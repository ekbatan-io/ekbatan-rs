//! The worker end to end on a real PostgreSQL, from plain blocking code. Java's
//! `WalletJobsIntegrationTest`: the stipend job tops up under-funded wallets (and leaves the
//! rest), and each top-up's event becomes a notification through the handler.

use std::time::{Duration, Instant};

use ekbatan::blocking::{Repository, block_on};
use ekbatan::{EkbatanConfig, Persistable, ShardIdentifier};
use job_worker_pg::action::{WalletCreateAction, wallet_create_action};
use job_worker_pg::app::Worker;
use job_worker_pg::jobs::{STIPEND, THRESHOLD};
use rust_decimal::Decimal;
use serde_json::json;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use uuid::Uuid;

/// The config file `main` reads. The test reads the same file, its placeholders filled from the
/// containers.
const CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ekbatan.toml");

#[test]
fn the_stipend_tops_up_poor_wallets_and_each_top_up_notifies() {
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
    let worker = Worker::start(&config).unwrap();

    // The driver setting in `ekbatan.toml` reached the live connection, not only the file.
    let name: String = worker
        .registry
        .primary(ShardIdentifier::DEFAULT)
        .unwrap()
        .get_result(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
            "current_setting('application_name')",
        )))
        .unwrap();
    assert_eq!(name, "wallet-service");

    let open = |balance: i64| {
        worker
            .executor
            .execute::<WalletCreateAction>(
                Some("test"),
                wallet_create_action::Params {
                    country_code: None,
                    owner_id: Uuid::new_v4(),
                    currency: "USD".to_owned(),
                    initial_balance: Decimal::from(balance),
                },
            )
            .unwrap()
    };
    let poor = open(0);
    let rich = open(500);

    let deadline = Instant::now() + Duration::from_secs(20);
    let notifications = loop {
        let found = worker.notifications.find_all().unwrap();
        if !found.is_empty() || Instant::now() > deadline {
            break found;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let topped_up = worker.wallets.get_by_id(poor.id()).unwrap();
    assert!(*topped_up.balance() >= STIPEND, "{}", topped_up.balance());
    assert!(*topped_up.balance() < THRESHOLD + STIPEND);
    assert_eq!(
        *worker.wallets.get_by_id(rich.id()).unwrap().balance(),
        Decimal::from(500)
    );
    println!(
        "the stipend topped the poor wallet up to {} and left the rich one at 500",
        topped_up.balance()
    );
    assert!(!notifications.is_empty());
    assert!(notifications.iter().all(|n| {
        n.recipient() == "stipend@system.local" && *n.wallet_id() == poor.id().uuid()
    }));
    println!(
        "each top-up's event became a notification ({} so far)",
        notifications.len()
    );

    let stopping = Instant::now();
    worker.stop();
    assert!(stopping.elapsed() < Duration::from_secs(5));
    println!(
        "stop(): running jobs finished, pools closed, in {:?}",
        stopping.elapsed()
    );
    let _inside = ekbatan::blocking::runtime().enter();
    drop(container);
}
