//! Flyway's own tests, ported: the runner-level tests of Flyway 4.2.0 (the last release whose
//! tests are public) that apply to what ekbatan-rs offers, on PostgreSQL, MySQL, MariaDB and
//! SQLite (`SQLiteMigrationMediumTest` ran `MigrationTestCase` too). Each case names the test it
//! came from. Where Flyway 13.10.3 (the version ekbatan-rs matches) does
//! something other than what 4.2.0 asserted, the case follows 13.10.3 and says so.
//!
//! Flyway 4.2.0's SQL files (`migration/sql`, `migration/failed`, ...) are not in the checkout the
//! tests were read from; each folder here is the smallest equivalent: files for which everything
//! the test asserts of them holds.
//!
//! Left out, each with its reason:
//! - `MigrationTestCase.upgradeMetadataTableTo40Format` (and the `createFlyway3MetadataTable` of
//!   the PostgreSQL and MySQL classes): Flyway 4.0's upgrade of the 3.x `schema_version` table.
//! - `MigrationTestCase.autoCommitFalse`, `.autoCommitTrue`: the JDBC `DataSource`'s auto-commit.
//! - `MigrationTestCase.group`: `group` is left out (ledger M21, S24).
//! - `MigrationTestCase.validateClean`, `.quotesAroundTableName`, `FlywayMediumTest.cleanDisabled`,
//!   `.cleanOnValidate`, `.cleanUnknownSchema`, `PostgreSQLMigrationMediumTest.cleanUnknown`:
//!   `clean` is left out (ledger S30); so is the `clean` and second `migrate` at the end of the
//!   PostgreSQL and MySQL statement tests (`type`, `storedProcedure`, ...).
//! - `MigrationTestCase.migrateMultipleSchemas`, `.setCurrentSchema`,
//!   `MySQLMigrationMediumTest.migrateWithNonExistingSchemaSetInPropertyButNotInUrl`,
//!   `.migrateWithExistingSchemaSetInPropertyButNotInUrl`: `schemas` is left out (ledger S4).
//! - `MigrationTestCase.schemaExists`: Flyway's internal `DbSupport` API.
//! - `FlywayMediumTest.noConnectionLeak`, `.noConnectionLeakWithException`, `.connectionCount`:
//!   counting the JDBC `DataSource`'s connections.
//! - `FlywayMediumTest.multipleSetDataSourceCalls`: a second `setDataSource` replaces the first;
//!   the builder here takes many targets by design (as Java's `FlywayMigrator.Builder`).
//! - `FlywayMediumTest.infoPending`: reads the default classpath location `db/migration`; the
//!   default here is the working directory's `migrations` folder (ledger S1).
//! - `FlywayMediumTest.callback`: callbacks are left out (ledger S31).
//! - `SQLiteMigrationMediumTest.noDriverCrashIssue746`: an in-memory database (`:memory:`) with
//!   a login, both refused by design (a migrator's connection would get a database of its own;
//!   SQLite has no login).
//! - `SQLiteMigrationMediumTest.cleanWithSystemTables`' `clean`: left out with `clean`; what it
//!   was about, a table SQLite makes itself (`sqlite_sequence`), is ported: such a table leaves
//!   the schema empty, as Flyway's `SQLiteSchema.doEmpty` takes it.
//!
//! A test binary of its own: it installs the process's global `tracing` subscriber, to see what
//! the migrator logs. The subscriber takes DEBUG too, so a failed statement's text is in its
//! error, as Flyway shows it with `-X`.

mod common;

use std::cell::RefCell;
use std::cmp::Ordering as Order;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};

use ekbatan::migration::{
    InfoResult, MigrationError, MigrationInfo, MigrationResult, MigrationState, MigrationTarget,
    Migrator, MigratorBuilder,
};
use ekbatan::{DataSourceConfig, Dialect, Error, ShardIdentifier};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

use common::{Server, concurrently_finishes, start};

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
    capture_logs();
    let cluster = start(dialect).await;
    let server = &*cluster.shards[0].server;
    migration_test_case::all(server).await;
    flyway_medium_test::all(server).await;
    db_baseline_test::all(server).await;
    concurrent_migration_test_case::migrate_concurrently(server).await;
    match dialect {
        Dialect::Postgres => postgresql_migration_medium_test::all(server).await,
        Dialect::MySql | Dialect::MariaDb => mysql_migration_test_case::all(server).await,
        Dialect::Sqlite => sqlite_migration_medium_test::all(server).await,
    }
}

// -- the log -------------------------------------------------------------------------------------

/// (target name, level, message) of each line the migrator logged; the target is the
/// `ekbatanTarget` field of the span the line was logged in.
static LINES: Mutex<Vec<(String, Level, String)>> = Mutex::new(Vec::new());
static SPANS: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);

thread_local! {
    static ENTERED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
}

struct Capture {
    next_span: AtomicU64,
}

#[derive(Default)]
struct Fields {
    message: String,
    target: Option<String>,
}

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.message = format!("{value:?}"),
            "ekbatanTarget" => self.target = Some(format!("{value:?}")),
            _ => {}
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => self.message = value.to_owned(),
            "ekbatanTarget" => self.target = Some(value.to_owned()),
            _ => {}
        }
    }
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("ekbatan::migration")
    }

    fn new_span(&self, attributes: &Attributes<'_>) -> Id {
        let id = self.next_span.fetch_add(1, Ordering::Relaxed) + 1;
        let mut fields = Fields::default();
        attributes.record(&mut fields);
        if let Some(target) = fields.target {
            SPANS
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .insert(id, target);
        }
        Id::from_u64(id)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        let entered = ENTERED.with(|entered| entered.borrow().clone());
        let target = {
            let spans = SPANS.lock().unwrap();
            entered
                .iter()
                .rev()
                .find_map(|id| spans.as_ref().and_then(|spans| spans.get(id).cloned()))
                .unwrap_or_default()
        };
        LINES
            .lock()
            .unwrap()
            .push((target, *event.metadata().level(), fields.message));
    }

    fn enter(&self, id: &Id) {
        ENTERED.with(|entered| entered.borrow_mut().push(id.into_u64()));
    }

    fn exit(&self, id: &Id) {
        ENTERED.with(|entered| {
            let mut entered = entered.borrow_mut();
            if let Some(at) = entered.iter().rposition(|e| *e == id.into_u64()) {
                entered.remove(at);
            }
        });
    }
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

/// Takes the lines logged for the target `name` so far, each with its execution times read as
/// `<time>`.
fn drain(name: &str) -> Vec<(Level, String)> {
    let mut all = LINES.lock().unwrap();
    let mut mine = Vec::new();
    all.retain(|(target, level, message)| {
        if target == name {
            mine.push((*level, without_times(message)));
            false
        } else {
            true
        }
    });
    mine
}

/// "(execution time 00:00.012s)" read as "(execution time <time>)".
fn without_times(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(at) = rest.find("execution time ") {
        out.push_str(&rest[..at + "execution time ".len()]);
        rest = &rest[at + "execution time ".len()..];
        let end = rest.find('s').map_or(rest.len(), |e| e + 1);
        out.push_str("<time>");
        rest = &rest[end..];
    }
    out.push_str(rest);
    out
}

#[track_caller]
fn assert_line(lines: &[(Level, String)], level: Level, text: &str) {
    assert!(
        lines.iter().any(|(l, m)| *l == level && m == text),
        "{level} {text:?} not logged; the lines:\n{lines:#?}"
    );
}

// -- a fresh database ----------------------------------------------------------------------------

/// A history row, as Flyway's table holds it; `installed_on` and `execution_time` left out.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Row {
    rank: i32,
    version: Option<String>,
    description: String,
    kind: String,
    script: String,
    checksum: Option<i32>,
    installed_by: String,
    success: bool,
}

#[allow(clippy::too_many_arguments)]
fn row(
    rank: i32,
    version: Option<&str>,
    description: &str,
    kind: &str,
    script: &str,
    checksum: Option<i32>,
    installed_by: &str,
    success: bool,
) -> Row {
    Row {
        rank,
        version: version.map(str::to_owned),
        description: description.to_owned(),
        kind: kind.to_owned(),
        script: script.to_owned(),
        checksum,
        installed_by: installed_by.to_owned(),
        success,
    }
}

/// The files of one location: (path inside it, text).
type Files = &'static [(&'static str, &'static str)];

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
        Dialect::Sqlite => "sq",
    }
}

