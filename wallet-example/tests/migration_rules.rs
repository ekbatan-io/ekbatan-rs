//! The migrator's rules on real databases, as Flyway's and ekbatan-py's: what is refused before
//! anything runs, what an older release only warns about, a failure and `repair`, repeatable
//! migrations, statements with bodies, and several processes migrating at once - each on a
//! fresh database, on PostgreSQL, MySQL and MariaDB.
//!
//! A test binary of its own: it installs the process's global `tracing` subscriber, to see what
//! the migrator logs.

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use ekbatan::migration::{
    MigrationError, MigrationResult, MigrationTarget, Migrator, RepairResult, ValidateError,
};
use ekbatan::{Dialect, Error, ShardIdentifier};
use sqlx::Connection;
use sqlx::migrate::Migrate;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

use common::{Cluster, Server, start};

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

async fn run(dialect: Dialect) {
    capture_logs();
    let cluster = start(dialect).await;
    let server = &*cluster.shards[0].server;
    basics(server).await;
    refusals(server).await;
    older_release(server).await;
    failure_and_repair(server).await;
    repair_records_what_was_meant(server).await;
    repeatables(server).await;
    a_newer_releases_repeatables(server).await;
    bodies(server).await;
    several_at_once(&cluster).await;
}

// -- the log -------------------------------------------------------------------------------------

/// (level, message) of each line the migrator logged.
static LINES: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());

struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target() == "ekbatan::migration"
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(self.next_span.fetch_add(1, Ordering::Relaxed) + 1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        struct Message(String);

        impl Visit for Message {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }

        let mut message = Message(String::new());
        event.record(&mut message);
        LINES
            .lock()
            .unwrap()
            .push((*event.metadata().level(), message.0));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn capture_logs() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        tracing::subscriber::set_global_default(Capture {
            next_span: AtomicU64::new(0),
        })
        .expect("the only subscriber");
    });
}

/// The lines logged about one target, in order.
fn logged(label: &str) -> Vec<(Level, String)> {
    let prefix = format!("{label}: ");
    LINES
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, line)| line.starts_with(&prefix))
        .map(|(level, line)| (*level, line[prefix.len()..].to_owned()))
        .collect()
}

// -- a fresh database ----------------------------------------------------------------------------

/// A fresh database on a test server, migrated from folders written for each run.
struct Db<'s> {
    server: &'s Server,
    name: String,
    runs: AtomicUsize,
}

fn tag(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "pg",
        Dialect::MySql => "my",
        Dialect::MariaDb => "ma",
    }
}

