//! The transfer saga end to end on a real PostgreSQL, from plain blocking code (the router's
//! calls run on a runtime of the test's own, as axum is async). Java's
//! `WalletSagaIntegrationTest`:
//!
//! 1. the happy path: 25 from A (100) to B (0) settles at A = 75, B = 25;
//! 2. a closed destination: A is debited, then refunded back to 100; B stays closed at 0;
//! 3. a missing destination: A is refunded back to 100.
//!
//! The first two also replay the follow-up step with the same transfer id, as an at-least-once
//! delivery would, and check that nothing moves twice.

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum_wallet_saga_pg::action::{
    CompleteTransferAction, RefundTransferAction, complete_transfer_action, refund_transfer_action,
};
use axum_wallet_saga_pg::app::App;
use axum_wallet_saga_pg::web::{TransferResponse, WalletResponse};
use ekbatan::blocking::block_on;
use ekbatan::{EkbatanConfig, ShardIdentifier, ShardedId};
use http_body_util::BodyExt;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use tower::ServiceExt;
use uuid::Uuid;

/// The config file `main` reads. The test reads the same file, its placeholders filled from the
/// containers.
const CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ekbatan.toml");

async fn call(
    router: &Router,
    method: &str,
    uri: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let request = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json")
        .body(match body {
            Some(body) => Body::from(body.to_string()),
            None => Body::empty(),
        })
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let value = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap()
    };
    (status, value)
}

/// The router, called from plain code: axum is async, so each call runs on a runtime of the
/// test's own and is waited on.
struct Http {
    runtime: tokio::runtime::Runtime,
    router: Router,
}

impl Http {
    fn call(&self, method: &str, uri: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.runtime.block_on(call(&self.router, method, uri, body))
    }
}

fn open(http: &Http, balance: i64) -> Uuid {
    let (status, body) = http.call(
        "POST",
        "/wallets",
        Some(json!({ "ownerId": Uuid::new_v4(), "currency": "USD", "initialBalance": balance })),
    );
    assert_eq!(status, StatusCode::CREATED, "{body}");
    serde_json::from_value::<WalletResponse>(body).unwrap().id
}

fn read(http: &Http, id: Uuid) -> WalletResponse {
    let (status, body) = http.call("GET", &format!("/wallets/{id}"), None);
    assert_eq!(status, StatusCode::OK, "{body}");
    serde_json::from_value(body).unwrap()
}

fn transfer(http: &Http, from: Uuid, to: Uuid, amount: i64) -> TransferResponse {
    let (status, body) = http.call(
        "POST",
        "/wallets/transfers",
        Some(json!({ "fromWalletId": from, "toWalletId": to, "amount": amount })),
    );
    assert_eq!(status, StatusCode::ACCEPTED, "{body}");
    serde_json::from_value(body).unwrap()
}

/// Waits (up to 15 seconds) until `id`'s balance is `expected`.
fn settles_at(http: &Http, id: Uuid, expected: i64) {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let balance = read(http, id).balance;
        if balance == Decimal::from(expected) {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{id}: {balance}, waited for {expected}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
fn transfers_settle_or_compensate() {
    let container = block_on(Postgres::default().with_tag("17-alpine").start()).unwrap();
    let port = block_on(container.get_host_port_ipv4(5432)).unwrap();
    let url = format!("jdbc:postgresql://127.0.0.1:{port}/postgres");
    let env = move |name: &str| match name {
        "DATABASE_URL" => Some(url.clone()),
        "DATABASE_USER" | "DATABASE_PASSWORD" => Some("postgres".to_owned()),
        _ => None,
    };
    let mut config = EkbatanConfig::load_with_env(CONFIG, &env).unwrap();
    // The jobs poll fast, so the test needn't wait for them.
    config.jobs = Some(json!({ "pollingInterval": "PT0.2S" }));
    let handler = config.local_event_handler.as_mut().unwrap();
    handler["fanoutPollDelay"] = json!("PT0.2S");
    handler["handlingPollDelay"] = json!("PT0.2S");
    let app = App::start(&config).unwrap();

    // The driver setting in `ekbatan.toml` reached the live connection, not only the file.
    let name: String = app
        .registry
        .primary(ShardIdentifier::DEFAULT)
        .unwrap()
        .get_result(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
            "current_setting('application_name')",
        )))
        .unwrap();
    assert_eq!(name, "wallet-service");
    let http = Http {
        runtime: tokio::runtime::Runtime::new().unwrap(),
        router: app.router.clone(),
    };

    // 1. The happy path.
    let (a, b) = (open(&http, 100), open(&http, 0));
    let started = transfer(&http, a, b, 25);
    assert_eq!(started.source_wallet.balance, Decimal::from(75));
    settles_at(&http, b, 25);
    assert_eq!(read(&http, a).balance, Decimal::from(75));
    // A replayed step 2 finds its marker and moves nothing.
    app.executor
        .execute::<CompleteTransferAction>(
            Some("replay"),
            complete_transfer_action::Params {
                transfer_id: started.transfer_id,
                from_wallet_id: ShardedId::from_uuid(a),
                to_wallet_id: ShardedId::from_uuid(b),
                amount: Decimal::from(25),
            },
        )
        .unwrap();
    assert_eq!(read(&http, b).balance, Decimal::from(25));
    assert_eq!(read(&http, a).balance, Decimal::from(75));
    println!(
        "happy path: 202, A debited to 75 at once, B credited to 25 after; a replay moves nothing"
    );

    // 2. A closed destination: debited, then refunded.
    let (a, b) = (open(&http, 100), open(&http, 0));
    let (status, body) = http.call("POST", &format!("/wallets/{b}/close"), None);
    assert_eq!(
        (status, body["state"].as_str()),
        (StatusCode::OK, Some("CLOSED"))
    );
    let started = transfer(&http, a, b, 25);
    assert_eq!(started.source_wallet.balance, Decimal::from(75));
    settles_at(&http, a, 100);
    let closed = read(&http, b);
    assert_eq!(
        (closed.balance, closed.state.as_str()),
        (Decimal::ZERO, "CLOSED")
    );
    app.executor
        .execute::<RefundTransferAction>(
            Some("replay"),
            refund_transfer_action::Params {
                transfer_id: started.transfer_id,
                from_wallet_id: ShardedId::from_uuid(a),
                amount: Decimal::from(25),
            },
        )
        .unwrap();
    assert_eq!(read(&http, a).balance, Decimal::from(100));
    println!(
        "closed destination: A debited to 75, then refunded to 100; B still CLOSED at 0; a replayed refund moves nothing"
    );

    // 3. A destination that doesn't exist.
    let a = open(&http, 100);
    transfer(&http, a, Uuid::new_v4(), 25);
    settles_at(&http, a, 100);
    println!("missing destination: A refunded to 100");

    // Step 1 refuses what it can't do, before anything is written.
    let (status, body) = http.call(
        "POST",
        "/wallets/transfers",
        Some(json!({ "fromWalletId": a, "toWalletId": Uuid::new_v4(), "amount": 1000 })),
    );
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "Insufficient balance for transfer");
    println!("an overdraft: 422 Insufficient balance for transfer, nothing written");

    app.stop();
    // The container removes itself on drop, which needs a runtime around it.
    let _inside = ekbatan::blocking::runtime().enter();
    drop(container);
}
