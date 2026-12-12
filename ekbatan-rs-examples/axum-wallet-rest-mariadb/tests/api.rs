//! The service end to end on a real MariaDB, from plain blocking code: the app is built from
//! its own `ekbatan.toml` (the database's address filled in through the file's `${DATABASE_URL}`
//! placeholders), every endpoint is called through the router (on a runtime of the test's own,
//! as axum is async), and the notification the event handler writes after a deposit is waited
//! for. Java's `WalletControllerIntegrationTest`.

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::Body;
use axum::http::{Request, StatusCode};
use axum_wallet_rest_mariadb::app::App;
use axum_wallet_rest_mariadb::web::WalletResponse;
use ekbatan::blocking::block_on;
use ekbatan::{EkbatanConfig, Persistable, ShardIdentifier};
use http_body_util::BodyExt;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use tower::ServiceExt;
use uuid::Uuid;

/// The config file `main` reads. The test reads the same file, its placeholders filled from the
/// containers.
const CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ekbatan.toml");

/// A driver setting `ekbatan.toml` passes to the connection (`dataSourceProperties`), and the SQL
/// that reads it back from the database.
const SETTING: (&str, &str) = ("CAST(@@session.innodb_lock_wait_timeout AS CHAR)", "10");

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

fn wallet(value: Value) -> WalletResponse {
    serde_json::from_value(value).unwrap()
}