impl<'s> Db<'s> {
    async fn fresh(server: &'s Server, scenario: &str) -> Db<'s> {
        let name = format!("{scenario}_{}", tag(server.dialect));
        // A SQLite database is a file, made when first opened.
        if server.dialect != Dialect::Sqlite {
            server
                .run_sql(server.first_database, &format!("CREATE DATABASE {name}"))
                .await;
        }
        Db {
            server,
            name,
            runs: AtomicUsize::new(0),
        }
    }

    fn dialect(&self) -> Dialect {
        self.server.dialect
    }

    /// MySQL or MariaDB: DDL that commits on its own, and a failed row left behind.
    fn mysql(&self) -> bool {
        matches!(self.dialect(), Dialect::MySql | Dialect::MariaDb)
    }

    fn config(&self) -> DataSourceConfig {
        self.server.config(&self.name)
    }

    fn target(&self) -> MigrationTarget {
        Migrator::named_target(ShardIdentifier::new(0, 0), &self.name, self.config())
    }

    /// The schema's name: PostgreSQL's `public`, the database's on MySQL and MariaDB, SQLite's
    /// `main`.
    fn schema_name(&self) -> &str {
        match self.dialect() {
            Dialect::Postgres => "public",
            Dialect::MySql | Dialect::MariaDb => &self.name,
            Dialect::Sqlite => "main",
        }
    }

    /// The schema as Flyway writes it: `"public"`, `` `the_database` ``, or `"main"`.
    fn schema(&self) -> String {
        self.quote(self.schema_name())
    }

    /// The history table as Flyway writes it.
    fn table(&self) -> String {
        format!("{}.{}", self.schema(), self.quote("flyway_schema_history"))
    }

    /// A name quoted as the database quotes it.
    fn quote(&self, name: &str) -> String {
        match self.dialect() {
            Dialect::Postgres | Dialect::Sqlite => format!("\"{name}\""),
            Dialect::MySql | Dialect::MariaDb => format!("`{name}`"),
        }
    }

    /// The login the rows are installed by.
    fn user(&self) -> &str {
        self.server.username
    }

    /// A fresh folder holding these files (a `/` in a name makes a subfolder).
    fn folder(&self, files: &[(&str, &str)]) -> PathBuf {
        let run = self.runs.fetch_add(1, Ordering::Relaxed);
        let dir =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("ported-{}-{run}", self.name));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    /// A migrator on this database reading one fresh folder per set of files, in this order:
    /// Flyway's `setLocations(...)`. No sets: no locations at all.
    fn at(&self, locations: &[&[(&str, &str)]]) -> MigratorBuilder {
        let dirs: Vec<PathBuf> = locations.iter().map(|files| self.folder(files)).collect();
        Migrator::builder()
            .with_target(self.target())
            .locations(dirs)
    }

    async fn migrate(&self, locations: &[&[(&str, &str)]]) -> Result<MigrationResult, Error> {
        self.at(locations)
            .migrate()
            .await
            .map(|mut results| results.remove(0))
    }

    /// Flyway's `info()` with the builder's settings.
    async fn info(&self, builder: MigratorBuilder) -> InfoResult {
        builder.info().await.unwrap().remove(0)
    }

    /// The lines logged for this database since the last call.
    fn lines(&self) -> Vec<(Level, String)> {
        drain(&self.name)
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

    fn current_schema(&self) -> &'static str {
        match self.dialect() {
            Dialect::Postgres => "current_schema()",
            Dialect::MySql | Dialect::MariaDb => "DATABASE()",
            Dialect::Sqlite => unreachable!("SQLite has no information_schema"),
        }
    }

    /// A table or a view of this name exists.
    async fn has(&self, table: &str) -> bool {
        if self.dialect() == Dialect::Sqlite {
            return self
                .numbers(&format!(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = '{table}'"
                ))
                .await
                == [1];
        }
        self.numbers(&format!(
            "SELECT COUNT(*) FROM information_schema.tables \
             WHERE table_schema = {} AND table_name = '{table}'",
            self.current_schema()
        ))
        .await
            == [1]
    }

    /// The history table `table` (in the connection's schema), in rank order.
    async fn history_of(&self, table: &str) -> Vec<Row> {
        let sql = format!(
            "SELECT installed_rank, version, description, type, script, checksum, \
             installed_by, success FROM {table} ORDER BY installed_rank"
        );
        self.server
            .rows(&self.name, &sql)
            .await
            .into_iter()
            .map(|r| Row {
                rank: r[0].as_deref().unwrap().parse().unwrap(),
                version: r[1].clone(),
                description: r[2].clone().unwrap(),
                kind: r[3].clone().unwrap(),
                script: r[4].clone().unwrap(),
                checksum: r[5].as_deref().map(|c| c.parse().unwrap()),
                installed_by: r[6].clone().unwrap(),
                success: matches!(r[7].as_deref(), Some("t" | "1")),
            })
            .collect()
    }

    async fn history(&self) -> Vec<Row> {
        self.history_of("flyway_schema_history").await
    }

    fn say(&self, test: &str) {
        self.lines();
        println!("[{:?}] {test}", self.dialect());
    }
}

/// Java's `String.hashCode`, which names Flyway's locks.
fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |h, unit| {
        h.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// Flyway's checksum of a file, computed here on its own: CRC-32 over each line's UTF-8 bytes,
/// line endings left out, a byte order mark dropped.
fn flyway_checksum(text: &str) -> i32 {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut crc: u32 = 0xFFFF_FFFF;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        for byte in line.bytes() {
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
    (crc ^ 0xFFFF_FFFF) as i32
}

/// The checksum of the file `name` of a location.
fn checksum_of(files: &[(&str, &str)], name: &str) -> Option<i32> {
    let (_, text) = files
        .iter()
        .find(|(file, _)| *file == name)
        .unwrap_or_else(|| panic!("no file {name}"));
    Some(flyway_checksum(text))
}

/// The error a run failed with; panics on success.
#[track_caller]
fn migration_error<T: std::fmt::Debug>(result: Result<T, Error>) -> MigrationError {
    match result {
        Err(Error::Migration { source, .. }) => source,
        other => panic!("expected a migration error, got {other:?}"),
    }
}

const VALIDATE_LINK: &str = "https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=\
                             flyway-blog/older-posts/customize-validation-rules-with-\
                             ignoremigrationpatterns";

const REBASELINING_LINK: &str =
    "https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=rebaselining";

/// Flyway's `FlywayValidateException` message around these problems.
fn validate_failed(problems: &[String]) -> String {
    format!(
        "Validate failed: Migrations have failed validation\n{}\nNeed more flexibility with \
         validation rules? Learn more: {VALIDATE_LINK}",
        problems.join("\n")
    )
}

fn not_resolved(version: &str) -> String {
    format!(
        "Detected applied migration not resolved locally: {version}.\nIf you removed this \
         migration intentionally, run repair to mark the migration as deleted."
    )
}

fn pending_problem(version: &str) -> String {
    format!(
        "Detected resolved migration not applied to database: {version}.\nTo fix this error, \
         either run migrate, or set 'ignore_migration_patterns' to '*:pending'."
    )
}

fn checksum_mismatch(version: &str, applied: Option<i32>, resolved: Option<i32>) -> String {
    format!(
        "Migration checksum mismatch for migration version {version}\n-> Applied to database : \
         {}\n-> Resolved locally    : {}\nEither revert the changes to the migration, or run \
         repair to update the schema history.",
        applied.unwrap(),
        resolved.unwrap()
    )
}

fn non_empty_schema_refused(db: &Db<'_>) -> MigrationError {
    MigrationError::Other(format!(
        "Found non-empty schema(s) {} but no schema history table. Use baseline() or set \
         'baseline_on_migrate' to true to initialize the schema history table.",
        db.schema()
    ))
}

// -- Flyway's MigrationInfoService ---------------------------------------------------------------

/// Flyway's `MigrationState.isApplied()`.
fn is_applied(state: MigrationState) -> bool {
    matches!(
        state,
        MigrationState::Baseline
            | MigrationState::MissingSuccess
            | MigrationState::MissingFailed
            | MigrationState::Success
            | MigrationState::Undone
            | MigrationState::Failed
            | MigrationState::OutOfOrder
            | MigrationState::FutureSuccess
            | MigrationState::FutureFailed
            | MigrationState::Outdated
            | MigrationState::Superseded
            | MigrationState::Deleted
    )
}

/// Flyway's `MigrationInfoService.applied()`.
fn applied(info: &InfoResult) -> Vec<&MigrationInfo> {
    info.migrations
        .iter()
        .filter(|m| is_applied(m.state))
        .collect()
}

/// Flyway's `MigrationInfoService.pending()`.
fn pending(info: &InfoResult) -> Vec<&MigrationInfo> {
    info.migrations
        .iter()
        .filter(|m| m.state == MigrationState::Pending)
        .collect()
}

/// Flyway's `MigrationVersion.compareTo`: part by part as whole numbers, missing parts 0.
fn compare_versions(a: &str, b: &str) -> Order {
    let parts = |v: &str| -> Vec<u128> { v.split('.').map(|p| p.parse().unwrap()).collect() };
    let (a, b) = (parts(a), parts(b));
    for i in 0..a.len().max(b.len()) {
        let order = a
            .get(i)
            .copied()
            .unwrap_or(0)
            .cmp(&b.get(i).copied().unwrap_or(0));
        if order != Order::Equal {
            return order;
        }
    }
    Order::Equal
}

/// Flyway's `MigrationInfoService.current()`: the highest applied version (deleted ones left
/// out), else the latest applied repeatable.
fn current(info: &InfoResult) -> Option<&MigrationInfo> {
    let counts = |m: &&MigrationInfo| {
        is_applied(m.state)
            && m.state != MigrationState::Deleted
            && m.kind != "DELETE"
            && m.state != MigrationState::Undone
    };
    let mut highest: Option<&MigrationInfo> = None;
    for m in info.migrations.iter().filter(counts) {
        if let Some(version) = &m.version
            && highest.is_none_or(|h| {
                compare_versions(version, h.version.as_deref().unwrap()) == Order::Greater
            })
        {
            highest = Some(m);
        }
    }
    highest.or_else(|| {
        info.migrations
            .iter()
            .rev()
            .filter(counts)
            .find(|m| m.version.is_none())
    })
}

/// `info().current()`'s version.
fn current_version(info: &InfoResult) -> Option<&str> {
    current(info).and_then(|m| m.version.as_deref())
}

fn states(info: &InfoResult) -> Vec<MigrationState> {
    info.migrations.iter().map(|m| m.state).collect()
}

// -- Flyway 4.2.0's test folders, as small equivalents -------------------------------------------

const V1_FIRST: &str =
    "CREATE TABLE test_user (\n  name VARCHAR(25) NOT NULL,\n  PRIMARY KEY(name)\n);\n";

const V2_0_NAME: &str = "V2_0__Add_foreign_key_and_super_mega_humongous_padding_to_exceed_the_\
                         maximum_column_length_in_the_metadata_table.sql";

/// `migration/sql`: four versions, 1, 1.1, 1.2 ("Populate table") and 2.0; `all_misters` sees
/// two rows.
const SQL: Files = &[
    ("V1__First.sql", V1_FIRST),
    (
        "V1_1__View.sql",
        "CREATE VIEW all_misters AS SELECT * FROM test_user WHERE name LIKE 'Mr.%';\n",
    ),
    (
        "V1_2__Populate_table.sql",
        "INSERT INTO test_user (name) VALUES ('Mr. T');\n\
         INSERT INTO test_user (name) VALUES ('Mr. Semicolon;');\n",
    ),
    (
        V2_0_NAME,
        "CREATE TABLE couple (\n  id INT NOT NULL,\n  name1 VARCHAR(25) NOT NULL,\n  \
         name2 VARCHAR(25) NOT NULL,\n  PRIMARY KEY(id),\n  CONSTRAINT couple_user1_fk FOREIGN \
         KEY (name1) REFERENCES test_user(name),\n  CONSTRAINT couple_user2_fk FOREIGN KEY \
         (name2) REFERENCES test_user(name)\n);\n\
         INSERT INTO couple (id, name1, name2) VALUES (1, 'Mr. T', 'Mr. Semicolon;');\n",
    ),
];

/// `migration/sql` without 1.1: `migration/missing`.
const MISSING: Files = &[
    ("V1__First.sql", V1_FIRST),
    (
        "V1_2__Populate_table.sql",
        "INSERT INTO test_user (name) VALUES ('Mr. T');\n\
         INSERT INTO test_user (name) VALUES ('Mr. Semicolon;');\n",
    ),
    (
        V2_0_NAME,
        "CREATE TABLE couple (\n  id INT NOT NULL,\n  name1 VARCHAR(25) NOT NULL,\n  \
         name2 VARCHAR(25) NOT NULL,\n  PRIMARY KEY(id),\n  CONSTRAINT couple_user1_fk FOREIGN \
         KEY (name1) REFERENCES test_user(name),\n  CONSTRAINT couple_user2_fk FOREIGN KEY \
         (name2) REFERENCES test_user(name)\n);\n\
         INSERT INTO couple (id, name1, name2) VALUES (1, 'Mr. T', 'Mr. Semicolon;');\n",
    ),
];

/// `migration/outoforder`: one version between 1.1 and 1.2.
const OUT_OF_ORDER: Files = &[(
    "V1_1_1__Out_of_order.sql",
    "CREATE TABLE out_of_order (x INT);\n",
)];

/// `migration/empty`.
const EMPTY: Files = &[];

/// `migration/validate`: its own `V1__First.sql`, with another checksum than `migration/sql`'s.
const VALIDATE: Files = &[(
    "V1__First.sql",
    "CREATE TABLE test_user (\n  name VARCHAR(25) NOT NULL,\n  PRIMARY KEY(name)\n);\n\
     -- the validate location's own copy\n",
)];

/// `migration/future_failed`: four versions, the last one, 3, failing.
const FUTURE_FAILED: Files = &[
    ("V1__First.sql", V1_FIRST),
    (
        "V1_1__Populate_table.sql",
        "INSERT INTO test_user (name) VALUES ('Mr. T');\n",
    ),
    (
        "V2_0__Another_table.sql",
        "CREATE TABLE another_table (x INT);\n",
    ),
    (
        "V3__Should_fail.sql",
        "CREATE TABLE half_done (x INT);\nTHIS IS NOT VALID SQL;\n",
    ),
];

/// `migration/failed`: version 1, "Should Fail", creating `${tableName}`, then failing at line
/// 21 on `THIS IS NOT VALID SQL`.
const FAILED: Files = &[(
    "V1__Should_Fail.sql",
    "--\n-- A migration that fails halfway.\n--\n-- It first creates the table its placeholder\n\
     -- names, then runs a statement no database\n-- understands. Flyway reports the line that\n\
     -- statement starts on, and the statement.\n--\n-- On a database whose DDL is \
     transactional\n-- the table is rolled back with the rest;\n-- elsewhere it stays.\n--\n\
     --\n--\n--\nCREATE TABLE ${tableName} (\n  name VARCHAR(25) NOT NULL,\n  \
     PRIMARY KEY(name)\n);\n\nTHIS IS NOT VALID SQL;\n",
)];

/// `migration/semicolon`: 1.1 "Populate table" inserts a name with a semicolon and a line
/// break.
const SEMICOLON: Files = &[
    (
        "V1__First.sql",
        "CREATE TABLE test_user (\n  name VARCHAR(100) NOT NULL,\n  PRIMARY KEY(name)\n);\n",
    ),
    (
        "V1_1__Populate_table.sql",
        "INSERT INTO test_user (name) VALUES ('Mr. Semicolon;');\n\
         INSERT INTO test_user (name) VALUES ('Mr. Semicolon+Linebreak;\nanother line');\n",
    ),
];

/// `migration/comment`: one version, with comments of every kind.
const COMMENT: Files = &[(
    "V1__Comment.sql",
    "/*\n * A block comment; with a semicolon, and a 'quote\n */\n\
     -- A line comment; with a semicolon and a 'quote\n\
     CREATE TABLE comment_test (\n  -- a comment inside a statement;\n  \
     name VARCHAR(25) NOT NULL /* an inline comment; */,\n  PRIMARY KEY(name)\n);\n\
     /* between statements */ INSERT INTO comment_test (name) VALUES ('-- not a comment');\n\
     INSERT INTO comment_test (name) VALUES ('/* not a comment */');\n\
     -- the last line is a comment, without a line ending",
)];

/// `migration/subdir`: three versions in subfolders.
const SUBDIR: Files = &[
    ("dir1/V1__First.sql", V1_FIRST),
    (
        "dir2/V1_1__Populate_table.sql",
        "INSERT INTO test_user (name) VALUES ('Mr. T');\n",
    ),
    (
        "dir2/deeper/V1_2__Populate_again.sql",
        "INSERT INTO test_user (name) VALUES ('Mr. Subdir');\n",
    ),
];

/// `migration/placeholder`: version 1 again, with another description and checksum than the
/// quote location's, and a placeholder no test gives a value.
const PLACEHOLDER: Files = &[(
    "V1__Placeholders.sql",
    "CREATE TABLE placeholder_test (name VARCHAR(25) NOT NULL);\n\
     INSERT INTO placeholder_test (name) VALUES ('${tableName}');\n",
)];

/// `migration/no_description`: names without a description, read with the separator `.sql`
/// and no suffix.
const NO_DESCRIPTION: Files = &[
    ("V1.sql", V1_FIRST),
    (
        "V1_1.sql",
        "INSERT INTO test_user (name) VALUES ('Mr. T');\n",
    ),
];

/// `migration/repeatable`: two repeatables that need nothing else.
const REPEATABLE: Files = &[
    (
        "R__View_one.sql",
        "CREATE OR REPLACE VIEW view_one AS SELECT 1 AS x;\n",
    ),
    (
        "R__View_two.sql",
        "CREATE OR REPLACE VIEW view_two AS SELECT 2 AS x;\n",
    ),
];

/// `migration/repeatable2`: the same two, changed.
const REPEATABLE2: Files = &[
    (
        "R__View_one.sql",
        "CREATE OR REPLACE VIEW view_one AS SELECT 11 AS x;\n",
    ),
    (
        "R__View_two.sql",
        "CREATE OR REPLACE VIEW view_two AS SELECT 22 AS x;\n",
    ),
];

/// SQLite's `migration/repeatable` and `migration/repeatable2`: no `CREATE OR REPLACE VIEW`
/// there, so each view is dropped first.
const SQLITE_REPEATABLE: Files = &[
    (
        "R__View_one.sql",
        "DROP VIEW IF EXISTS view_one;\nCREATE VIEW view_one AS SELECT 1 AS x;\n",
    ),
    (
        "R__View_two.sql",
        "DROP VIEW IF EXISTS view_two;\nCREATE VIEW view_two AS SELECT 2 AS x;\n",
    ),
];

const SQLITE_REPEATABLE2: Files = &[
    (
        "R__View_one.sql",
        "DROP VIEW IF EXISTS view_one;\nCREATE VIEW view_one AS SELECT 11 AS x;\n",
    ),
    (
        "R__View_two.sql",
        "DROP VIEW IF EXISTS view_two;\nCREATE VIEW view_two AS SELECT 22 AS x;\n",
    ),
];

fn repeatable_files(db: &Db<'_>) -> Files {
    if db.dialect() == Dialect::Sqlite {
        SQLITE_REPEATABLE
    } else {
        REPEATABLE
    }
}

fn repeatable2_files(db: &Db<'_>) -> Files {
    if db.dialect() == Dialect::Sqlite {
        SQLITE_REPEATABLE2
    } else {
        REPEATABLE2
    }
}

/// `migration/repeatable_failed`: a repeatable that fails halfway.
const REPEATABLE_FAILED: Files = &[(
    "R__Fail.sql",
    "CREATE TABLE before_the_failure (x INT);\nTHIS IS NOT VALID SQL;\n",
)];

/// `migration/repeatable_version`: a repeatable's name with a version.
const REPEATABLE_VERSION: Files = &[(
    "R1__Version.sql",
    "CREATE OR REPLACE VIEW view_version AS SELECT 1 AS x;\n",
)];

/// `migration/concurrent`: four versions, in the schema `${schema}`.
const CONCURRENT: Files = &[
    (
        "V1__First.sql",
        "CREATE TABLE ${schema}.test_user (\n  name VARCHAR(25) NOT NULL,\n  \
         PRIMARY KEY(name)\n);\n",
    ),
    (
        "V1_1__Populate_table.sql",
        "INSERT INTO ${schema}.test_user (name) VALUES ('Mr. T');\n",
    ),
    (
        "V1_2__Populate_table_again.sql",
        "INSERT INTO ${schema}.test_user (name) VALUES ('Mr. Semicolon;');\n",
    ),
    (
        "V2_0__Another_table.sql",
        "CREATE TABLE ${schema}.couple (id INT NOT NULL PRIMARY KEY);\n",
    ),
];

/// PostgreSQL's `migration/quote`: a table named `table`.
const PG_QUOTE: Files = &[(
    "V1__Quote.sql",
    "CREATE TABLE \"table\" (\n  \"name\" VARCHAR(25) NOT NULL,\n  PRIMARY KEY(\"name\")\n);\n",
)];

/// MySQL's `migration/dbsupport/mysql/sql/quote`.
const MYSQL_QUOTE: Files = &[(
    "V1__Quote.sql",
    "CREATE TABLE `table` (\n  `name` VARCHAR(25) NOT NULL,\n  PRIMARY KEY(`name`)\n);\n",
)];

fn quote_files(db: &Db<'_>) -> Files {
    if db.mysql() { MYSQL_QUOTE } else { PG_QUOTE }
}

// -- MigrationTestCase ---------------------------------------------------------------------------

/// Flyway 4.2.0's `MigrationTestCase`, run there by `PostgreSQLMigrationMediumTest`,
/// `MySQLMigrationMediumTest` and `MariaDBMigrationMediumTest`.
mod migration_test_case {
    use super::*;

    pub(super) async fn all(server: &Server) {
        migrate(server).await;
        target(server).await;
        custom_table_name(server).await;
        validate_fails(server).await;
        validate_more_applied_than_available(server).await;
        failed_migration(server).await;
        future_failed_migration(server).await;
        future_failed_migration_ignore(server).await;
        future_failed_migration_ignore_available_migrations(server).await;
        table_exists(server).await;
        column_exists(server).await;
        quote(server).await;
        check_validation_with_init_row(server).await;
        is_schema_empty(server).await;
        non_empty_schema(server).await;
        non_empty_schema_with_init(server).await;
        non_empty_schema_with_init_on_migrate(server).await;
        non_empty_schema_with_init_on_migrate_high_version(server).await;
        semicolon_within_string_literal(server).await;
        sub_dir(server).await;
        comment(server).await;
        out_of_order_multiple_rank_increase(server).await;
        repair(server).await;
        repair_checksum(server).await;
    }

    /// `MigrationTestCase.createTestTable`.
    async fn create_test_table(db: &Db<'_>) {
        db.sql("CREATE TABLE t1 (\n  name VARCHAR(25) NOT NULL,\n  PRIMARY KEY(name))")
            .await;
    }

    /// From Flyway 4.2.0 `MigrationTestCase.migrate`: the four files run; a second run runs
    /// none; each applied row's checksum is its file's (`assertChecksum`); the view sees two
    /// rows.
    async fn migrate(server: &Server) {
        let db = Db::fresh(server, "mtc_migrate").await;
        db.migrate(&[SQL]).await.unwrap();
        let info = db.info(db.at(&[SQL])).await;
        assert_eq!(current_version(&info), Some("2.0"));
        assert_eq!(db.migrate(&[SQL]).await.unwrap().migrations_executed, 0);
        // No schema creation marker: the schema was there.
        let info = db.info(db.at(&[SQL])).await;
        let applied = applied(&info);
        assert_eq!(applied.len(), 4);
        for migration in applied {
            assert_eq!(
                migration.checksum,
                checksum_of(SQL, &migration.script),
                "Wrong checksum for {}",
                migration.script
            );
        }
        assert_eq!(db.numbers("select count(*) from all_misters").await, [2]);
        db.say("MigrationTestCase.migrate");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.target`: up to 1.2; a target below the current
    /// version (1.0, which is version 1) runs nothing; then the rest.
    async fn target(server: &Server) {
        let db = Db::fresh(server, "mtc_target").await;
        let up_to = |target: &str| db.at(&[SQL]).target(target);
        up_to("1.2").migrate().await.unwrap();
        let info = db.info(up_to("1.2")).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.description.as_str()),
            (Some("1.2"), "Populate table")
        );
        up_to("1.0").migrate().await.unwrap();
        let info = db.info(up_to("1.0")).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.description.as_str()),
            (Some("1.2"), "Populate table")
        );
        up_to("latest").migrate().await.unwrap();
        assert_eq!(
            current_version(&db.info(up_to("latest")).await),
            Some("2.0")
        );
        db.say("MigrationTestCase.target");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.customTableName`: the history in
    /// `my_custom_table`, four rows.
    async fn custom_table_name(server: &Server) {
        let db = Db::fresh(server, "mtc_custom_table").await;
        db.at(&[SQL])
            .table("my_custom_table")
            .migrate()
            .await
            .unwrap();
        assert_eq!(
            db.numbers("select count(*) from my_custom_table").await,
            [4]
        );
        assert!(!db.has("flyway_schema_history").await);
        db.say("MigrationTestCase.customTableName");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.validateFails`: with the suffix `First.sql` only
    /// `V1__First.sql` is a migration (version 1, no description); with the prefix
    /// `CheckValidate` too, no file is, and validation refuses the applied row once future rows
    /// aren't ignored. 4.2.0's `ignoreFutureMigrations(false)` is 13.10.3's
    /// `ignoreMigrationPatterns` without `*:future`.
    async fn validate_fails(server: &Server) {
        let db = Db::fresh(server, "mtc_validate_fails").await;
        let first_only = || db.at(&[SQL]).sql_migration_suffixes(["First.sql"]);
        first_only().migrate().await.unwrap();
        assert_eq!(current_version(&db.info(first_only()).await), Some("1"));
        assert_eq!(
            db.history().await,
            [row(
                1,
                Some("1"),
                "",
                "SQL",
                "V1__First.sql",
                checksum_of(SQL, "V1__First.sql"),
                db.user(),
                true
            )]
        );
        let error = migration_error(
            first_only()
                .ignore_migration_patterns(Vec::<String>::new())
                .sql_migration_prefix("CheckValidate")
                .validate()
                .await,
        );
        assert_eq!(error.to_string(), validate_failed(&[not_resolved("1")]));
        db.say("MigrationTestCase.validateFails");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.validateMoreAppliedThanAvailable`: four versions
    /// applied, then validated against `migration/validate`, which has only its own version 1:
    /// refused for that file's checksum. 13.10.3, as 4.2.0, lets the three newer rows pass by
    /// default (`*:future`), and refuses them without that pattern.
    async fn validate_more_applied_than_available(server: &Server) {
        let db = Db::fresh(server, "mtc_validate_more").await;
        db.migrate(&[SQL]).await.unwrap();
        assert_eq!(current_version(&db.info(db.at(&[SQL])).await), Some("2.0"));
        let error = migration_error(db.at(&[VALIDATE]).validate().await);
        assert_eq!(
            error.to_string(),
            validate_failed(&[checksum_mismatch(
                "1",
                checksum_of(SQL, "V1__First.sql"),
                checksum_of(VALIDATE, "V1__First.sql")
            )])
        );
        // The newer rows on their own: let through by default, refused without `*:future`.
        let only_v1: Files = &[("V1__First.sql", V1_FIRST)];
        assert_eq!(
            db.at(&[only_v1]).validate().await.unwrap()[0].validate_count,
            4
        );
        let error = migration_error(
            db.at(&[only_v1])
                .ignore_migration_patterns(Vec::<String>::new())
                .validate()
                .await,
        );
        assert_eq!(
            error.to_string(),
            validate_failed(&[
                not_resolved("1.1"),
                not_resolved("1.2"),
                not_resolved("2.0")
            ])
        );
        db.say("MigrationTestCase.validateMoreAppliedThanAvailable");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.failedMigration`: version 1 "Should Fail" fails at
    /// line 21 on `THIS IS NOT VALID SQL`. PostgreSQL rolls it back (no table, no row);
    /// MySQL and MariaDB keep the table and a failed row.
    async fn failed_migration(server: &Server) {
        let db = Db::fresh(server, "mtc_failed_migration").await;
        let failing = || {
            db.at(&[FAILED])
                .placeholder("tableName", db.quote("before_the_error"))
        };
        let error = migration_error(failing().migrate().await);
        let MigrationError::Failed {
            version,
            description,
            rolled_back,
            message,
        } = &error
        else {
            panic!("{error:?}")
        };
        assert_eq!(
            (version.as_deref(), description.as_str()),
            (Some("1"), "Should Fail")
        );
        assert!(
            message.starts_with("Failed to execute script V1__Should_Fail.sql\n"),
            "{message}"
        );
        assert!(message.contains("\nLine       : 21\n"), "{message}");
        assert!(
            message.ends_with("\nStatement  : THIS IS NOT VALID SQL\n"),
            "{message}"
        );
        let supports_ddl_transactions = !db.mysql();
        assert_eq!(*rolled_back, supports_ddl_transactions);
        assert_eq!(supports_ddl_transactions, !db.has("before_the_error").await);
        let info = db.info(failing()).await;
        if supports_ddl_transactions {
            assert!(current(&info).is_none());
        } else {
            let migration = current(&info).unwrap();
            assert_eq!(
                (
                    migration.version.as_deref(),
                    migration.description.as_str(),
                    migration.state
                ),
                (Some("1"), "Should Fail", MigrationState::Failed)
            );
            assert_eq!(applied(&info).len(), 1);
        }
        db.say("MigrationTestCase.failedMigration");
    }

    /// The first run of the `futureFailed...` tests: `migration/future_failed` fails at 3.
    async fn future_failed_first_run(db: &Db<'_>) {
        let error = migration_error(
            db.at(&[FUTURE_FAILED])
                .validate_on_migrate(false)
                .migrate()
                .await,
        );
        assert!(
            matches!(&error, MigrationError::Failed { version: Some(v), .. } if v == "3"),
            "{error:?}"
        );
    }

    /// From Flyway 4.2.0 `MigrationTestCase.futureFailedMigration`: after 3 failed, the
    /// shorter `migration/sql`, with future rows not ignored: PostgreSQL rolled 3 back and
    /// carries on; MySQL and MariaDB hold a failed row for 3 and refuse. 4.2.0's
    /// `ignoreFutureMigrations(false)` is 13.10.3's `ignoreMigrationPatterns` without
    /// `*:future`.
    async fn future_failed_migration(server: &Server) {
        let db = Db::fresh(server, "mtc_future_failed").await;
        future_failed_first_run(&db).await;
        let result = db
            .at(&[SQL])
            .validate_on_migrate(false)
            .ignore_migration_patterns(Vec::<String>::new())
            .migrate()
            .await;
        if db.mysql() {
            assert_eq!(
                migration_error(result),
                MigrationError::Other(format!(
                    "Schema {} contains a failed migration to version 3 !",
                    db.schema()
                ))
            );
        } else {
            assert_eq!(result.unwrap()[0].migrations_executed, 0);
        }
        db.say("MigrationTestCase.futureFailedMigration");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.futureFailedMigrationIgnore`: the same, with a
    /// failed future row ignored (4.2.0's `ignoreFailedFutureMigration`; 13.10.3 ignores it
    /// with the default `*:future`, and warns): carries on everywhere.
    async fn future_failed_migration_ignore(server: &Server) {
        let db = Db::fresh(server, "mtc_future_failed_ignore").await;
        future_failed_first_run(&db).await;
        db.lines();
        db.at(&[SQL])
            .validate_on_migrate(false)
            .migrate()
            .await
            .unwrap();
        if db.mysql() {
            assert_line(
                &db.lines(),
                Level::WARN,
                &format!(
                    "Schema {} contains a failed future migration to version 3 !",
                    db.schema()
                ),
            );
        }
        db.say("MigrationTestCase.futureFailedMigrationIgnore");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.futureFailedMigrationIgnoreAvailableMigrations`:
    /// the failed version is no future one while its file is there: PostgreSQL runs it again
    /// and fails on its statement; MySQL and MariaDB refuse the failed row.
    async fn future_failed_migration_ignore_available_migrations(server: &Server) {
        let db = Db::fresh(server, "mtc_future_failed_available").await;
        future_failed_first_run(&db).await;
        let error = migration_error(
            db.at(&[FUTURE_FAILED])
                .validate_on_migrate(false)
                .migrate()
                .await,
        );
        if db.mysql() {
            assert!(
                error.to_string().contains("contains a failed migration"),
                "{error}"
            );
        } else {
            assert!(
                error.to_string().contains("THIS IS NOT VALID SQL"),
                "{error}"
            );
        }
        db.say("MigrationTestCase.futureFailedMigrationIgnoreAvailableMigrations");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.tableExists`: `baseline` creates the history
    /// table in the schema.
    async fn table_exists(server: &Server) {
        let db = Db::fresh(server, "mtc_table_exists").await;
        db.at(&[EMPTY]).baseline().await.unwrap();
        assert!(db.has("flyway_schema_history").await);
        db.say("MigrationTestCase.tableExists");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.columnExists`: the history table has
    /// `installed_rank`, and no `dummy`.
    async fn column_exists(server: &Server) {
        let db = Db::fresh(server, "mtc_column_exists").await;
        db.at(&[EMPTY]).baseline().await.unwrap();
        let has_column = |column: &'static str| {
            let db = &db;
            async move {
                if db.dialect() == Dialect::Sqlite {
                    return db
                        .numbers(&format!(
                            "SELECT COUNT(*) FROM pragma_table_info('flyway_schema_history') \
                             WHERE name = '{column}'"
                        ))
                        .await
                        == [1];
                }
                db.numbers(&format!(
                    "SELECT COUNT(*) FROM information_schema.columns WHERE table_schema = {} \
                     AND table_name = 'flyway_schema_history' AND column_name = '{column}'",
                    db.current_schema()
                ))
                .await
                    == [1]
            }
        };
        assert!(has_column("installed_rank").await);
        assert!(!has_column("dummy").await);
        db.say("MigrationTestCase.columnExists");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.quote`: a table named with a reserved word.
    async fn quote(server: &Server) {
        let db = Db::fresh(server, "mtc_quote").await;
        db.migrate(&[quote_files(&db)]).await.unwrap();
        assert_eq!(
            db.texts(&format!(
                "SELECT COUNT(name) FROM {}.{}",
                db.quote(db.schema_name()),
                db.quote("table")
            ))
            .await,
            ["0"]
        );
        db.say("MigrationTestCase.quote");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.checkValidationWithInitRow`: migrated to 1.1, the
    /// history dropped, a baseline at 1.1 ("initial version 1.1"), then the rest; it validates.
    async fn check_validation_with_init_row(server: &Server) {
        let db = Db::fresh(server, "mtc_init_row").await;
        db.at(&[SQL]).target("1.1").migrate().await.unwrap();
        assert_eq!(
            current_version(&db.info(db.at(&[SQL]).target("1.1")).await),
            Some("1.1")
        );
        db.sql("DROP TABLE flyway_schema_history").await;
        let baselined = || {
            db.at(&[SQL])
                .baseline_version("1.1")
                .baseline_description("initial version 1.1")
        };
        baselined().baseline().await.unwrap();
        baselined().target("latest").migrate().await.unwrap();
        assert_eq!(current_version(&db.info(baselined()).await), Some("2.0"));
        baselined().validate().await.unwrap();
        db.say("MigrationTestCase.checkValidationWithInitRow");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.isSchemaEmpty`, without its `clean`: a fresh
    /// schema is empty, so `migrate` needs no baseline; after it the schema is not empty: with
    /// the history table gone, `migrate` refuses it.
    async fn is_schema_empty(server: &Server) {
        let db = Db::fresh(server, "mtc_schema_empty").await;
        db.migrate(&[SQL]).await.unwrap();
        assert_line(
            &db.lines(),
            Level::INFO,
            &format!(
                "Current version of schema {}: << Empty Schema >>",
                db.schema()
            ),
        );
        db.sql("DROP TABLE flyway_schema_history").await;
        assert_eq!(
            migration_error(db.migrate(&[SQL]).await),
            non_empty_schema_refused(&db)
        );
        db.say("MigrationTestCase.isSchemaEmpty");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.nonEmptySchema`: a table, no history: refused.
    async fn non_empty_schema(server: &Server) {
        let db = Db::fresh(server, "mtc_non_empty").await;
        create_test_table(&db).await;
        assert_eq!(
            migration_error(db.migrate(&[SQL]).await),
            non_empty_schema_refused(&db)
        );
        db.say("MigrationTestCase.nonEmptySchema");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.nonEmptySchemaWithInit`: a baseline at 0 first,
    /// then all four run.
    async fn non_empty_schema_with_init(server: &Server) {
        let db = Db::fresh(server, "mtc_non_empty_init").await;
        create_test_table(&db).await;
        db.at(&[SQL])
            .baseline_version("0")
            .baseline()
            .await
            .unwrap();
        let result = db.at(&[SQL]).baseline_version("0").migrate().await.unwrap();
        assert_eq!(result[0].migrations_executed, 4);
        db.say("MigrationTestCase.nonEmptySchemaWithInit");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.nonEmptySchemaWithInitOnMigrate`:
    /// `baselineOnMigrate` at 0: a baseline row first, then all four.
    async fn non_empty_schema_with_init_on_migrate(server: &Server) {
        let db = Db::fresh(server, "mtc_init_on_migrate").await;
        create_test_table(&db).await;
        let flyway = || {
            db.at(&[SQL])
                .baseline_version("0")
                .baseline_on_migrate(true)
        };
        flyway().migrate().await.unwrap();
        let info = db.info(flyway()).await;
        assert_eq!(info.migrations.len(), 5);
        assert_eq!(info.migrations[0].kind, "BASELINE");
        assert_eq!(info.migrations[0].version.as_deref(), Some("0"));
        assert_eq!(current_version(&info), Some("2.0"));
        db.say("MigrationTestCase.nonEmptySchemaWithInitOnMigrate");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.nonEmptySchemaWithInitOnMigrateHighVersion`:
    /// `baselineOnMigrate` at 99: every file is below the baseline, listed first.
    async fn non_empty_schema_with_init_on_migrate_high_version(server: &Server) {
        let db = Db::fresh(server, "mtc_init_on_migrate_high").await;
        create_test_table(&db).await;
        let flyway = || {
            db.at(&[SQL])
                .baseline_on_migrate(true)
                .baseline_version("99")
        };
        flyway().migrate().await.unwrap();
        let info = db.info(flyway()).await;
        assert_eq!(info.migrations.len(), 5);
        let first = &info.migrations[0];
        assert_eq!(
            (first.kind.as_str(), first.version.as_deref(), first.state),
            ("SQL", Some("1"), MigrationState::BelowBaseline)
        );
        let now = current(&info).unwrap();
        assert_eq!(
            (now.kind.as_str(), now.version.as_deref()),
            ("BASELINE", Some("99"))
        );
        db.say("MigrationTestCase.nonEmptySchemaWithInitOnMigrateHighVersion");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.semicolonWithinStringLiteral`: a string holding a
    /// semicolon and a line break stays one statement.
    async fn semicolon_within_string_literal(server: &Server) {
        let db = Db::fresh(server, "mtc_semicolon").await;
        db.migrate(&[SEMICOLON]).await.unwrap();
        let info = db.info(db.at(&[SEMICOLON])).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.description.as_str()),
            (Some("1.1"), "Populate table")
        );
        assert_eq!(
            db.texts("select name from test_user where name like '%line'")
                .await,
            ["Mr. Semicolon+Linebreak;\nanother line"]
        );
        db.say("MigrationTestCase.semicolonWithinStringLiteral");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.subDir`: files in subfolders run.
    async fn sub_dir(server: &Server) {
        let db = Db::fresh(server, "mtc_sub_dir").await;
        assert_eq!(db.migrate(&[SUBDIR]).await.unwrap().migrations_executed, 3);
        db.say("MigrationTestCase.subDir");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.comment`: a file of comments of every kind.
    async fn comment(server: &Server) {
        let db = Db::fresh(server, "mtc_comment").await;
        assert_eq!(db.migrate(&[COMMENT]).await.unwrap().migrations_executed, 1);
        assert_eq!(
            db.texts("SELECT name FROM comment_test ORDER BY name")
                .await,
            ["-- not a comment", "/* not a comment */"]
        );
        db.say("MigrationTestCase.comment");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.outOfOrderMultipleRankIncrease`: a version below
    /// the newest, run with `outOfOrder`, is the last one listed, "Out of Order".
    async fn out_of_order_multiple_rank_increase(server: &Server) {
        let db = Db::fresh(server, "mtc_out_of_order").await;
        db.migrate(&[SQL]).await.unwrap();
        db.at(&[SQL, OUT_OF_ORDER])
            .out_of_order(true)
            .migrate()
            .await
            .unwrap();
        let info = db
            .info(db.at(&[SQL, OUT_OF_ORDER]).out_of_order(true))
            .await;
        assert_eq!(
            info.migrations.last().unwrap().state,
            MigrationState::OutOfOrder
        );
        db.say("MigrationTestCase.outOfOrderMultipleRankIncrease");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.repair`: 3 fails; PostgreSQL is left at 2.0,
    /// MySQL and MariaDB at a failed 3, which `repair` removes.
    async fn repair(server: &Server) {
        let db = Db::fresh(server, "mtc_repair").await;
        assert_eq!(db.info(db.at(&[FUTURE_FAILED])).await.migrations.len(), 4);
        assert!(db.migrate(&[FUTURE_FAILED]).await.is_err());
        let info = db.info(db.at(&[FUTURE_FAILED])).await;
        let now = current(&info).unwrap();
        if db.mysql() {
            assert_eq!(
                (now.version.as_deref(), now.state),
                (Some("3"), MigrationState::Failed)
            );
        } else {
            assert_eq!(
                (now.version.as_deref(), now.state),
                (Some("2.0"), MigrationState::Success)
            );
        }
        db.at(&[FUTURE_FAILED]).repair().await.unwrap();
        let info = db.info(db.at(&[FUTURE_FAILED])).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.state),
            (Some("2.0"), MigrationState::Success)
        );
        db.say("MigrationTestCase.repair");
    }

    /// From Flyway 4.2.0 `MigrationTestCase.repairChecksum`: version 1 of the quote location
    /// applied, then `repair` with the comment location's version 1 writes that file's
    /// checksum.
    async fn repair_checksum(server: &Server) {
        let db = Db::fresh(server, "mtc_repair_checksum").await;
        let quote = quote_files(&db);
        let comment_checksum = pending(&db.info(db.at(&[COMMENT])).await)[0].checksum;
        let quote_checksum = pending(&db.info(db.at(&[quote])).await)[0].checksum;
        assert_ne!(comment_checksum, quote_checksum);
        db.migrate(&[quote]).await.unwrap();
        assert_eq!(
            applied(&db.info(db.at(&[quote])).await)[0].checksum,
            quote_checksum
        );
        db.at(&[COMMENT]).repair().await.unwrap();
        assert_eq!(
            applied(&db.info(db.at(&[COMMENT])).await)[0].checksum,
            comment_checksum
        );
        db.say("MigrationTestCase.repairChecksum");
    }
}

// -- FlywayMediumTest ----------------------------------------------------------------------------

/// Flyway 4.2.0's `FlywayMediumTest`, on H2 there, on each database here; its schema `new1`
/// (a fresh schema for a test) is a fresh database here.
mod flyway_medium_test {
    use super::*;

    pub(super) async fn all(server: &Server) {
        info(server).await;
        no_description(server).await;
        repair_first(server).await;
        repair_description(server).await;
        info_baseline(server).await;
        baseline_again_with_same_version(server).await;
        baseline_again_with_different_version(server).await;
        baseline_after_init(server).await;
        baseline_on_migrate(server).await;
        baseline_repair(server).await;
        baseline_on_migrate_check(server).await;
        baseline_on_migrate_skip_failed(server).await;
        out_of_order(server).await;
        out_of_order_in_order(server).await;
        repeatable(server).await;
        repeatable_failed(server).await;
        repeatable_only(server).await;
        repeatable_version(server).await;
        current_empty(server).await;
        empty_locations(server).await;
        no_placeholder_replacement(server).await;
        missing_migrations(server).await;
        missing_migrations_not_allowed(server).await;
        future_migrations(server).await;
        future_migrations_not_allowed(server).await;
        validate_applied(server).await;
        installed_by(server).await;
        validate_missing(server).await;
        placeholder_disabled(server).await;
        no_locations(server).await;
        invalid_locations(server).await;
        validate_out_of_order(server).await;
        validate_empty(server).await;
        validate_not_applied(server).await;
        validate_with_pending_without_target(server).await;
        validate_with_pending_with_target(server).await;
        migrate_with_target_current(server).await;
        failed(server).await;
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.info`: what `info` counts as all and pending, with
    /// a target and without; the current migration's checksum (4.2.0's -133051733 was its own
    /// file's; here, this file's CRC-32) and state.
    async fn info(server: &Server) {
        let db = Db::fresh(server, "fmt_info").await;
        let counts = |info: &InfoResult| (info.migrations.len(), pending(info).len());
        let info = db.info(db.at(&[SQL])).await;
        assert_eq!(counts(&info), (4, 4));
        let up_to = || db.at(&[SQL]).target("1.1");
        let info = db.info(up_to()).await;
        assert_eq!(counts(&info), (4, 2));
        assert_eq!(info.migrations[2].state, MigrationState::AboveTarget);
        assert_eq!(info.migrations[3].state, MigrationState::AboveTarget);
        up_to().migrate().await.unwrap();
        let info = db.info(up_to()).await;
        let now = current(&info).unwrap();
        assert_eq!(now.checksum, checksum_of(SQL, "V1_1__View.sql"));
        assert_eq!(
            (now.version.as_deref(), now.state),
            (Some("1.1"), MigrationState::Success)
        );
        assert_eq!(counts(&info), (4, 0));
        let latest = || db.at(&[SQL]).target("latest");
        assert_eq!(counts(&db.info(latest()).await), (4, 2));
        latest().migrate().await.unwrap();
        let info = db.info(latest()).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.state),
            (Some("2.0"), MigrationState::Success)
        );
        assert_eq!(counts(&info), (4, 0));
        db.say("FlywayMediumTest.info");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.noDescription`: with the separator `.sql` and no
    /// suffix, `V1.sql` and `V1_1.sql` are versions 1 and 1.1 without a description.
    async fn no_description(server: &Server) {
        let db = Db::fresh(server, "fmt_no_description").await;
        let flyway = || {
            db.at(&[NO_DESCRIPTION])
                .sql_migration_separator(".sql")
                .sql_migration_suffixes([""])
        };
        flyway().migrate().await.unwrap();
        let info = db.info(flyway()).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.description.as_str(), now.state),
            (Some("1.1"), "", MigrationState::Success)
        );
        db.say("FlywayMediumTest.noDescription");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.repairFirst`: a failed version 1, repaired away.
    /// On H2 (4.2.0) and on MySQL and MariaDB the failure leaves a failed row; 13.10.3 on
    /// PostgreSQL rolls it back and leaves none, so there is nothing to repair.
    async fn repair_first(server: &Server) {
        let db = Db::fresh(server, "fmt_repair_first").await;
        let flyway = || db.at(&[FAILED]).placeholder("tableName", "aaa");
        assert_eq!(db.info(flyway()).await.migrations.len(), 1);
        assert!(flyway().migrate().await.is_err());
        let info = db.info(flyway()).await;
        if db.mysql() {
            let now = current(&info).unwrap();
            assert_eq!(
                (now.version.as_deref(), now.state),
                (Some("1"), MigrationState::Failed)
            );
        } else {
            assert!(current(&info).is_none());
        }
        flyway().repair().await.unwrap();
        assert!(current(&db.info(flyway()).await).is_none());
        db.say("FlywayMediumTest.repairFirst");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.repairDescription`: version 1 swapped for a file
    /// with another description and checksum: `validate` refuses (13.10.3 names the first
    /// mismatch it finds, the checksum), `repair` takes the new file, and nothing is left to
    /// run.
    async fn repair_description(server: &Server) {
        let db = Db::fresh(server, "fmt_repair_description").await;
        let quote = quote_files(&db);
        assert_eq!(db.migrate(&[quote]).await.unwrap().migrations_executed, 1);
        let error = migration_error(db.at(&[PLACEHOLDER]).validate().await);
        assert_eq!(
            error.to_string(),
            validate_failed(&[checksum_mismatch(
                "1",
                checksum_of(quote, "V1__Quote.sql"),
                checksum_of(PLACEHOLDER, "V1__Placeholders.sql")
            )])
        );
        db.at(&[PLACEHOLDER]).repair().await.unwrap();
        assert_eq!(
            db.migrate(&[PLACEHOLDER])
                .await
                .unwrap()
                .migrations_executed,
            0
        );
        let history = db.history().await;
        assert_eq!(
            (history[0].description.as_str(), history[0].checksum),
            (
                "Placeholders",
                checksum_of(PLACEHOLDER, "V1__Placeholders.sql")
            )
        );
        db.say("FlywayMediumTest.repairDescription");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.infoBaseline`: after `baseline`, with nothing to
    /// read, `info` has the baseline row alone, the current one. 4.2.0 set no locations at all;
    /// here an empty folder, since ekbatan-rs refuses no locations (see `noLocations`).
    async fn info_baseline(server: &Server) {
        let db = Db::fresh(server, "fmt_info_baseline").await;
        db.at(&[EMPTY]).baseline().await.unwrap();
        let info = db.info(db.at(&[EMPTY])).await;
        assert_eq!(info.migrations.len(), 1);
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.state),
            (Some("1"), MigrationState::Baseline)
        );
        db.say("FlywayMediumTest.infoBaseline");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.baselineAgainWithSameVersion`: `baseline` twice
    /// at 0.5: one row.
    async fn baseline_again_with_same_version(server: &Server) {
        let db = Db::fresh(server, "fmt_baseline_same").await;
        let flyway = || db.at(&[SQL]).baseline_version("0.5");
        flyway().baseline().await.unwrap();
        flyway().baseline().await.unwrap();
        let info = db.info(flyway()).await;
        assert_eq!(applied(&info).len(), 1);
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.kind.as_str(), now.state),
            (Some("0.5"), "BASELINE", MigrationState::Baseline)
        );
        db.say("FlywayMediumTest.baselineAgainWithSameVersion");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.baselineAgainWithDifferentVersion`: a second
    /// baseline at another version is refused.
    async fn baseline_again_with_different_version(server: &Server) {
        let db = Db::fresh(server, "fmt_baseline_different").await;
        db.at(&[EMPTY]).baseline().await.unwrap();
        let error = migration_error(db.at(&[EMPTY]).baseline_version("2").baseline().await);
        assert_eq!(
            error,
            MigrationError::Other(format!(
                "Unable to baseline schema history table {} with (2,<< Flyway Baseline >>) as it \
                 has already been baselined with (1,<< Flyway Baseline >>)\nNeed to reset your \
                 baseline? Learn more: {REBASELINING_LINK}",
                db.table()
            ))
        );
        db.say("FlywayMediumTest.baselineAgainWithDifferentVersion");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.baselineAfterInit`: the baseline row rewritten to
    /// the type it has (4.2.0's leftover from renaming `INIT` to `BASELINE`), then `baseline`
    /// again: still version 1, `BASELINE`.
    async fn baseline_after_init(server: &Server) {
        let db = Db::fresh(server, "fmt_baseline_after_init").await;
        db.at(&[VALIDATE]).baseline().await.unwrap();
        db.sql("UPDATE flyway_schema_history SET type='BASELINE' WHERE type='BASELINE'")
            .await;
        let check = || async {
            let info = db.info(db.at(&[VALIDATE])).await;
            let now = current(&info).unwrap();
            assert_eq!(
                (now.version.as_deref(), now.kind.as_str()),
                (Some("1"), "BASELINE")
            );
        };
        check().await;
        db.at(&[VALIDATE]).baseline().await.unwrap();
        check().await;
        db.say("FlywayMediumTest.baselineAfterInit");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.baselineOnMigrate`: migrated to 2.0; then, with
    /// another history table, `baselineOnMigrate` at 3 finds a non-empty schema and records a
    /// baseline, which is the current version.
    async fn baseline_on_migrate(server: &Server) {
        let db = Db::fresh(server, "fmt_baseline_on_migrate").await;
        let flyway = || db.at(&[SQL]).baseline_version("3");
        flyway().migrate().await.unwrap();
        let info = db.info(flyway()).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.kind.as_str()),
            (Some("2.0"), "SQL")
        );
        let other = || flyway().table("other_metadata").baseline_on_migrate(true);
        other().migrate().await.unwrap();
        let info = db.info(other()).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.kind.as_str()),
            (Some("3"), "BASELINE")
        );
        db.say("FlywayMediumTest.baselineOnMigrate");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.baselineRepair`: a baseline at 2 survives `repair`
    /// and `migrate`: 1, 1.1 and 1.2 are below it, 2.0 is it (13.10.3: "Ignored (Baseline)",
    /// listed before the baseline row: `MigrationInfoImpl.compareTo` puts `BASELINE_IGNORED`
    /// before applied rows).
    async fn baseline_repair(server: &Server) {
        let db = Db::fresh(server, "fmt_baseline_repair").await;
        let flyway = || db.at(&[SQL]).baseline_version("2");
        let check = || async {
            let info = db.info(flyway()).await;
            let now = current(&info).unwrap();
            assert_eq!(
                (now.version.as_deref(), now.kind.as_str()),
                (Some("2"), "BASELINE")
            );
            info
        };
        flyway().baseline().await.unwrap();
        check().await;
        flyway().repair().await.unwrap();
        check().await;
        assert_eq!(flyway().migrate().await.unwrap()[0].migrations_executed, 0);
        let info = check().await;
        assert_eq!(
            states(&info),
            [
                MigrationState::BelowBaseline,
                MigrationState::BelowBaseline,
                MigrationState::BelowBaseline,
                MigrationState::BaselineIgnored,
                MigrationState::Baseline,
            ]
        );
        db.say("FlywayMediumTest.baselineRepair");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.baselineOnMigrateCheck`: `baselineOnMigrate` on an
    /// empty schema records no baseline; all four run.
    async fn baseline_on_migrate_check(server: &Server) {
        let db = Db::fresh(server, "fmt_baseline_check").await;
        let flyway = || {
            db.at(&[SQL])
                .baseline_version("3")
                .baseline_on_migrate(true)
        };
        flyway().migrate().await.unwrap();
        let info = db.info(flyway()).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.kind.as_str()),
            (Some("2.0"), "SQL")
        );
        db.say("FlywayMediumTest.baselineOnMigrateCheck");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.baselineOnMigrateSkipFailed`: with another history
    /// table, `baselineOnMigrate` at 3 skips the failing version 1 (below the baseline; never
    /// run, so its placeholder needs no value).
    async fn baseline_on_migrate_skip_failed(server: &Server) {
        let db = Db::fresh(server, "fmt_baseline_skip_failed").await;
        let flyway = || db.at(&[SQL]).baseline_version("3");
        flyway().migrate().await.unwrap();
        let info = db.info(flyway()).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.kind.as_str()),
            (Some("2.0"), "SQL")
        );
        let failing = || {
            db.at(&[FAILED])
                .baseline_version("3")
                .table("other_metadata")
                .baseline_on_migrate(true)
        };
        failing().migrate().await.unwrap();
        let info = db.info(failing()).await;
        let now = current(&info).unwrap();
        assert_eq!(
            (now.version.as_deref(), now.kind.as_str()),
            (Some("3"), "BASELINE")
        );
        db.say("FlywayMediumTest.baselineOnMigrateSkipFailed");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.outOfOrder` (its `clean` of a fresh database left
    /// out): up to 1.2, then 2.0; a new 1.1.1 is ignored, run only with `outOfOrder`, and
    /// listed last as "Out of Order". 4.2.0 listed the ignored 1.1.1 third, between the
    /// applied versions; 13.10.3 lists it after them (`MigrationInfoImpl.compareTo`: installed
    /// before not installed, with no exception for `IGNORED` any more).
    async fn out_of_order(server: &Server) {
        let db = Db::fresh(server, "fmt_out_of_order").await;
        let up_to = || db.at(&[SQL]).target("1.2");
        let info = db.info(up_to()).await;
        assert_eq!((info.migrations.len(), pending(&info).len()), (4, 3));
        assert_eq!(up_to().migrate().await.unwrap()[0].migrations_executed, 3);
        let info = db.info(up_to()).await;
        assert_eq!(current_version(&info), Some("1.2"));
        assert_eq!(pending(&info).len(), 0);
        assert_eq!(db.migrate(&[SQL]).await.unwrap().migrations_executed, 1);
        assert_eq!(current_version(&db.info(db.at(&[SQL])).await), Some("2.0"));
        let both = || db.at(&[SQL, OUT_OF_ORDER]);
        let info = db.info(both()).await;
        assert_eq!(info.migrations.len(), 5);
        assert_eq!(info.migrations[4].state, MigrationState::Ignored);
        assert_eq!(
            both().validate_on_migrate(false).migrate().await.unwrap()[0].migrations_executed,
            0
        );
        let info = db.info(both().out_of_order(true)).await;
        assert_eq!(info.migrations[4].state, MigrationState::Pending);
        assert_eq!(
            both().out_of_order(true).migrate().await.unwrap()[0].migrations_executed,
            1
        );
        let info = db.info(both().out_of_order(true)).await;
        assert_eq!(current_version(&info), Some("2.0"));
        assert_eq!(info.migrations[3].state, MigrationState::Success);
        assert_eq!(info.migrations[4].state, MigrationState::OutOfOrder);
        db.say("FlywayMediumTest.outOfOrder");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.outOfOrderInOrder`: run in order, every row is
    /// "Success", in rising versions up to 2.0.
    async fn out_of_order_in_order(server: &Server) {
        let db = Db::fresh(server, "fmt_in_order").await;
        db.migrate(&[SQL]).await.unwrap();
        let info = db.info(db.at(&[SQL])).await;
        let mut highest: Option<&str> = None;
        for migration in applied(&info) {
            assert_eq!(migration.state, MigrationState::Success);
            let version = migration.version.as_deref().unwrap();
            if let Some(before) = highest {
                assert_eq!(compare_versions(version, before), Order::Greater);
            }
            highest = Some(version);
        }
        assert_eq!(highest, Some("2.0"));
        db.say("FlywayMediumTest.outOfOrderInOrder");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.repeatable`: repeatables run with a target (it
    /// holds versions back only); changed, they are outdated and run again, superseding the
    /// earlier runs; changed back, again.
    async fn repeatable(server: &Server) {
        use MigrationState::{AboveTarget, Outdated, Pending, Success, Superseded};
        let db = Db::fresh(server, "fmt_repeatable").await;
        let versioned = |info: &InfoResult| -> Vec<bool> {
            info.migrations
                .iter()
                .map(|m| m.version.is_some())
                .collect()
        };
        let up_to = || db.at(&[SQL, repeatable_files(&db)]).target("1.1");
        assert_eq!(up_to().migrate().await.unwrap()[0].migrations_executed, 4);
        let info = db.info(up_to()).await;
        assert_eq!(pending(&info).len(), 0);
        assert_eq!(
            states(&info),
            [Success, Success, Success, Success, AboveTarget, AboveTarget]
        );

        let changed = || db.at(&[SQL, repeatable2_files(&db)]);
        let info = db.info(changed()).await;
        assert_eq!(
            states(&info),
            [
                Success, Success, Outdated, Outdated, Pending, Pending, Pending, Pending
            ]
        );
        assert_eq!(
            versioned(&info),
            [true, true, false, false, true, true, false, false]
        );
        assert_eq!(pending(&info).len(), 4);
        assert_eq!(changed().migrate().await.unwrap()[0].migrations_executed, 4);
        let info = db.info(changed()).await;
        assert_eq!(pending(&info).len(), 0);
        assert_eq!(
            states(&info),
            [
                Success, Success, Superseded, Superseded, Success, Success, Success, Success
            ]
        );
        assert_eq!(
            versioned(&info),
            [true, true, false, false, true, true, false, false]
        );
        assert_eq!(changed().migrate().await.unwrap()[0].migrations_executed, 0);

        // Back to the first repeatables, which run again.
        let back = || db.at(&[SQL, repeatable_files(&db)]);
        let info = db.info(back()).await;
        assert_eq!(
            states(&info),
            [
                Success, Success, Superseded, Superseded, Success, Success, Outdated, Outdated,
                Pending, Pending
            ]
        );
        assert_eq!(back().migrate().await.unwrap()[0].migrations_executed, 2);
        let info = db.info(back()).await;
        assert_eq!(pending(&info).len(), 0);
        assert_eq!(
            states(&info),
            [
                Success, Success, Superseded, Superseded, Success, Success, Superseded, Superseded,
                Success, Success
            ]
        );
        assert_eq!(
            versioned(&info),
            [
                true, true, false, false, true, true, false, false, false, false
            ]
        );
        db.say("FlywayMediumTest.repeatable");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.repeatableFailed`: a failing repeatable. Where its
    /// failed row stays (H2 in 4.2.0; MySQL and MariaDB), `validate` and the next `migrate`
    /// refuse a "failed repeatable migration"; 13.10.3 on PostgreSQL rolls it back and leaves
    /// no row: `validate` finds it pending, and without it the next `migrate` runs.
    async fn repeatable_failed(server: &Server) {
        let db = Db::fresh(server, "fmt_repeatable_failed").await;
        assert!(db.migrate(&[REPEATABLE_FAILED]).await.is_err());
        let info = db.info(db.at(&[REPEATABLE_FAILED])).await;
        let error = migration_error(db.at(&[REPEATABLE_FAILED]).validate().await);
        if db.mysql() {
            assert_eq!(current(&info).unwrap().state, MigrationState::Failed);
            assert!(
                error.to_string().contains("failed repeatable migration"),
                "{error}"
            );
            let error = migration_error(db.migrate(&[repeatable_files(&db)]).await);
            assert!(
                error.to_string().contains("failed repeatable migration"),
                "{error}"
            );
        } else {
            assert!(current(&info).is_none());
            assert_eq!(
                error.to_string(),
                validate_failed(&["Detected resolved repeatable migration not applied to \
                                   database: Fail.\nTo fix this error, either run migrate, or \
                                   set 'ignore_migration_patterns' to '*:pending'."
                    .to_owned()])
            );
            assert_eq!(
                db.migrate(&[repeatable_files(&db)])
                    .await
                    .unwrap()
                    .migrations_executed,
                2
            );
        }
        db.say("FlywayMediumTest.repeatableFailed");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.repeatableOnly`: two repeatables, no versions.
    async fn repeatable_only(server: &Server) {
        let db = Db::fresh(server, "fmt_repeatable_only").await;
        assert_eq!(
            db.migrate(&[repeatable_files(&db)])
                .await
                .unwrap()
                .migrations_executed,
            2
        );
        db.say("FlywayMediumTest.repeatableOnly");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.repeatableVersion`: `R1__Version.sql` is no
    /// migration. 4.2.0 refused it; 13.10.3 skips it with two INFO lines, and refuses it only
    /// with `validateMigrationNaming`.
    async fn repeatable_version(server: &Server) {
        let db = Db::fresh(server, "fmt_repeatable_version").await;
        assert_eq!(
            db.migrate(&[REPEATABLE_VERSION])
                .await
                .unwrap()
                .migrations_executed,
            0
        );
        assert_line(
            &db.lines(),
            Level::INFO,
            "1 SQL migrations were detected but not run because they did not follow the \
             filename convention.",
        );
        let error = migration_error(
            db.at(&[REPEATABLE_VERSION])
                .validate_migration_naming(true)
                .migrate()
                .await,
        );
        assert_eq!(
            error,
            MigrationError::Other(
                "Invalid SQL filenames found:\r\nInvalid repeatable migration / callback name \
                 format: R1__Version.sql (It cannot contain a version and should look like \
                 this: R__Version.sql)"
                    .to_owned()
            )
        );
        db.say("FlywayMediumTest.repeatableVersion");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.currentEmpty`: target `current` on an empty
    /// database runs nothing.
    async fn current_empty(server: &Server) {
        let db = Db::fresh(server, "fmt_current_empty").await;
        let result = db.at(&[SQL]).target("current").migrate().await.unwrap();
        assert_eq!(result[0].migrations_executed, 0);
        db.say("FlywayMediumTest.currentEmpty");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.emptyLocations`: an empty folder, twice; the
    /// second run finds the history table the first one created.
    async fn empty_locations(server: &Server) {
        let db = Db::fresh(server, "fmt_empty_locations").await;
        assert_eq!(db.migrate(&[EMPTY]).await.unwrap().migrations_executed, 0);
        assert_eq!(db.migrate(&[EMPTY]).await.unwrap().migrations_executed, 0);
        db.say("FlywayMediumTest.emptyLocations");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.noPlaceholderReplacement`.
    async fn no_placeholder_replacement(server: &Server) {
        let db = Db::fresh(server, "fmt_no_placeholders").await;
        let result = db
            .at(&[SQL])
            .placeholder_replacement(false)
            .migrate()
            .await
            .unwrap();
        assert_eq!(result[0].migrations_executed, 4);
        db.say("FlywayMediumTest.noPlaceholderReplacement");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.missingMigrations`: 1.1's file gone, and missing
    /// rows allowed (4.2.0's `ignoreMissingMigrations`, 13.10.3's `*:missing`): it is
    /// "Missing".
    async fn missing_migrations(server: &Server) {
        let db = Db::fresh(server, "fmt_missing").await;
        db.migrate(&[SQL]).await.unwrap();
        let flyway = || db.at(&[MISSING]).ignore_migration_patterns(["*:missing"]);
        flyway().migrate().await.unwrap();
        assert_eq!(
            applied(&db.info(flyway()).await)[1].state,
            MigrationState::MissingSuccess
        );
        db.say("FlywayMediumTest.missingMigrations");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.missingMigrationsNotAllowed`: 1.1's file gone:
    /// refused.
    async fn missing_migrations_not_allowed(server: &Server) {
        let db = Db::fresh(server, "fmt_missing_refused").await;
        db.migrate(&[SQL]).await.unwrap();
        let error = migration_error(db.migrate(&[MISSING]).await);
        assert_eq!(error.to_string(), validate_failed(&[not_resolved("1.1")]));
        db.say("FlywayMediumTest.missingMigrationsNotAllowed");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.futureMigrations`: no files at all: every row is
    /// "Future", let through by default; 13.10.3 logs that no file was found.
    async fn future_migrations(server: &Server) {
        let db = Db::fresh(server, "fmt_future").await;
        db.migrate(&[SQL]).await.unwrap();
        db.lines();
        db.at(&[EMPTY])
            .validate_on_migrate(true)
            .migrate()
            .await
            .unwrap();
        assert_line(
            &db.lines(),
            Level::ERROR,
            &format!(
                "Schema {} has version 2.0, but no migration could be resolved in the \
                 configured locations !",
                db.schema()
            ),
        );
        assert_eq!(
            applied(&db.info(db.at(&[EMPTY])).await)[0].state,
            MigrationState::FutureSuccess
        );
        db.say("FlywayMediumTest.futureMigrations");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.futureMigrationsNotAllowed`: the same, without
    /// `*:future` (4.2.0's `ignoreFutureMigrations(false)`): refused, row by row.
    async fn future_migrations_not_allowed(server: &Server) {
        let db = Db::fresh(server, "fmt_future_refused").await;
        db.migrate(&[SQL]).await.unwrap();
        let error = migration_error(
            db.at(&[EMPTY])
                .ignore_migration_patterns(Vec::<String>::new())
                .migrate()
                .await,
        );
        assert_eq!(
            error.to_string(),
            validate_failed(&[
                not_resolved("1"),
                not_resolved("1.1"),
                not_resolved("1.2"),
                not_resolved("2.0")
            ])
        );
        db.say("FlywayMediumTest.futureMigrationsNotAllowed");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.validateApplied`.
    async fn validate_applied(server: &Server) {
        let db = Db::fresh(server, "fmt_validate_applied").await;
        db.migrate(&[SQL]).await.unwrap();
        assert_eq!(db.at(&[SQL]).validate().await.unwrap()[0].validate_count, 4);
        db.say("FlywayMediumTest.validateApplied");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.installedBy`: `installedBy` for one run only; the
    /// others are the database user's (4.2.0's H2 `SA`).
    async fn installed_by(server: &Server) {
        let db = Db::fresh(server, "fmt_installed_by").await;
        db.at(&[SQL]).target("1").migrate().await.unwrap();
        db.at(&[SQL])
            .target("1.1")
            .installed_by("abc")
            .migrate()
            .await
            .unwrap();
        db.at(&[SQL]).migrate().await.unwrap();
        let info = db.info(db.at(&[SQL])).await;
        let by: Vec<Option<&str>> = applied(&info)
            .iter()
            .map(|m| m.installed_by.as_deref())
            .collect();
        let user = Some(db.user());
        assert_eq!(by, [user, Some("abc"), user, user]);
        db.say("FlywayMediumTest.installedBy");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.validateMissing`: 1.1.1 applied, then its
    /// location dropped: refused.
    async fn validate_missing(server: &Server) {
        let db = Db::fresh(server, "fmt_validate_missing").await;
        db.migrate(&[SQL, OUT_OF_ORDER]).await.unwrap();
        let error = migration_error(db.migrate(&[SQL]).await);
        assert_eq!(error.to_string(), validate_failed(&[not_resolved("1.1.1")]));
        db.say("FlywayMediumTest.validateMissing");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.placeholderDisabled`: with replacement off, the
    /// placeholder is sent as written.
    async fn placeholder_disabled(server: &Server) {
        let db = Db::fresh(server, "fmt_placeholder_disabled").await;
        db.at(&[PLACEHOLDER])
            .placeholder_replacement(false)
            .migrate()
            .await
            .unwrap();
        assert_eq!(
            db.texts("SELECT name FROM placeholder_test").await,
            ["${tableName}"]
        );
        db.say("FlywayMediumTest.placeholderDisabled");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.noLocations`: no location at all is no error. Flyway
    /// 13.10.3 then finds nothing to run; Java's `FlywayMigrator`, which `Migrator` follows,
    /// reads its default location instead (`normalizeLocations`): here the working directory's
    /// `migrations` folder, as with no `locations` call. wallet-example's holds a folder per
    /// database, so both read the same files, the three databases' together.
    async fn no_locations(server: &Server) {
        let db = Db::fresh(server, "fmt_no_locations").await;
        let shown = |result: Result<Vec<InfoResult>, Error>| match result {
            Ok(results) => format!("{:?}", results[0].migrations),
            Err(error) => error.to_string(),
        };
        let none = Migrator::builder()
            .with_target(db.target())
            .locations(Vec::<PathBuf>::new())
            .info()
            .await;
        let default = Migrator::builder().with_target(db.target()).info().await;
        let (none, default) = (shown(none), shown(default));
        assert_eq!(none, default);
        assert!(none.contains("eventlog"), "{none}");
        db.say("FlywayMediumTest.noLocations");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.invalidLocations`: two folders that don't exist are
    /// skipped (13.10.3: an ERROR line each) and nothing fails.
    async fn invalid_locations(server: &Server) {
        let db = Db::fresh(server, "fmt_invalid_locations").await;
        let result = Migrator::builder()
            .with_target(db.target())
            .locations(["abcd", "efgh"])
            .migrate()
            .await
            .unwrap();
        assert_eq!(result[0].migrations_executed, 0);
        let lines = db.lines();
        let cwd = std::env::current_dir().unwrap();
        for missing in ["abcd", "efgh"] {
            assert_line(
                &lines,
                Level::ERROR,
                &format!(
                    "Skipping filesystem location: {missing} (not found) Resolved to '{}'. If \
                     this is not where your migrations are, check that your working directory \
                     is set correctly (working directory: '{}').",
                    cwd.join(missing).display(),
                    cwd.display()
                ),
            );
        }
        db.say("FlywayMediumTest.invalidLocations");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.validateOutOfOrder`: a new 1.1.1 is "not applied"
    /// to `validate`, with `outOfOrder` or without (13.10.3's words differ: ignored, then
    /// pending); once run, it validates.
    async fn validate_out_of_order(server: &Server) {
        let db = Db::fresh(server, "fmt_validate_out_of_order").await;
        db.migrate(&[SQL]).await.unwrap();
        db.at(&[SQL]).validate().await.unwrap();
        let error = migration_error(db.at(&[SQL, OUT_OF_ORDER]).validate().await);
        assert_eq!(
            error.to_string(),
            validate_failed(&["Detected resolved migration not applied to database: \
                               1.1.1.\nTo ignore this migration, set \
                               'ignore_migration_patterns' to '*:ignored'. To allow executing \
                               this migration, set 'out_of_order' to true."
                .to_owned()])
        );
        let error = migration_error(
            db.at(&[SQL, OUT_OF_ORDER])
                .out_of_order(true)
                .validate()
                .await,
        );
        assert_eq!(
            error.to_string(),
            validate_failed(&[pending_problem("1.1.1")])
        );
        db.at(&[SQL, OUT_OF_ORDER])
            .out_of_order(true)
            .migrate()
            .await
            .unwrap();
        db.at(&[SQL, OUT_OF_ORDER])
            .out_of_order(true)
            .validate()
            .await
            .unwrap();
        db.say("FlywayMediumTest.validateOutOfOrder");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.validateEmpty`: nothing to validate is no error;
    /// 13.10.3 warns.
    async fn validate_empty(server: &Server) {
        let db = Db::fresh(server, "fmt_validate_empty").await;
        let result = db.at(&[EMPTY]).validate().await.unwrap();
        assert_eq!(result[0].validate_count, 0);
        assert_line(
            &db.lines(),
            Level::WARN,
            "No migrations found. Are your locations set up correctly?",
        );
        db.say("FlywayMediumTest.validateEmpty");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.validateNotApplied`: `validate` refuses files not
    /// run yet.
    async fn validate_not_applied(server: &Server) {
        let db = Db::fresh(server, "fmt_validate_not_applied").await;
        let error = migration_error(db.at(&[SQL]).validate().await);
        assert_eq!(
            error.to_string(),
            validate_failed(&[
                pending_problem("1"),
                pending_problem("1.1"),
                pending_problem("1.2"),
                pending_problem("2.0")
            ])
        );
        db.say("FlywayMediumTest.validateNotApplied");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.validateWithPendingWithoutTarget`: migrated to
    /// 1.2, `validate` refuses the pending 2.0.
    async fn validate_with_pending_without_target(server: &Server) {
        let db = Db::fresh(server, "fmt_validate_pending").await;
        db.at(&[SQL]).target("1.2").migrate().await.unwrap();
        let error = migration_error(db.at(&[SQL]).validate().await);
        assert_eq!(
            error.to_string(),
            validate_failed(&[pending_problem("2.0")])
        );
        db.say("FlywayMediumTest.validateWithPendingWithoutTarget");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.validateWithPendingWithTarget`: the same with
    /// target `current`: 2.0 is above it, and it validates.
    async fn validate_with_pending_with_target(server: &Server) {
        let db = Db::fresh(server, "fmt_validate_current").await;
        db.at(&[SQL]).target("1.2").migrate().await.unwrap();
        db.at(&[SQL]).target("current").validate().await.unwrap();
        db.say("FlywayMediumTest.validateWithPendingWithTarget");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.migrateWithTargetCurrent`: migrated to 1.2, then
    /// target `current` runs nothing; 2.0 stays above the target.
    async fn migrate_with_target_current(server: &Server) {
        let db = Db::fresh(server, "fmt_target_current").await;
        let check = |info: InfoResult| {
            assert_eq!(info.migrations.len(), 4);
            assert_eq!(applied(&info).len(), 3);
            assert_eq!(pending(&info).len(), 0);
            assert_eq!(info.migrations[3].state, MigrationState::AboveTarget);
        };
        db.at(&[SQL]).target("1.2").migrate().await.unwrap();
        check(db.info(db.at(&[SQL]).target("1.2")).await);
        let result = db.at(&[SQL]).target("current").migrate().await.unwrap();
        assert_eq!(result[0].migrations_executed, 0);
        check(db.info(db.at(&[SQL]).target("current")).await);
        db.say("FlywayMediumTest.migrateWithTargetCurrent");
    }

    /// From Flyway 4.2.0 `FlywayMediumTest.failed`: `migration/failed` with no value for its
    /// placeholder fails (4.2.0 printed the log); 13.10.3's words: "No value provided for
    /// placeholder: ${tableName}.  Check your configuration!".
    async fn failed(server: &Server) {
        let db = Db::fresh(server, "fmt_failed").await;
        let error = migration_error(db.migrate(&[FAILED]).await);
        assert!(
            error.to_string().contains(
                "No value provided for placeholder: ${tableName}.  Check your configuration!"
            ),
            "{error:?}"
        );
        db.say("FlywayMediumTest.failed");
    }
}

// -- DbBaselineTest ------------------------------------------------------------------------------

/// Flyway 4.2.0's `DbBaselineTest`: `DbBaseline` against a mocked history table there, a real
/// one here; its callbacks are left out (ledger S31).
mod db_baseline_test {
    use super::*;

    const TEST_BASELINE_VERSION: &str = "2.0.0";
    const TEST_BASELINE_DESCRIPTION: &str = "test baseline";

    pub(super) async fn all(server: &Server) {
        new_baseline(server).await;
        new_baseline_with_migrations(server).await;
        same_baseline_marker_present_without_migrations(server).await;
        same_baseline_marker_present_with_migrations(server).await;
        different_baseline_marker_version_present(server).await;
        different_baseline_marker_description_present(server).await;
        schema_marker_present_and_baseline_version_zero(server).await;
    }

    fn baseline(db: &Db<'_>, version: &str, description: &str) -> MigratorBuilder {
        db.at(&[EMPTY])
            .baseline_version(version)
            .baseline_description(description)
    }

    fn test_baseline(db: &Db<'_>) -> MigratorBuilder {
        baseline(db, TEST_BASELINE_VERSION, TEST_BASELINE_DESCRIPTION)
    }

    fn marker(db: &Db<'_>, version: &str, description: &str) -> Row {
        row(
            1,
            Some(version),
            description,
            "BASELINE",
            description,
            None,
            db.user(),
            true,
        )
    }

    /// From Flyway 4.2.0 `DbBaselineTest.newBaseline`: no marker yet: one is written, with
    /// the version and description given.
    async fn new_baseline(server: &Server) {
        let db = Db::fresh(server, "dbb_new").await;
        let result = test_baseline(&db).baseline().await.unwrap();
        assert!(result[0].successfully_baselined);
        assert_eq!(
            result[0].baseline_version.as_deref(),
            Some(TEST_BASELINE_VERSION)
        );
        assert_eq!(
            db.history().await,
            [marker(
                &db,
                TEST_BASELINE_VERSION,
                TEST_BASELINE_DESCRIPTION
            )]
        );
        assert_line(
            &db.lines(),
            Level::INFO,
            "Successfully baselined schema with version: 2.0.0",
        );
        db.say("DbBaselineTest.newBaseline");
    }

    /// From Flyway 4.2.0 `DbBaselineTest.newBaselineWithMigrations`: migrations already
    /// applied and no marker: refused, "contains migrations".
    async fn new_baseline_with_migrations(server: &Server) {
        let db = Db::fresh(server, "dbb_with_migrations").await;
        db.migrate(&[&[("V1__First.sql", V1_FIRST)]]).await.unwrap();
        let error = migration_error(test_baseline(&db).baseline().await);
        assert_eq!(
            error,
            MigrationError::Other(format!(
                "Unable to baseline schema history table {} as it already contains \
                 migrations\nNeed to reset your baseline? Learn more: {REBASELINING_LINK}",
                db.table()
            ))
        );
        db.say("DbBaselineTest.newBaselineWithMigrations");
    }

    /// From Flyway 4.2.0 `DbBaselineTest.sameBaselineMarkerPresentWithoutMigrations`: the
    /// same marker again: skipped, nothing written.
    async fn same_baseline_marker_present_without_migrations(server: &Server) {
        let db = Db::fresh(server, "dbb_same_marker").await;
        test_baseline(&db).baseline().await.unwrap();
        db.lines();
        let result = test_baseline(&db).baseline().await.unwrap();
        assert!(result[0].successfully_baselined);
        assert_line(
            &db.lines(),
            Level::INFO,
            &format!(
                "Schema history table {} already initialized with (2.0.0,test baseline). \
                 Skipping.",
                db.table()
            ),
        );
        assert_eq!(
            db.history().await,
            [marker(
                &db,
                TEST_BASELINE_VERSION,
                TEST_BASELINE_DESCRIPTION
            )]
        );
        db.say("DbBaselineTest.sameBaselineMarkerPresentWithoutMigrations");
    }

    /// From Flyway 4.2.0 `DbBaselineTest.sameBaselineMarkerPresentWithMigrations`: the same
    /// marker, with a migration applied above it: still skipped, nothing written.
    async fn same_baseline_marker_present_with_migrations(server: &Server) {
        let db = Db::fresh(server, "dbb_same_marker_migrated").await;
        test_baseline(&db).baseline().await.unwrap();
        let v3: Files = &[("V3__Third.sql", "CREATE TABLE third_table (x INT);\n")];
        assert_eq!(db.migrate(&[v3]).await.unwrap().migrations_executed, 1);
        test_baseline(&db).baseline().await.unwrap();
        assert_eq!(db.history().await.len(), 2);
        db.say("DbBaselineTest.sameBaselineMarkerPresentWithMigrations");
    }

    /// From Flyway 4.2.0 `DbBaselineTest.differentBaselineMarkerVersionPresent`: a marker at
    /// 3.0.0: refused, naming both.
    async fn different_baseline_marker_version_present(server: &Server) {
        let db = Db::fresh(server, "dbb_other_version").await;
        baseline(&db, "3.0.0", TEST_BASELINE_DESCRIPTION)
            .baseline()
            .await
            .unwrap();
        let error = migration_error(test_baseline(&db).baseline().await);
        assert_eq!(
            error,
            MigrationError::Other(format!(
                "Unable to baseline schema history table {} with (2.0.0,test baseline) as it \
                 has already been baselined with (3.0.0,test baseline)\nNeed to reset your \
                 baseline? Learn more: {REBASELINING_LINK}",
                db.table()
            ))
        );
        db.say("DbBaselineTest.differentBaselineMarkerVersionPresent");
    }

    /// From Flyway 4.2.0 `DbBaselineTest.differentBaselineMarkerDescriptionPresent`: a marker
    /// with another description: refused, naming both.
    async fn different_baseline_marker_description_present(server: &Server) {
        let db = Db::fresh(server, "dbb_other_description").await;
        baseline(&db, TEST_BASELINE_VERSION, "Differen description")
            .baseline()
            .await
            .unwrap();
        let error = migration_error(test_baseline(&db).baseline().await);
        assert_eq!(
            error,
            MigrationError::Other(format!(
                "Unable to baseline schema history table {} with (2.0.0,test baseline) as it \
                 has already been baselined with (2.0.0,Differen description)\nNeed to reset \
                 your baseline? Learn more: {REBASELINING_LINK}",
                db.table()
            ))
        );
        db.say("DbBaselineTest.differentBaselineMarkerDescriptionPresent");
    }

    /// From Flyway 4.2.0 `DbBaselineTest.schemaMarkerPresentAndBaselineVersionZero`: a
    /// history whose first row says the migrator created the schema refuses a baseline at 0,
    /// the version that row stands for. On PostgreSQL the marker is the migrator's own (its
    /// connection points at a schema not there yet, which `create_schemas(true)` creates); on MySQL
    /// and MariaDB, where the schema is the connection's database and always there, and on
    /// SQLite (a file's `main`), the row is written as Flyway (in Java) writes it.
    async fn schema_marker_present_and_baseline_version_zero(server: &Server) {
        let db = Db::fresh(server, "dbb_schema_marker").await;
        let (target, table, history) = if db.dialect() != Dialect::Postgres {
            db.migrate(&[EMPTY]).await.unwrap();
            db.sql(&format!(
                "INSERT INTO flyway_schema_history (installed_rank, version, description, type, \
                 script, checksum, installed_by, execution_time, success) VALUES (0, NULL, \
                 '<< Flyway Schema Creation >>', 'SCHEMA', '{}', NULL, '{}', 0, 1)",
                db.schema(),
                db.user()
            ))
            .await;
            (db.target(), db.table(), "flyway_schema_history")
        } else {
            let mut config = db.config();
            config
                .data_source_properties
                .push(("options".to_owned(), "-c search_path=new_schema".to_owned()));
            let target = Migrator::named_target(ShardIdentifier::new(0, 0), &db.name, config);
            // Flyway's test runs on its default, `createSchemas` on; ekbatan-rs's is off.
            Migrator::builder()
                .with_target(target.clone())
                .locations([db.folder(EMPTY)])
                .create_schemas(true)
                .migrate()
                .await
                .unwrap();
            (
                target,
                "\"new_schema\".\"flyway_schema_history\"".to_owned(),
                "new_schema.flyway_schema_history",
            )
        };
        let schema = if db.dialect() != Dialect::Postgres {
            db.schema()
        } else {
            "\"new_schema\"".to_owned()
        };
        // Rank 0, as Flyway gives a schema marker (`SchemaHistory.calculateInstalledRank`).
        assert_eq!(
            db.history_of(history).await,
            [row(
                0,
                None,
                "<< Flyway Schema Creation >>",
                "SCHEMA",
                &schema,
                None,
                db.user(),
                true
            )]
        );
        let error = migration_error(
            Migrator::builder()
                .with_target(target)
                .locations([db.folder(EMPTY)])
                .baseline_version("0")
                .baseline_description(TEST_BASELINE_DESCRIPTION)
                .baseline()
                .await,
        );
        assert_eq!(
            error,
            MigrationError::Other(format!(
                "Unable to baseline schema history table {table} with version 0 as this \
                 version was used for schema creation"
            ))
        );
        db.say("DbBaselineTest.schemaMarkerPresentAndBaselineVersionZero");
    }
}

// -- ConcurrentMigrationTestCase -----------------------------------------------------------------

/// Flyway 4.2.0's `ConcurrentMigrationTestCase`, run there by
/// `PostgreSQLConcurrentMigrationMediumTest` and `MySQLConcurrentMigrationMediumTest` (MariaDB
/// had none; it runs here too).
mod concurrent_migration_test_case {
    use super::*;

    const NUM_THREADS: usize = 10;

    /// From Flyway 4.2.0 `ConcurrentMigrationTestCase.migrateConcurrently`: ten migrations of
    /// one database at once, none failing; four rows, version 2.0, nothing left to run, and
    /// each file ran once.
    pub(super) async fn migrate_concurrently(server: &Server) {
        let db = Db::fresh(server, "cmt_concurrent").await;
        let dir = db.folder(CONCURRENT);
        let schema = db.schema();
        let create_flyway = || {
            Migrator::builder()
                .with_target(db.target())
                .locations([dir.clone()])
                .placeholder("schema", schema.clone())
                .baseline_version("0.1")
        };
        let threads: Vec<_> = (0..NUM_THREADS)
            .map(|_| tokio::spawn(create_flyway().migrate()))
            .collect();
        let mut executed = 0;
        for thread in threads {
            executed += thread.await.unwrap().expect("Migrate failed")[0].migrations_executed;
        }
        assert_eq!(executed, 4);
        let info = create_flyway().info().await.unwrap().remove(0);
        assert_eq!(applied(&info).len(), 4);
        assert_eq!(current_version(&info), Some("2.0"));
        assert_eq!(
            create_flyway().migrate().await.unwrap()[0].migrations_executed,
            0
        );
        assert_eq!(
            db.numbers(&format!("SELECT COUNT(*) FROM {schema}.test_user"))
                .await,
            [2]
        );
        db.say("ConcurrentMigrationTestCase.migrateConcurrently");
    }
}

// -- PostgreSQLMigrationMediumTest ---------------------------------------------------------------

/// Flyway 4.2.0's `PostgreSQLMigrationMediumTest`'s own tests (it also ran
/// `MigrationTestCase`'s). Each of its statement tests ended with `clean` and a second
/// `migrate`, left out with `clean`.
mod postgresql_migration_medium_test {
    use super::*;

    pub(super) async fn all(server: &Server) {
        type_(server).await;
        vacuum(server).await;
        concurrently_finishes(index(server)).await;
        stored_procedure(server).await;
        function(server).await;
        trigger(server).await;
        view(server).await;
        materializedview(server).await;
        inheritance(server).await;
        domain(server).await;
        enumeration(server).await;
        aggregate(server).await;
        dollar_quote(server).await;
        multi_line(server).await;
        copy(server).await;
        lock(server).await;
        empty_search_path(server).await;
        warning(server).await;
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.type`: a composite type and an enum,
    /// used in a table.
    async fn type_(server: &Server) {
        let db = Db::fresh(server, "pgm_type").await;
        db.migrate(&[&[(
            "V1__Type.sql",
            "CREATE TYPE complex AS (\n  r DOUBLE PRECISION,\n  i DOUBLE PRECISION\n);\n\
             CREATE TYPE mood AS ENUM ('sad', 'ok', 'happy');\n\
             CREATE TABLE type_test (\n  c complex,\n  m mood\n);\n\
             INSERT INTO type_test VALUES (ROW(1.0, 2.0), 'happy');\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT COUNT(*) FROM type_test").await, [1]);
        db.say("PostgreSQLMigrationMediumTest.type");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.vacuum`: `VACUUM` can't run in a
    /// transaction; beside a statement that can, the file is refused unless `mixed` (4.2.0's
    /// `allowMixedMigrations`), which runs it outside one.
    async fn vacuum(server: &Server) {
        let db = Db::fresh(server, "pgm_vacuum").await;
        let vacuum: Files = &[(
            "V1__Vacuum.sql",
            "CREATE TABLE vacuum_test (x INT);\nVACUUM vacuum_test;\n",
        )];
        let error = migration_error(db.migrate(&[vacuum]).await);
        assert!(error.to_string().contains("non-transactional"), "{error}");
        assert_eq!(
            error,
            MigrationError::Other(
                "Detected both transactional and non-transactional statements within the same \
                 migration (even though mixed is false). Offending statement found at line 2: \
                 VACUUM vacuum_test [non-transactional]"
                    .to_owned()
            )
        );
        db.at(&[vacuum]).mixed(true).migrate().await.unwrap();
        assert_line(
            &db.lines(),
            Level::INFO,
            "Migrating schema \"public\" to version \"1 - Vacuum\" [non-transactional]",
        );
        db.say("PostgreSQLMigrationMediumTest.vacuum");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.index`: `CREATE INDEX CONCURRENTLY`
    /// beside a `CREATE TABLE`, with `mixed`.
    async fn index(server: &Server) {
        let db = Db::fresh(server, "pgm_index").await;
        db.at(&[&[(
            "V1__Index.sql",
            "CREATE TABLE index_test (x INT);\n\
             CREATE INDEX CONCURRENTLY index_test_x ON index_test (x);\n",
        )]])
        .mixed(true)
        .migrate()
        .await
        .unwrap();
        assert_eq!(
            db.numbers("SELECT COUNT(*) FROM pg_indexes WHERE indexname = 'index_test_x'")
                .await,
            [1]
        );
        db.say("PostgreSQLMigrationMediumTest.index");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.storedProcedure`: a procedure with a
    /// dollar-quoted body, called.
    async fn stored_procedure(server: &Server) {
        let db = Db::fresh(server, "pgm_procedure").await;
        db.migrate(&[&[(
            "V1__Procedure.sql",
            "CREATE TABLE test_data (\n  value VARCHAR(25) NOT NULL PRIMARY KEY\n);\n\n\
             CREATE PROCEDURE add_data() LANGUAGE plpgsql AS $$\nBEGIN\n  \
             INSERT INTO test_data (value) VALUES ('Hello');\nEND;\n$$;\n\nCALL add_data();\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.texts("SELECT value FROM test_data").await, ["Hello"]);
        db.say("PostgreSQLMigrationMediumTest.storedProcedure");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.function`: bodies in a quoted string
    /// holding a semicolon, in `$$`, and in `$body$`.
    async fn function(server: &Server) {
        let db = Db::fresh(server, "pgm_function").await;
        db.migrate(&[&[(
            "V1__Function.sql",
            "CREATE FUNCTION add(integer, integer) RETURNS integer\n    \
             AS 'select $1 + $2;'\n    LANGUAGE SQL\n    IMMUTABLE\n    \
             RETURNS NULL ON NULL INPUT;\n\n\
             CREATE OR REPLACE FUNCTION increment(i integer) RETURNS integer AS $$\n        \
             BEGIN\n                RETURN i + 1;\n        END;\n$$ LANGUAGE plpgsql;\n\n\
             CREATE FUNCTION dup(in int, out f1 int, out f2 text)\n    \
             AS $body$ SELECT $1, CAST($1 AS text) || ' is text' $body$\n    LANGUAGE SQL;\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT add(1, 2)").await, [3]);
        assert_eq!(db.numbers("SELECT increment(41)").await, [42]);
        assert_eq!(db.texts("SELECT f2 FROM dup(42)").await, ["42 is text"]);
        db.say("PostgreSQLMigrationMediumTest.function");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.trigger`: a trigger function, its
    /// trigger, and the rows it touches (the MySQL manual's example, in PL/pgSQL).
    async fn trigger(server: &Server) {
        let db = Db::fresh(server, "pgm_trigger").await;
        db.migrate(&[&[(
            "V1__Trigger.sql",
            "CREATE TABLE test1(a1 INT);\nCREATE TABLE test2(a2 INT);\n\
             CREATE TABLE test3(a3 INT NOT NULL PRIMARY KEY);\n\
             CREATE TABLE test4(a4 INT NOT NULL PRIMARY KEY, b4 INT DEFAULT 0);\n\n\
             CREATE FUNCTION testref() RETURNS trigger AS $testref$\n    BEGIN\n        \
             INSERT INTO test2(a2) VALUES (NEW.a1);\n        \
             DELETE FROM test3 WHERE a3 = NEW.a1;\n        \
             UPDATE test4 SET b4 = b4 + 1 WHERE a4 = NEW.a1;\n        RETURN NEW;\n    \
             END;\n$testref$ LANGUAGE plpgsql;\n\n\
             CREATE TRIGGER testref BEFORE INSERT ON test1\n    \
             FOR EACH ROW EXECUTE PROCEDURE testref();\n\n\
             INSERT INTO test3 (a3) VALUES (1), (2), (3), (4), (5), (6), (7), (8), (9), (10);\n\
             INSERT INTO test4 (a4) VALUES (1), (2), (3), (4), (5), (6), (7), (8), (9), (10);\n\
             INSERT INTO test1 VALUES (1), (3), (1), (7), (1), (8), (4), (4);\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT count(*) FROM test4").await, [10]);
        assert_eq!(db.numbers("SELECT count(*) FROM test2").await, [8]);
        db.say("PostgreSQLMigrationMediumTest.trigger");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.view`: a view whose name holds double
    /// quotes.
    async fn view(server: &Server) {
        let db = Db::fresh(server, "pgm_view").await;
        db.migrate(&[&[(
            "V1__View.sql",
            "CREATE TABLE \"t\" (value INT);\nINSERT INTO \"t\" VALUES (100), (50);\n\
             CREATE VIEW \"\"\"v\"\"\" AS SELECT SUM(value) AS value FROM \"t\";\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT value FROM \"\"\"v\"\"\"").await, [150]);
        db.say("PostgreSQLMigrationMediumTest.view");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.materializedview` (`@Ignore`d there:
    /// PostgreSQL 9.3 and newer only; PostgreSQL 17 here).
    async fn materializedview(server: &Server) {
        let db = Db::fresh(server, "pgm_materialized").await;
        db.migrate(&[&[(
            "V1__Materialized_view.sql",
            "CREATE TABLE mv_source (x INT);\nINSERT INTO mv_source VALUES (1), (2);\n\
             CREATE MATERIALIZED VIEW mv AS SELECT SUM(x) AS total FROM mv_source;\n\
             REFRESH MATERIALIZED VIEW mv;\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT total FROM mv").await, [3]);
        db.say("PostgreSQLMigrationMediumTest.materializedview");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.inheritance`.
    async fn inheritance(server: &Server) {
        let db = Db::fresh(server, "pgm_inheritance").await;
        db.migrate(&[&[(
            "V1__Inheritance.sql",
            "CREATE TABLE cities (\n  name TEXT,\n  population REAL,\n  altitude INT\n);\n\
             CREATE TABLE capitals (\n  state CHAR(2)\n) INHERITS (cities);\n\
             INSERT INTO capitals VALUES ('Sacramento', 3.694E+05, 30, 'CA');\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT COUNT(*) FROM cities").await, [1]);
        db.say("PostgreSQLMigrationMediumTest.inheritance");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.domain`.
    async fn domain(server: &Server) {
        let db = Db::fresh(server, "pgm_domain").await;
        db.migrate(&[&[(
            "V1__Domain.sql",
            "CREATE DOMAIN short_text AS VARCHAR(10) CHECK (VALUE <> '');\n\
             CREATE TABLE t (x short_text);\nINSERT INTO t VALUES ('foo');\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.texts("SELECT x FROM t").await, ["foo"]);
        db.say("PostgreSQLMigrationMediumTest.domain");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.enumeration`.
    async fn enumeration(server: &Server) {
        let db = Db::fresh(server, "pgm_enum").await;
        db.migrate(&[&[(
            "V1__Enum.sql",
            "CREATE TYPE sign AS ENUM ('negative', 'zero', 'positive');\n\
             CREATE TABLE t (x sign);\nINSERT INTO t VALUES ('positive');\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.texts("SELECT x FROM t").await, ["positive"]);
        db.say("PostgreSQLMigrationMediumTest.enumeration");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.aggregate`.
    async fn aggregate(server: &Server) {
        let db = Db::fresh(server, "pgm_aggregate").await;
        db.migrate(&[&[(
            "V1__Aggregate.sql",
            "CREATE FUNCTION add_up(state INT, x INT) RETURNS INT AS $$ SELECT state + x $$ \
             LANGUAGE SQL;\n\
             CREATE AGGREGATE total (INT) (\n  sfunc = add_up,\n  stype = INT,\n  \
             initcond = '0'\n);\n",
        )]])
        .await
        .unwrap();
        assert_eq!(
            db.numbers("SELECT total(x) FROM (VALUES (1), (2), (3)) AS v(x)")
                .await,
            [6]
        );
        db.say("PostgreSQLMigrationMediumTest.aggregate");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.dollarQuote`: nine strings in dollar
    /// quotes with and without tags, holding semicolons, quotes, line breaks and other
    /// dollars, and dollars in other strings.
    async fn dollar_quote(server: &Server) {
        let db = Db::fresh(server, "pgm_dollar").await;
        db.migrate(&[&[(
            "V1__Dollar.sql",
            r#"CREATE TABLE dollar (str VARCHAR(100));
INSERT INTO dollar VALUES ($$Hello 'quoted' World$$);
INSERT INTO dollar VALUES ($$Hello; World$$);
INSERT INTO dollar VALUES ($abc$Hello $$ World$abc$);
INSERT INTO dollar VALUES ($abc$Hello; 'World$abc$);
INSERT INTO dollar VALUES ($$multi-line;
string$$);
INSERT INTO dollar VALUES ($a1$with digits in the tag$a1$);
INSERT INTO dollar VALUES ('$$ inside a quoted string;');
INSERT INTO dollar VALUES (E'escaped \' quote; $$');
INSERT INTO dollar VALUES ($_$underscore tag$_$);
"#,
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("select count(*) from dollar").await, [9]);
        db.say("PostgreSQLMigrationMediumTest.dollarQuote");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.multiLine`: one row from a statement
    /// over many lines, its string holding a line break, a `--` and a semicolon.
    async fn multi_line(server: &Server) {
        let db = Db::fresh(server, "pgm_multi_line").await;
        db.migrate(&[&[(
            "V1__Multi_line.sql",
            "CREATE TABLE address (\n  id SERIAL PRIMARY KEY,\n  street TEXT,\n  city TEXT\n);\n\
             INSERT INTO address (street, city)\nVALUES (\n  'Main Street 1\n\
             -- not a comment\nsecond line; still the street',\n  'Springfield'\n);\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("select count(*) from address").await, [1]);
        assert_eq!(
            db.texts("SELECT street FROM address").await,
            ["Main Street 1\n-- not a comment\nsecond line; still the street"]
        );
        db.say("PostgreSQLMigrationMediumTest.multiLine");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.copy`: six rows from two
    /// `COPY ... FROM STDIN`s with their data in the file.
    async fn copy(server: &Server) {
        let db = Db::fresh(server, "pgm_copy").await;
        db.migrate(&[&[(
            "V1__Copy.sql",
            "CREATE TABLE copy_test (c1 INT, c2 TEXT, c3 TEXT);\n\
             COPY copy_test (c1, c2, c3) FROM stdin;\n\
             1\tutf8: \u{fc}mlaute: \u{e4}\u{fc}\u{df}\tNaN\n2\t\\N\t123\n3\ttext\t123.234444\n\\.\n\
             COPY copy_test (c1, c2, c3) FROM STDIN;\n\
             4\ta semicolon; here\tx\n5\tx\ty\n6\tz\tw\n\\.\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("select count(*) from copy_test").await, [6]);
        assert_eq!(
            db.numbers("SELECT count(*) FROM copy_test WHERE c2 IS NULL")
                .await,
            [1]
        );
        db.say("PostgreSQLMigrationMediumTest.copy");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.lock`: `LOCK TABLE` needs the file's
    /// transaction.
    async fn lock(server: &Server) {
        let db = Db::fresh(server, "pgm_lock").await;
        db.migrate(&[&[(
            "V1__Lock.sql",
            "CREATE TABLE lock_test (x INT);\nLOCK TABLE lock_test IN ACCESS EXCLUSIVE MODE;\n\
             INSERT INTO lock_test VALUES (1);\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT x FROM lock_test").await, [1]);
        db.say("PostgreSQLMigrationMediumTest.lock");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.emptySearchPath`: a connection whose
    /// `search_path` is empty. 4.2.0 set `schemas=public`, which isn't offered here (the
    /// history lives where the connection points, ledger S4); 13.10.3 without `schemas`
    /// refuses, and so does ekbatan-rs: "Unable to determine current schema as search_path is
    /// empty." (13.10.3's next sentence names the JDBC URL and the `schemas` property; there
    /// are none here, so ekbatan-rs names the connection's search_path.)
    async fn empty_search_path(server: &Server) {
        let db = Db::fresh(server, "pgm_empty_search_path").await;
        let mut config = db.config();
        config
            .data_source_properties
            .push(("options".to_owned(), "-c search_path=".to_owned()));
        let error = Migrator::builder()
            .with_target(Migrator::named_target(
                ShardIdentifier::new(0, 0),
                &db.name,
                config,
            ))
            .locations([db.folder(SQL)])
            .migrate()
            .await
            .unwrap_err();
        assert!(
            error
                .to_string()
                .contains("Unable to determine current schema as search_path is empty."),
            "{error}"
        );
        db.say("PostgreSQLMigrationMediumTest.emptySearchPath");
    }

    /// From Flyway 4.2.0 `PostgreSQLMigrationMediumTest.warning`: a warning raised before
    /// the file fails is logged (13.10.3: WARN, with its SQL state).
    async fn warning(server: &Server) {
        let db = Db::fresh(server, "pgm_warning").await;
        let error = migration_error(
            db.migrate(&[&[(
                "V1__Warning.sql",
                "DO $$ BEGIN RAISE WARNING 'This is a warning'; END $$;\n\
                 DO $$ BEGIN RAISE EXCEPTION 'This is an error'; END $$;\n",
            )]])
            .await,
        );
        let MigrationError::Failed { message, .. } = &error else {
            panic!("{error:?}")
        };
        assert!(message.contains("SQL State  : P0001\n"), "{message}");
        assert!(message.contains("ERROR: This is an error"), "{message}");
        assert_line(
            &db.lines(),
            Level::WARN,
            "DB: This is a warning (SQL State: 01000 - Error Code: 0)",
        );
        db.say("PostgreSQLMigrationMediumTest.warning");
    }
}

// -- MySQLMigrationTestCase ----------------------------------------------------------------------

/// Flyway 4.2.0's `MySQLMigrationTestCase`'s own tests, run there by `MySQLMigrationMediumTest`
/// and `MariaDBMigrationMediumTest` (which also ran `MigrationTestCase`'s). Each of its
/// statement tests ended with `clean` and a second `migrate`, left out with `clean`. Bodies
/// with `BEGIN ... END` are written with `DELIMITER`, as 4.2.0's parser needed (ledger P9).
mod mysql_migration_test_case {
    use super::*;

    pub(super) async fn all(server: &Server) {
        stored_procedure(server).await;
        delimiter(server).await;
        hash_comment(server).await;
        trigger(server).await;
        view(server).await;
        event(server).await;
        dump(server).await;
        upper_case(server).await;
        double_quote(server).await;
        escape_single_quote(server).await;
        lock_on_connection_re_use(server).await;
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.storedProcedure`: a procedure, called.
    async fn stored_procedure(server: &Server) {
        let db = Db::fresh(server, "mym_procedure").await;
        db.migrate(&[&[(
            "V1__Procedure.sql",
            "CREATE TABLE test_data (\n  value VARCHAR(25) NOT NULL,\n  PRIMARY KEY(value)\n);\n\n\
             DELIMITER //\nCREATE PROCEDURE AddData()\n BEGIN\n   \
             INSERT INTO test_data (value) VALUES ('Hello');\n END //\nDELIMITER ;\n\n\
             CALL AddData();\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.texts("SELECT value FROM test_data").await, ["Hello"]);
        db.say("MySQLMigrationTestCase.storedProcedure");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.delimiter`: `DELIMITER $$` and `DELIMITER
    /// //`, each back to `;`.
    async fn delimiter(server: &Server) {
        let db = Db::fresh(server, "mym_delimiter").await;
        db.migrate(&[&[(
            "V1__Delimiter.sql",
            "CREATE TABLE delimiter_test (x INT);\n\n\
             DELIMITER $$\nCREATE PROCEDURE add_one()\nBEGIN\n  \
             INSERT INTO delimiter_test VALUES (1);\nEND $$\nDELIMITER ;\n\n\
             CALL add_one();\n\n\
             DELIMITER //\nCREATE FUNCTION one_more() RETURNS INT DETERMINISTIC\nBEGIN\n  \
             RETURN 1;\nEND//\nDELIMITER ;\n\n\
             INSERT INTO delimiter_test VALUES (one_more());\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT COUNT(*) FROM delimiter_test").await, [2]);
        db.say("MySQLMigrationTestCase.delimiter");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.hashComment`: `#` comments, holding
    /// semicolons and quotes, alone on a line and after a statement.
    async fn hash_comment(server: &Server) {
        let db = Db::fresh(server, "mym_hash_comment").await;
        db.migrate(&[&[(
            "V1__Hash_comment.sql",
            "# A hash comment; with a semicolon and a 'quote\n\
             CREATE TABLE hash_comment (x INT); # after a statement; with a 'quote\n\
             #no space after the hash\nINSERT INTO hash_comment VALUES (1);\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT COUNT(*) FROM hash_comment").await, [1]);
        db.say("MySQLMigrationTestCase.hashComment");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.trigger`: the MySQL manual's trigger example.
    async fn trigger(server: &Server) {
        let db = Db::fresh(server, "mym_trigger").await;
        db.migrate(&[&[(
            "V1__Trigger.sql",
            "CREATE TABLE test1(a1 INT);\nCREATE TABLE test2(a2 INT);\n\
             CREATE TABLE test3(a3 INT NOT NULL AUTO_INCREMENT PRIMARY KEY);\n\
             CREATE TABLE test4(\n  a4 INT NOT NULL AUTO_INCREMENT PRIMARY KEY,\n  \
             b4 INT DEFAULT 0\n);\n\n\
             DELIMITER |\n\n\
             CREATE TRIGGER testref BEFORE INSERT ON test1\n  FOR EACH ROW BEGIN\n    \
             INSERT INTO test2 SET a2 = NEW.a1;\n    DELETE FROM test3 WHERE a3 = NEW.a1;\n    \
             UPDATE test4 SET b4 = b4 + 1 WHERE a4 = NEW.a1;\n  END;\n|\n\n\
             DELIMITER ;\n\n\
             INSERT INTO test3 (a3) VALUES\n  (NULL), (NULL), (NULL), (NULL), (NULL),\n  \
             (NULL), (NULL), (NULL), (NULL), (NULL);\n\
             INSERT INTO test4 (a4) VALUES\n  (0), (0), (0), (0), (0), (0), (0), (0), (0), (0);\n\
             INSERT INTO test1 VALUES (1), (3), (1), (7), (1), (8), (4), (4);\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT count(*) FROM test4").await, [10]);
        assert_eq!(db.numbers("SELECT count(*) FROM test2").await, [8]);
        db.say("MySQLMigrationTestCase.trigger");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.view`.
    async fn view(server: &Server) {
        let db = Db::fresh(server, "mym_view").await;
        db.migrate(&[&[(
            "V1__View.sql",
            "CREATE TABLE t (value INT);\nINSERT INTO t VALUES (100), (50);\n\
             CREATE VIEW v AS SELECT SUM(value) AS value FROM t;\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT value FROM v").await, [150]);
        db.say("MySQLMigrationTestCase.view");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.event`: an event of one statement, and one
    /// with a `BEGIN ... END` body.
    async fn event(server: &Server) {
        let db = Db::fresh(server, "mym_event").await;
        db.migrate(&[&[(
            "V1__Event.sql",
            "CREATE TABLE event_test (x INT);\n\
             CREATE EVENT myevent\n    ON SCHEDULE AT CURRENT_TIMESTAMP + INTERVAL 1 HOUR\n    \
             DO\n      UPDATE event_test SET x = x + 1;\n\n\
             DELIMITER |\n\
             CREATE EVENT e_daily\n    ON SCHEDULE\n      EVERY 1 DAY STARTS \
             CURRENT_TIMESTAMP + INTERVAL 1 DAY\n    \
             COMMENT 'Saves total number of sessions; then clears the table each day'\n    \
             DO\n      BEGIN\n        INSERT INTO event_test VALUES (1);\n        \
             DELETE FROM event_test WHERE x > 100;\n      END |\nDELIMITER ;\n",
        )]])
        .await
        .unwrap();
        assert_eq!(
            db.numbers(
                "SELECT COUNT(*) FROM information_schema.events WHERE event_schema = DATABASE()"
            )
            .await,
            [2]
        );
        db.say("MySQLMigrationTestCase.event");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.dump`: a `mysqldump` file, with its `/*!...*/`
    /// statements (here one of them, turning `FOREIGN_KEY_CHECKS` off, lets a row in whose
    /// parent isn't there: it ran), `LOCK TABLES` and `UNLOCK TABLES`.
    async fn dump(server: &Server) {
        let db = Db::fresh(server, "mym_dump").await;
        db.migrate(&[&[("V1__Dump.sql", MYSQL_DUMP)]])
            .await
            .unwrap();
        assert_eq!(db.numbers("SELECT count(id) FROM user_account").await, [0]);
        assert_eq!(db.numbers("SELECT count(*) FROM user_role").await, [1]);
        db.say("MySQLMigrationTestCase.dump");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.upperCase`: names in upper case.
    async fn upper_case(server: &Server) {
        let db = Db::fresh(server, "mym_upper_case").await;
        db.migrate(&[&[(
            "V1__Upper_case.sql",
            "CREATE TABLE A1 (\n  ID INT NOT NULL,\n  NAME VARCHAR(25) NOT NULL,\n  \
             PRIMARY KEY (ID)\n);\n",
        )]])
        .await
        .unwrap();
        assert_eq!(db.numbers("SELECT count(*) FROM A1").await, [0]);
        db.say("MySQLMigrationTestCase.upperCase");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.doubleQuote`: strings in double quotes,
    /// holding semicolons, single quotes, doubled and escaped double quotes.
    async fn double_quote(server: &Server) {
        let db = Db::fresh(server, "mym_double_quote").await;
        db.migrate(&[&[(
            "V1__Double_quote.sql",
            r#"CREATE TABLE double_quote (name VARCHAR(100) NOT NULL);
INSERT INTO double_quote (name) VALUES ("a ""doubled"" quote; and a 'single' one");
INSERT INTO double_quote (name) VALUES ("an escaped \" quote; here");
"#,
        )]])
        .await
        .unwrap();
        assert_eq!(
            db.texts("SELECT name FROM double_quote ORDER BY name")
                .await,
            [
                "a \"doubled\" quote; and a 'single' one",
                "an escaped \" quote; here"
            ]
        );
        db.say("MySQLMigrationTestCase.doubleQuote");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.escapeSingleQuote`: `\'` and `''` in single
    /// quotes, and a string ending in an escaped backslash.
    async fn escape_single_quote(server: &Server) {
        let db = Db::fresh(server, "mym_escape").await;
        db.migrate(&[&[(
            "V1__Escape.sql",
            r"CREATE TABLE escape_test (name VARCHAR(100) NOT NULL);
INSERT INTO escape_test (name) VALUES ('it\'s; escaped');
INSERT INTO escape_test (name) VALUES ('it''s; doubled');
INSERT INTO escape_test (name) VALUES ('a backslash at the end\\');
INSERT INTO escape_test (name) VALUES ('the next one; fine');
",
        )]])
        .await
        .unwrap();
        assert_eq!(
            db.texts("SELECT name FROM escape_test ORDER BY name").await,
            [
                "a backslash at the end\\",
                "it's; doubled",
                "it's; escaped",
                "the next one; fine"
            ]
        );
        db.say("MySQLMigrationTestCase.escapeSingleQuote");
    }

    /// From Flyway 4.2.0 `MySQLMigrationTestCase.lockOnConnectionReUse`, in its spirit: after
    /// `migrate` its lock is let go, so connections are fit for use. 4.2.0 gave Flyway a data
    /// source of two connections, to have it reuse them, and read the rows on each; ekbatan-rs
    /// opens connections of its own, so here its `GET_LOCK` (ledger L4) is free again and two
    /// other connections read the rows.
    async fn lock_on_connection_re_use(server: &Server) {
        let db = Db::fresh(server, "mym_lock_reuse").await;
        db.migrate(&[SQL]).await.unwrap();
        let name = format!(
            "Flyway-{}",
            java_hash(&format!("`{}`.`flyway_schema_history`", db.name))
        );
        let connection1 = server.session(&db.name).await;
        let connection2 = server.session(&db.name).await;
        assert_eq!(
            connection1
                .texts(&format!("SELECT IS_FREE_LOCK('{name}')"))
                .await,
            ["1"]
        );
        assert_eq!(
            connection1.texts("SELECT COUNT(*) FROM test_user").await,
            ["2"]
        );
        assert_eq!(
            connection2.texts("SELECT COUNT(*) FROM test_user").await,
            ["2"]
        );
        db.say("MySQLMigrationTestCase.lockOnConnectionReUse");
    }

    /// A `mysqldump` file, as small as it goes.
    const MYSQL_DUMP: &str = "-- MySQL dump 10.13  Distrib 5.5.31, for debian-linux-gnu (x86_64)
--
-- Host: localhost    Database: flyway_db
-- ------------------------------------------------------
-- Server version\t5.5.31-0ubuntu0.12.04.1

/*!40101 SET @OLD_CHARACTER_SET_CLIENT=@@CHARACTER_SET_CLIENT */;
/*!40101 SET @OLD_CHARACTER_SET_RESULTS=@@CHARACTER_SET_RESULTS */;
/*!40101 SET @OLD_COLLATION_CONNECTION=@@COLLATION_CONNECTION */;
/*!40101 SET NAMES utf8mb4 */;
/*!40103 SET @OLD_TIME_ZONE=@@TIME_ZONE */;
/*!40103 SET TIME_ZONE='+00:00' */;
/*!40014 SET @OLD_UNIQUE_CHECKS=@@UNIQUE_CHECKS, UNIQUE_CHECKS=0 */;
/*!40014 SET @OLD_FOREIGN_KEY_CHECKS=@@FOREIGN_KEY_CHECKS, FOREIGN_KEY_CHECKS=0 */;
/*!40101 SET @OLD_SQL_MODE=@@SQL_MODE, SQL_MODE='NO_AUTO_VALUE_ON_ZERO' */;
/*!40111 SET @OLD_SQL_NOTES=@@SQL_NOTES, SQL_NOTES=0 */;

--
-- Table structure for table `user_account`
--

DROP TABLE IF EXISTS `user_account`;
/*!40101 SET @saved_cs_client     = @@character_set_client */;
/*!40101 SET character_set_client = utf8mb4 */;
CREATE TABLE `user_account` (
  `id` bigint NOT NULL AUTO_INCREMENT,
  `name` varchar(255) DEFAULT NULL,
  PRIMARY KEY (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
/*!40101 SET character_set_client = @saved_cs_client */;

--
-- Table structure for table `user_role`
--

DROP TABLE IF EXISTS `user_role`;
CREATE TABLE `user_role` (
  `user_id` bigint NOT NULL,
  `role` varchar(50) NOT NULL,
  PRIMARY KEY (`user_id`,`role`),
  CONSTRAINT `fk_user_role_user` FOREIGN KEY (`user_id`) REFERENCES `user_account` (`id`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;

--
-- Dumping data for table `user_account`
--

LOCK TABLES `user_account` WRITE;
/*!40000 ALTER TABLE `user_account` DISABLE KEYS */;
/*!40000 ALTER TABLE `user_account` ENABLE KEYS */;
UNLOCK TABLES;

--
-- Dumping data for table `user_role`
--

LOCK TABLES `user_role` WRITE;
/*!40000 ALTER TABLE `user_role` DISABLE KEYS */;
INSERT INTO `user_role` VALUES (42,'admin');
/*!40000 ALTER TABLE `user_role` ENABLE KEYS */;
UNLOCK TABLES;
/*!40103 SET TIME_ZONE=@OLD_TIME_ZONE */;

/*!40101 SET SQL_MODE=@OLD_SQL_MODE */;
/*!40014 SET FOREIGN_KEY_CHECKS=@OLD_FOREIGN_KEY_CHECKS */;
/*!40014 SET UNIQUE_CHECKS=@OLD_UNIQUE_CHECKS */;
/*!40101 SET CHARACTER_SET_CLIENT=@OLD_CHARACTER_SET_CLIENT */;
/*!40101 SET CHARACTER_SET_RESULTS=@OLD_CHARACTER_SET_RESULTS */;
/*!40101 SET COLLATION_CONNECTION=@OLD_COLLATION_CONNECTION */;
/*!40111 SET SQL_NOTES=@OLD_SQL_NOTES */;

-- Dump completed on 2013-06-15 11:40:42
";
}

// -- SQLiteMigrationMediumTest -------------------------------------------------------------------

/// Flyway 4.2.0's `SQLiteMigrationMediumTest`'s own tests (it also ran `MigrationTestCase`'s).
/// Its statement tests ended with `clean` and a second `migrate`, left out with `clean`.
mod sqlite_migration_medium_test {
    use super::*;

    pub(super) async fn all(server: &Server) {
        trigger(server).await;
        foreign_key(server).await;
        system_tables(server).await;
        single_connection(server).await;
    }

    /// From Flyway 4.2.0 `SQLiteMigrationMediumTest.trigger` (`migration/dbsupport/sqlite/sql/
    /// trigger`): a table with a comment in it, then a trigger whose body ends at `END;`.
    async fn trigger(server: &Server) {
        let db = Db::fresh(server, "sqm_trigger").await;
        db.migrate(&[&[(
            "V1__Trigger.sql",
            "CREATE TABLE usertable (\n  id INT NOT NULL,\n  \
             name VARCHAR(25) NOT NULL,  -- this is a valid comment\n  PRIMARY KEY(name)\n);\n\n\
             CREATE TRIGGER update_usertable UPDATE OF name ON usertable\n  BEGIN\n    \
             UPDATE usertable SET id = 666 WHERE name = old.name;\n  END;\n",
        )]])
        .await
        .unwrap();
        assert_eq!(
            db.numbers(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' \
                 AND name = 'update_usertable'"
            )
            .await,
            [1]
        );
        db.say("SQLiteMigrationMediumTest.trigger");
    }

    /// From Flyway 4.2.0 `SQLiteMigrationMediumTest.foreignKey` (`migration/dbsupport/sqlite/
    /// sql/foreign_key`): two tables joined by a foreign key, and rows that keep it. Its data
    /// source turned foreign keys on, as ekbatan does: a row that breaks it is refused.
    async fn foreign_key(server: &Server) {
        let db = Db::fresh(server, "sqm_foreign_key").await;
        let tables = (
            "V1__ForeignKey.sql",
            "create table parent(\nid integer primary KEY\n);\n\n\
             create table child(\nid integer primary KEY ,\n\
             parent_id integer not null REFERENCES parent(id)\n);\n\n\
             insert into parent values(1);\ninsert into child values(1,1);\n",
        );
        db.migrate(&[&[tables]]).await.unwrap();
        assert_eq!(db.numbers("SELECT COUNT(*) FROM child").await, [1]);
        let orphan = ("V2__Orphan.sql", "insert into child values(2,99);\n");
        let error = migration_error(db.migrate(&[&[tables, orphan]]).await);
        assert!(
            matches!(&error, MigrationError::Failed { message, .. }
                if message.contains("FOREIGN KEY constraint failed")),
            "{error:?}"
        );
        db.say("SQLiteMigrationMediumTest.foreignKey");
    }

    /// From Flyway 4.2.0 `SQLiteMigrationMediumTest.cleanWithSystemTables`, without its
    /// `clean`: an AUTOINCREMENT column makes SQLite add `sqlite_sequence`, a table of its own,
    /// which stays when the table goes. As Flyway's `SQLiteSchema.doEmpty`, the migrator leaves
    /// it (and Android's `android_metadata`) out when it asks whether the schema is empty: no
    /// baseline is needed.
    async fn system_tables(server: &Server) {
        let db = Db::fresh(server, "sqm_system_tables").await;
        db.sql(
            "CREATE TABLE test_table (id INTEGER PRIMARY KEY AUTOINCREMENT);\n\
             INSERT INTO test_table DEFAULT VALUES;\nDROP TABLE test_table;\n\
             CREATE TABLE android_metadata (locale TEXT);",
        )
        .await;
        assert!(db.has("sqlite_sequence").await);
        db.lines();
        let autoincrement: Files = &[(
            "V1__Autoincrement.sql",
            "CREATE TABLE test_table (\n  id INTEGER PRIMARY KEY AUTOINCREMENT\n);\n",
        )];
        assert_eq!(
            db.migrate(&[autoincrement])
                .await
                .unwrap()
                .migrations_executed,
            1
        );
        assert_line(
            &db.lines(),
            Level::INFO,
            "Current version of schema \"main\": << Empty Schema >>",
        );
        db.say("SQLiteMigrationMediumTest.cleanWithSystemTables");
    }

    /// From Flyway 4.2.0 `SQLiteMigrationMediumTest.singleConnectionExternalDataSource` and
    /// `.singleConnectionInternalDataSource`: `migration/sql` on a file set up as the first
    /// one's data source was (WAL, synchronous NORMAL), and as the second's (the defaults).
    async fn single_connection(server: &Server) {
        for (scenario, properties) in [
            (
                "sqm_single_external",
                vec![
                    ("journal_mode".to_owned(), "WAL".to_owned()),
                    ("synchronous".to_owned(), "NORMAL".to_owned()),
                ],
            ),
            ("sqm_single_internal", Vec::new()),
        ] {
            let db = Db::fresh(server, scenario).await;
            let mut config = db.config();
            config.data_source_properties = properties;
            let result = Migrator::builder()
                .with_target(Migrator::named_target(
                    ShardIdentifier::new(0, 0),
                    &db.name,
                    config,
                ))
                .locations([db.folder(SQL)])
                .migrate()
                .await
                .unwrap();
            assert_eq!(result[0].migrations_executed, 4);
            db.say(if scenario.ends_with("external") {
                "SQLiteMigrationMediumTest.singleConnectionExternalDataSource"
            } else {
                "SQLiteMigrationMediumTest.singleConnectionInternalDataSource"
            });
        }
    }
}
