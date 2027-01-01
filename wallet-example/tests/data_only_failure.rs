//! A migration file that only changes data, failing, on MySQL and MariaDB
//! (docs/reference/migrations.md, "When a migration fails"): its data is rolled back as a whole,
//! yet the run is recorded as failed, as Flyway records it on a database whose schema changes
//! commit on their own. The next run refuses until `repair()` removes the failed row; then the
//! fixed file runs.

mod common;

use std::path::PathBuf;

use ekbatan::migration::{MigrationError, Migrator};
use ekbatan::{Dialect, Error};

use common::start_one;

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

fn folder(dialect: Dialect, name: &str, files: &[(&str, &str)]) -> PathBuf {
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("data-only-failure-{dialect:?}"))
        .join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

async fn run(dialect: Dialect) {
    let server = start_one(dialect).await;
    let database = server.first_database;
    let config = server.config(database);
    let first = ("V1__table.sql", "CREATE TABLE t (x BIGINT);");
    // Data only: the first INSERT runs, the second fails.
    let bad = (
        "V2__data.sql",
        "INSERT INTO t VALUES (1);\nINSERT INTO nope VALUES (1);\n",
    );
    let failing = folder(dialect, "failing", &[first, bad]);
    let error = Migrator::migrate(&config, [failing.to_str().unwrap()])
        .await
        .unwrap_err();
    let Error::Migration { source, .. } = &error else {
        panic!("{error:?}")
    };
    let MigrationError::Failed {
        version,
        rolled_back,
        ..
    } = source
    else {
        panic!("{source:?}")
    };
    assert_eq!(version.as_deref(), Some("2"));
    // The data is rolled back...
    assert_eq!(
        server.numbers(database, "SELECT COUNT(*) FROM t").await,
        [0]
    );
    // ...and the run recorded as failed all the same.
    assert!(!rolled_back);
    let history = server
        .rows(
            database,
            "SELECT version, CASE WHEN success THEN 'ok' ELSE 'failed' END \
             FROM flyway_schema_history ORDER BY installed_rank",
        )
        .await;
    assert_eq!(
        history,
        [
            vec![Some("1".to_owned()), Some("ok".to_owned())],
            vec![Some("2".to_owned()), Some("failed".to_owned())],
        ]
    );
    println!(
        "[{dialect:?}] a data-only file failed: its row rolled back, the run recorded as failed"
    );

    // The next run refuses until repair().
    let fixed = folder(
        dialect,
        "fixed",
        &[first, ("V2__data.sql", "INSERT INTO t VALUES (1);\n")],
    );
    let refused = Migrator::migrate(&config, [fixed.to_str().unwrap()])
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("failed migration"), "{refused}");
    println!("[{dialect:?}] the next run refuses: {refused}");
    let repaired = Migrator::repair(&config, [fixed.to_str().unwrap()])
        .await
        .unwrap();
    assert_eq!(repaired.migrations_removed.len(), 1);
    let done = Migrator::migrate(&config, [fixed.to_str().unwrap()])
        .await
        .unwrap();
    assert_eq!(done.migrations_executed, 1);
    assert_eq!(
        server.numbers(database, "SELECT COUNT(*) FROM t").await,
        [1]
    );
    println!("[{dialect:?}] repair() removed the failed row; the fixed file ran");
}