#[test]
fn the_wallet_api_end_to_end() {
    let container = block_on(
        Mariadb::default()
            .with_tag("11.8")
            .with_env_var("MARIADB_USER", "wallet")
            .with_env_var("MARIADB_PASSWORD", "wallet")
            .with_copy_to(
                "/docker-entrypoint-initdb.d/init.sql",
                include_bytes!("../init.sql").to_vec(),
            )
            .start(),
    )
    .unwrap();
    let port = block_on(container.get_host_port_ipv4(3306)).unwrap();

    // The shipped config file, read as `main` reads it, with the container's address in its
    // placeholders.
    let url = format!("jdbc:mariadb://127.0.0.1:{port}/test");
    let env = move |name: &str| match name {
        "DATABASE_URL" => Some(url.clone()),
        "DATABASE_USER" | "DATABASE_PASSWORD" => Some("wallet".to_owned()),
        _ => None,
    };
    let mut config = EkbatanConfig::load_with_env(CONFIG, &env).unwrap();
    // The jobs poll fast, so the test needn't wait for them.
    config.jobs = Some(json!({ "pollingInterval": "PT0.2S" }));
    let handler = config.local_event_handler.as_mut().unwrap();
    handler["fanoutPollDelay"] = json!("PT0.2S");
    handler["handlingPollDelay"] = json!("PT0.2S");
    let app = App::start(&config).unwrap();
    let router = &app.router;
    // axum is async: the router's calls run on a runtime of the test's own.
    let http = tokio::runtime::Runtime::new().unwrap();

    // The driver setting in `ekbatan.toml` reached the live connection, not only the file.
    let (read_back, expected) = SETTING;
    let value: String = app
        .registry
        .primary(ShardIdentifier::DEFAULT)
        .unwrap()
        .get_result(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
            read_back,
        )))
        .unwrap();
    assert_eq!(value, expected);
    println!("the driver setting from ekbatan.toml reached the connection: {value}");

    // Open.
    let owner = Uuid::new_v4();
    let (status, body) = http.block_on(call(
        router,
        "POST",
        "/wallets",
        Some(json!({ "ownerId": owner, "currency": "USD", "initialBalance": 10 })),
    ));
    assert_eq!(status, StatusCode::CREATED, "{body}");
    let opened = wallet(body);
    assert_eq!((opened.balance, opened.version), (Decimal::TEN, 1));
    assert_eq!((opened.shard_group, opened.shard_member), (0, 0));
    let id = opened.id;
    println!("POST /wallets: 201, balance 10, version 1");

    // Two deposits at once: the keyed lock runs them one after the other, so neither fails on
    // the optimistic lock.
    let deposits = format!("/wallets/{id}/deposits");
    let (first, second) = http.block_on(async {
        tokio::join!(
            call(
                router,
                "POST",
                &deposits,
                Some(json!({ "amount": 5.5, "recipient": "alice@example.com" }))
            ),
            call(
                router,
                "POST",
                &deposits,
                Some(json!({ "amount": 1, "recipient": "bob@example.com" }))
            ),
        )
    });
    assert_eq!(
        (first.0, second.0),
        (StatusCode::OK, StatusCode::OK),
        "{first:?} {second:?}"
    );
    let (status, body) = http.block_on(call(router, "GET", &format!("/wallets/{id}"), None));
    assert_eq!(status, StatusCode::OK);
    let read = wallet(body);
    assert_eq!((read.balance, read.version), (Decimal::new(165, 1), 3));
    println!("two deposits at once under the keyed lock: both 200, balance 16.5, version 3");

    // Mistakes answer as such.
    let (status, body) = http.block_on(call(
        router,
        "POST",
        &deposits,
        Some(json!({ "amount": -1 })),
    ));
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{body}");
    assert_eq!(body["error"], "Deposit amount must be positive");
    let (status, _) = http.block_on(call(
        router,
        "GET",
        &format!("/wallets/{}", Uuid::new_v4()),
        None,
    ));
    assert_eq!(status, StatusCode::NOT_FOUND);
    println!("a negative deposit: 422 with the model's message; an unknown wallet: 404");

    // The repository's own queries, Java's: by owner, on a shard, open and poor.
    let mine = app.wallets.find_all_by_owner_id(owner).unwrap();
    assert_eq!(mine.iter().map(|w| w.id().uuid()).collect::<Vec<_>>(), [id]);
    let home = ShardIdentifier::DEFAULT;
    assert!(app.wallets.exists_on_shard(home, id).unwrap());
    assert_eq!(app.wallets.find_all_on_shard(home).unwrap().len(), 1);
    let poor = app
        .wallets
        .find_open_with_balance_below(Decimal::new(20, 0))
        .unwrap();
    assert_eq!(poor.iter().map(|w| w.id().uuid()).collect::<Vec<_>>(), [id]);
    println!("by owner, on the home shard, open with less than 20: the one wallet");

    // The handler: each deposit becomes a notification, in its own transaction, soon after.
    let deadline = Instant::now() + Duration::from_secs(15);
    let notifications = loop {
        let found = app.notifications.find_all_by_wallet_id(id).unwrap();
        if found.len() >= 2 || Instant::now() > deadline {
            break found;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut recipients: Vec<&str> = notifications
        .iter()
        .map(|n| n.recipient().as_str())
        .collect();
    recipients.sort();
    assert_eq!(recipients, ["alice@example.com", "bob@example.com"]);
    assert!(
        notifications
            .iter()
            .all(|n| *n.wallet_id() == id && n.message().starts_with("Deposit of "))
    );
    println!("the event handler recorded a notification per deposit");

    // A join (wallets JOIN notifications): the wallets that notified a recipient.
    let notifying_alice = app.wallets.find_all_notifying("alice@example.com").unwrap();
    assert_eq!(
        notifying_alice
            .iter()
            .map(|w| w.id().uuid())
            .collect::<Vec<_>>(),
        [id]
    );
    let notifying_nobody = app.wallets.find_all_notifying("carol@example.com").unwrap();
    assert!(notifying_nobody.is_empty());
    println!("the join finds the wallet that notified alice, and none for carol");

    // Close.
    let (status, body) = http.block_on(call(router, "POST", &format!("/wallets/{id}/close"), None));
    assert_eq!(status, StatusCode::OK);
    assert_eq!(wallet(body).state, "CLOSED");
    println!("POST /wallets/{{id}}/close: CLOSED");

    let stopping = Instant::now();
    app.stop();
    assert!(stopping.elapsed() < Duration::from_secs(5));
    // The container removes itself on drop, which needs a runtime around it.
    let _inside = ekbatan::blocking::runtime().enter();
    drop(container);
}
