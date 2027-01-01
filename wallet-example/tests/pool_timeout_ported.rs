//! Java's `BasePoolTimeoutIntegrationTest` (ekbatan-integration-tests, core-repo; run there on
//! PostgreSQL, MySQL and MariaDB), on PostgreSQL, MySQL, MariaDB and SQLite: a caller waits the
//! pool timeout for a connection, then fails. Rust's connections.rs checks this on PostgreSQL
//! only.
//!
//! Java reads the pool's settings from a map (`maximumPoolSize` 1, `poolTimeout` PT1S); here they
//! are set on the config in code (reading `pool_timeout` from a file is
//! ekbatan/tests/data_source_durations_ported.rs's).

mod common;

use std::time::{Duration, Instant};

use common::{GLOBAL, start};
use ekbatan::DataSourceConfig;
use ekbatan::{ConnectionProvider, Dialect};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    a_caller_waits_the_pool_timeout_for_a_connection_and_then_fails(&cluster, dialect).await;
}

async fn a_caller_waits_the_pool_timeout_for_a_connection_and_then_fails(
    cluster: &common::Cluster,
    dialect: Dialect,
) {
    println!("[{dialect:?}] case: a_caller_waits_the_pool_timeout_for_a_connection_and_then_fails");
    // GIVEN - a pool of one, its only connection held
    let config = DataSourceConfig {
        maximum_pool_size: 1,
        pool_timeout: Some(Duration::from_secs(1)),
        ..cluster.config(GLOBAL)
    };
    let pool = ConnectionProvider::from_config(&config).unwrap();
    let held = pool.acquire().await.unwrap();

    // WHEN
    let started = Instant::now();
    let refused = pool.acquire().await.err().map(|e| e.to_string());
    let waited = started.elapsed();

    // THEN - it failed after about the second it was given, not the default 30
    println!("  Rust: after {waited:?}: {refused:?}");
    assert_eq!(
        refused.as_deref(),
        Some(
            "no database connection: timed out waiting for a connection from the pool after 1s \
             (pool_timeout)"
        )
    );
    assert!(
        waited >= Duration::from_millis(900) && waited <= Duration::from_secs(5),
        "{waited:?}"
    );
    drop(held);
    pool.close().await;
}
