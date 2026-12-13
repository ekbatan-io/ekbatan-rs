//! Moving the migration history the releases before this one kept to `flyway_schema_history`,
//! once, on PostgreSQL, MySQL and MariaDB: sqlx's `_sqlx_migrations` (the numbered migrations)
//! and ekbatan's `_ekbatan_migrations` (each run of a repeatable migration, and `repair`'s
//! deleted marks), with a failed migration and edited files among them; `validate` and `info`
//! before the move, which write nothing; a release before this one starting after the move, as
//! during a rolling deploy; its lock waited for; several instances at once; a history found in
//! both places; and the empty table a crash on MySQL can leave. No release before this one ran
//! on SQLite, so there is nothing to move there: a table of the old name is the app's own.
//!
//! With `EKBATAN_OLD_RELEASE` naming the runner of the release before (EKB-0102), which
//! `scripts/old-release-check.sh` builds, that release writes the old history itself, and is
//! started again after the move. Without it, the old tables are written here as that release
//! leaves them; the run with the real release checks they hold the same rows.

mod common;

use std::path::{Path, PathBuf};
use std::time::Duration;

use ekbatan::migration::{MigrationError, MigrationTarget, Migrator};
use ekbatan::{Dialect, Error, ShardIdentifier};
use sha2::{Digest, Sha384};

use common::{Server, start};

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

/// No release before this one ran on SQLite: nothing is moved. A `_sqlx_migrations` table in a
/// SQLite file is a table like any other, so the schema isn't empty (Flyway's refusal), and a
/// baseline leaves it alone.
#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    let cluster = start(Dialect::Sqlite).await;
    let server = &*cluster.shards[0].server;
    let file = "no_old_history_sq";
    server
        .run_sql(
            file,
            "CREATE TABLE _sqlx_migrations (version BIGINT PRIMARY KEY, description TEXT); \
             INSERT INTO _sqlx_migrations VALUES (1, 'wallets');",
        )
        .await;
    let target = || Migrator::named_target(ShardIdentifier::new(0, 0), file, server.config(file));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join("old-history-sqlite");
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("V1__wallets.sql"), V1).unwrap();
    let refused = Migrator::builder()
        .with_target(target())
        .locations([dir.clone()])
        .migrate()
        .await;
    assert_eq!(
        migration_error(refused),
        MigrationError::Other(
            "Found non-empty schema(s) \"main\" but no schema history table. Use baseline() or \
             set 'baseline_on_migrate' to true to initialize the schema history table."
                .to_owned()
        )
    );
    let migrated = Migrator::builder()
        .with_target(target())
        .locations([dir])
        .baseline_on_migrate(true)
        .baseline_version("0")
        .migrate()
        .await
        .unwrap();
    assert_eq!(migrated[0].migrations_executed, 1);
    assert_eq!(
        server
            .numbers(file, "SELECT COUNT(*) FROM _sqlx_migrations")
            .await,
        [1]
    );
    assert_eq!(
        server
            .texts(
                file,
                "SELECT type FROM flyway_schema_history ORDER BY installed_rank"
            )
            .await,
        ["BASELINE", "SQL"]
    );
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let server = &*cluster.shards[0].server;
    let release = match old_release() {
        Some(runner) => format!("the release before ({})", runner.display()),
        None => "tables written as the release before leaves them".to_owned(),
    };
    eprintln!("{dialect:?}: the old history from {release}");
    history_moves(server).await;
    repair_moves_a_changed_file(server).await;
    baseline_moves_first(server).await;
    rolling_deploy(server).await;
    the_old_lock_is_waited_for(server).await;
    several_at_once(server).await;
    two_histories_are_refused(server).await;
    an_empty_table_left_by_a_crash(server).await;
}

/// Why the scenarios that move the old history never run on SQLite.
const NO_SQLITE: &str = "no release before this one ran on SQLite";

// -- the files -----------------------------------------------------------------------------------

const V1: &str = "CREATE TABLE wallets (id INT);\n";
const V1_EDITED: &str = "CREATE TABLE wallets (id INT); -- the wallets\n";
const V2: &str = "CREATE TABLE accounts (id INT);\n";
const V2_EDITED: &str = "CREATE TABLE accounts (id INT); -- edited after it ran\n";
const V3: &str = "CREATE TABLE gone (id INT);\n";
const V4: &str = "CREATE TABLE kept (id INT);\n";
const V5_FAILING: &str = "CREATE TABLE in_the_way (id INT);\nINSERT INTO nope VALUES (1);\n";
const V5_FIXED: &str =
    "CREATE TABLE IF NOT EXISTS in_the_way (id INT);\nINSERT INTO in_the_way VALUES (1);\n";
const V6: &str = "CREATE TABLE after_the_move (id INT);\n";
const VIEW1: &str = "CREATE OR REPLACE VIEW wallet_view AS SELECT 1 AS one;\n";
const VIEW2: &str = "CREATE OR REPLACE VIEW wallet_view AS SELECT 1 AS one, 2 AS two;\n";
const OLD_VIEW: &str = "CREATE OR REPLACE VIEW old_view AS SELECT 3 AS three;\n";

// -- the release before ----------------------------------------------------------------------------

/// The runner of the release before, when `EKBATAN_OLD_RELEASE` names it.
fn old_release() -> Option<PathBuf> {
    std::env::var_os("EKBATAN_OLD_RELEASE").map(PathBuf::from)
}

