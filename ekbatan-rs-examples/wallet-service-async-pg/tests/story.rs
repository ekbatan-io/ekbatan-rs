//! The story against a PostgreSQL in Docker, checked step by step. The settings are the
//! example's own `ekbatan.toml`, read as `main` reads it with the container's address in its
//! placeholders, and its driver setting is checked on a live connection.

use ekbatan::aio::AsyncDatabaseRegistry;
use ekbatan::{EkbatanConfig, ShardIdentifier};
use rust_decimal::Decimal;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

/// The config file `main` reads. The test reads the same file, its placeholders filled from the
/// container.
const CONFIG: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/ekbatan.toml");

#[tokio::test(flavor = "multi_thread")]
async fn one_wallets_life() {
    let container = Postgres::default()
        .with_tag("17-alpine")
        .start()
        .await
        .unwrap();
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let url = format!("jdbc:postgresql://127.0.0.1:{port}/postgres");
    let env = move |name: &str| match name {
        "DATABASE_URL" => Some(url.clone()),
        "DATABASE_USER" | "DATABASE_PASSWORD" => Some("postgres".to_owned()),
        _ => None,
    };
    let config = EkbatanConfig::load_with_env(CONFIG, &env).unwrap();

    let mut lines = Vec::new();
    let ending = wallet_service_async_pg::story::run(&config, |line| {
        println!("{line}");
        lines.push(line);
    })
    .await
    .unwrap();

    assert_eq!(lines[0], "1. migrated: 4 migration file(s) applied");
    assert_eq!(ending.balance, Decimal::new(3550, 2));
    assert_eq!((ending.state.as_str(), ending.version), ("CLOSED", 3));
    assert_eq!(
        ending.event_types,
        ["WalletCreatedEvent", "WalletMoneyDepositedEvent"]
    );
    assert_eq!(ending.refused, "Deposit amount must be positive");
    assert_eq!(lines.len(), 7);

    // The driver setting in `ekbatan.toml` reached a live connection, not only the file.
    let registry =
        AsyncDatabaseRegistry::from_sharding_config(config.sharding.as_ref().unwrap()).unwrap();
    let name: String = registry
        .primary(ShardIdentifier::DEFAULT)
        .unwrap()
        .get_result(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
            "current_setting('application_name')",
        )))
        .await
        .unwrap();
    registry.close().await;
    assert_eq!(name, "wallet-service");
}