impl<'s> Db<'s> {
    async fn fresh(server: &'s Server, scenario: &str) -> Db<'s> {
        let name = format!("{scenario}_{}", tag(server.dialect));
        server
            .run_sql(server.first_database, &format!("CREATE DATABASE {name}"))
            .await;
        Db {
            server,
            name,
            runs: AtomicUsize::new(0),
        }
    }

    fn target(&self) -> MigrationTarget {
        Migrator::named_target(
            ShardIdentifier::new(0, 0),
            &self.name,
            self.server.config(&self.name),
        )
    }

    fn label(&self) -> String {
        format!("{} (0:0)", self.name)
    }

    /// A fresh folder holding these files.
    fn folder(&self, files: &[(&str, &str)]) -> PathBuf {
        let run = self.runs.fetch_add(1, Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rules-{}-{run}", self.name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        dir
    }

    async fn migrate(&self, files: &[(&str, &str)]) -> Result<MigrationResult, Error> {
        Migrator::builder()
            .with_target(self.target())
            .locations([self.folder(files)])
            .migrate()
            .await
            .map(|mut results| results.remove(0))
    }

    async fn repair(&self, files: &[(&str, &str)]) -> Result<RepairResult, Error> {
        Migrator::builder()
            .with_target(self.target())
            .locations([self.folder(files)])
            .repair()
            .await
            .map(|mut results| results.remove(0))
    }

    async fn sql(&self, sql: &str) {
        self.server.run_sql(&self.name, sql).await;
    }

    async fn numbers(&self, sql: &str) -> Vec<i64> {
        self.server.numbers(&self.name, sql).await
    }

    async fn texts(&self, sql: &str) -> Vec<String> {
        self.server.texts(&self.name, sql).await
    }

    /// A table or a view of this name exists.
    async fn has(&self, table: &str) -> bool {
        let schema = match self.server.dialect {
            Dialect::Postgres => "current_schema()",
            Dialect::MySql | Dialect::MariaDb => "DATABASE()",
        };
        self.numbers(&format!(
            "SELECT COUNT(*) FROM information_schema.tables \
             WHERE table_schema = {schema} AND table_name = '{table}'"
        ))
        .await
            == [1]
    }

    async fn versions(&self) -> Vec<i64> {
        self.numbers("SELECT version FROM _sqlx_migrations ORDER BY version")
            .await
    }
}

/// The problems a refused run names; panics on anything else.
fn problems(result: Result<MigrationResult, Error>) -> Vec<ValidateError> {
    match result {
        Err(Error::Migration {
            source: MigrationError::Validate(problems),
            ..
        }) => problems,
        other => panic!("expected the run refused, got {other:?}"),
    }
}

/// The migration that failed, and whether its row is kept as failed; panics on anything else.
fn failure(result: &Result<MigrationResult, Error>) -> (String, bool) {
    match result {
        Err(Error::Migration {
            source:
                MigrationError::Failed {
                    migration,
                    kept_as_failed,
                    ..
                },
            ..
        }) => (migration.clone(), *kept_as_failed),
        other => panic!("expected a failed migration, got {other:?}"),
    }
}

fn say(dialect: Dialect, what: &str) {
    println!("[{dialect:?}] {what}");
}

// -- the scenarios -------------------------------------------------------------------------------

/// Numbered files, then repeatable ones in Java's order; nothing again; line endings and a
/// byte-order mark aren't a change; no files at all is a warning; each step logged.
async fn basics(server: &Server) {
    let db = Db::fresh(server, "basics").await;
    let files = [
        (
            "V1__first.sql",
            "CREATE TABLE first_table (\n    x BIGINT\n);\n",
        ),
        (
            "V2__second.sql",
            "CREATE TABLE second_table (\n    x BIGINT\n);\n",
        ),
        (
            "R__b_view.sql",
            "CREATE OR REPLACE VIEW b_view AS\nSELECT x FROM first_table;\n",
        ),
        (
            "R__A_view.sql",
            "CREATE OR REPLACE VIEW a_view AS\nSELECT x FROM second_table;\n",
        ),
    ];
    let first = db.migrate(&files).await.unwrap();
    assert_eq!(
        first.migrations,
        [
            "V1__first.sql",
            "V2__second.sql",
            "R__A_view.sql",
            "R__b_view.sql"
        ]
    );
    assert_eq!(first.migrations_executed, 4);
    assert_eq!(
        (first.initial_version, first.target_version),
        (None, Some(2))
    );
    assert!(first.warnings.is_empty(), "{:?}", first.warnings);
    assert!(db.has("a_view").await && db.has("b_view").await);
    assert_eq!(db.versions().await, [1, 2]);

    let again = db.migrate(&files).await.unwrap();
    assert!(again.migrations.is_empty() && again.warnings.is_empty());
    assert_eq!(
        (again.initial_version, again.target_version),
        (Some(2), Some(2))
    );

    let windows: Vec<(String, String)> = files
        .iter()
        .map(|(name, text)| {
            (
                (*name).to_owned(),
                format!("\u{feff}{}", text.replace('\n', "\r\n")),
            )
        })
        .collect();
    let windows: Vec<(&str, &str)> = windows.iter().map(|(n, t)| (&**n, &**t)).collect();
    let same = db.migrate(&windows).await.unwrap();
    assert!(
        same.migrations.is_empty() && same.warnings.is_empty(),
        "{same:?}"
    );

    let none = db.migrate(&[]).await.unwrap();
    assert!(none.migrations.is_empty());
    assert_eq!(
        none.warnings[0],
        "no migrations found - are the locations right?"
    );

    let lines = logged(&db.label());
    for expected in [
        (Level::INFO, "current version << empty >>"),
        (Level::INFO, "migrating to version 1 - first"),
        (Level::INFO, "migrating to version 2 - second"),
        (Level::INFO, "applying repeatable migration \"A view\""),
        (Level::INFO, "applying repeatable migration \"b view\""),
        (Level::INFO, "applied 4 migrations, now at version 2"),
        (Level::INFO, "current version 2"),
        (Level::INFO, "up to date, nothing to apply"),
        (
            Level::WARN,
            "no migrations found - are the locations right?",
        ),
    ] {
        assert!(
            lines
                .iter()
                .any(|(l, m)| *l == expected.0 && m == expected.1),
            "{expected:?} not in {lines:#?}"
        );
    }
    say(
        server.dialect,
        "basics: numbered then repeatable, line endings no change, logged",
    );
}

/// What Flyway refuses is refused before anything runs, every problem named.
async fn refusals(server: &Server) {
    let db = Db::fresh(server, "refusals").await;
    let a = ("V1__a.sql", "CREATE TABLE a (x BIGINT);");
    let b = ("V2__b.sql", "CREATE TABLE b (x BIGINT);");
    let c = ("V3__c.sql", "CREATE TABLE c (x BIGINT);");
    let d = ("V4__d.sql", "CREATE TABLE d (x BIGINT);");
    db.migrate(&[a, c]).await.unwrap();

    // C1: 2 arrived after 3 was applied. Nothing runs, not even 4.
    assert_eq!(
        problems(db.migrate(&[a, b, c, d]).await),
        [ValidateError::ResolvedVersionedMigrationNotApplied {
            version: 2,
            description: "b".to_owned(),
            newest_applied: 3
        }]
    );
    assert!(!db.has("b").await && !db.has("d").await);

    let edited = ("V1__a.sql", "CREATE TABLE a (x BIGINT); -- edited");
    assert_eq!(
        problems(db.migrate(&[edited, c]).await),
        [ValidateError::ChecksumMismatch {
            version: 1,
            description: "a".to_owned()
        }]
    );
    assert_eq!(
        problems(db.migrate(&[a, ("V3__c_renamed.sql", c.1)]).await),
        [ValidateError::DescriptionMismatch {
            version: 3,
            applied: "c".to_owned(),
            resolved: "c renamed".to_owned()
        }]
    );
    assert_eq!(
        problems(db.migrate(&[c]).await),
        [ValidateError::AppliedVersionedMigrationNotResolved {
            version: 1,
            description: "a".to_owned()
        }]
    );

    let message = db.migrate(&[edited, b, c]).await.unwrap_err().to_string();
    let expected = format!(
        "{}: the migrations here do not match what this database has applied, so nothing was \
         run:\n  - version 1 (a) has changed since it was applied. An applied migration is \
         history: put the file back as it was, and make the change in a new migration - or, if \
         the change was meant, run repair() to record the file as it is now.\n  - version 2 (b) \
         has not been applied, but version 3 already has. Migrations run in version order, so \
         this one would never run in the place its number says: give it a version after 3.",
        db.label()
    );
    assert_eq!(message, expected);
    assert_eq!(db.versions().await, [1, 3]);
    say(
        server.dialect,
        "refusals: out of order, edited, renamed, gone - nothing ran",
    );
}

/// C2, C2a: an older release on a database a newer one migrated starts, with warnings.
async fn older_release(server: &Server) {
    let db = Db::fresh(server, "older").await;
    let a = ("V1__a.sql", "CREATE TABLE a (x BIGINT);");
    let b = ("V2__b.sql", "CREATE TABLE b (x BIGINT);");
    let c = ("V3__c.sql", "CREATE TABLE c (x BIGINT);");
    db.migrate(&[a, b, c]).await.unwrap();

    let older = db.migrate(&[a, b]).await.unwrap();
    assert!(older.migrations.is_empty());
    assert_eq!(
        (older.initial_version, older.target_version),
        (Some(3), Some(3))
    );
    assert_eq!(
        older.warnings,
        [
            "version 3 (c) has been applied to this database, but is newer than every migration \
          here - a newer release applied it: left alone, as Flyway leaves it."
        ]
    );

    // A newer release's failure: the row sqlx keeps on MySQL and MariaDB, written by hand here.
    let checksum = match server.dialect {
        Dialect::Postgres => "'\\x00'",
        Dialect::MySql | Dialect::MariaDb => "X'00'",
    };
    db.sql(&format!(
        "INSERT INTO _sqlx_migrations (version, description, success, checksum, execution_time) \
         VALUES (4, 'd', FALSE, {checksum}, -1)"
    ))
    .await;
    let older = db.migrate(&[a, b]).await.unwrap();
    assert_eq!(older.warnings.len(), 2, "{:?}", older.warnings);
    assert!(
        older.warnings[1].starts_with("version 4 (d) failed when a newer release applied it"),
        "{:?}",
        older.warnings
    );
    // The newer release itself is refused until it is repaired.
    let d = ("V4__d.sql", "CREATE TABLE d (x BIGINT);");
    assert_eq!(
        problems(db.migrate(&[a, b, c, d]).await),
        [ValidateError::FailedVersionedMigration {
            version: 4,
            description: "d".to_owned()
        }]
    );
    // A file gone from below the newest file here is still refused.
    assert_eq!(
        problems(db.migrate(&[a, c]).await),
        [ValidateError::AppliedVersionedMigrationNotResolved {
            version: 2,
            description: "b".to_owned()
        }]
    );
    say(
        server.dialect,
        "an older release: a newer one's migrations and failure warned about, started",
    );
}

/// A failure: what MySQL and MariaDB keep, the refusal until `repair`, and the next run.
async fn failure_and_repair(server: &Server) {
    let dialect = server.dialect;
    let keeps = dialect != Dialect::Postgres;
    let db = Db::fresh(server, "failure").await;
    let a = ("V1__a.sql", "CREATE TABLE a (x BIGINT);");
    let half = (
        "V2__half.sql",
        "CREATE TABLE h (x BIGINT);\nCREATE TABLE h (x BIGINT);\n",
    );
    let failed = db.migrate(&[a, half]).await;
    assert_eq!(failure(&failed), ("version 2 (half)".to_owned(), keeps));
    // PostgreSQL rolled the file back; MySQL and MariaDB kept its first statement.
    assert_eq!(db.has("h").await, keeps);
    assert_eq!(
        db.numbers("SELECT version FROM _sqlx_migrations WHERE success")
            .await,
        [1]
    );
    let message = failed.unwrap_err().to_string();
    assert_eq!(
        message.contains("It is recorded as failed"),
        keeps,
        "{message}"
    );

    let fixed = ("V2__half.sql", "CREATE TABLE IF NOT EXISTS h (x BIGINT);\n");
    if keeps {
        assert_eq!(
            problems(db.migrate(&[a, fixed]).await),
            [ValidateError::FailedVersionedMigration {
                version: 2,
                description: "half".to_owned()
            }]
        );
        let repaired = db.repair(&[a, fixed]).await.unwrap();
        assert_eq!(repaired.removed, ["version 2 (half)"]);
        assert!(repaired.deleted.is_empty() && repaired.aligned.is_empty());
    }
    assert_eq!(
        db.migrate(&[a, fixed]).await.unwrap().migrations,
        ["V2__half.sql"]
    );

    // A repeatable migration that fails: the same.
    let broken = (
        "R__w.sql",
        "CREATE OR REPLACE VIEW w AS SELECT x FROM nowhere;",
    );
    let failed = db.migrate(&[a, fixed, broken]).await;
    assert_eq!(
        failure(&failed),
        ("repeatable migration \"w\"".to_owned(), keeps)
    );
    let good = ("R__w.sql", "CREATE OR REPLACE VIEW w AS SELECT x FROM a;");
    if keeps {
        assert_eq!(
            problems(db.migrate(&[a, fixed, good]).await),
            [ValidateError::FailedRepeatableMigration {
                description: "w".to_owned()
            }]
        );
        let repaired = db.repair(&[a, fixed, good]).await.unwrap();
        assert_eq!(repaired.removed, ["repeatable migration \"w\""]);
    }
    assert_eq!(
        db.migrate(&[a, fixed, good]).await.unwrap().migrations,
        ["R__w.sql"]
    );

    // A numbered migration that fails stops the run before the repeatable ones.
    let bad = ("V3__bad.sql", "SELECT x FROM nowhere;");
    let changed = (
        "R__w.sql",
        "CREATE OR REPLACE VIEW w AS SELECT x + 1 AS x FROM a;",
    );
    let failed = db.migrate(&[a, fixed, bad, changed]).await;
    assert_eq!(failure(&failed), ("version 3 (bad)".to_owned(), false));
    assert_eq!(
        db.numbers(
            "SELECT COUNT(*) FROM _ekbatan_migrations WHERE type = 'REPEATABLE' AND success"
        )
        .await,
        [1]
    );
    let lines = logged(&db.label());
    assert!(
        lines.iter().any(|(l, m)| *l == Level::ERROR
            && m == "applied before the failure, and kept: [\"V1__a.sql\"]"),
        "{lines:#?}"
    );
    say(
        dialect,
        "a failure: kept as failed on MySQL and MariaDB until repair, then applied",
    );
}

/// C5a, C5b: `repair` records an edit and a rename that were meant, and a deletion.
async fn repair_records_what_was_meant(server: &Server) {
    let db = Db::fresh(server, "repair").await;
    let a = ("V1__a.sql", "CREATE TABLE a (x BIGINT);");
    let b = ("V2__b.sql", "CREATE TABLE b (x BIGINT);");
    let c = ("V3__c.sql", "CREATE TABLE c (x BIGINT);");
    let keep = (
        "R__keep.sql",
        "CREATE OR REPLACE VIEW keep_view AS SELECT x FROM a;",
    );
    let gone = (
        "R__gone.sql",
        "CREATE OR REPLACE VIEW gone_view AS SELECT x FROM b;",
    );
    db.migrate(&[a, b, c, keep, gone]).await.unwrap();

    let reviewed = ("V1__a.sql", "CREATE TABLE a (x BIGINT); -- reviewed");
    let renamed = ("V3__c_renamed.sql", c.1);
    let now = [reviewed, renamed, keep];
    assert_eq!(
        problems(db.migrate(&now).await),
        [
            ValidateError::ChecksumMismatch {
                version: 1,
                description: "a".to_owned()
            },
            ValidateError::AppliedVersionedMigrationNotResolved {
                version: 2,
                description: "b".to_owned()
            },
            ValidateError::DescriptionMismatch {
                version: 3,
                applied: "c".to_owned(),
                resolved: "c renamed".to_owned()
            },
            ValidateError::AppliedRepeatableMigrationNotResolved {
                description: "gone".to_owned()
            },
        ]
    );
    let repaired = db.repair(&now).await.unwrap();
    assert!(repaired.removed.is_empty());
    assert_eq!(
        repaired.deleted,
        ["version 2 (b)", "repeatable migration \"gone\""]
    );
    assert_eq!(repaired.aligned, ["version 1 (a)", "version 3 (c renamed)"]);
    let after = db.migrate(&now).await.unwrap();
    assert!(
        after.migrations.is_empty() && after.warnings.is_empty(),
        "{after:?}"
    );
    let again = db.repair(&now).await.unwrap();
    assert!(again.removed.is_empty() && again.deleted.is_empty() && again.aligned.is_empty());

    // sqlx's table holds the files as they are now; version 2's row moved to ekbatan's table.
    assert_eq!(db.versions().await, [1, 3]);
    assert_eq!(
        db.texts("SELECT description FROM _sqlx_migrations ORDER BY version")
            .await,
        ["a", "c renamed"]
    );
    assert_eq!(
        db.texts(
            "SELECT description FROM _ekbatan_migrations WHERE type = 'DELETE' \
             ORDER BY installed_rank"
        )
        .await,
        ["b", "gone"]
    );
    assert_eq!(
        db.numbers(
            "SELECT version FROM _ekbatan_migrations WHERE type = 'DELETE' \
             AND version IS NOT NULL"
        )
        .await,
        [2]
    );
    // The history only: the schema is as it was.
    assert!(db.has("b").await && db.has("gone_view").await);
    let lines = logged(&db.label());
    for expected in [
        "repair marked deleted version 2 (b)",
        "repair realigned version 3 (c renamed)",
        "nothing to repair",
    ] {
        assert!(
            lines.iter().any(|(_, m)| m == expected),
            "{expected} not in {lines:#?}"
        );
    }

    // b's file back, below version 3: out of order. The gone view's file back: it runs again.
    assert_eq!(
        problems(db.migrate(&[reviewed, b, renamed, keep]).await),
        [ValidateError::ResolvedVersionedMigrationNotApplied {
            version: 2,
            description: "b".to_owned(),
            newest_applied: 3
        }]
    );
    assert_eq!(
        db.migrate(&[reviewed, renamed, keep, gone])
            .await
            .unwrap()
            .migrations,
        ["R__gone.sql"]
    );

    // Nothing to repair on a database never migrated, and nothing created there.
    let empty = Db::fresh(server, "repair_empty").await;
    let nothing = empty.repair(&now).await.unwrap();
    assert!(nothing.removed.is_empty() && nothing.deleted.is_empty() && nothing.aligned.is_empty());
    assert!(!empty.has("_sqlx_migrations").await);
    say(
        server.dialect,
        "repair: an edit, a rename and two deletions recorded; the schema untouched",
    );
}

/// C7: a repeatable migration runs when its text changes, and not for line endings alone.
async fn repeatables(server: &Server) {
    let db = Db::fresh(server, "repeatable").await;
    let t = (
        "V1__t.sql",
        "CREATE TABLE t (x BIGINT);\nINSERT INTO t VALUES (1);\n",
    );
    // (PostgreSQL's CREATE OR REPLACE VIEW keeps the columns: only what they hold changes.)
    let first = (
        "R__v.sql",
        "CREATE OR REPLACE VIEW v AS\nSELECT x, x + 1 AS y FROM t;\n",
    );
    let second = (
        "R__v.sql",
        "CREATE OR REPLACE VIEW v AS\nSELECT x, x + 2 AS y FROM t;\n",
    );
    assert_eq!(
        db.migrate(&[t, first]).await.unwrap().migrations,
        ["V1__t.sql", "R__v.sql"]
    );
    assert_eq!(db.numbers("SELECT y FROM v").await, [2]);
    assert_eq!(
        db.migrate(&[t, second]).await.unwrap().migrations,
        ["R__v.sql"]
    );
    assert_eq!(db.numbers("SELECT y FROM v").await, [3]);
    let windows = second.1.replace('\n', "\r\n");
    assert!(
        db.migrate(&[t, ("R__v.sql", &windows)])
            .await
            .unwrap()
            .migrations
            .is_empty()
    );
    // Back to the first text: the newest row counts, so it runs again.
    assert_eq!(
        db.migrate(&[t, first]).await.unwrap().migrations,
        ["R__v.sql"]
    );
    assert_eq!(db.numbers("SELECT y FROM v").await, [2]);
    assert_eq!(
        db.numbers(
            "SELECT COUNT(*) FROM _ekbatan_migrations \
             WHERE type = 'REPEATABLE' AND success AND newest_version = 1"
        )
        .await,
        [3]
    );
    // Recorded in UTC, as everything ekbatan writes.
    let off_by = match server.dialect {
        Dialect::Postgres => {
            "SELECT CAST(ABS(EXTRACT(EPOCH FROM (now() AT TIME ZONE 'UTC') - MAX(installed_on))) \
             AS BIGINT) FROM _ekbatan_migrations"
        }
        Dialect::MySql | Dialect::MariaDb => {
            "SELECT ABS(TIMESTAMPDIFF(SECOND, MAX(installed_on), UTC_TIMESTAMP(6))) \
             FROM _ekbatan_migrations"
        }
    };
    let seconds = db.numbers(off_by).await[0];
    assert!(seconds < 600, "installed_on is {seconds}s from UTC now");

    if server.dialect == Dialect::Postgres {
        let index = (
            "R__t_index.sql",
            "-- no-transaction\nCREATE INDEX CONCURRENTLY IF NOT EXISTS t_x ON t (x);\n",
        );
        assert_eq!(
            db.migrate(&[t, first, index]).await.unwrap().migrations,
            ["R__t_index.sql"]
        );
    }
    say(
        server.dialect,
        "repeatable: run when changed, not for line endings, recorded in UTC",
    );
}

/// C7a: what a newer release did to repeatable migrations is left alone by an older one.
async fn a_newer_releases_repeatables(server: &Server) {
    let db = Db::fresh(server, "newer").await;
    let a = ("V1__a.sql", "CREATE TABLE a (x BIGINT);");
    let b = ("V2__b.sql", "CREATE TABLE b (x BIGINT);");
    let v_newer = (
        "R__v.sql",
        "CREATE OR REPLACE VIEW v AS SELECT x, 'newer' AS release_name FROM a;",
    );
    let n = ("R__n.sql", "CREATE OR REPLACE VIEW n AS SELECT x FROM a;");
    db.migrate(&[a, b, v_newer, n]).await.unwrap();
    db.sql("INSERT INTO a VALUES (1)").await;

    let v_older = (
        "R__v.sql",
        "CREATE OR REPLACE VIEW v AS SELECT x, 'older' AS release_name FROM a;",
    );
    let older = db.migrate(&[a, v_older]).await.unwrap();
    assert!(older.migrations.is_empty());
    assert_eq!(
        older.warnings,
        [
            "version 2 (b) has been applied to this database, but is newer than every migration \
             here - a newer release applied it: left alone, as Flyway leaves it.",
            "repeatable migration \"v\" was last applied by a newer release, as that release has \
             it: left alone, and this release's file not applied over it.",
            "repeatable migration \"n\" was added by a newer release, and has no file here: left \
             alone.",
        ]
    );
    assert_eq!(db.texts("SELECT release_name FROM v").await, ["newer"]);
    let newer_again = db.migrate(&[a, b, v_newer, n]).await.unwrap();
    assert!(newer_again.migrations.is_empty() && newer_again.warnings.is_empty());
    say(
        server.dialect,
        "an older release: a newer one's repeatable migrations left alone",
    );
}

/// T4: functions, procedures and triggers, bodies and all, each one statement.
async fn bodies(server: &Server) {
    let db = Db::fresh(server, "bodies").await;
    match server.dialect {
        Dialect::Postgres => {
            let numbered = (
                "V1__bodies.sql",
                "CREATE TABLE t (x BIGINT);\n\
                 CREATE FUNCTION add_one(i BIGINT) RETURNS BIGINT AS $$\n\
                 BEGIN\n    RETURN i + 1;\nEND;\n$$ LANGUAGE plpgsql;\n\
                 CREATE FUNCTION bump() RETURNS trigger AS $body$\n\
                 BEGIN\n    NEW.x := NEW.x + 10;\n    RETURN NEW;\nEND;\n$body$ LANGUAGE plpgsql;\n\
                 CREATE TRIGGER t_bump BEFORE INSERT ON t FOR EACH ROW EXECUTE FUNCTION bump();\n",
            );
            let repeatable = (
                "R__add_two.sql",
                "CREATE OR REPLACE FUNCTION add_two(i BIGINT) RETURNS BIGINT AS $$\n\
                 BEGIN\n    RETURN add_one(add_one(i));\nEND;\n$$ LANGUAGE plpgsql;\n",
            );
            db.migrate(&[numbered, repeatable]).await.unwrap();
            db.sql("INSERT INTO t VALUES (1)").await;
            assert_eq!(db.numbers("SELECT x FROM t").await, [11]);
            assert_eq!(db.numbers("SELECT add_two(1)").await, [3]);
        }
        Dialect::MySql | Dialect::MariaDb => {
            let numbered = (
                "V1__bodies.sql",
                "CREATE TABLE t (x BIGINT);\n\
                 CREATE PROCEDURE fill()\nBEGIN\n    INSERT INTO t VALUES (1);\n    \
                 INSERT INTO t VALUES (2);\nEND;\n\
                 CREATE TRIGGER t_bump BEFORE INSERT ON t FOR EACH ROW\nBEGIN\n    \
                 SET NEW.x = NEW.x + 10;\nEND;\n",
            );
            let repeatable = (
                "R__fill_twice.sql",
                "DROP PROCEDURE IF EXISTS fill_twice;\n\
                 CREATE PROCEDURE fill_twice()\nBEGIN\n    CALL fill();\n    CALL fill();\nEND;\n",
            );
            db.migrate(&[numbered, repeatable]).await.unwrap();
            db.sql("CALL fill_twice()").await;
            assert_eq!(
                db.numbers("SELECT x FROM t ORDER BY x").await,
                [11, 11, 12, 12]
            );
        }
    }
    say(
        server.dialect,
        "bodies: functions, procedures and triggers each one statement",
    );
}

/// T3: eight processes migrating every shard at once run each file once.
async fn several_at_once(cluster: &Cluster) {
    let dialect = cluster.dialect;
    let mut targets = Vec::new();
    for shard in &cluster.shards {
        let name = format!("at_once_{}_{}", tag(dialect), shard.shard.group);
        shard
            .server
            .run_sql(
                shard.server.first_database,
                &format!("CREATE DATABASE {name}"),
            )
            .await;
        targets.push((
            Migrator::named_target(shard.shard, &name, shard.server.config(&name)),
            shard,
            name,
        ));
    }
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rules-at-once-{dialect:?}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for (file, text) in [
        ("V1__once.sql", "CREATE TABLE once_only (x BIGINT);"),
        (
            "V2__twice_fails.sql",
            "CREATE TABLE twice_fails (x BIGINT);",
        ),
        (
            "R__count_runs.sql",
            "CREATE TABLE IF NOT EXISTS runs (x BIGINT);\nINSERT INTO runs VALUES (1);",
        ),
    ] {
        std::fs::write(dir.join(file), text).unwrap();
    }
    let all: Vec<MigrationTarget> = targets.iter().map(|(t, _, _)| t.clone()).collect();
    let processes: Vec<_> = (0..8)
        .map(|_| {
            tokio::spawn(
                Migrator::builder()
                    .with_targets(all.clone())
                    .locations([dir.clone()])
                    .migrate(),
            )
        })
        .collect();
    let mut applied = vec![0; targets.len()];
    for process in processes {
        let results = process.await.unwrap().unwrap();
        for (i, result) in results.iter().enumerate() {
            applied[i] += result.migrations_executed;
        }
    }
    assert_eq!(applied, vec![3; targets.len()]);
    for (_, shard, name) in &targets {
        assert_eq!(
            shard
                .server
                .numbers(name, "SELECT COUNT(*) FROM runs")
                .await,
            [1]
        );
        assert_eq!(
            shard
                .server
                .numbers(
                    name,
                    "SELECT version FROM _sqlx_migrations ORDER BY version"
                )
                .await,
            [1, 2]
        );
    }
    say(
        dialect,
        "eight processes at once, every shard: each file ran once",
    );

    // A process on a release before this one takes sqlx's own lock: it is waited for. (On
    // MariaDB sqlx's lock is never taken - it asks GET_LOCK with a timeout MariaDB refuses - so
    // there is nothing to wait for.)
    if dialect == Dialect::MariaDb {
        return;
    }
    let (target, shard, name) = &targets[0];
    let url = shard.server.url(name);
    let (mut pg, mut my) = (None, None);
    match dialect {
        Dialect::Postgres => {
            let mut c = sqlx::PgConnection::connect(&url).await.unwrap();
            Migrate::lock(&mut c).await.unwrap();
            pg = Some(c);
        }
        Dialect::MySql | Dialect::MariaDb => {
            let mut c = sqlx::MySqlConnection::connect(&url).await.unwrap();
            Migrate::lock(&mut c).await.unwrap();
            my = Some(c);
        }
    }
    let waiting = tokio::spawn(
        Migrator::builder()
            .with_target(target.clone())
            .locations([dir.clone()])
            .migrate(),
    );
    // Past one round of GET_LOCK's 10 seconds, to see the wait said.
    tokio::time::sleep(std::time::Duration::from_secs(11)).await;
    assert!(
        !waiting.is_finished(),
        "ran while an older release held the lock"
    );
    if let Some(mut c) = pg {
        Migrate::unlock(&mut c).await.unwrap();
    }
    if let Some(mut c) = my {
        Migrate::unlock(&mut c).await.unwrap();
    }
    let after = waiting.await.unwrap().unwrap();
    assert_eq!(after[0].migrations_executed, 0);
    if dialect == Dialect::MySql {
        let label = format!("{name} (0:0)");
        assert!(
            logged(&label).iter().any(|(l, m)| *l == Level::INFO
                && m == "waiting for the migration lock, which another process holds"),
            "{:#?}",
            logged(&label)
        );
    }
    say(dialect, "an older release's lock, sqlx's own: waited for");
}