/// What a run of the release before printed: `OK ...` or `ERR ...`, and its log.
struct OldRun {
    ok: bool,
    out: String,
    log: String,
}

/// Runs the release before: `migrate` or `repair`.
fn old_run(runner: &Path, db: &Db<'_>, command: &str, folder: &Path) -> OldRun {
    let dialect = match db.dialect() {
        Dialect::Postgres => "postgres",
        Dialect::MySql => "mysql",
        Dialect::MariaDb => "mariadb",
        Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
    };
    let output = std::process::Command::new(runner)
        .args([
            command,
            dialect,
            &format!("{}/{}", db.server.host, db.name),
            db.server.username,
            db.server.password.unwrap_or(""),
            folder.to_str().unwrap(),
        ])
        .output()
        .expect("the release before runs");
    OldRun {
        ok: output.status.success(),
        out: String::from_utf8_lossy(&output.stdout).into_owned(),
        log: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

fn sha(text: &str) -> String {
    Sha384::digest(text.as_bytes())
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// A row of `_sqlx_migrations`, as the release before leaves it.
struct Numbered {
    version: i64,
    description: &'static str,
    text: &'static str,
    success: bool,
    /// When it was written (UTC), in the written tables.
    at: &'static str,
    nanos: i64,
}

/// A row of `_ekbatan_migrations`, as the release before leaves it.
struct Extra {
    rank: i64,
    kind: &'static str,
    version: Option<i64>,
    description: &'static str,
    text: &'static str,
    newest: i64,
    at: &'static str,
    nanos: i64,
}

fn numbered(
    version: i64,
    description: &'static str,
    text: &'static str,
    success: bool,
    at: &'static str,
) -> Numbered {
    Numbered {
        version,
        description,
        text,
        success,
        at,
        nanos: if success { 2_000_000 } else { -1 },
    }
}

fn ran(
    rank: i64,
    description: &'static str,
    text: &'static str,
    newest: i64,
    at: &'static str,
) -> Extra {
    Extra {
        rank,
        kind: "REPEATABLE",
        version: None,
        description,
        text,
        newest,
        at,
        nanos: 1_000_000,
    }
}

fn deleted(
    rank: i64,
    version: Option<i64>,
    description: &'static str,
    text: &'static str,
    newest: i64,
    at: &'static str,
) -> Extra {
    Extra {
        rank,
        kind: "DELETE",
        version,
        description,
        text,
        newest,
        at,
        nanos: 0,
    }
}

/// The old tables' statements, and how a checksum and a time are written on this database.
type OldTables = (
    &'static str,
    &'static str,
    fn(&str) -> String,
    fn(&str) -> String,
);

/// Writes the old tables as the release before leaves them: sqlx 0.9's `_sqlx_migrations` and
/// ekbatan's `_ekbatan_migrations`, with these rows.
async fn write_old(db: &Db<'_>, rows: &[Numbered], extras: &[Extra]) {
    let (sqlx, ekbatan, bytes, ts): OldTables = match db.dialect() {
        Dialect::Postgres => (
            "CREATE TABLE IF NOT EXISTS _sqlx_migrations (
    version BIGINT PRIMARY KEY,
    description TEXT NOT NULL,
    installed_on TIMESTAMPTZ NOT NULL DEFAULT now(),
    success BOOLEAN NOT NULL,
    checksum BYTEA NOT NULL,
    execution_time BIGINT NOT NULL
);",
            "CREATE TABLE IF NOT EXISTS _ekbatan_migrations (
                        installed_rank BIGINT PRIMARY KEY,
                        type VARCHAR(20) NOT NULL,
                        version BIGINT,
                        description TEXT NOT NULL,
                        checksum BYTEA,
                        newest_version BIGINT,
                        installed_on TIMESTAMP NOT NULL,
                        success BOOLEAN NOT NULL,
                        execution_time BIGINT NOT NULL
                    )",
            |hex| format!("decode('{hex}', 'hex')"),
            |at| format!("'{at}+00'"),
        ),
        Dialect::MySql | Dialect::MariaDb => (
            "CREATE TABLE IF NOT EXISTS _sqlx_migrations (
    version BIGINT PRIMARY KEY,
    description TEXT NOT NULL,
    installed_on TIMESTAMP NOT NULL DEFAULT CURRENT_TIMESTAMP,
    success BOOLEAN NOT NULL,
    checksum BLOB NOT NULL,
    execution_time BIGINT NOT NULL
);",
            "CREATE TABLE IF NOT EXISTS _ekbatan_migrations (
                        installed_rank BIGINT PRIMARY KEY,
                        type VARCHAR(20) NOT NULL,
                        version BIGINT,
                        description TEXT NOT NULL,
                        checksum BLOB,
                        newest_version BIGINT,
                        installed_on DATETIME(6) NOT NULL,
                        success BOOLEAN NOT NULL,
                        execution_time BIGINT NOT NULL
                    )",
            |hex| format!("X'{hex}'"),
            |at| format!("'{at}'"),
        ),
        Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
    };
    db.sql(sqlx).await;
    for row in rows {
        db.sql(&format!(
            "INSERT INTO _sqlx_migrations (version, description, installed_on, success, \
             checksum, execution_time) VALUES ({}, '{}', {}, {}, {}, {})",
            row.version,
            row.description,
            ts(row.at),
            if row.success { "TRUE" } else { "FALSE" },
            bytes(&sha(row.text)),
            row.nanos
        ))
        .await;
    }
    if extras.is_empty() {
        return;
    }
    db.sql(ekbatan).await;
    for row in extras {
        db.sql(&format!(
            "INSERT INTO _ekbatan_migrations (installed_rank, type, version, description, \
             checksum, newest_version, installed_on, success, execution_time) VALUES \
             ({}, '{}', {}, '{}', {}, {}, '{}', TRUE, {})",
            row.rank,
            row.kind,
            row.version.map_or("NULL".to_owned(), |v| v.to_string()),
            row.description,
            bytes(&sha(row.text)),
            row.newest,
            row.at,
            row.nanos
        ))
        .await;
    }
}

