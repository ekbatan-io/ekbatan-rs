//! The migrator on real databases: Java's migration files, per shard, run by the app.

mod common;

use std::path::{Path, PathBuf};

use ekbatan::migration::{MigrationError, MigrationLocation, Migrator};
use ekbatan::{Dialect, Error, embed_migrations};

use common::{Cluster, MEXICO, concurrently_finishes, start};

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

fn targets(cluster: &Cluster) -> Vec<ekbatan::migration::MigrationTarget> {
    cluster
        .shards
        .iter()
        .map(|s| Migrator::target(s.shard, s.server.config(&s.database)))
        .collect()
}

/// A fresh folder under the test's target dir, with these files.
fn folder(name: &str, dialect: Dialect, files: &[(&str, &str)]) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("migrations-{dialect:?}-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in files {
        std::fs::write(dir.join(file), text).unwrap();
    }
    dir
}

fn embedded(dialect: Dialect) -> MigrationLocation {
    match dialect {
        Dialect::Postgres => embed_migrations!("migrations/postgres"),
        Dialect::MySql => embed_migrations!("migrations/mysql"),
        Dialect::MariaDb => embed_migrations!("migrations/mariadb"),
        Dialect::Sqlite => embed_migrations!("migrations/sqlite"),
    }
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let say = |what: &str| println!("[{dialect:?}] {what}");
    // MySQL and MariaDB also make the event log's database (V0000).
    let files = if matches!(dialect, Dialect::Postgres | Dialect::Sqlite) {
        4
    } else {
        5
    };

    // First run: every file, on every shard, in order.
    let results = Migrator::builder()
        .with_targets(targets(&cluster))
        .locations([cluster.migrations()])
        .migrate()
        .await
        .unwrap();
    assert_eq!(results.len(), 2);
    for result in &results {
        assert_eq!(result.migrations_executed, files);
        assert_eq!(result.initial_schema_version, None);
        assert_eq!(result.target_schema_version.as_deref(), Some("0004"));
    }
    assert_eq!(results[1].target.name, "shard-1-0");
    say("first run: Java's files applied on both shards");

    // Again: nothing to do. And the same files built into the binary are the same migrations
    // (a changed checksum would be refused).
    for location in [
        MigrationLocation::from(cluster.migrations()),
        embedded(dialect),
    ] {
        let again = Migrator::builder()
            .with_targets(targets(&cluster))
            .locations([location])
            .migrate()
            .await
            .unwrap();
        assert!(
            again.iter().all(|r| r.migrations_executed == 0
                && r.initial_schema_version.as_deref() == Some("0004"))
        );
    }
    say("second run, from the folder and from the binary: nothing applied");

    // A file changed after it was applied is refused.
    let original = std::fs::read_dir(cluster.migrations()).unwrap();
    let mut copied: Vec<(String, String)> = original
        .map(|e| e.unwrap().path())
        .map(|p| {
            let name = p.file_name().unwrap().to_str().unwrap().to_owned();
            (name, std::fs::read_to_string(&p).unwrap())
        })
        .collect();
    for (name, text) in &mut copied {
        if name.starts_with("V0003") {
            text.push_str("\n-- changed\n");
        }
    }
    let borrowed: Vec<(&str, &str)> = copied.iter().map(|(n, t)| (&**n, &**t)).collect();
    let changed = Migrator::builder()
        .with_targets(targets(&cluster))
        .locations([folder("changed", dialect, &borrowed)])
        .migrate()
        .await;
    assert!(
        matches!(
            &changed,
            Err(Error::Migration {
                source: MigrationError::Validate { problems, .. },
                ..
            }) if matches!(&problems[..], [problem]
                if problem.starts_with("Migration checksum mismatch for migration version 0003\n"))
        ),
        "{changed:?}"
    );
    say("a file changed after it was applied: refused");

    // Outside a transaction: PostgreSQL's CREATE INDEX CONCURRENTLY is found on its own, as
    // Flyway finds it; Flyway's executeInTransaction=false takes any file out.
    let (concurrent_a, concurrent_b) = match dialect {
        Dialect::Postgres => (
            "CREATE INDEX CONCURRENTLY idx_wallets_currency ON wallets (currency);",
            "CREATE INDEX CONCURRENTLY idx_wallets_state ON wallets (state);",
        ),
        Dialect::MySql | Dialect::MariaDb | Dialect::Sqlite => (
            "CREATE INDEX idx_wallets_currency ON wallets (currency);",
            "CREATE INDEX idx_wallets_state ON wallets (state);",
        ),
    };
    let outside_files = [
        ("V0005__concurrent_index.sql", concurrent_a),
        ("V0006__concurrent_index_flyway_conf.sql", concurrent_b),
        (
            "V0006__concurrent_index_flyway_conf.sql.conf",
            "executeInTransaction=false\n",
        ),
    ];
    let outside = concurrently_finishes(
        Migrator::builder()
            .with_targets(targets(&cluster))
            .locations([
                MigrationLocation::from(cluster.migrations()),
                folder("no-tx", dialect, &outside_files).into(),
            ])
            .migrate(),
    )
    .await
    .unwrap();
    assert!(
        outside
            .iter()
            .all(|r| r.migrations_executed == 2
                && r.target_schema_version.as_deref() == Some("0006"))
    );
    say("CREATE INDEX CONCURRENTLY and executeInTransaction=false: run outside a transaction");

    // A failure on the second shard: the first stays migrated, the error names the shard.
    cluster
        .run_sql(MEXICO, "CREATE TABLE in_the_way (x INT)")
        .await;
    let mut failing_files = outside_files.to_vec();
    failing_files.push(("V0007__in_the_way.sql", "CREATE TABLE in_the_way (x INT);"));
    let failed = Migrator::builder()
        .with_targets(targets(&cluster))
        .locations([
            MigrationLocation::from(cluster.migrations()),
            folder("fails", dialect, &failing_files).into(),
        ])
        .migrate()
        .await;
    // PostgreSQL and SQLite roll the file back; MySQL and MariaDB keep a failed row.
    let rolled_back = matches!(dialect, Dialect::Postgres | Dialect::Sqlite);
    assert!(
        matches!(
            &failed,
            Err(Error::Migration {
                target,
                source: MigrationError::Failed { version, description, rolled_back: r, .. },
            }) if target == "shard-1-0 (1:0)"
                && version.as_deref() == Some("0007")
                && description == "in the way"
                && *r == rolled_back
        ),
        "{failed:?}"
    );
    say("a failure on the second shard: stops there and names it");

    // Names Flyway can't read are refused with validate_migration_naming; one version twice
    // is refused always.
    for bad in [
        "V2_x.sql",
        "v3__lower_case.sql",
        "R4__numbered_repeatable.sql",
    ] {
        let refused = Migrator::builder()
            .with_targets(targets(&cluster))
            .locations([folder("bad", dialect, &[(bad, "SELECT 1;")])])
            .validate_migration_naming(true)
            .migrate()
            .await;
        assert!(
            matches!(
                &refused,
                Err(Error::Migration { source: MigrationError::Other(m), .. })
                    if m.starts_with("Invalid SQL filenames found:\r\n")
            ),
            "{bad}: {refused:?}"
        );
    }
    let twice = Migrator::builder()
        .with_targets(targets(&cluster))
        .locations([
            folder("one", dialect, &[("V9__a.sql", "SELECT 1;")]),
            folder("two", dialect, &[("V9__b.sql", "SELECT 1;")]),
        ])
        .migrate()
        .await;
    assert!(
        matches!(
            &twice,
            Err(Error::Migration { source: MigrationError::Other(m), .. })
                if m.starts_with("Found more than one migration with version 9\nOffenders:\n")
        ),
        "{twice:?}"
    );
    say("bad names and a version twice: refused");
}