/// The old tables' rows, times aside: what the real release before left is checked against
/// what [`write_old`] writes.
async fn old_rows(db: &Db<'_>) -> (Vec<String>, Vec<String>) {
    let hex = match db.dialect() {
        Dialect::Postgres => "encode(checksum, 'hex')",
        Dialect::MySql | Dialect::MariaDb => "LOWER(HEX(checksum))",
        Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
    };
    let numbered = db
        .rows(&format!(
            "SELECT version, description, CASE WHEN success THEN 1 ELSE 0 END, {hex} \
             FROM _sqlx_migrations ORDER BY version"
        ))
        .await;
    let extras = db
        .rows(&format!(
            "SELECT installed_rank, type, version, description, {hex}, newest_version, \
             CASE WHEN success THEN 1 ELSE 0 END FROM _ekbatan_migrations \
             ORDER BY installed_rank"
        ))
        .await;
    let line = |row: Vec<Option<String>>| {
        row.into_iter()
            .map(|cell| cell.unwrap_or_else(|| "NULL".to_owned()))
            .collect::<Vec<_>>()
            .join(" | ")
    };
    (
        numbered.into_iter().map(line).collect(),
        extras.into_iter().map(line).collect(),
    )
}

fn expected_old(rows: &[Numbered], extras: &[Extra]) -> (Vec<String>, Vec<String>) {
    (
        rows.iter()
            .map(|r| {
                format!(
                    "{} | {} | {} | {}",
                    r.version,
                    r.description,
                    i32::from(r.success),
                    sha(r.text)
                )
            })
            .collect(),
        extras
            .iter()
            .map(|r| {
                format!(
                    "{} | {} | {} | {} | {} | {} | 1",
                    r.rank,
                    r.kind,
                    r.version.map_or("NULL".to_owned(), |v| v.to_string()),
                    r.description,
                    sha(r.text),
                    r.newest
                )
            })
            .collect(),
    )
}

// -- the database ---------------------------------------------------------------------------------

struct Db<'s> {
    server: &'s Server,
    name: String,
    runs: std::sync::atomic::AtomicUsize,
}

impl<'s> Db<'s> {
    async fn fresh(server: &'s Server, scenario: &str) -> Db<'s> {
        let tag = match server.dialect {
            Dialect::Postgres => "pg",
            Dialect::MySql => "my",
            Dialect::MariaDb => "ma",
            Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
        };
        let name = format!("{scenario}_{tag}");
        server
            .run_sql(server.first_database, &format!("CREATE DATABASE {name}"))
            .await;
        Db {
            server,
            name,
            runs: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn dialect(&self) -> Dialect {
        self.server.dialect
    }

    fn mysql(&self) -> bool {
        self.dialect() != Dialect::Postgres
    }

    /// The history table as Flyway writes it.
    fn table(&self) -> String {
        match self.dialect() {
            Dialect::Postgres => "\"public\".\"flyway_schema_history\"".to_owned(),
            Dialect::MySql | Dialect::MariaDb => format!("`{}`.`flyway_schema_history`", self.name),
            Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
        }
    }

    fn target(&self) -> MigrationTarget {
        Migrator::named_target(
            ShardIdentifier::new(0, 0),
            &self.name,
            self.server.config(&self.name),
        )
    }

    /// A fresh folder holding these files.
    fn folder(&self, files: &[(&str, &str)]) -> PathBuf {
        let run = self.runs.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("old-{}-{run}", self.name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            std::fs::write(dir.join(file), text).unwrap();
        }
        dir
    }

    fn builder(&self, files: &[(&str, &str)]) -> ekbatan::migration::MigratorBuilder {
        Migrator::builder()
            .with_target(self.target())
            .locations([self.folder(files)])
    }

    async fn sql(&self, sql: &str) {
        self.server.run_sql(&self.name, sql).await;
    }

    async fn rows(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        self.server.rows(&self.name, sql).await
    }

    async fn count(&self, sql: &str) -> i64 {
        self.server.numbers(&self.name, sql).await[0]
    }

    /// A table of this name exists.
    async fn has(&self, table: &str) -> bool {
        let schema = match self.dialect() {
            Dialect::Postgres => "current_schema()",
            Dialect::MySql | Dialect::MariaDb => "DATABASE()",
            Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
        };
        self.count(&format!(
            "SELECT COUNT(*) FROM information_schema.tables \
             WHERE table_schema = {schema} AND table_name = '{table}'"
        ))
        .await
            == 1
    }

    /// Flyway's history: rank, version, description, type, script, checksum, success.
    async fn history(&self) -> Vec<String> {
        self.rows(
            "SELECT installed_rank, version, description, type, script, checksum, \
             CASE WHEN success THEN 1 ELSE 0 END FROM flyway_schema_history \
             ORDER BY installed_rank",
        )
        .await
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|cell| cell.unwrap_or_else(|| "NULL".to_owned()))
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect()
    }

    /// Flyway's history: installed_on (to the second), installed_by, execution_time.
    async fn history_times(&self) -> Vec<String> {
        let at = match self.dialect() {
            Dialect::Postgres => "to_char(installed_on, 'YYYY-MM-DD HH24:MI:SS')",
            Dialect::MySql | Dialect::MariaDb => "DATE_FORMAT(installed_on, '%Y-%m-%d %H:%i:%s')",
            Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
        };
        self.rows(&format!(
            "SELECT {at}, installed_by, execution_time FROM flyway_schema_history \
             ORDER BY installed_rank"
        ))
        .await
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|cell| cell.unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect()
    }

    /// The row the move leaves in `_sqlx_migrations`.
    async fn moved_mark(&self) -> Vec<String> {
        let hex = match self.dialect() {
            Dialect::Postgres => "encode(checksum, 'hex')",
            Dialect::MySql | Dialect::MariaDb => "HEX(checksum)",
            Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
        };
        self.rows(&format!(
            "SELECT version, description, CASE WHEN success THEN 1 ELSE 0 END, {hex}, \
             execution_time FROM _sqlx_migrations WHERE version = 9223372036854775807"
        ))
        .await
        .into_iter()
        .map(|row| {
            row.into_iter()
                .map(|cell| cell.unwrap_or_default())
                .collect::<Vec<_>>()
                .join(" | ")
        })
        .collect()
    }
}

fn row(
    rank: i32,
    version: Option<&str>,
    description: &str,
    kind: &str,
    script: &str,
    checksum: Option<i32>,
    success: bool,
) -> String {
    format!(
        "{rank} | {} | {description} | {kind} | {script} | {} | {}",
        version.unwrap_or("NULL"),
        checksum.map_or("NULL".to_owned(), |c| c.to_string()),
        i32::from(success)
    )
}

/// Flyway's checksum of a file, computed here on its own: CRC-32 over each line's bytes.
fn crc(text: &str) -> i32 {
    let mut crc = !0u32;
    for line in text.split(['\n', '\r']) {
        for &byte in line.as_bytes() {
            crc ^= u32::from(byte);
            for _ in 0..8 {
                crc = if crc & 1 == 1 {
                    (crc >> 1) ^ 0xEDB8_8320
                } else {
                    crc >> 1
                };
            }
        }
    }
    !crc as i32
}

fn migration_error<T: std::fmt::Debug>(result: Result<T, Error>) -> MigrationError {
    match result {
        Err(Error::Migration { source, .. }) => source,
        other => panic!("expected a migration error, got {other:?}"),
    }
}

const MOVED: &str = "moved to flyway_schema_history by a newer release: migrations are recorded \
                     there now";

fn sleep_a_second() {
    // MySQL's `_sqlx_migrations` keeps whole seconds: the runs of the release before are a
    // second apart, as deploys are.
    std::thread::sleep(Duration::from_millis(1100));
}

// -- the scenarios ---------------------------------------------------------------------------------

/// A history with everything the releases before could write: numbered migrations (one edited
/// and repaired, one edited after), two runs of a repeatable, a deleted numbered migration and
/// a deleted repeatable (`repair`'s marks), and on MySQL and MariaDB a failed migration. Then
/// `info` and `validate` before the move, which write nothing; `migrate`, which moves it and
/// refuses what Flyway refuses; `repair`, and `migrate` again.
async fn history_moves(server: &Server) {
    let db = Db::fresh(server, "history_moves").await;
    let mysql = db.mysql();
    let rows = {
        let mut rows = vec![
            numbered(1, "wallets", V1_EDITED, true, "2026-01-01 10:00:00"),
            numbered(2, "accounts", V2, true, "2026-01-01 10:00:00"),
            numbered(4, "kept", V4, true, "2026-01-01 10:00:01"),
        ];
        if mysql {
            rows.push(numbered(
                5,
                "in the way",
                V5_FAILING,
                false,
                "2026-01-01 10:00:04",
            ));
        }
        rows
    };
    let extras = [
        ran(1, "wallet view", VIEW1, 2, "2026-01-01 10:00:00.200000"),
        ran(2, "old view", OLD_VIEW, 4, "2026-01-01 10:00:01.100000"),
        ran(3, "wallet view", VIEW2, 4, "2026-01-01 10:00:01.200000"),
        deleted(4, Some(3), "gone", V3, 4, "2026-01-01 10:00:02"),
        deleted(5, None, "old view", OLD_VIEW, 4, "2026-01-01 10:00:02"),
    ];
    let mut now = vec![
        ("V0001__wallets.sql", V1_EDITED),
        ("V0002__accounts.sql", V2_EDITED),
        ("V0004__kept.sql", V4),
        ("R__wallet_view.sql", VIEW2),
    ];
    if mysql {
        now.push(("V0005__in_the_way.sql", V5_FAILING));
    }
    match old_release() {
        Some(runner) => {
            let run = |files: &[(&str, &str)], command: &str| {
                old_run(&runner, &db, command, &db.folder(files))
            };
            let first = run(
                &[
                    ("V0001__wallets.sql", V1),
                    ("V0002__accounts.sql", V2),
                    ("R__wallet_view.sql", VIEW1),
                ],
                "migrate",
            );
            assert!(first.ok, "{}\n{}", first.out, first.log);
            sleep_a_second();
            let second = run(
                &[
                    ("V0001__wallets.sql", V1),
                    ("V0002__accounts.sql", V2),
                    ("V0003__gone.sql", V3),
                    ("V0004__kept.sql", V4),
                    ("R__wallet_view.sql", VIEW2),
                    ("R__old_view.sql", OLD_VIEW),
                ],
                "migrate",
            );
            assert!(second.ok, "{}\n{}", second.out, second.log);
            sleep_a_second();
            // Files deleted on purpose: repair marks them deleted.
            let deleting = run(
                &[
                    ("V0001__wallets.sql", V1),
                    ("V0002__accounts.sql", V2),
                    ("V0004__kept.sql", V4),
                    ("R__wallet_view.sql", VIEW2),
                ],
                "repair",
            );
            assert!(deleting.ok, "{}\n{}", deleting.out, deleting.log);
            sleep_a_second();
            // An edit that was meant: repair records it.
            let aligning = run(
                &[
                    ("V0001__wallets.sql", V1_EDITED),
                    ("V0002__accounts.sql", V2),
                    ("V0004__kept.sql", V4),
                    ("R__wallet_view.sql", VIEW2),
                ],
                "repair",
            );
            assert!(aligning.ok, "{}\n{}", aligning.out, aligning.log);
            if mysql {
                sleep_a_second();
                let failing = run(
                    &[
                        ("V0001__wallets.sql", V1_EDITED),
                        ("V0002__accounts.sql", V2),
                        ("V0004__kept.sql", V4),
                        ("V0005__in_the_way.sql", V5_FAILING),
                        ("R__wallet_view.sql", VIEW2),
                    ],
                    "migrate",
                );
                assert!(!failing.ok, "{}\n{}", failing.out, failing.log);
            }
            // The release before left the rows written here when there is no release to run.
            assert_eq!(old_rows(&db).await, expected_old(&rows, &extras));
        }
        None => write_old(&db, &rows, &extras).await,
    }

    // info and validate show the history as it will be moved, and write nothing.
    let info = Migrator::builder()
        .with_target(db.target())
        .locations([db.folder(&now)])
        .info()
        .await
        .unwrap()
        .remove(0);
    let states: Vec<String> = info
        .migrations
        .iter()
        .map(|m| {
            format!(
                "{} | {} | {:?}",
                m.version.as_deref().unwrap_or("-"),
                m.description,
                m.state
            )
        })
        .collect();
    // Flyway lists applied migrations by rank; a deleted repeatable's DELETE row is listed too.
    // Version 3 was moved with the time repair marked it deleted: the history before kept no
    // other.
    let mut expected_states = vec![
        "0001 | wallets | Success",
        "0002 | accounts | Success",
        "- | wallet view | Superseded",
        "0004 | kept | Success",
        "- | old view | Deleted",
        "- | wallet view | Success",
        "3 | gone | Deleted",
        "- | old view | Success",
    ];
    if mysql {
        expected_states.push("0005 | in the way | Failed");
    }
    assert_eq!(states, expected_states);
    let table = db.table();
    let stopped = format!(
        "Unable to move the migration history kept by the releases before this one to Schema \
         History table {table}: these migrations changed after they were applied\n-> version \
         0002 (V0002__accounts.sql)\nEither revert the changes to the migrations, or run repair \
         to move the history and record them as they are now."
    );
    let refused = migration_error(
        Migrator::builder()
            .with_target(db.target())
            .locations([db.folder(&now)])
            .validate()
            .await,
    );
    assert_eq!(refused.to_string(), stopped);
    assert!(!db.has("flyway_schema_history").await);
    assert!(db.moved_mark().await.is_empty());

    // A numbered migration changed after it was applied stops the move, as it stopped the
    // release before: nothing is written.
    let refused = migration_error(db.builder(&now).migrate().await);
    assert_eq!(refused.to_string(), stopped);
    assert!(!db.has("flyway_schema_history").await);
    assert!(db.moved_mark().await.is_empty());

    // Put back, migrate moves it, then refuses what Flyway refuses.
    let back: Vec<(&str, &str)> = now
        .iter()
        .map(|&(file, text)| match file {
            "V0002__accounts.sql" => (file, V2),
            _ => (file, text),
        })
        .collect();
    let migrated = db.builder(&back).migrate().await;
    if mysql {
        match migration_error(migrated) {
            MigrationError::Validate { problems, .. } => assert_eq!(
                problems,
                [
                    "Detected failed migration to version 0005 (in the way).\nPlease remove any \
                  half-completed changes then run repair to fix the schema history."
                ]
            ),
            other => panic!("{other:?}"),
        }
    } else {
        assert!(migrated.unwrap()[0].migrations.is_empty());
    }
    let mut moved = vec![
        row(
            1,
            Some("0001"),
            "wallets",
            "SQL",
            "V0001__wallets.sql",
            Some(crc(V1_EDITED)),
            true,
        ),
        row(
            2,
            Some("0002"),
            "accounts",
            "SQL",
            "V0002__accounts.sql",
            Some(crc(V2)),
            true,
        ),
        // A repeatable's earlier text: superseded.
        row(
            3,
            None,
            "wallet view",
            "SQL",
            "R__wallet_view.sql",
            None,
            true,
        ),
        row(
            4,
            Some("0004"),
            "kept",
            "SQL",
            "V0004__kept.sql",
            Some(crc(V4)),
            true,
        ),
        row(5, None, "old view", "SQL", "R__old_view.sql", None, true),
        row(
            6,
            None,
            "wallet view",
            "SQL",
            "R__wallet_view.sql",
            Some(crc(VIEW2)),
            true,
        ),
        // repair took version 3 out of _sqlx_migrations; Flyway keeps it, and its DELETE row.
        row(7, Some("3"), "gone", "SQL", "V3__gone.sql", None, true),
        row(8, Some("3"), "gone", "DELETE", "V3__gone.sql", None, true),
        row(9, None, "old view", "DELETE", "R__old_view.sql", None, true),
    ];
    if mysql {
        moved.push(row(
            10,
            Some("0005"),
            "in the way",
            "SQL",
            "V0005__in_the_way.sql",
            Some(crc(V5_FAILING)),
            false,
        ));
    }
    assert_eq!(db.history().await, moved);
    let user = db.server.username;
    let times = db.history_times().await;
    if old_release().is_none() {
        let mut expected = vec![
            format!("2026-01-01 10:00:00 | {user} | 2"),
            format!("2026-01-01 10:00:00 | {user} | 2"),
            format!("2026-01-01 10:00:00 | {user} | 1"),
            format!("2026-01-01 10:00:01 | {user} | 2"),
            format!("2026-01-01 10:00:01 | {user} | 1"),
            format!("2026-01-01 10:00:01 | {user} | 1"),
            format!("2026-01-01 10:00:02 | {user} | 0"),
            format!("2026-01-01 10:00:02 | {user} | 0"),
            format!("2026-01-01 10:00:02 | {user} | 0"),
        ];
        if mysql {
            expected.push(format!("2026-01-01 10:00:04 | {user} | 0"));
        }
        assert_eq!(times, expected);
    } else {
        assert!(times.iter().all(|t| t.contains(&format!(" | {user} | "))));
    }
    assert_eq!(
        db.moved_mark().await,
        [format!("9223372036854775807 | {MOVED} | 1 |  | 0")]
    );
    // The old tables are kept.
    assert_eq!(
        db.count("SELECT COUNT(*) FROM _ekbatan_migrations").await,
        5
    );

    // Edited again: repair records it, and removes the failed row; then migrate goes on.
    let mut fixed = vec![
        ("V0001__wallets.sql", V1_EDITED),
        ("V0002__accounts.sql", V2_EDITED),
        ("V0004__kept.sql", V4),
        ("V0006__after_the_move.sql", V6),
        ("R__wallet_view.sql", VIEW2),
    ];
    if mysql {
        fixed.push(("V0005__in_the_way.sql", V5_FIXED));
    }
    let repaired = db.builder(&fixed).repair().await.unwrap().remove(0);
    let mut actions = Vec::new();
    if mysql {
        actions.push("Removed failed migrations".to_owned());
    }
    actions.push("Aligned applied migration checksums".to_owned());
    assert_eq!(repaired.repair_actions, actions);
    let migrated = db.builder(&fixed).migrate().await.unwrap().remove(0);
    let applied: Vec<&str> = migrated
        .migrations
        .iter()
        .map(|m| m.version.as_str())
        .collect();
    if mysql {
        assert_eq!(applied, ["0005", "0006"]);
    } else {
        assert_eq!(applied, ["0006"]);
    }
    let history = db.history().await;
    assert_eq!(
        history[1],
        row(
            2,
            Some("0002"),
            "accounts",
            "SQL",
            "V0002__accounts.sql",
            Some(crc(V2_EDITED)),
            true
        )
    );
    assert!(
        history
            .last()
            .unwrap()
            .contains(" | 0006 | after the move | SQL | ")
    );
}

/// `repair` moves a history whose file changed after it was applied, recording the file as it
/// is now, and reports it aligned, as Flyway's `repair` reports a checksum it aligns.
async fn repair_moves_a_changed_file(server: &Server) {
    let db = Db::fresh(server, "repair_moves").await;
    write_old(
        &db,
        &[
            numbered(1, "wallets", V1, true, "2026-01-01 10:00:00"),
            numbered(2, "accounts", V2, true, "2026-01-01 10:00:01"),
        ],
        &[],
    )
    .await;
    let files = [
        ("V0001__wallets.sql", V1),
        ("V0002__accounts.sql", V2_EDITED),
    ];
    let repaired = db.builder(&files).repair().await.unwrap().remove(0);
    assert_eq!(
        repaired.repair_actions,
        ["Aligned applied migration checksums"]
    );
    let aligned: Vec<(&str, &str, &str)> = repaired
        .migrations_aligned
        .iter()
        .map(|m| {
            (
                m.version.as_str(),
                m.description.as_str(),
                m.script.as_str(),
            )
        })
        .collect();
    assert_eq!(aligned, [("0002", "accounts", "V0002__accounts.sql")]);
    assert_eq!(
        db.history().await,
        [
            row(
                1,
                Some("0001"),
                "wallets",
                "SQL",
                "V0001__wallets.sql",
                Some(crc(V1)),
                true
            ),
            row(
                2,
                Some("0002"),
                "accounts",
                "SQL",
                "V0002__accounts.sql",
                Some(crc(V2_EDITED)),
                true
            ),
        ]
    );
    assert!(
        db.builder(&files).migrate().await.unwrap()[0]
            .migrations
            .is_empty()
    );
}

/// `baseline` moves the history too, then refuses as Flyway refuses a table with migrations in
/// it. Until it is moved, info shows the history and validate passes.
async fn baseline_moves_first(server: &Server) {
    let db = Db::fresh(server, "baseline_moves").await;
    write_old(
        &db,
        &[
            numbered(1, "wallets", V1, true, "2026-01-01 10:00:00"),
            numbered(2, "accounts", V2, true, "2026-01-01 10:00:01"),
        ],
        &[],
    )
    .await;
    let files = [("V0001__wallets.sql", V1), ("V0002__accounts.sql", V2)];
    let refused = migration_error(db.builder(&files).baseline().await);
    let table = db.table();
    assert_eq!(
        refused,
        MigrationError::Other(format!(
            "Unable to baseline schema history table {table} as it already contains \
             migrations\nNeed to reset your baseline? Learn more: \
             https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=rebaselining"
        ))
    );
    assert_eq!(
        db.history().await,
        [
            row(
                1,
                Some("0001"),
                "wallets",
                "SQL",
                "V0001__wallets.sql",
                Some(crc(V1)),
                true
            ),
            row(
                2,
                Some("0002"),
                "accounts",
                "SQL",
                "V0002__accounts.sql",
                Some(crc(V2)),
                true
            ),
        ]
    );
    assert!(!db.moved_mark().await.is_empty());
    assert!(
        db.builder(&files).migrate().await.unwrap()[0]
            .migrations
            .is_empty()
    );
}

/// After the move, an instance of the release before still starts when it has nothing to apply,
/// as during a rolling deploy, and refuses a numbered migration it would apply. This release
/// doesn't move a history twice.
async fn rolling_deploy(server: &Server) {
    let db = Db::fresh(server, "rolling_deploy").await;
    let before = [("V0001__wallets.sql", V1), ("R__wallet_view.sql", VIEW1)];
    let runner = old_release();
    match &runner {
        Some(runner) => {
            let first = old_run(runner, &db, "migrate", &db.folder(&before));
            assert!(first.ok, "{}\n{}", first.out, first.log);
        }
        None => {
            write_old(
                &db,
                &[numbered(1, "wallets", V1, true, "2026-01-01 10:00:00")],
                &[ran(1, "wallet view", VIEW1, 1, "2026-01-01 10:00:00.5")],
            )
            .await;
        }
    }
    let after = [
        ("V0001__wallets.sql", V1),
        ("V0002__accounts.sql", V2),
        ("R__wallet_view.sql", VIEW1),
    ];
    let migrated = db.builder(&after).migrate().await.unwrap().remove(0);
    assert_eq!(migrated.initial_schema_version.as_deref(), Some("0001"));
    assert_eq!(migrated.migrations.len(), 1);
    assert_eq!(
        db.history().await,
        [
            row(
                1,
                Some("0001"),
                "wallets",
                "SQL",
                "V0001__wallets.sql",
                Some(crc(V1)),
                true
            ),
            row(
                2,
                None,
                "wallet view",
                "SQL",
                "R__wallet_view.sql",
                Some(crc(VIEW1)),
                true
            ),
            row(
                3,
                Some("0002"),
                "accounts",
                "SQL",
                "V0002__accounts.sql",
                Some(crc(V2)),
                true
            ),
        ]
    );
    assert_eq!(
        db.moved_mark().await,
        [format!("9223372036854775807 | {MOVED} | 1 |  | 0")]
    );
    // Moved once: the next start finds the mark.
    let again = db.builder(&after).migrate().await.unwrap().remove(0);
    assert!(again.migrations.is_empty());
    assert_eq!(db.history().await.len(), 3);
    if let Some(runner) = &runner {
        let old_rows_before = old_rows(&db).await;
        // An instance of the release before, starting with nothing to apply: it starts, and
        // says why the history looks newer.
        let starts = old_run(runner, &db, "migrate", &db.folder(&before));
        assert!(starts.ok, "{}\n{}", starts.out, starts.log);
        assert!(
            starts.log.contains(&format!(
                "version 9223372036854775807 ({MOVED}) has been applied to this database, but \
                 is newer than every migration here"
            )),
            "{}",
            starts.log
        );
        // One that would apply a numbered migration: refused, nothing applied.
        let refused = old_run(
            runner,
            &db,
            "migrate",
            &db.folder(&[
                ("V0001__wallets.sql", V1),
                ("V0003__old_hotfix.sql", V3),
                ("R__wallet_view.sql", VIEW1),
            ]),
        );
        assert!(!refused.ok, "{}\n{}", refused.out, refused.log);
        assert!(
            refused.out.contains(
                "version 3 (old hotfix) has not been applied, but version 9223372036854775807 \
                 already has"
            ),
            "{}",
            refused.out
        );
        assert_eq!(old_rows(&db).await, old_rows_before);
        assert!(!db.has("gone").await);
    }
}

/// sqlx's lock, which the release before takes to migrate: the move waits for it.
async fn the_old_lock_is_waited_for(server: &Server) {
    let db = Db::fresh(server, "old_lock").await;
    write_old(
        &db,
        &[numbered(1, "wallets", V1, true, "2026-01-01 10:00:00")],
        &[],
    )
    .await;
    // sqlx's lock on the database's name: 0x3d32ad9e * CRC-32 of it.
    let key = 0x3d32_ad9e_i64 * i64::from(crc32(db.name.as_bytes()));
    let holder = db.server.session(&db.name).await;
    let release = match db.dialect() {
        Dialect::Postgres => {
            holder.run(&format!("SELECT pg_advisory_lock({key})")).await;
            format!("SELECT pg_advisory_unlock({key})")
        }
        Dialect::MySql | Dialect::MariaDb => {
            let name = format!("{key:x}");
            assert_eq!(
                holder.texts(&format!("SELECT GET_LOCK('{name}', 0)")).await,
                ["1"]
            );
            format!("SELECT RELEASE_LOCK('{name}')")
        }
        Dialect::Sqlite => unreachable!("{NO_SQLITE}"),
    };
    let files = [("V0001__wallets.sql", V1)];
    let migrate = tokio::spawn(db.builder(&files).migrate());
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(!migrate.is_finished());
    assert!(db.moved_mark().await.is_empty());
    holder.run(&release).await;
    migrate.await.unwrap().unwrap();
    assert_eq!(db.history().await.len(), 1);
    assert_eq!(db.moved_mark().await.len(), 1);
}

/// CRC-32 (ISO-HDLC), as sqlx's lock uses it.
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in bytes {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xEDB8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

/// Several instances start at once on a history the release before kept: one moves it, the
/// others find it moved.
async fn several_at_once(server: &Server) {
    let db = Db::fresh(server, "moves_at_once").await;
    write_old(
        &db,
        &[
            numbered(1, "wallets", V1, true, "2026-01-01 10:00:00"),
            numbered(2, "accounts", V2, true, "2026-01-01 10:00:01"),
        ],
        &[ran(1, "wallet view", VIEW1, 2, "2026-01-01 10:00:02")],
    )
    .await;
    let files = [
        ("V0001__wallets.sql", V1),
        ("V0002__accounts.sql", V2),
        ("V0003__gone.sql", V3),
        ("R__wallet_view.sql", VIEW1),
    ];
    let runs: Vec<_> = (0..6)
        .map(|_| tokio::spawn(db.builder(&files).migrate()))
        .collect();
    let mut applied = 0;
    for run in runs {
        applied += run.await.unwrap().unwrap().remove(0).migrations.len();
    }
    assert_eq!(applied, 1);
    let history = db.history().await;
    assert_eq!(history.len(), 4);
    assert!(history[3].starts_with("4 | 0003 | gone | SQL | "));
    assert_eq!(db.moved_mark().await.len(), 1);
}

/// A history both in the old tables and in Flyway's: which is right can't be told, so nothing
/// runs.
async fn two_histories_are_refused(server: &Server) {
    let db = Db::fresh(server, "two_histories").await;
    write_old(
        &db,
        &[numbered(1, "wallets", V1, true, "2026-01-01 10:00:00")],
        &[],
    )
    .await;
    let files = [("V0001__wallets.sql", V1)];
    db.builder(&files).migrate().await.unwrap();
    // As if the release before had migrated again since, without the mark.
    db.sql("DELETE FROM _sqlx_migrations WHERE version = 9223372036854775807")
        .await;
    let table = db.table();
    let refused = migration_error(db.builder(&files).migrate().await);
    assert_eq!(
        refused.to_string(),
        format!(
            "Found a migration history both in _sqlx_migrations, kept by the releases before \
             this one, and in Schema History table {table}: only one of them can be right. If \
             {table} is, drop _sqlx_migrations and _ekbatan_migrations; if they are, drop \
             {table}."
        )
    );
    let info = migration_error(db.builder(&files).info().await);
    assert_eq!(info.to_string(), refused.to_string());
}

/// MySQL and MariaDB commit `CREATE TABLE` on its own: a crash after it leaves Flyway's table
/// empty and the old history not moved. The next start moves it into that table.
async fn an_empty_table_left_by_a_crash(server: &Server) {
    let db = Db::fresh(server, "empty_table").await;
    write_old(
        &db,
        &[numbered(1, "wallets", V1, true, "2026-01-01 10:00:00")],
        &[ran(1, "wallet view", VIEW1, 1, "2026-01-01 10:00:01")],
    )
    .await;
    let files = [("V0001__wallets.sql", V1), ("R__wallet_view.sql", VIEW1)];
    db.builder(&files).migrate().await.unwrap();
    let moved = db.history().await;
    db.sql("DELETE FROM flyway_schema_history").await;
    db.sql("DELETE FROM _sqlx_migrations WHERE version = 9223372036854775807")
        .await;
    db.builder(&files).migrate().await.unwrap();
    assert_eq!(db.history().await, moved);
    assert_eq!(db.moved_mark().await.len(), 1);
}
