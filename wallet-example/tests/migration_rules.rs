//! The migrator's rules on real databases, as Flyway 13.10.3's: the history rows it writes, what
//! runs and in what order, what is refused and with which words, failures halfway and `repair`,
//! repeatable migrations, `baseline`, `validate` and `info`, statements PostgreSQL can't run in a
//! transaction, the lock, a process killed halfway, several processes at once, and a real
//! password that never shows - each on a fresh database, on PostgreSQL, MySQL, MariaDB and
//! SQLite (a fresh file; its expectations are Flyway's SQLite code's, since the twin runs wait
//! for the driver).
//!
//! A test binary of its own: it installs the process's global `tracing` subscriber, to see what
//! the migrator logs, word for word. The subscriber takes DEBUG too, so a failed statement's
//! text is shown in its error, as Flyway shows it with `-X`.

mod common;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Mutex, Once};
use std::time::{Duration, Instant};

use ekbatan::aio::{AsyncDatabaseRegistry, AsyncTransactionManager};
use ekbatan::migration::{
    MigrationError, MigrationResult, MigrationState, MigrationTarget, Migrator, MigratorBuilder,
};
use ekbatan::{ConnectionProvider, Dialect, Error, ShardIdentifier};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

use common::{Cluster, Server, Session, concurrently_finishes, start};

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
    basics(server).await;
    validation(server).await;
    file_names(server).await;
    failure_and_repair(server).await;
    repair_records_what_was_meant(server).await;
    repeatables(server).await;
    baseline(server).await;
    commands(server).await;
    settings_read_when_needed(server).await;
    statements(server).await;
    concurrently_finishes(outside_a_transaction(server)).await;
    lock(server).await;
    killed_halfway(server).await;
    several_at_once(&cluster).await;
    password_never_shown(server).await;
    connections_and_session(server).await;
    history_rules(server).await;
    one_target_fails(server).await;
    statements_by_design(server).await;
    no_schema(server).await;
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
    shard: Option<String>,
}

/// Each target's `ekbatanShard` span field, by its `ekbatanTarget`.
static SHARDS: Mutex<Option<HashMap<String, String>>> = Mutex::new(None);

impl Visit for Fields {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        match field.name() {
            "message" => self.message = format!("{value:?}"),
            "ekbatanTarget" => self.target = Some(format!("{value:?}")),
            "ekbatanShard" => self.shard = Some(format!("{value:?}")),
            _ => {}
        }
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        match field.name() {
            "message" => self.message = value.to_owned(),
            "ekbatanTarget" => self.target = Some(value.to_owned()),
            "ekbatanShard" => self.shard = Some(value.to_owned()),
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
        if let (Some(target), Some(shard)) = (&fields.target, &fields.shard) {
            SHARDS
                .lock()
                .unwrap()
                .get_or_insert_with(HashMap::new)
                .insert(target.clone(), shard.clone());
        }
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

/// Takes the lines logged outside any target's span that name `label`.
fn outside_spans(label: &str) -> Vec<(Level, String)> {
    let mut all = LINES.lock().unwrap();
    let mut mine = Vec::new();
    all.retain(|(target, level, message)| {
        if target.is_empty() && message.contains(label) {
            mine.push((*level, message.clone()));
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

/// The lines at INFO, WARN and ERROR.
fn shown(lines: Vec<(Level, String)>) -> Vec<(Level, String)> {
    lines
        .into_iter()
        .filter(|(level, _)| *level <= Level::INFO)
        .collect()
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

/// A file that replaces a view, as each database writes it: SQLite has no `CREATE OR REPLACE
/// VIEW`, so the view is dropped first.
fn replace_view(dialect: Dialect, text: &str) -> String {
    if dialect != Dialect::Sqlite {
        return text.to_owned();
    }
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("CREATE OR REPLACE VIEW ") {
        let after = &rest[at + "CREATE OR REPLACE VIEW ".len()..];
        let name = after.split_whitespace().next().unwrap();
        out.push_str(&rest[..at]);
        out.push_str(&format!("DROP VIEW IF EXISTS {name};\nCREATE VIEW "));
        rest = after;
    }
    out.push_str(rest);
    out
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

    fn mysql(&self) -> bool {
        matches!(self.dialect(), Dialect::MySql | Dialect::MariaDb)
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

    /// The schema as Flyway writes it: `"public"`, `` `the_database` ``, or SQLite's `"main"`.
    fn schema(&self) -> String {
        match self.dialect() {
            Dialect::Postgres => "\"public\"".to_owned(),
            Dialect::MySql | Dialect::MariaDb => format!("`{}`", self.name),
            Dialect::Sqlite => "\"main\"".to_owned(),
        }
    }

    /// The history table as Flyway writes it.
    fn table(&self) -> String {
        match self.dialect() {
            Dialect::Postgres => "\"public\".\"flyway_schema_history\"".to_owned(),
            Dialect::MySql | Dialect::MariaDb => {
                format!("`{}`.`flyway_schema_history`", self.name)
            }
            Dialect::Sqlite => "\"main\".\"flyway_schema_history\"".to_owned(),
        }
    }

    /// The login the rows are installed by.
    fn user(&self) -> &str {
        self.server.username
    }

    /// The folder of the next run.
    fn next_folder(&self) -> PathBuf {
        let run = self.runs.load(Ordering::Relaxed);
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("rules-{}-{run}", self.name))
    }

    /// A fresh folder holding these files (a `/` in a name makes a subfolder).
    fn folder(&self, files: &[(&str, &str)]) -> PathBuf {
        let dir = self.next_folder();
        self.runs.fetch_add(1, Ordering::Relaxed);
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for (file, text) in files {
            let path = dir.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        }
        dir
    }

    fn builder(&self, files: &[(&str, &str)]) -> MigratorBuilder {
        Migrator::builder()
            .with_target(self.target())
            .locations([self.folder(files)])
    }

    async fn migrate(&self, files: &[(&str, &str)]) -> Result<MigrationResult, Error> {
        self.builder(files)
            .migrate()
            .await
            .map(|mut results| results.remove(0))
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

    /// The "Database:" line for this server, worked out here from what the server says it is:
    /// the URL's scheme in Rust's form, the rest hidden, then the product and its major and
    /// minor version.
    async fn database_line(&self) -> String {
        let (sql, product, scheme) = match self.dialect() {
            Dialect::Postgres => (
                "SELECT current_setting('server_version')",
                "PostgreSQL",
                "postgres",
            ),
            Dialect::MySql => ("SELECT VERSION()", "MySQL", "mysql"),
            Dialect::MariaDb => ("SELECT VERSION()", "MariaDB", "mariadb"),
            Dialect::Sqlite => ("SELECT sqlite_version()", "SQLite", "sqlite"),
        };
        let version = self.server.texts(&self.name, sql).await.remove(0);
        // "17.12 (Debian ...)", "8.4.7", "11.8.5-MariaDB-ubu2404": the first two numbers.
        let numbers: Vec<&str> = version
            .split(|c: char| !c.is_ascii_digit())
            .filter(|part| !part.is_empty())
            .take(2)
            .collect();
        format!(
            "Database: {scheme}://******** ({product} {}.{})",
            numbers[0], numbers[1]
        )
    }

    /// A table or a view of this name exists.
    async fn has(&self, table: &str) -> bool {
        let schema = match self.dialect() {
            Dialect::Postgres => "current_schema()",
            Dialect::MySql | Dialect::MariaDb => "DATABASE()",
            Dialect::Sqlite => {
                return self
                    .numbers(&format!(
                        "SELECT COUNT(*) FROM sqlite_master WHERE name = '{table}'"
                    ))
                    .await
                    == [1];
            }
        };
        self.numbers(&format!(
            "SELECT COUNT(*) FROM information_schema.tables \
             WHERE table_schema = {schema} AND table_name = '{table}'"
        ))
        .await
            == [1]
    }

    /// The history, in rank order.
    async fn history(&self) -> Vec<Row> {
        let sql = "SELECT installed_rank, version, description, type, script, checksum, \
                   installed_by, success FROM flyway_schema_history ORDER BY installed_rank";
        self.server
            .rows(&self.name, sql)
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

/// Java's `String.hashCode`.
fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0i32, |h, unit| {
        h.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

/// The error a run failed with; panics on success.
fn migration_error<T: std::fmt::Debug>(result: Result<T, Error>) -> MigrationError {
    match result {
        Err(Error::Migration { source, .. }) => source,
        other => panic!("expected a migration error, got {other:?}"),
    }
}

fn say(dialect: Dialect, what: &str) {
    println!("[{dialect:?}] {what}");
}

const VALIDATE_LINK: &str = "https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=\
                             flyway-blog/older-posts/customize-validation-rules-with-\
                             ignoremigrationpatterns";

/// Flyway's `FlywayValidateException` message around these problems.
fn validate_failed(problems: &[String]) -> String {
    format!(
        "Validate failed: Migrations have failed validation\n{}\nNeed more flexibility with \
         validation rules? Learn more: {VALIDATE_LINK}",
        problems.join("\n")
    )
}

// -- the scenarios -------------------------------------------------------------------------------

/// The rows Flyway writes (dotted versions, subfolders, repeatables after versions), the log
/// line for line, nothing on a second run, and line endings that change nothing.
async fn basics(server: &Server) {
    let db = Db::fresh(server, "basics").await;
    let b_view = replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW b_view AS\nSELECT x FROM first_table;\n",
    );
    let a_view = replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW a_view AS\nSELECT x FROM second_table;\n",
    );
    let files = [
        (
            "V1__first.sql",
            "CREATE TABLE first_table (\n    x BIGINT\n);\n",
        ),
        (
            "V1.1__second_one.sql",
            "CREATE TABLE second_table (x BIGINT);",
        ),
        (
            "sub/V2__in_a_folder.sql",
            "CREATE TABLE third_table (x BIGINT);\n",
        ),
        ("R__b_view.sql", b_view.as_str()),
        ("R__A_view.sql", a_view.as_str()),
    ];
    let first = db.migrate(&files).await.unwrap();
    let scripts: Vec<&str> = first.migrations.iter().map(|m| m.script.as_str()).collect();
    assert_eq!(
        scripts,
        [
            "V1__first.sql",
            "V1.1__second_one.sql",
            "sub/V2__in_a_folder.sql",
            "R__A_view.sql",
            "R__b_view.sql"
        ]
    );
    let versions: Vec<&str> = first
        .migrations
        .iter()
        .map(|m| m.version.as_str())
        .collect();
    assert_eq!(versions, ["1", "1.1", "2", "", ""]);
    assert_eq!(first.migrations_executed, 5);
    assert_eq!(
        (
            first.initial_schema_version.as_deref(),
            first.target_schema_version.as_deref()
        ),
        (None, Some("2"))
    );
    let user = db.user();
    let sum = |i: usize| Some(flyway_checksum(files[i].1));
    assert_eq!(
        db.history().await,
        [
            row(
                1,
                Some("1"),
                "first",
                "SQL",
                "V1__first.sql",
                sum(0),
                user,
                true
            ),
            row(
                2,
                Some("1.1"),
                "second one",
                "SQL",
                "V1.1__second_one.sql",
                sum(1),
                user,
                true
            ),
            row(
                3,
                Some("2"),
                "in a folder",
                "SQL",
                "sub/V2__in_a_folder.sql",
                sum(2),
                user,
                true
            ),
            row(
                4,
                None,
                "A view",
                "SQL",
                "R__A_view.sql",
                sum(4),
                user,
                true
            ),
            row(
                5,
                None,
                "b view",
                "SQL",
                "R__b_view.sql",
                sum(3),
                user,
                true
            ),
        ]
    );
    let (schema, table, label) = (db.schema(), db.table(), db.label());
    let database = db.database_line().await;
    // Java's MDC: the shard and the target's name on every line (the lines are found by the
    // name).
    assert_eq!(
        SHARDS
            .lock()
            .unwrap()
            .as_ref()
            .and_then(|s| s.get(&db.name)),
        Some(&"0:0".to_owned())
    );
    let expected: Vec<(Level, String)> = vec![
        (Level::INFO, format!("Migrating {label}")),
        (Level::INFO, database.clone()),
        (
            Level::INFO,
            format!("Schema history table {table} does not exist yet"),
        ),
        (
            Level::INFO,
            "Successfully validated 5 migrations (execution time <time>)".to_owned(),
        ),
        (
            Level::INFO,
            format!("Creating Schema History table {table} ..."),
        ),
        (
            Level::INFO,
            format!("Current version of schema {schema}: << Empty Schema >>"),
        ),
        (
            Level::INFO,
            format!("Migrating schema {schema} to version \"1 - first\""),
        ),
        (
            Level::INFO,
            format!("Migrating schema {schema} to version \"1.1 - second one\""),
        ),
        (
            Level::INFO,
            format!("Migrating schema {schema} to version \"2 - in a folder\""),
        ),
        (
            Level::INFO,
            format!("Migrating schema {schema} with repeatable migration \"A view\""),
        ),
        (
            Level::INFO,
            format!("Migrating schema {schema} with repeatable migration \"b view\""),
        ),
        (
            Level::INFO,
            format!(
                "Successfully applied 5 migrations to schema {schema}, now at version v2 \
                 (execution time <time>)"
            ),
        ),
        (Level::INFO, format!("{label} is at version 2 (5 applied)")),
    ];
    assert_eq!(shown(db.lines()), expected);

    let again = db.migrate(&files).await.unwrap();
    assert_eq!(again.migrations_executed, 0);
    assert_eq!(again.initial_schema_version.as_deref(), Some("2"));
    assert_eq!(
        shown(db.lines()),
        vec![
            (Level::INFO, format!("Migrating {label}")),
            (Level::INFO, database),
            (
                Level::INFO,
                "Successfully validated 5 migrations (execution time <time>)".to_owned()
            ),
            (
                Level::INFO,
                format!("Current version of schema {schema}: 2")
            ),
            (
                Level::INFO,
                format!("Schema {schema} is up to date. No migration necessary.")
            ),
            (Level::INFO, format!("{label} is at version 2 (0 applied)")),
        ]
    );

    // The same files with Windows line endings and a byte order mark: the same checksums.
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
    assert_eq!(db.migrate(&windows).await.unwrap().migrations_executed, 0);
    db.lines();
    say(
        server.dialect,
        "basics: Flyway's rows and lines, dotted versions, subfolders",
    );
}

/// What validation refuses, in Flyway's words, before anything runs; and what it lets pass.
async fn validation(server: &Server) {
    let db = Db::fresh(server, "validation").await;
    let v1 = ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);");
    let v2 = ("V2__second.sql", "CREATE TABLE second_table (x BIGINT);");
    db.migrate(&[v1, v2]).await.unwrap();

    // An applied file edited.
    let edited = (
        "V1__first.sql",
        "CREATE TABLE first_table (x BIGINT, y BIGINT);",
    );
    let error = migration_error(db.migrate(&[edited, v2]).await);
    assert_eq!(
        error.to_string(),
        validate_failed(&[format!(
            "Migration checksum mismatch for migration version 1\n-> Applied to database : \
             {}\n-> Resolved locally    : {}\nEither revert the changes to the migration, or \
             run repair to update the schema history.",
            flyway_checksum(v1.1),
            flyway_checksum(edited.1)
        )])
    );

    // An applied file renamed.
    let renamed = ("V1__renamed.sql", v1.1);
    let error = migration_error(db.migrate(&[renamed, v2]).await);
    assert_eq!(
        error.to_string(),
        validate_failed(&[
            "Migration description mismatch for migration version 1\n-> Applied \
                           to database : first\n-> Resolved locally    : renamed\nEither revert \
                           the changes to the migration, or run repair to update the schema \
                           history."
                .to_owned()
        ])
    );

    // An applied file gone, below the newest file.
    let error = migration_error(db.migrate(&[v2]).await);
    assert_eq!(
        error.to_string(),
        validate_failed(&[
            "Detected applied migration not resolved locally: 1.\nIf you removed \
                           this migration intentionally, run repair to mark the migration as \
                           deleted."
                .to_owned()
        ])
    );

    // A new file below the newest applied version.
    let late = ("V1.5__late.sql", "CREATE TABLE late_table (x BIGINT);");
    let error = migration_error(db.migrate(&[v1, late, v2]).await);
    assert_eq!(
        error.to_string(),
        validate_failed(&[
            "Detected resolved migration not applied to database: 1.5.\nTo \
                           ignore this migration, set 'ignore_migration_patterns' to \
                           '*:ignored'. To allow executing this migration, set 'out_of_order' \
                           to true."
                .to_owned()
        ])
    );
    assert!(!db.has("late_table").await, "nothing ran");
    db.lines();
    // ... applied with out_of_order, marked so.
    let applied = db
        .builder(&[v1, late, v2])
        .out_of_order(true)
        .migrate()
        .await
        .unwrap();
    assert_eq!(applied[0].migrations_executed, 1);
    let lines = db.lines();
    assert_line(
        &lines,
        Level::INFO,
        &format!(
            "'out_of_order' mode is active. Migration of schema {} may not be reproducible.",
            db.schema()
        ),
    );
    assert_line(
        &lines,
        Level::INFO,
        &format!(
            "Migrating schema {} to version \"1.5 - late\" [out of order]",
            db.schema()
        ),
    );

    // Rows a newer release wrote, with no files here: warned about, not refused (`*:future`).
    let v3 = ("V3__newer.sql", "CREATE TABLE newer (x BIGINT);");
    db.migrate(&[v1, late, v2, v3]).await.unwrap();
    db.lines();
    let older = db.migrate(&[v1, late, v2]).await.unwrap();
    assert_eq!(older.migrations_executed, 0);
    // "The latest available migration" is, as Flyway takes it, the last one in the history's
    // order that has a file: 1.5, applied out of order after 2.
    assert_line(
        &db.lines(),
        Level::WARN,
        &format!(
            "Schema {} has a version (3) that is newer than the latest available migration \
             (1.5) !",
            db.schema()
        ),
    );
    // ... refused when `future` isn't ignored.
    let error = migration_error(
        db.builder(&[v1, late, v2])
            .ignore_migration_patterns(Vec::<String>::new())
            .migrate()
            .await,
    );
    assert_eq!(
        error.to_string(),
        validate_failed(&[
            "Detected applied migration not resolved locally: 3.\nIf you removed \
                           this migration intentionally, run repair to mark the migration as \
                           deleted."
                .to_owned()
        ])
    );
    db.lines();

    // Objects but no history: refused, unless baselined.
    let other = Db::fresh(server, "unbaselined").await;
    other.sql("CREATE TABLE already_here (x BIGINT)").await;
    let error = migration_error(other.migrate(&[v1]).await);
    assert_eq!(
        error,
        MigrationError::Other(format!(
            "Found non-empty schema(s) {} but no schema history table. Use baseline() or set \
             'baseline_on_migrate' to true to initialize the schema history table.",
            other.schema()
        ))
    );
    other.lines();
    say(
        server.dialect,
        "validation: Flyway's refusals, out of order, a newer release's rows",
    );
}

/// Names that aren't a migration's: skipped with Flyway's lines, or refused.
async fn file_names(server: &Server) {
    let db = Db::fresh(server, "file_names").await;
    let files = [
        ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);"),
        ("V2_one_underscore.sql", "CREATE TABLE never (x BIGINT);"),
        (
            "v3__lower_case.sql",
            "CREATE TABLE never_either (x BIGINT);",
        ),
        ("notes.txt", "not a migration"),
    ];
    assert_eq!(db.migrate(&files).await.unwrap().migrations_executed, 1);
    let lines = db.lines();
    assert_line(
        &lines,
        Level::INFO,
        "2 SQL migrations were detected but not run because they did not follow the filename \
         convention.",
    );
    assert_line(
        &lines,
        Level::INFO,
        "Set 'validate_migration_naming' to true to fail fast and see a list of the invalid \
         file names.",
    );
    let error = migration_error(
        db.builder(&files)
            .validate_migration_naming(true)
            .migrate()
            .await,
    );
    let MigrationError::Other(message) = &error else {
        panic!("{error:?}")
    };
    assert!(
        message.starts_with("Invalid SQL filenames found:\r\n"),
        "{message}"
    );
    assert_eq!(message.matches("\r\n").count(), 2, "{message}");
    db.lines();
    say(
        server.dialect,
        "file names: skipped with Flyway's lines, or refused",
    );
}

/// A file failing halfway: PostgreSQL and SQLite roll it back; MySQL and MariaDB keep what ran
/// and a failed row, which repair removes.
async fn failure_and_repair(server: &Server) {
    let db = Db::fresh(server, "failure").await;
    let v1 = ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);");
    let bad_text = "CREATE TABLE half_done (x BIGINT);\nINSERT INTO nope VALUES (1);\n";
    let bad = ("V2__bad.sql", bad_text);
    let path = db.next_folder().join("V2__bad.sql").display().to_string();
    let error = migration_error(db.migrate(&[v1, bad]).await);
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
        (Some("2"), "bad")
    );
    let title = "Failed to execute script V2__bad.sql";
    let (state, code, said) = match db.dialect() {
        Dialect::Postgres => (
            "42P01",
            0,
            "ERROR: relation \"nope\" does not exist\n  Position: 13".to_owned(),
        ),
        Dialect::MySql | Dialect::MariaDb => (
            "42S02",
            1146,
            format!("Table '{}.nope' doesn't exist", db.name),
        ),
        // xerial's driver: no SQL state, SQLite's primary code, its own words first.
        Dialect::Sqlite => (
            "null",
            1,
            "[SQLITE_ERROR] SQL error or missing database (no such table: nope)".to_owned(),
        ),
    };
    assert_eq!(
        *message,
        format!(
            "{title}\n{}\nSQL State  : {state}\nError Code : {code}\nMessage    : {said}\n\
             Location   : {path} ({path})\nLine       : 2\nStatement  : INSERT INTO nope VALUES \
             (1)\n",
            "-".repeat(title.len())
        )
    );
    let schema = db.schema();
    let lines = db.lines();
    let fixed = ("V2__bad.sql", "CREATE TABLE half_done (x BIGINT);\n");
    if db.mysql() {
        assert!(!rolled_back);
        assert_line(
            &lines,
            Level::ERROR,
            &format!(
                "Migration of schema {schema} to version \"2 - bad\" failed! Please restore \
                 backups and roll back database and code!"
            ),
        );
        assert!(
            db.has("half_done").await,
            "MySQL commits each DDL statement"
        );
        assert_eq!(
            db.history().await[1],
            row(
                2,
                Some("2"),
                "bad",
                "SQL",
                "V2__bad.sql",
                Some(flyway_checksum(bad_text)),
                db.user(),
                false
            )
        );
        // The next run refuses, as Flyway does.
        let error = migration_error(db.migrate(&[v1, bad]).await);
        assert_eq!(
            error.to_string(),
            validate_failed(&[
                "Detected failed migration to version 2 (bad).\nPlease remove any \
                               half-completed changes then run repair to fix the schema \
                               history."
                    .to_owned()
            ])
        );
        // Without validation, Flyway's own refusal.
        let error = migration_error(
            db.builder(&[v1, bad])
                .validate_on_migrate(false)
                .migrate()
                .await,
        );
        assert_eq!(
            error,
            MigrationError::Other(format!(
                "Schema {schema} contains a failed migration to version 2 !"
            ))
        );
        db.lines();
        // Repair removes the failed row.
        db.sql("DROP TABLE half_done").await;
        let repaired = db.builder(&[v1, fixed]).repair().await.unwrap();
        assert_eq!(repaired[0].migrations_removed.len(), 1);
        assert_eq!(repaired[0].repair_actions, ["Removed failed migrations"]);
        let lines = db.lines();
        assert_line(
            &lines,
            Level::INFO,
            &format!(
                "Successfully repaired schema history table {} (execution time <time>).",
                db.table()
            ),
        );
        assert_line(
            &lines,
            Level::INFO,
            "Manual cleanup of the remaining effects of the failed migration may still be \
             required.",
        );
        assert_eq!(db.history().await.len(), 1);
    } else {
        assert!(rolled_back);
        assert_line(
            &lines,
            Level::ERROR,
            &format!(
                "Migration of schema {schema} to version \"2 - bad\" failed! Changes \
                 successfully rolled back."
            ),
        );
        assert!(!db.has("half_done").await, "rolled back");
        assert_eq!(db.history().await.len(), 1, "no row for a rolled-back file");
    }
    assert_eq!(
        db.migrate(&[v1, fixed]).await.unwrap().migrations_executed,
        1
    );
    db.lines();
    say(server.dialect, "a file failing halfway, and repair");
}

/// Repair records an edit, a rename and a deletion that were meant, with Flyway's lines.
async fn repair_records_what_was_meant(server: &Server) {
    let db = Db::fresh(server, "repair").await;
    let v1 = ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);");
    let v2 = ("V2__second.sql", "CREATE TABLE second_table (x BIGINT);");
    let v3 = ("V3__third.sql", "CREATE TABLE third_table (x BIGINT);");
    db.migrate(&[v1, v2, v3]).await.unwrap();
    db.lines();
    let edited = (
        "V1__first.sql",
        "CREATE TABLE first_table (x BIGINT); -- meant",
    );
    let renamed = ("V3__third_renamed.sql", v3.1);
    let repaired = db.builder(&[edited, renamed]).repair().await.unwrap();
    let repaired = &repaired[0];
    assert_eq!(
        repaired.repair_actions,
        [
            "Marked missing migrations as deleted",
            "Aligned applied migration checksums"
        ]
    );
    let deleted: Vec<&str> = repaired
        .migrations_deleted
        .iter()
        .map(|m| m.version.as_str())
        .collect();
    assert_eq!(deleted, ["2"]);
    let aligned: Vec<&str> = repaired
        .migrations_aligned
        .iter()
        .map(|m| m.version.as_str())
        .collect();
    assert_eq!(aligned, ["1", "3"]);
    let lines = db.lines();
    assert_line(
        &lines,
        Level::INFO,
        &format!(
            "Repair of failed migration in Schema History table {} not necessary. No failed \
             migration detected.",
            db.table()
        ),
    );
    assert_line(
        &lines,
        Level::INFO,
        "Repairing Schema History table for version \"2\" (Marking as DELETED)  ...",
    );
    assert_line(
        &lines,
        Level::INFO,
        &format!(
            "Repairing Schema History table for version 1 (Description: first, Type: SQL, \
             Checksum: {})  ...",
            flyway_checksum(edited.1)
        ),
    );
    assert_line(
        &lines,
        Level::INFO,
        &format!(
            "Repairing Schema History table for version 3 (Description: third renamed, Type: \
             SQL, Checksum: {})  ...",
            flyway_checksum(v3.1)
        ),
    );
    assert_line(
        &lines,
        Level::INFO,
        "Please ensure the previous contents of the deleted migrations are removed from the \
         database, or moved into an existing migration.",
    );
    let user = db.user();
    let sum = |text: &str| Some(flyway_checksum(text));
    assert_eq!(
        db.history().await,
        [
            row(
                1,
                Some("1"),
                "first",
                "SQL",
                "V1__first.sql",
                sum(edited.1),
                user,
                true
            ),
            row(
                2,
                Some("2"),
                "second",
                "SQL",
                "V2__second.sql",
                sum(v2.1),
                user,
                true
            ),
            row(
                3,
                Some("3"),
                "third renamed",
                "SQL",
                "V3__third.sql",
                sum(v3.1),
                user,
                true
            ),
            row(
                4,
                Some("2"),
                "second",
                "DELETE",
                "V2__second.sql",
                sum(v2.1),
                user,
                true
            ),
        ]
    );
    // Now valid, and info says so.
    assert_eq!(
        db.migrate(&[edited, renamed])
            .await
            .unwrap()
            .migrations_executed,
        0
    );
    let info = db.builder(&[edited, renamed]).info().await.unwrap();
    let states: Vec<(Option<&str>, MigrationState)> = info[0]
        .migrations
        .iter()
        .map(|m| (m.version.as_deref(), m.state))
        .collect();
    assert_eq!(
        states,
        [
            (Some("1"), MigrationState::Success),
            (Some("2"), MigrationState::Deleted),
            (Some("3"), MigrationState::Success),
        ]
    );
    db.lines();
    say(
        server.dialect,
        "repair: an edit, a rename and a deletion recorded",
    );
}

/// Repeatables run again when their text, or a placeholder in it, changes.
async fn repeatables(server: &Server) {
    let db = Db::fresh(server, "repeatables").await;
    let v1 = ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);");
    let view_text = replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW a_view AS SELECT x FROM first_table;",
    );
    let view = ("R__view.sql", view_text.as_str());
    db.migrate(&[v1, view]).await.unwrap();
    assert_eq!(
        db.migrate(&[v1, view]).await.unwrap().migrations_executed,
        0
    );
    let changed_text = replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW a_view AS SELECT x, x AS y FROM first_table;",
    );
    let changed = ("R__view.sql", changed_text.as_str());
    assert_eq!(
        db.migrate(&[v1, changed])
            .await
            .unwrap()
            .migrations_executed,
        1
    );
    // A placeholder's value is part of the checksum.
    let placed_text = replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW p_view AS SELECT ${n} AS n;",
    );
    let placed = ("R__placed.sql", placed_text.as_str());
    let files = [v1, changed, placed];
    let with = |n: &str| db.builder(&files).placeholder("n", n);
    assert_eq!(with("1").migrate().await.unwrap()[0].migrations_executed, 1);
    assert_eq!(with("1").migrate().await.unwrap()[0].migrations_executed, 0);
    assert_eq!(with("2").migrate().await.unwrap()[0].migrations_executed, 1);
    assert_eq!(db.numbers("SELECT n FROM p_view").await, [2]);
    let history = db.history().await;
    let placed_rows: Vec<&Row> = history
        .iter()
        .filter(|r| r.script == "R__placed.sql")
        .collect();
    assert_eq!(placed_rows.len(), 2);
    assert_eq!(
        placed_rows[1].checksum,
        Some(flyway_checksum(&replace_view(
            server.dialect,
            "CREATE OR REPLACE VIEW p_view AS SELECT 2 AS n;"
        )))
    );
    let info = with("2").info().await.unwrap();
    let states: Vec<MigrationState> = info[0].migrations.iter().map(|m| m.state).collect();
    assert_eq!(
        states,
        [
            MigrationState::Success,
            MigrationState::Superseded,
            MigrationState::Success,
            MigrationState::Superseded,
            MigrationState::Success,
        ]
    );
    // Changed again: info says the applied one is outdated and the file pending.
    let info = with("3").info().await.unwrap();
    let last: Vec<MigrationState> = info[0].migrations.iter().map(|m| m.state).collect();
    assert_eq!(
        last[last.len() - 2..],
        [MigrationState::Outdated, MigrationState::Pending]
    );
    db.lines();
    say(
        server.dialect,
        "repeatables: run again on a change, placeholders included",
    );
}

/// `baseline`, and `baseline_on_migrate`, as Flyway does them.
async fn baseline(server: &Server) {
    let db = Db::fresh(server, "baseline").await;
    db.sql("CREATE TABLE legacy (x BIGINT)").await;
    let v1 = ("V1__legacy.sql", "CREATE TABLE legacy (x BIGINT);");
    let v2 = ("V2__new.sql", "CREATE TABLE new_table (x BIGINT);");
    let result = db.builder(&[v1, v2]).baseline().await.unwrap();
    assert!(result[0].successfully_baselined);
    assert_eq!(result[0].baseline_version.as_deref(), Some("1"));
    let lines = db.lines();
    assert_line(
        &lines,
        Level::INFO,
        &format!(
            "Creating Schema History table {} with baseline ...",
            db.table()
        ),
    );
    assert_line(
        &lines,
        Level::INFO,
        "Successfully baselined schema with version: 1",
    );
    assert_eq!(
        db.history().await,
        [row(
            1,
            Some("1"),
            "<< Flyway Baseline >>",
            "BASELINE",
            "<< Flyway Baseline >>",
            None,
            db.user(),
            true
        )]
    );
    // Again: skipped.
    db.builder(&[v1, v2]).baseline().await.unwrap();
    assert_line(
        &db.lines(),
        Level::INFO,
        &format!(
            "Schema history table {} already initialized with (1,<< Flyway Baseline >>). \
             Skipping.",
            db.table()
        ),
    );
    // With another version: refused.
    let error = migration_error(db.builder(&[v1, v2]).baseline_version("2").baseline().await);
    assert_eq!(
        error,
        MigrationError::Other(format!(
            "Unable to baseline schema history table {} with (2,<< Flyway Baseline >>) as it has \
             already been baselined with (1,<< Flyway Baseline >>)\nNeed to reset your \
             baseline? Learn more: https://help.red-gate.com/help/flyway-cli13/help_10.aspx?\
             topic=rebaselining",
            db.table()
        ))
    );
    // Migrate applies only what is above the baseline.
    let result = db.migrate(&[v1, v2]).await.unwrap();
    assert_eq!(result.migrations_executed, 1);
    assert!(db.has("new_table").await);
    db.lines();

    // baseline_on_migrate on a schema with objects.
    let other = Db::fresh(server, "baseline_on_migrate").await;
    other.sql("CREATE TABLE legacy (x BIGINT)").await;
    let result = other
        .builder(&[v1, v2])
        .baseline_on_migrate(true)
        .migrate()
        .await
        .unwrap();
    assert_eq!(result[0].migrations_executed, 1);
    let kinds: Vec<String> = other.history().await.into_iter().map(|r| r.kind).collect();
    assert_eq!(kinds, ["BASELINE", "SQL"]);
    other.lines();
    // ... and on an empty one: no baseline row, Flyway's line.
    let empty = Db::fresh(server, "baseline_empty").await;
    empty
        .builder(&[v1, v2])
        .baseline_on_migrate(true)
        .migrate()
        .await
        .unwrap();
    assert_line(
        &empty.lines(),
        Level::INFO,
        &format!(
            "Schema {} is empty; a baseline marker will not be added to Flyway's schema history \
             table. A baseline or migration script with a lower version than the baseline \
             version may execute if available. Check the connection's schema if this is not \
             intended. See https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=\
             baseline-on-migrate for more info",
            empty.schema()
        ),
    );
    assert_eq!(empty.history().await.len(), 2);
    say(server.dialect, "baseline, and baseline_on_migrate");
}

/// `validate` and `info` write nothing; `target` stops where it says.
async fn commands(server: &Server) {
    let db = Db::fresh(server, "commands").await;
    let files = [
        ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);"),
        ("V2__second.sql", "CREATE TABLE second_table (x BIGINT);"),
        ("V3__third.sql", "CREATE TABLE third_table (x BIGINT);"),
    ];
    // `validate` on its own counts pending files as problems, as Flyway's does.
    let error = migration_error(db.builder(&files).validate().await);
    let pending = |v: &str| {
        format!(
            "Detected resolved migration not applied to database: {v}.\nTo fix this error, \
             either run migrate, or set 'ignore_migration_patterns' to '*:pending'."
        )
    };
    assert_eq!(
        error.to_string(),
        validate_failed(&[pending("1"), pending("2"), pending("3")])
    );
    let info = db.builder(&files).info().await.unwrap();
    assert!(info[0].schema_version.is_none());
    assert!(
        info[0]
            .migrations
            .iter()
            .all(|m| m.state == MigrationState::Pending)
    );
    assert!(
        !db.has("flyway_schema_history").await,
        "validate and info write nothing"
    );
    let result = db.builder(&files).target("2").migrate().await.unwrap();
    assert_eq!(result[0].target_schema_version.as_deref(), Some("2"));
    let info = db.builder(&files).target("2").info().await.unwrap();
    let states: Vec<MigrationState> = info[0].migrations.iter().map(|m| m.state).collect();
    assert_eq!(
        states,
        [
            MigrationState::Success,
            MigrationState::Success,
            MigrationState::AboveTarget
        ]
    );
    // A target with no file: refused, unless it ends in `?`.
    let error = migration_error(db.builder(&files).target("9").migrate().await);
    assert_eq!(
        error,
        MigrationError::Other(
            "No migration with a target version 9 could be found. Ensure target is specified \
             correctly and the migration exists."
                .to_owned()
        )
    );
    let result = db.builder(&files).target("9?").migrate().await.unwrap();
    assert_eq!(result[0].migrations_executed, 1);
    let result = db.builder(&files).validate().await.unwrap();
    assert_eq!(result[0].validate_count, 3);
    db.lines();
    say(server.dialect, "validate, info and target");
}

/// Flyway 13.10.3 reads an ignore pattern, the target and the baseline version only when a
/// command needs them, once it has connected: a value it can't read is refused by those
/// commands alone, as Flyway's own error, between Java's lines; the other commands run. The
/// same steps run against real Flyway in `flyway_twins.rs` (`refused_settings`).
async fn settings_read_when_needed(server: &Server) {
    let db = Db::fresh(server, "settings_read").await;
    let files = [("V1__first.sql", "CREATE TABLE first_table (x BIGINT);")];
    let bad_pattern = MigrationError::Other(
        "Invalid migration state 'bogus'. Valid states are: [*, missing, pending, ignored, \
         future]"
            .to_owned(),
    );
    let bad_version = MigrationError::Other(
        "Version may only contain 0..9 and . (dot). Invalid version: abc".to_owned(),
    );
    let (label, database) = (db.label(), db.database_line().await);
    let pattern = |b: MigratorBuilder| b.ignore_migration_patterns(["*:bogus"]);

    // info reads the target only.
    pattern(db.builder(&files))
        .baseline_version("abc")
        .info()
        .await
        .unwrap();
    db.lines();
    let error = migration_error(db.builder(&files).target("abc").info().await);
    assert_eq!(error, bad_version);
    assert_eq!(
        shown(db.lines()),
        vec![
            (Level::INFO, format!("Reading {label}")),
            (Level::INFO, database.clone()),
            (Level::ERROR, format!("Reading {label} failed")),
        ]
    );
    // Java's last line comes after the target's span, as after Java's MDC.
    assert_eq!(
        outside_spans(&label),
        [(
            Level::ERROR,
            format!("Stopped at {label}; already read: []")
        )]
    );

    // validate reads the patterns and the target, not the baseline version.
    let error = migration_error(pattern(db.builder(&files)).validate().await);
    assert_eq!(error, bad_pattern);
    assert_eq!(
        shown(db.lines()),
        vec![
            (Level::INFO, format!("Validating {label}")),
            (Level::INFO, database.clone()),
            (Level::ERROR, format!("Validating {label} failed")),
        ]
    );
    assert_eq!(
        outside_spans(&label),
        [(
            Level::ERROR,
            format!("Stopped at {label}; already validated: []")
        )]
    );
    let error = migration_error(db.builder(&files).target("abc").validate().await);
    assert_eq!(error, bad_version);
    let error = migration_error(db.builder(&files).baseline_version("abc").validate().await);
    assert!(
        matches!(error, MigrationError::Validate { .. }),
        "the pending file fails validation, as without the setting: {error:?}"
    );

    // repair reads the patterns, for each migration it looks at.
    db.builder(&files)
        .target("abc")
        .baseline_version("abc")
        .repair()
        .await
        .unwrap();
    let error = migration_error(pattern(db.builder(&files)).repair().await);
    assert_eq!(error, bad_pattern);

    // baseline reads the baseline version only.
    let error = migration_error(db.builder(&files).baseline_version("abc").baseline().await);
    assert_eq!(error, bad_version);
    assert!(!db.has("flyway_schema_history").await, "nothing written");

    // migrate reads the patterns (to validate first) and the target; the baseline version only
    // when it baselines.
    let error = migration_error(pattern(db.builder(&files)).migrate().await);
    assert_eq!(error, bad_pattern);
    let error = migration_error(db.builder(&files).target("abc").migrate().await);
    assert_eq!(error, bad_version);
    assert!(!db.has("flyway_schema_history").await, "nothing written");
    let result = db
        .builder(&files)
        .baseline_version("abc")
        .migrate()
        .await
        .unwrap();
    assert_eq!(result[0].migrations_executed, 1);
    let error = migration_error(pattern(db.builder(&files)).target("abc").baseline().await);
    assert!(
        error.to_string().starts_with(&format!(
            "Unable to baseline schema history table {} as it already contains migrations",
            db.table()
        )),
        "{error}"
    );
    db.sql("DROP TABLE flyway_schema_history").await;
    let error = migration_error(
        db.builder(&files)
            .baseline_on_migrate(true)
            .baseline_version("abc")
            .migrate()
            .await,
    );
    assert_eq!(error, bad_version);
    db.lines();
    say(
        server.dialect,
        "a pattern, target or baseline version Flyway can't read: refused where Flyway reads it",
    );
}

/// Statements with bodies, comments and strings holding semicolons; query results logged as
/// Flyway's table; the database's warnings logged as Flyway logs them.
async fn statements(server: &Server) {
    let db = Db::fresh(server, "statements").await;
    let file = match server.dialect {
        Dialect::Postgres => (
            "V1__function.sql",
            "-- a comment; with a semicolon\nCREATE TABLE t (x TEXT);\n\
             INSERT INTO t VALUES ('a;b'), ($$c;d$$);\n\
             CREATE FUNCTION f() RETURNS INT AS $body$\nBEGIN\n  RETURN 1;\nEND;\n$body$ \
             LANGUAGE plpgsql;\n\
             DO $$ BEGIN RAISE NOTICE 'hello from a notice'; END $$;\n\
             SELECT x FROM t ORDER BY x;\n",
        ),
        Dialect::MySql | Dialect::MariaDb => (
            "V1__procedure.sql",
            "-- a comment; with a semicolon\nCREATE TABLE t (x TEXT);\n\
             INSERT INTO t VALUES ('a;b'), ('c;d');\n\
             DELIMITER //\nCREATE PROCEDURE p() BEGIN\n  SELECT 1;\nEND //\nDELIMITER ;\n\
             CREATE TABLE IF NOT EXISTS t (x TEXT);\n\
             SELECT x FROM t ORDER BY x;\n",
        ),
        // A trigger's body holds statements, and CASE ... END, up to its END: one statement.
        Dialect::Sqlite => (
            "V1__trigger.sql",
            "-- a comment; with a semicolon\nCREATE TABLE t (x TEXT);\n\
             INSERT INTO t VALUES ('a;b'), ('c;d');\n\
             CREATE TRIGGER t_kept AFTER UPDATE ON t BEGIN\n  \
             UPDATE t SET x = CASE WHEN x = 'END;' THEN 'still; inside' ELSE x END WHERE 0;\n  \
             SELECT 1;\nEND;\n\
             SELECT x FROM t ORDER BY x;\n",
        ),
    };
    db.migrate(&[file]).await.unwrap();
    assert_eq!(db.numbers("SELECT COUNT(*) FROM t").await, [2]);
    let lines = db.lines();
    assert_line(
        &lines,
        Level::INFO,
        "+-----+\n| x   |\n+-----+\n| a;b |\n| c;d |\n+-----+\n",
    );
    match server.dialect {
        Dialect::Postgres => assert_line(&lines, Level::INFO, "DB: hello from a notice"),
        Dialect::MySql | Dialect::MariaDb => assert_line(
            &lines,
            Level::WARN,
            "DB: Table 't' already exists (SQL State:  - Error Code: 1050)",
        ),
        // SQLite has no warnings to pass on.
        Dialect::Sqlite => {
            assert!(
                !lines.iter().any(|(_, m)| m.starts_with("DB: ")),
                "{lines:#?}"
            );
            assert_eq!(
                db.numbers("SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger'")
                    .await,
                [1]
            );
        }
    }
    // PostgreSQL's COPY ... FROM STDIN, with its data in the file, as Flyway runs it.
    if server.dialect == Dialect::Postgres {
        let copy = Db::fresh(server, "statements_copy").await;
        copy.migrate(&[(
            "V1__copy.sql",
            "CREATE TABLE c (a INT, b TEXT);\nCOPY c (a, b) FROM stdin;\n1\tone\n\
             2\ttwo; still two\n\\.\nINSERT INTO c VALUES (3, 'three');\n",
        )])
        .await
        .unwrap();
        assert_eq!(copy.numbers("SELECT a FROM c ORDER BY a").await, [1, 2, 3]);
        assert_line(&copy.lines(), Level::DEBUG, "2 rows affected");
    }
    // outputQueryResults off: no table.
    let quiet = Db::fresh(server, "statements_quiet").await;
    quiet
        .builder(&[("V1__q.sql", "SELECT 1 AS one;")])
        .output_query_results(false)
        .migrate()
        .await
        .unwrap();
    assert!(!quiet.lines().iter().any(|(_, m)| m.starts_with("+--")));
    say(
        server.dialect,
        "statements: bodies, strings, results and warnings",
    );
}

/// PostgreSQL's statements that can't run in a transaction run outside one, marked so, as does
/// SQLite's `PRAGMA foreign_keys` (which SQLite ignores in a transaction); a file mixing both
/// kinds is refused; `.sql.conf` decides too.
async fn outside_a_transaction(server: &Server) {
    let v1 = ("V1__table.sql", "CREATE TABLE t (x BIGINT);");
    if server.dialect == Dialect::Postgres {
        let db = Db::fresh(server, "outside").await;
        let v2 = ("V2__index.sql", "CREATE INDEX CONCURRENTLY t_x ON t (x);");
        db.migrate(&[v1, v2]).await.unwrap();
        assert_line(
            &db.lines(),
            Level::INFO,
            &format!(
                "Migrating schema {} to version \"2 - index\" [non-transactional]",
                db.schema()
            ),
        );
        let mixed = (
            "V3__mixed.sql",
            "CREATE TABLE u (x BIGINT);\nCREATE INDEX CONCURRENTLY u_x ON u (x);",
        );
        let error = migration_error(db.migrate(&[v1, v2, mixed]).await);
        assert_eq!(
            error,
            MigrationError::Other(
                "Detected both transactional and non-transactional statements within the same \
                 migration (even though mixed is false). Offending statement found at line 2: \
                 CREATE INDEX CONCURRENTLY u_x ON u (x) [non-transactional]"
                    .to_owned()
            )
        );
        assert!(!db.has("u").await);
        // ... allowed with `mixed`.
        let result = db
            .builder(&[v1, v2, mixed])
            .mixed(true)
            .migrate()
            .await
            .unwrap();
        assert_eq!(result[0].migrations_executed, 1);
        db.lines();
        // A failing statement outside a transaction: Flyway's failed row is written in its
        // lock's transaction, which the failure rolls back.
        let failing = (
            "V4__failing.sql",
            "CREATE INDEX CONCURRENTLY nope_x ON nope (x);",
        );
        let error = migration_error(db.migrate(&[v1, v2, mixed, failing]).await);
        assert!(
            matches!(
                error,
                MigrationError::Failed {
                    rolled_back: false,
                    ..
                }
            ),
            "{error:?}"
        );
        assert_line(
            &db.lines(),
            Level::ERROR,
            &format!(
                "Migration of schema {} to version \"4 - failing\" [non-transactional] failed! \
                 Please restore backups and roll back database and code!",
                db.schema()
            ),
        );
        assert_eq!(db.history().await.len(), 3);
        // Under the session lock nothing rolls the failed row back: it stays, and the next run
        // refuses until repair removes it.
        let error = migration_error(
            db.builder(&[v1, v2, mixed, failing])
                .postgresql_transactional_lock(false)
                .migrate()
                .await,
        );
        assert!(
            matches!(
                error,
                MigrationError::Failed {
                    rolled_back: false,
                    ..
                }
            ),
            "{error:?}"
        );
        let history = db.history().await;
        assert_eq!(
            (history.len(), history[3].success),
            (4, false),
            "{history:?}"
        );
        assert!(matches!(
            migration_error(db.migrate(&[v1, v2, mixed, failing]).await),
            MigrationError::Validate { .. }
        ));
        let repaired = db.builder(&[v1, v2, mixed]).repair().await.unwrap();
        assert_eq!(repaired[0].migrations_removed.len(), 1);
        assert_eq!(db.history().await.len(), 3);
        db.lines();
    }
    if server.dialect == Dialect::Sqlite {
        let db = Db::fresh(server, "outside_pragma").await;
        let v2 = ("V2__pragma.sql", "PRAGMA foreign_keys = OFF;");
        let v3 = (
            "V3__seen.sql",
            "CREATE TABLE seen AS SELECT foreign_keys AS fk FROM pragma_foreign_keys;",
        );
        db.migrate(&[v1, v2, v3]).await.unwrap();
        assert_line(
            &db.lines(),
            Level::INFO,
            "Migrating schema \"main\" to version \"2 - pragma\" [non-transactional]",
        );
        // It took: the files after it run on the same connection, foreign keys off.
        assert_eq!(db.numbers("SELECT fk FROM seen").await, [0]);
        let mixed = (
            "V4__mixed.sql",
            "CREATE TABLE u (x BIGINT);\nPRAGMA foreign_keys = ON;",
        );
        let error = migration_error(db.migrate(&[v1, v2, v3, mixed]).await);
        assert_eq!(
            error,
            MigrationError::Other(
                "Detected both transactional and non-transactional statements within the same \
                 migration (even though mixed is false). Offending statement found at line 2: \
                 PRAGMA foreign_keys = ON [non-transactional]"
                    .to_owned()
            )
        );
        assert!(!db.has("u").await);
        let result = db
            .builder(&[v1, v2, v3, mixed])
            .mixed(true)
            .migrate()
            .await
            .unwrap();
        assert_eq!(result[0].migrations_executed, 1);
        assert!(db.has("u").await);
        db.lines();
        // A file outside a transaction fails: Flyway, which takes no lock on SQLite, then rolls
        // back a connection in auto-commit mode, and logs the driver's refusal as its line alone
        // (the error goes with it, as fields here). Found by the twin runs.
        let failing = (
            "V5__failing.sql",
            "INSERT INTO u VALUES (1);\nINSERT INTO nope VALUES (1);",
        );
        let failing_conf = ("V5__failing.sql.conf", "executeInTransaction=false\n");
        let error = migration_error(
            db.migrate(&[v1, v2, v3, mixed, failing, failing_conf])
                .await,
        );
        assert!(
            matches!(
                error,
                MigrationError::Failed {
                    rolled_back: false,
                    ..
                }
            ),
            "{error:?}"
        );
        assert_line(&db.lines(), Level::ERROR, "Unable to rollback transaction");
    }
    // `.sql.conf` takes a file out of its transaction.
    let conf = Db::fresh(server, "outside_conf").await;
    conf.migrate(&[
        v1,
        ("V2__conf.sql", "INSERT INTO t VALUES (1);"),
        ("V2__conf.sql.conf", "executeInTransaction=false\n"),
    ])
    .await
    .unwrap();
    assert_line(
        &conf.lines(),
        Level::INFO,
        &format!(
            "Migrating schema {} to version \"2 - conf\" [non-transactional]",
            conf.schema()
        ),
    );
    // sqlx's `-- no-transaction` first line, kept from the releases before Flyway's rules.
    let marked = Db::fresh(server, "outside_marked").await;
    marked
        .migrate(&[
            v1,
            (
                "V2__marked.sql",
                "-- no-transaction\nINSERT INTO t VALUES (1);",
            ),
        ])
        .await
        .unwrap();
    assert_line(
        &marked.lines(),
        Level::INFO,
        &format!(
            "Migrating schema {} to version \"2 - marked\" [non-transactional]",
            marked.schema()
        ),
    );
    say(server.dialect, "statements outside a transaction");
}

/// The lock: Flyway's PostgreSQL advisory lock number and MySQL lock name; held elsewhere, it
/// is waited for, and on PostgreSQL given up after `lock_retry_count`. Flyway takes no lock on
/// SQLite; ekbatan's is the file's write lock (`BEGIN IMMEDIATE`), waited for as MySQL's is.
async fn lock(server: &Server) {
    let db = Db::fresh(server, "locked").await;
    let v1 = ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);");
    match server.dialect {
        Dialect::Postgres => {
            // 0x466C79776179 + "\"public\".\"flyway_schema_history\"".hashCode()
            let number =
                0x466C_7977_6179_i64 + i64::from(java_hash("\"public\".\"flyway_schema_history\""));
            let holder = server.session(&db.name).await;
            holder
                .run(&format!("SELECT pg_advisory_lock({number})"))
                .await;
            let started = Instant::now();
            let error = migration_error(db.builder(&[v1]).lock_retry_count(1).migrate().await);
            assert_eq!(
                error,
                MigrationError::Other(
                    "Number of retries exceeded while attempting to acquire PostgreSQL advisory \
                     lock. Configure the number of retries with the 'lock_retry_count' \
                     configuration option: https://help.red-gate.com/help/flyway-cli13/\
                     help_10.aspx?topic=reference/configuration/flyway-namespace/\
                     flyway-lock-retry-count-setting"
                        .to_owned()
                )
            );
            assert!(started.elapsed() >= Duration::from_secs(1));
            reads_without_the_lock(&db, &[v1]).await;
            // `lock_retry_count(-1)`: no limit, waited for past the one try above.
            let unlimited = Db::fresh(server, "locked_unlimited").await;
            let other = server.session(&unlimited.name).await;
            other
                .run(&format!("SELECT pg_advisory_lock({number})"))
                .await;
            let patient = tokio::spawn(unlimited.builder(&[v1]).lock_retry_count(-1).migrate());
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert!(!patient.is_finished(), "ran while the lock was held");
            other
                .run(&format!("SELECT pg_advisory_unlock({number})"))
                .await;
            assert_eq!(patient.await.unwrap().unwrap()[0].migrations_executed, 1);
            unlimited.lines();
            // repair and baseline take it (ledger L7): refused after one more try.
            assert_eq!(
                migration_error(db.builder(&[v1]).lock_retry_count(1).repair().await),
                error
            );
            assert_eq!(
                migration_error(db.builder(&[v1]).lock_retry_count(1).baseline().await),
                error
            );
            // Waited for while held, then taken.
            db.lines();
            let waiting = tokio::spawn(db.builder(&[v1]).migrate());
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(!waiting.is_finished(), "ran while the lock was held");
            holder
                .run(&format!("SELECT pg_advisory_unlock({number})"))
                .await;
            assert_eq!(waiting.await.unwrap().unwrap()[0].migrations_executed, 1);
        }
        Dialect::MySql | Dialect::MariaDb => {
            let name = format!(
                "Flyway-{}",
                java_hash(&format!("`{}`.`flyway_schema_history`", db.name))
            );
            let holder = server.session(&db.name).await;
            assert_eq!(
                holder.texts(&format!("SELECT GET_LOCK('{name}', 0)")).await,
                ["1"]
            );
            reads_without_the_lock(&db, &[v1]).await;
            db.lines();
            let waiting = tokio::spawn(db.builder(&[v1]).migrate());
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(!waiting.is_finished(), "ran while the lock was held");
            holder.run(&format!("SELECT RELEASE_LOCK('{name}')")).await;
            assert_eq!(waiting.await.unwrap().unwrap()[0].migrations_executed, 1);
            // repair and baseline take it too (ledger L7), each on a database of its own.
            let repair_db = Db::fresh(server, "locked_repair").await;
            let (repair_holder, repair_lock) = hold_mysql_lock(server, &repair_db).await;
            let repairing = tokio::spawn(repair_db.builder(&[v1]).repair());
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(!repairing.is_finished(), "repaired while the lock was held");
            repair_holder
                .run(&format!("SELECT RELEASE_LOCK('{repair_lock}')"))
                .await;
            repairing.await.unwrap().unwrap();
            repair_db.lines();
            let baseline_db = Db::fresh(server, "locked_baseline").await;
            let (baseline_holder, baseline_lock) = hold_mysql_lock(server, &baseline_db).await;
            let baselining = tokio::spawn(baseline_db.builder(&[v1]).baseline());
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(
                !baselining.is_finished(),
                "baselined while the lock was held"
            );
            baseline_holder
                .run(&format!("SELECT RELEASE_LOCK('{baseline_lock}')"))
                .await;
            baselining.await.unwrap().unwrap();
            baseline_db.lines();
        }
        Dialect::Sqlite => {
            let holder = hold_sqlite_lock(server, &db).await;
            reads_without_the_lock(&db, &[v1]).await;
            db.lines();
            // Held past the 5 seconds a statement waits (busy_timeout): the lock waits on.
            let waiting = tokio::spawn(db.builder(&[v1]).migrate());
            tokio::time::sleep(Duration::from_secs(6)).await;
            assert!(!waiting.is_finished(), "ran while the lock was held");
            holder.run("ROLLBACK").await;
            assert_eq!(waiting.await.unwrap().unwrap()[0].migrations_executed, 1);
            // repair and baseline take it too, each on a database of its own.
            let repair_db = Db::fresh(server, "locked_repair").await;
            let repair_holder = hold_sqlite_lock(server, &repair_db).await;
            let repairing = tokio::spawn(repair_db.builder(&[v1]).repair());
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(!repairing.is_finished(), "repaired while the lock was held");
            repair_holder.run("ROLLBACK").await;
            repairing.await.unwrap().unwrap();
            repair_db.lines();
            let baseline_db = Db::fresh(server, "locked_baseline").await;
            let baseline_holder = hold_sqlite_lock(server, &baseline_db).await;
            let baselining = tokio::spawn(baseline_db.builder(&[v1]).baseline());
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(
                !baselining.is_finished(),
                "baselined while the lock was held"
            );
            baseline_holder.run("ROLLBACK").await;
            baselining.await.unwrap().unwrap();
            baseline_db.lines();
        }
    }
    // Nothing at INFO or above says the run waited (ledger L8): its lines are a run's lines.
    let (label, schema, table) = (db.label(), db.schema(), db.table());
    let lines = db.lines();
    if server.dialect == Dialect::Sqlite {
        // Where Flyway's DEBUG line says SQLite can't be locked (ledger W9).
        assert_line(
            &lines,
            Level::DEBUG,
            &format!(
                "Locked {table} with SQLite's write lock on the file (BEGIN IMMEDIATE): a \
                 concurrent migration waits for it."
            ),
        );
    }
    assert_eq!(
        shown(lines),
        [
            (Level::INFO, format!("Migrating {label}")),
            (Level::INFO, db.database_line().await),
            (
                Level::INFO,
                format!("Schema history table {table} does not exist yet")
            ),
            (
                Level::INFO,
                "Successfully validated 1 migration (execution time <time>)".to_owned()
            ),
            (
                Level::INFO,
                format!("Creating Schema History table {table} ...")
            ),
            (
                Level::INFO,
                format!("Current version of schema {schema}: << Empty Schema >>")
            ),
            (
                Level::INFO,
                format!("Migrating schema {schema} to version \"1 - first\"")
            ),
            (
                Level::INFO,
                format!(
                    "Successfully applied 1 migration to schema {schema}, now at version v1 \
                     (execution time <time>)"
                )
            ),
            (Level::INFO, format!("{label} is at version 1 (1 applied)")),
        ]
    );
    say(
        server.dialect,
        if server.dialect == Dialect::Sqlite {
            "the lock: the file's write lock (Flyway has none on SQLite), waited for"
        } else {
            "the lock: Flyway's own, waited for"
        },
    );
}

/// `create_schemas` is off unless set, where Flyway's is on (the user's rule, 2026-10-18: "if an
/// schema does not exist, people should manually create it, automatic is not good"). PostgreSQL
/// only: there a connection can point at a schema that isn't there; a MySQL URL naming no database
/// is refused when connecting.
async fn missing_schema_is_not_created(server: &Server) {
    let one = [("V1__one.sql", "CREATE TABLE one (x INT);")];
    let pointing_at = |db: &Db<'_>, schema: &str| {
        let mut config = server.config(&db.name);
        config
            .data_source_properties
            .push(("options".to_owned(), format!("-c search_path={schema}")));
        Migrator::builder()
            .with_target(Migrator::named_target(
                ShardIdentifier::new(0, 0),
                &db.name,
                config,
            ))
            .locations([db.folder(&one)])
    };
    let schema_is_there = |db: &Db<'_>| {
        let db = db.name.clone();
        async move {
            server
                .numbers(
                    &db,
                    "SELECT count(*) FROM information_schema.schemata WHERE schema_name = 'app'",
                )
                .await
        }
    };

    // migrate: Flyway's warning, then the database's own error; no schema made.
    let db = Db::fresh(server, "schema_not_made").await;
    let error = pointing_at(&db, "app").migrate().await.unwrap_err();
    let said = error.to_string();
    assert!(said.contains("schema \"app\" does not exist"), "{said}");
    assert_line(
        &db.lines(),
        Level::WARN,
        "The configuration option 'create_schemas' is false.\nHowever, the schema history table \
         still needs a schema to reside in.\nYou must manually create a schema for the schema \
         history table to reside in.\nSee https://help.red-gate.com/help/flyway-cli13/help_10.\
         aspx?topic=flyway-concepts/migrations",
    );
    assert_eq!(schema_is_there(&db).await, [0]);
    // Made by hand, the same run goes through.
    db.sql("CREATE SCHEMA app").await;
    pointing_at(&db, "app").migrate().await.unwrap();
    db.lines();
    // Asked for, it is made, with Flyway's marker row.
    let asked = Db::fresh(server, "schema_made_asked").await;
    pointing_at(&asked, "app")
        .create_schemas(true)
        .migrate()
        .await
        .unwrap();
    assert_eq!(schema_is_there(&asked).await, [1]);
    asked.lines();

    // baseline: Flyway's other warning (ledger W3) when the schema is missing, then the error...
    let missing = Db::fresh(server, "baseline_schema_missing").await;
    let error = pointing_at(&missing, "app").baseline().await.unwrap_err();
    let said = error.to_string();
    assert!(said.contains("schema \"app\" does not exist"), "{said}");
    assert_line(
        &missing.lines(),
        Level::WARN,
        "The configuration option 'create_schemas' is false.\nEven though the migrator is \
         configured not to create any schemas, the schema history table still needs a schema to \
         reside in.\nYou must manually create a schema for the schema history table to reside \
         in.\nSee https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=\
         flyway-concepts/migrations",
    );
    // ...and no warning with the schema there, where Flyway warns whenever the setting is off.
    let kept = Db::fresh(server, "baseline_not_created").await;
    kept.builder(&one).baseline().await.unwrap();
    let lines = kept.lines();
    assert!(
        !lines.iter().any(|(level, _)| *level == Level::WARN),
        "{lines:#?}"
    );
}

/// Takes the migrator's MySQL / MariaDB lock for `db` on a session of the test's own.
async fn hold_mysql_lock(server: &Server, db: &Db<'_>) -> (Session, String) {
    let name = format!(
        "Flyway-{}",
        java_hash(&format!("`{}`.`flyway_schema_history`", db.name))
    );
    let holder = server.session(&db.name).await;
    assert_eq!(
        holder.texts(&format!("SELECT GET_LOCK('{name}', 0)")).await,
        ["1"]
    );
    (holder, name)
}

/// Takes SQLite's write lock on `db`'s file on a connection of the test's own (the file in WAL
/// mode first, as ekbatan opens it, so others still read).
async fn hold_sqlite_lock(server: &Server, db: &Db<'_>) -> Session {
    let holder = server.session(&db.name).await;
    holder
        .run("PRAGMA journal_mode = WAL; BEGIN IMMEDIATE;")
        .await;
    holder
}

/// `validate` and `info` take no lock (ledger L6): they end while another session holds it.
async fn reads_without_the_lock(db: &Db<'_>, files: &[(&str, &str)]) {
    let validated = tokio::time::timeout(
        Duration::from_secs(5),
        db.builder(files).lock_retry_count(1).validate(),
    )
    .await
    .expect("validate waited for the lock");
    // The file is pending: validate's own refusal, not the lock's.
    assert!(
        matches!(
            validated,
            Err(Error::Migration {
                source: MigrationError::Validate { .. },
                ..
            })
        ),
        "{validated:?}"
    );
    tokio::time::timeout(
        Duration::from_secs(5),
        db.builder(files).lock_retry_count(1).info(),
    )
    .await
    .expect("info waited for the lock")
    .unwrap();
}

/// A process stopped in the middle of a file: its connections go, the server ends their
/// sessions once the statement running is over, the lock goes with them, and the next start
/// goes on.
async fn killed_halfway(server: &Server) {
    let db = Db::fresh(server, "killed").await;
    let v1 = ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);");
    let (slow, sleeping) = match server.dialect {
        Dialect::Postgres => (
            (
                "V2__slow.sql",
                "CREATE TABLE slow (x BIGINT);\nSELECT pg_sleep(5);\n",
            ),
            "SELECT COUNT(*) FROM pg_stat_activity WHERE query = 'SELECT pg_sleep(5)'",
        ),
        Dialect::MySql | Dialect::MariaDb => (
            (
                "V2__slow.sql",
                "CREATE TABLE slow (x BIGINT);\nSELECT SLEEP(5);\n",
            ),
            "SELECT COUNT(*) FROM information_schema.processlist WHERE info = 'SELECT SLEEP(5)'",
        ),
        // No sleep in SQLite: counting to 15 million takes a few seconds. No list of what
        // runs either: V1's row, committed, says V2 comes next.
        Dialect::Sqlite => (
            (
                "V2__slow.sql",
                "CREATE TABLE slow (x BIGINT);\nWITH RECURSIVE n(x) AS (SELECT 1 UNION ALL \
                 SELECT x + 1 FROM n WHERE x < 15000000) SELECT COUNT(*) FROM n;\n",
            ),
            "SELECT COUNT(*) FROM sqlite_master WHERE name = 'flyway_schema_history' AND \
             (SELECT COUNT(*) FROM pragma_table_info('flyway_schema_history')) > 0",
        ),
    };
    let running = tokio::spawn(db.builder(&[v1, slow]).migrate());
    let deadline = Instant::now() + Duration::from_secs(30);
    while db.numbers(sleeping).await != [1]
        || (server.dialect == Dialect::Sqlite
            && db
                .numbers("SELECT COUNT(*) FROM flyway_schema_history WHERE version = '1'")
                .await
                != [1])
    {
        assert!(Instant::now() < deadline, "the file never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    if server.dialect == Dialect::Sqlite {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
    // What the file did so far: PostgreSQL's and SQLite's open transaction never commits (the
    // SQLite connection closes once the statement running is over, which rolls it back);
    // MySQL's and MariaDB's DDL committed on its own. No row either way.
    assert_eq!(db.has("slow").await, db.mysql());
    let fixed = (
        "V2__slow.sql",
        "CREATE TABLE IF NOT EXISTS slow (x BIGINT);\n",
    );
    let started = Instant::now();
    let result = db.migrate(&[v1, fixed]).await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "waited too long"
    );
    assert_eq!(result.migrations_executed, 1);
    let scripts: Vec<String> = db.history().await.into_iter().map(|r| r.script).collect();
    assert_eq!(scripts, ["V1__first.sql", "V2__slow.sql"]);
    assert!(db.has("slow").await);
    db.lines();
    say(
        server.dialect,
        "a process killed halfway: the next start goes on",
    );
}

/// Eight processes migrating every shard at once: each file runs once.
async fn several_at_once(cluster: &Cluster) {
    let dialect = cluster.dialect;
    let mut targets = Vec::new();
    for shard in &cluster.shards {
        let name = format!("at_once_{}_{}", tag(dialect), shard.shard.group);
        if dialect != Dialect::Sqlite {
            shard
                .server
                .run_sql(
                    shard.server.first_database,
                    &format!("CREATE DATABASE {name}"),
                )
                .await;
        }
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
                    "SELECT installed_rank FROM flyway_schema_history ORDER BY installed_rank"
                )
                .await,
            [1, 2, 3]
        );
        drain(name);
    }
    say(
        dialect,
        "eight processes at once, every shard: each file ran once",
    );
}

/// A real password, in no line logged and in no error, on a failure of each kind. SQLite has no
/// login: a password given is refused before anything opens, and not shown either.
async fn password_never_shown(server: &Server) {
    let db = Db::fresh(server, "password").await;
    let password = "Sup3r-S3cret-Pa55word-x7Q";
    let user = format!("migrator_{}", tag(server.dialect));
    match server.dialect {
        Dialect::Sqlite => {}
        Dialect::Postgres => {
            db.sql(&format!("CREATE USER {user} WITH PASSWORD '{password}'"))
                .await;
            db.sql(&format!("ALTER DATABASE {} OWNER TO {user}", db.name))
                .await;
            db.sql(&format!("GRANT ALL ON SCHEMA public TO {user}"))
                .await;
        }
        Dialect::MySql | Dialect::MariaDb => {
            db.sql(&format!(
                "CREATE USER '{user}'@'%' IDENTIFIED BY '{password}'"
            ))
            .await;
            db.sql(&format!("GRANT ALL ON {}.* TO '{user}'@'%'", db.name))
                .await;
        }
    }
    let sqlite = server.dialect == Dialect::Sqlite;
    let target = |password: &str| {
        let mut config = server.config(&db.name);
        if !sqlite || password != PASSWORD_NOT_GIVEN {
            config.username = Some(user.clone());
            config.password = Some(password.to_owned());
        }
        Migrator::named_target(ShardIdentifier::new(0, 0), &db.name, config)
    };
    let login = if sqlite { PASSWORD_NOT_GIVEN } else { password };
    // A run that succeeds first: its result is shown below too.
    let good = db.folder(&[("V1__first.sql", "CREATE TABLE first_table (x BIGINT);")]);
    let done = Migrator::builder()
        .with_target(target(login))
        .locations([good])
        .migrate()
        .await
        .unwrap();
    let dir = db.folder(&[
        ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);"),
        ("V2__bad.sql", "INSERT INTO nope VALUES (1);"),
    ]);
    let failed = Migrator::builder()
        .with_target(target(if sqlite { PASSWORD_NOT_GIVEN } else { password }))
        .locations([dir.clone()])
        .migrate()
        .await;
    // On SQLite, any password is the wrong one.
    let wrong = if sqlite {
        password
    } else {
        "Wr0ng-Pa55word-Not-This-One-z9"
    };
    let refused = Migrator::builder()
        .with_target(target(wrong))
        .locations([dir.clone()])
        .migrate()
        .await;
    assert!(matches!(
        failed,
        Err(Error::Migration {
            source: MigrationError::Failed { .. },
            ..
        })
    ));
    assert!(refused.is_err());
    let mut texts = vec![
        format!("{failed:?}"),
        format!("{refused:?}"),
        format!("{done:?}"),
    ];
    // The data source built from the same login, connected: none of its parts shows it.
    let mut config = server.config(&db.name);
    if !sqlite {
        config.username = Some(user.clone());
        config.password = Some(password.to_owned());
    }
    let provider = ConnectionProvider::from_config(&config).unwrap();
    let manager = AsyncTransactionManager::new(
        ShardIdentifier::new(0, 0),
        provider.clone(),
        Some(provider.clone()),
    );
    manager.begin().await.unwrap().rollback().await.unwrap();
    let registry = AsyncDatabaseRegistry::builder()
        .with_default_database(manager.clone())
        .build()
        .unwrap();
    texts.extend([
        format!("{config:?}"),
        format!("{provider:?}"),
        format!("{manager:?}"),
        format!("{:?}", manager.blocking()),
        format!("{registry:?}"),
        format!("{:?}", registry.blocking()),
    ]);
    registry.close().await;
    for result in [&failed, &refused] {
        if let Err(error) = result {
            texts.push(error.to_string());
        }
    }
    let logged = db.lines();
    assert!(logged.iter().any(|(level, _)| *level == Level::ERROR));
    texts.extend(logged.into_iter().map(|(_, line)| line));
    for text in &texts {
        assert!(!text.contains(password), "the password shown: {text}");
        assert!(!text.contains(wrong), "the wrong password shown: {text}");
    }
    say(
        server.dialect,
        "a real password: never in a line or an error",
    );
}

/// No login at all: SQLite's target in `password_never_shown`.
const PASSWORD_NOT_GIVEN: &str = "";

// -- what a run's result doesn't show: seen from inside the database ------------------------------

/// The first column of the first row a query gives, and the rest, as text.
async fn first_row(db: &Db<'_>, sql: &str) -> Vec<Option<String>> {
    db.server.rows(&db.name, sql).await.remove(0)
}

fn texts(values: &[&str]) -> Vec<Option<String>> {
    values.iter().map(|v| Some((*v).to_owned())).collect()
}

/// Whether a query runs for the test's own login (a table that may not be there).
async fn runs(server: &Server, database: &str, sql: &str) -> bool {
    match server.session(database).await {
        Session::Postgres(client) => client.simple_query(sql).await.is_ok(),
        Session::MySql(conn) => {
            use mysql_async::prelude::Queryable;
            conn.lock().await.query_drop(sql).await.is_ok()
        }
        Session::Sqlite(conn) => {
            use diesel::connection::SimpleConnection;
            let sql = sql.to_owned();
            tokio::task::spawn_blocking(move || conn.lock().unwrap().batch_execute(&sql).is_ok())
                .await
                .unwrap()
        }
    }
}

/// The connections and the session each file starts from. PostgreSQL runs the files on a
/// connection of their own while the other holds the lock, or on the one connection with the
/// session lock; MySQL and MariaDB run them on the connection holding the lock. What a file
/// changes in its session is put back before the next file and before a history row is
/// written. Each statement goes as plain text, not prepared; on MySQL and MariaDB the history
/// table is locked (`SELECT ... FOR UPDATE`) before each row is written. A row's
/// `execution_time` is in milliseconds, its `installed_on` the database's own time, in UTC.
/// SQLite runs the files on the one connection, as Flyway does, which puts nothing back there.
async fn connections_and_session(server: &Server) {
    match server.dialect {
        Dialect::Sqlite => {
            // One connection: a temporary table, a connection's own, is seen by the next file;
            // and a setting a file changes stays for the next one.
            let db = Db::fresh(server, "one_connection").await;
            db.migrate(&[
                (
                    "V1__mark.sql",
                    "CREATE TEMP TABLE marker AS SELECT 1 AS x;\nPRAGMA recursive_triggers = ON;",
                ),
                (
                    "V2__read.sql",
                    "CREATE TABLE seen AS SELECT (SELECT COUNT(*) FROM temp.marker) AS marked, \
                     (SELECT recursive_triggers FROM pragma_recursive_triggers) AS rt;",
                ),
            ])
            .await
            .unwrap();
            assert_eq!(
                first_row(&db, "SELECT marked, rt FROM seen").await,
                texts(&["1", "1"])
            );
        }
        Dialect::Postgres => {
            let held = "CREATE TABLE held AS SELECT \
                        (SELECT COUNT(*) FROM pg_locks WHERE locktype = 'advisory' \
                         AND pid = pg_backend_pid()) AS mine, \
                        (SELECT COUNT(*) FROM pg_locks WHERE locktype = 'advisory' AND granted \
                         AND database = (SELECT oid FROM pg_database \
                                         WHERE datname = current_database())) AS anyone;";
            // Flyway's default lock: held by the other connection, not the files' one.
            let two = Db::fresh(server, "two_connections").await;
            two.migrate(&[("V1__held.sql", held)]).await.unwrap();
            assert_eq!(
                first_row(&two, "SELECT mine, anyone FROM held").await,
                texts(&["0", "1"])
            );
            // The session lock: one connection, holding it while the file runs.
            let one = Db::fresh(server, "one_connection").await;
            one.builder(&[("V1__held.sql", held)])
                .postgresql_transactional_lock(false)
                .migrate()
                .await
                .unwrap();
            assert_eq!(
                first_row(&one, "SELECT mine, anyone FROM held").await,
                texts(&["1", "1"])
            );
            // `SET ROLE` in a file: the login is back before the next file, and before the
            // history row (a role with no rights on the table couldn't write it).
            server
                .run_sql(
                    server.first_database,
                    "DO $$ BEGIN CREATE ROLE x9_role; \
                     EXCEPTION WHEN duplicate_object THEN NULL; END $$",
                )
                .await;
            for transactional in [true, false] {
                let name = if transactional {
                    "role_back_two"
                } else {
                    "role_back_one"
                };
                let db = Db::fresh(server, name).await;
                db.builder(&[
                    ("V1__become.sql", "SET ROLE x9_role;"),
                    (
                        "V2__who.sql",
                        "CREATE TABLE who AS SELECT current_user::text AS name;",
                    ),
                ])
                .postgresql_transactional_lock(transactional)
                .migrate()
                .await
                .unwrap();
                assert_eq!(
                    db.server.texts(&db.name, "SELECT name FROM who").await,
                    [server.username]
                );
            }
            // Plain text: a prepared statement would be listed while it runs.
            let plain = Db::fresh(server, "plain_text").await;
            plain
                .migrate(&[(
                    "V1__plain.sql",
                    "CREATE TABLE plain AS SELECT COUNT(*) AS prepared \
                     FROM pg_prepared_statements WHERE statement LIKE '%plain_marker%';",
                )])
                .await
                .unwrap();
            assert_eq!(plain.numbers("SELECT prepared FROM plain").await, [0]);
        }
        Dialect::MySql | Dialect::MariaDb => {
            let db = Db::fresh(server, "one_connection").await;
            let lock = format!(
                "Flyway-{}",
                java_hash(&format!("`{}`.`flyway_schema_history`", db.name))
            );
            let held = format!(
                "CREATE TABLE held AS SELECT IS_USED_LOCK('{lock}') = CONNECTION_ID() AS mine;"
            );
            // The server's own log of every statement, as a table, for this run only.
            let admin = server.session(server.first_database).await;
            admin.run("SET GLOBAL log_output = 'TABLE'").await;
            admin.run("TRUNCATE TABLE mysql.general_log").await;
            admin.run("SET GLOBAL general_log = 'ON'").await;
            let migrated = db
                .migrate(&[
                    ("V1__held.sql", &held),
                    (
                        "V2__plain.sql",
                        "CREATE TABLE plain (x INT) COMMENT 'plain_marker';",
                    ),
                ])
                .await;
            admin.run("SET GLOBAL general_log = 'OFF'").await;
            let logged = admin
                .rows(
                    "SELECT command_type, CONVERT(argument USING utf8mb4) \
                     FROM mysql.general_log",
                )
                .await;
            admin.run("TRUNCATE TABLE mysql.general_log").await;
            migrated.unwrap();
            assert_eq!(db.numbers("SELECT mine FROM held").await, [1]);
            let marked: Vec<&str> = logged
                .iter()
                .filter(|row| {
                    row[1]
                        .as_deref()
                        .is_some_and(|s| s.contains("'plain_marker'"))
                })
                .map(|row| row[0].as_deref().unwrap_or_default())
                .collect();
            assert_eq!(marked, ["Query"], "sent once, as plain text");
            // The file in a transaction as Connector/J makes one: autocommit off, then COMMIT.
            let sent: Vec<&str> = logged
                .iter()
                .filter(|row| row[0].as_deref() != Some("Prepare"))
                .filter_map(|row| row[1].as_deref())
                .collect();
            let at = sent
                .iter()
                .position(|s| s.contains("'plain_marker'"))
                .unwrap();
            let before = sent[..at]
                .iter()
                .rev()
                .find(|s| s.starts_with("SET autocommit="));
            let after = sent[at..]
                .iter()
                .find(|s| ["COMMIT", "ROLLBACK"].contains(*s));
            assert_eq!(
                (before, after),
                (Some(&"SET autocommit=0"), Some(&"COMMIT"))
            );
            let table = format!("`{}`.`flyway_schema_history`", db.name);
            let (mut locked, mut written) = (false, 0);
            for row in &logged {
                let (kind, text) = (
                    row[0].as_deref().unwrap_or_default(),
                    row[1].as_deref().unwrap_or_default(),
                );
                if text == format!("SELECT * FROM {table} FOR UPDATE") {
                    locked = true;
                } else if kind != "Prepare" && text.starts_with(&format!("INSERT INTO {table}")) {
                    assert!(
                        locked,
                        "a row written without the table locked first: {text}"
                    );
                    locked = false;
                    written += 1;
                }
            }
            assert_eq!(written, 2, "{logged:#?}");
            // What a file changes in its session is put back before the next one; user
            // variables only where the server lists them (MariaDB's list is a plugin, off by
            // default: Flyway leaves them then, as here).
            let session = Db::fresh(server, "session_back").await;
            session
                .migrate(&[
                    (
                        "V1__change.sql",
                        "SET @x9 = 'left over';\nSET foreign_key_checks = 0;\n\
                         SET sql_safe_updates = 1;",
                    ),
                    (
                        "V2__read.sql",
                        "CREATE TABLE seen AS SELECT COALESCE(@x9, 'cleared') AS x, \
                         @@foreign_key_checks AS fk, @@sql_safe_updates AS su;",
                    ),
                ])
                .await
                .unwrap();
            let listed = match server.dialect {
                Dialect::MySql => {
                    "SELECT variable_name FROM performance_schema.user_variables_by_thread"
                }
                _ => "SELECT variable_name FROM information_schema.user_variables",
            };
            let cleared = if runs(server, &session.name, listed).await {
                "cleared"
            } else {
                "left over"
            };
            assert_eq!(
                first_row(&session, "SELECT x, fk, su FROM seen").await,
                texts(&[cleared, "1", "0"])
            );
        }
    }
    // Milliseconds, and the database's time in UTC.
    let sleep = match server.dialect {
        Dialect::Postgres => "SELECT pg_sleep(0.3);",
        Dialect::MySql | Dialect::MariaDb => "DO SLEEP(0.3);",
        // No sleep in SQLite: counting to 5 million takes longer than 0.3 seconds.
        Dialect::Sqlite => {
            "WITH RECURSIVE n(x) AS (SELECT 1 UNION ALL SELECT x + 1 FROM n WHERE x < 5000000) \
             SELECT COUNT(*) FROM n;"
        }
    };
    let timed = Db::fresh(server, "timed").await;
    timed.migrate(&[("V1__sleep.sql", sleep)]).await.unwrap();
    let millis = timed
        .numbers("SELECT execution_time FROM flyway_schema_history WHERE version = '1'")
        .await[0];
    assert!((300..30_000).contains(&millis), "{millis}");
    let off_by = match server.dialect {
        Dialect::Postgres => {
            "SELECT ABS(EXTRACT(EPOCH FROM (installed_on - (now() AT TIME ZONE 'UTC'))))::bigint \
             FROM flyway_schema_history"
        }
        Dialect::MySql | Dialect::MariaDb => {
            "SELECT ABS(UNIX_TIMESTAMP(installed_on) - UNIX_TIMESTAMP()) FROM flyway_schema_history"
        }
        Dialect::Sqlite => {
            "SELECT ABS(CAST(strftime('%s', installed_on) AS INTEGER) - \
             CAST(strftime('%s', 'now') AS INTEGER)) FROM flyway_schema_history"
        }
    };
    assert!(timed.numbers(off_by).await[0] < 300);
    timed.lines();
    say(
        server.dialect,
        "connections, the session put back, plain text, milliseconds, the database's time",
    );
}

/// Rows of the history: an empty file recorded as run, a type Flyway doesn't know refused,
/// baseline on an empty table refused, a repair leaving versions newer than every file alone
/// and changing nothing when it fails halfway; the other prefixes, the placeholder marks and
/// `executeInTransaction` set on the builder, a `.sql.conf` turning placeholders off, a
/// missing location refused, and the lines when there are no migrations.
async fn history_rules(server: &Server) {
    let user = server.username;
    let db = Db::fresh(server, "history_rules").await;
    let empty = ("V1__empty.sql", "-- nothing to run here\n");
    let one = ("V2__one.sql", "CREATE TABLE debug_seen (x INT);");
    db.migrate(&[empty, one]).await.unwrap();
    assert_eq!(
        db.history().await,
        [
            row(
                1,
                Some("1"),
                "empty",
                "SQL",
                "V1__empty.sql",
                Some(flyway_checksum(empty.1)),
                user,
                true
            ),
            row(
                2,
                Some("2"),
                "one",
                "SQL",
                "V2__one.sql",
                Some(flyway_checksum(one.1)),
                user,
                true
            ),
        ]
    );
    assert_line(
        &db.lines(),
        Level::DEBUG,
        "Executing SQL: CREATE TABLE debug_seen (x INT)",
    );
    db.sql("UPDATE flyway_schema_history SET type = 'BOGUS' WHERE version = '1'")
        .await;
    assert_eq!(
        migration_error(db.builder(&[empty, one]).info().await),
        MigrationError::Other("Unknown migration type 'BOGUS' found in schema history.".to_owned())
    );
    db.sql("UPDATE flyway_schema_history SET type = 'SQL' WHERE version = '1'")
        .await;

    // Baseline on a history table that is there but empty.
    let fresh = Db::fresh(server, "baseline_on_empty").await;
    fresh.builder(&[]).baseline().await.unwrap();
    fresh.sql("DELETE FROM flyway_schema_history").await;
    assert_eq!(
        migration_error(fresh.builder(&[]).baseline().await),
        MigrationError::Other(format!(
            "Unable to baseline schema history table {} as it already exists, and is empty.\n\
             Delete the schema history table, and run baseline again.",
            fresh.table()
        ))
    );

    // Repair: an applied version newer than every file is left alone (`*:future`), unless
    // the patterns say otherwise.
    let future = Db::fresh(server, "repair_future").await;
    let f1 = ("V1__one.sql", "CREATE TABLE f1 (x INT);");
    let f2 = ("V2__two.sql", "CREATE TABLE f2 (x INT);");
    future.migrate(&[f1, f2]).await.unwrap();
    let repaired = future.builder(&[f1]).repair().await.unwrap();
    assert!(repaired[0].migrations_deleted.is_empty());
    assert_eq!(future.history().await.len(), 2);
    let repaired = future
        .builder(&[f1])
        .ignore_migration_patterns(Vec::<String>::new())
        .repair()
        .await
        .unwrap();
    assert_eq!(repaired[0].migrations_deleted.len(), 1);
    assert_eq!(future.history().await[2].kind, "DELETE");

    // Repair failing halfway changes nothing: the failed row it removed first is back.
    let whole = Db::fresh(server, "repair_whole").await;
    let a = ("V1__a.sql", "CREATE TABLE rp7a (x INT);");
    let b = ("V2__b.sql", "CREATE TABLE rp7b (x INT);");
    whole.migrate(&[a, b]).await.unwrap();
    let no = if server.dialect == Dialect::Postgres {
        "false"
    } else {
        "0"
    };
    whole
        .sql(&format!(
            "INSERT INTO flyway_schema_history (installed_rank, version, description, type, \
             script, checksum, installed_by, execution_time, success) \
             VALUES (3, '3', 'c', 'SQL', 'V3__c.sql', 1, 'someone', 0, {no})"
        ))
        .await;
    whole
        .sql(match server.dialect {
            Dialect::Postgres => {
                "ALTER TABLE flyway_schema_history ALTER COLUMN description TYPE VARCHAR(5)"
            }
            Dialect::MySql | Dialect::MariaDb => {
                "ALTER TABLE flyway_schema_history MODIFY description VARCHAR(5) NOT NULL"
            }
            // SQLite keeps no length: a trigger refuses a long description.
            Dialect::Sqlite => {
                "CREATE TRIGGER description_too_long BEFORE UPDATE OF description ON \
                 flyway_schema_history WHEN length(NEW.description) > 5 BEGIN \
                 SELECT RAISE(ABORT, 'description too long'); END"
            }
        })
        .await;
    // The file renamed: repair would write the new description, too long now.
    let renamed = ("V2__a_much_longer_name.sql", b.1);
    let error = migration_error(whole.builder(&[a, renamed]).repair().await);
    // The new description is what failed: after the failed row was removed.
    let too_long = match server.dialect {
        Dialect::Postgres => "value too long for type character varying(5)",
        Dialect::MySql | Dialect::MariaDb => "Data too long for column 'description'",
        Dialect::Sqlite => "description too long",
    };
    assert!(
        matches!(&error, MigrationError::Other(m) if m.contains(too_long)),
        "{error:?}"
    );
    let history = whole.history().await;
    assert_eq!(history.len(), 3);
    assert!(!history[2].success, "the failed row is still there");
    assert_eq!(history[1].description, "b");

    // Repair realigns a repeatable only when its row holds the checksum of the file before its
    // placeholders were filled in: the same file, read the old way. A file really changed is
    // left to run again.
    let realign = Db::fresh(server, "realign").await;
    let raw = replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW realign_v AS SELECT '${flyway:filename}' AS f;",
    );
    let raw = raw.as_str();
    let view = ("R__view.sql", raw);
    realign.migrate(&[view]).await.unwrap();
    let filled = flyway_checksum(&replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW realign_v AS SELECT 'R__view.sql' AS f;",
    ));
    assert_eq!(realign.history().await[0].checksum, Some(filled));
    realign
        .sql(&format!(
            "UPDATE flyway_schema_history SET checksum = {} WHERE version IS NULL",
            flyway_checksum(raw)
        ))
        .await;
    realign.builder(&[view]).validate().await.unwrap();
    let repaired = realign.builder(&[view]).repair().await.unwrap();
    assert_eq!(repaired[0].migrations_aligned.len(), 1);
    assert_eq!(realign.history().await[0].checksum, Some(filled));
    let changed_text = replace_view(
        server.dialect,
        "CREATE OR REPLACE VIEW realign_v AS SELECT 'changed' AS f;",
    );
    let changed = ("R__view.sql", changed_text.as_str());
    let repaired = realign.builder(&[changed]).repair().await.unwrap();
    assert!(repaired[0].migrations_aligned.is_empty());
    let again = realign.builder(&[changed]).migrate().await.unwrap();
    assert_eq!(again[0].migrations_executed, 1);
    realign.lines();

    // The other prefixes, on the builder.
    let prefixes = Db::fresh(server, "prefixes").await;
    prefixes
        .builder(&[
            (
                "BB2__snapshot.sql",
                "CREATE TABLE s1 (x INT);\nCREATE TABLE s2 (x INT);",
            ),
            ("V1__one.sql", "CREATE TABLE s1 (x INT);"),
            ("V2__two.sql", "CREATE TABLE s2 (x INT);"),
            ("V3__three.sql", "CREATE TABLE s3 (x INT);"),
            ("RR__view.sql", "CREATE VIEW s_view AS SELECT x FROM s3;"),
        ])
        .baseline_migration_prefix("BB")
        .repeatable_sql_migration_prefix("RR")
        .migrate()
        .await
        .unwrap();
    let kinds: Vec<(Option<String>, String, String)> = prefixes
        .history()
        .await
        .into_iter()
        .map(|r| (r.version, r.description, r.kind))
        .collect();
    assert_eq!(
        kinds,
        [
            (
                Some("2".to_owned()),
                "snapshot".to_owned(),
                "SQL_BASELINE".to_owned()
            ),
            (Some("3".to_owned()), "three".to_owned(), "SQL".to_owned()),
            (None, "view".to_owned(), "SQL".to_owned()),
        ]
    );

    // The placeholder marks and separator, on the builder.
    let marks = Db::fresh(server, "placeholder_marks").await;
    marks
        .builder(&[(
            "V1__marks.sql",
            "CREATE TABLE marks (who VARCHAR(20), tbl VARCHAR(40));\n\
             INSERT INTO marks VALUES ('#[who]', '#[flyway::table]');",
        )])
        .placeholder_prefix("#[")
        .placeholder_suffix("]")
        .placeholder_separator("::")
        .placeholder("who", "Ada")
        .migrate()
        .await
        .unwrap();
    assert_eq!(
        first_row(&marks, "SELECT who, tbl FROM marks").await,
        texts(&["Ada", "flyway_schema_history"])
    );

    // A placeholder with no value: refused where it stands, with no link to Flyway's parser's
    // limitations (ledger W6).
    let missing = Db::fresh(server, "placeholder_missing").await;
    let folder = missing.next_folder();
    assert_eq!(
        migration_error(
            missing
                .migrate(&[(
                    "V1__missing.sql",
                    "CREATE TABLE missing (v VARCHAR(40));\n\
                     INSERT INTO missing VALUES ('${nobody}');",
                )])
                .await
        ),
        MigrationError::Other(format!(
            "Unable to parse statement in {} at line 2 col 30. No value provided for \
             placeholder: ${{nobody}}.  Check your configuration!",
            folder.join("V1__missing.sql").display()
        ))
    );
    missing.lines();

    // A `.sql.conf` turning placeholders off for its file.
    let literal = Db::fresh(server, "literal").await;
    literal
        .migrate(&[
            (
                "V1__literal.sql",
                "CREATE TABLE literal (v VARCHAR(40));\n\
                 INSERT INTO literal VALUES ('${not_a_placeholder}');",
            ),
            ("V1__literal.sql.conf", "placeholderReplacement=false\n"),
        ])
        .await
        .unwrap();
    assert_eq!(
        literal
            .server
            .texts(&literal.name, "SELECT v FROM literal")
            .await,
        ["${not_a_placeholder}"]
    );

    // `execute_in_transaction(false)`: each statement commits on its own, so the one before
    // a failing statement stays.
    let outside = Db::fresh(server, "outside_builder").await;
    let error = migration_error(
        outside
            .builder(&[
                ("V1__kept.sql", "CREATE TABLE kept (x INT);"),
                (
                    "V2__half.sql",
                    "INSERT INTO kept VALUES (1);\nINSERT INTO missing_table VALUES (2);",
                ),
            ])
            .execute_in_transaction(false)
            .migrate()
            .await,
    );
    assert!(matches!(error, MigrationError::Failed { .. }), "{error:?}");
    assert_eq!(outside.numbers("SELECT x FROM kept").await, [1]);
    assert_line(
        &outside.lines(),
        Level::INFO,
        &format!(
            "Migrating schema {} to version \"2 - half\" [non-transactional]",
            outside.schema()
        ),
    );

    // A location that isn't there, with `fail_on_missing_locations`.
    let missing = outside.next_folder().join("not_there");
    assert_eq!(
        migration_error(
            Migrator::builder()
                .with_target(outside.target())
                .locations([missing.clone()])
                .fail_on_missing_locations(true)
                .migrate()
                .await
        ),
        MigrationError::Other(format!(
            "Failed to find filesystem location: {} (not found)",
            missing.display()
        ))
    );

    // No migrations at all: Flyway's lines and its table of the settings that find them, under
    // the builder's names.
    let none = Db::fresh(server, "no_files").await;
    let folder = none.next_folder();
    none.migrate(&[]).await.unwrap();
    let lines = shown(none.lines());
    assert_line(
        &lines,
        Level::INFO,
        "No migrations found on disk.\nHere are some relevant configuration settings.",
    );
    let table = lines
        .iter()
        .find(|(_, m)| m.starts_with("\n+-"))
        .map(|(_, m)| m.as_str())
        .unwrap_or_else(|| panic!("{lines:#?}"));
    let rows: Vec<(&str, &str)> = table
        .lines()
        .filter(|line| line.starts_with("| "))
        .map(|line| {
            let cells: Vec<&str> = line.split('|').map(str::trim).collect();
            (cells[1], cells[2])
        })
        .collect();
    let working_directory = std::env::current_dir().unwrap().display().to_string();
    let location = folder.display().to_string();
    assert_eq!(
        rows,
        [
            ("Setting", "Value"),
            ("locations", location.as_str()),
            ("working directory", working_directory.as_str()),
            ("repeatable_sql_migration_prefix", "R"),
            ("sql_migration_prefix", "V"),
            ("baseline_migration_prefix", "B"),
            ("sql_migration_separator", "__"),
            ("sql_migration_suffixes", ".sql"),
        ],
        "{table}"
    );
    db.lines();
    fresh.lines();
    future.lines();
    whole.lines();
    prefixes.lines();
    marks.lines();
    literal.lines();
    say(
        server.dialect,
        "history rows, repair, prefixes, placeholder marks, .sql.conf, no migrations",
    );
}

/// Java's lines when one of several targets fails: ERROR "Migrating {label} failed" in its
/// span, then "Stopped at {label}; already migrated: [names]" after it.
async fn one_target_fails(server: &Server) {
    let first = Db::fresh(server, "stops_first").await;
    let second = Db::fresh(server, "stops_second").await;
    // A table and no history: refused.
    second.sql("CREATE TABLE in_the_way (x INT)").await;
    let files = [("V1__one.sql", "CREATE TABLE one (x INT);")];
    let error = Migrator::builder()
        .with_target(first.target())
        .with_target(second.target())
        .locations([first.folder(&files)])
        .migrate()
        .await
        .unwrap_err();
    match error {
        Error::Migration { target, .. } => assert_eq!(target, second.label()),
        other => panic!("expected a migration error, got {other:?}"),
    }
    assert_line(
        &first.lines(),
        Level::INFO,
        &format!("{} is at version 1 (1 applied)", first.label()),
    );
    let lines = shown(second.lines());
    assert_eq!(
        lines.last(),
        Some(&(Level::ERROR, format!("Migrating {} failed", second.label())))
    );
    assert_eq!(
        outside_spans(&second.label()),
        [(
            Level::ERROR,
            format!(
                "Stopped at {}; already migrated: [{}]",
                second.label(),
                first.name
            )
        )]
    );
    say(server.dialect, "one target of two fails: Java's lines");
}

/// Where the simple statement splitter differs from Flyway's parser, by design: a statement
/// left open at the end of a file goes to the database, which refuses it (Flyway refuses the
/// file before running any of it), a SQLite trigger's body never ended too; MariaDB's
/// `BEGIN NOT ATOMIC` block needs `DELIMITER`.
async fn statements_by_design(server: &Server) {
    let open = Db::fresh(server, "left_open").await;
    let error = migration_error(
        open.migrate(&[(
            "V1__open.sql",
            "CREATE TABLE before_it (x INT);\nINSERT INTO before_it VALUES ('never closed);\n",
        )])
        .await,
    );
    let MigrationError::Failed { message, .. } = &error else {
        panic!("expected the database's refusal, got {error:?}");
    };
    assert!(!message.contains("Unable to parse statement"), "{message}");
    // The statement before it ran: rolled back with the file on PostgreSQL and SQLite, kept on
    // MySQL and MariaDB, whose DDL commits on its own.
    assert_eq!(open.has("before_it").await, open.mysql());
    open.lines();
    if server.dialect == Dialect::Sqlite {
        // A trigger's body the file never ends: Flyway refuses the file before running any of
        // it ("Incomplete statement"); here it goes to SQLite, which refuses it.
        let body = Db::fresh(server, "open_body").await;
        let error = migration_error(
            body.migrate(&[(
                "V1__open_body.sql",
                "CREATE TABLE t (x INT);\nCREATE TRIGGER t_never AFTER INSERT ON t BEGIN\n  \
                 SELECT 1;\n",
            )])
            .await,
        );
        let MigrationError::Failed { message, .. } = &error else {
            panic!("expected SQLite's refusal, got {error:?}");
        };
        assert!(message.contains("incomplete input"), "{message}");
        assert!(!body.has("t").await, "rolled back with the file");
        body.lines();
    }
    if server.dialect == Dialect::MariaDb {
        let block = Db::fresh(server, "not_atomic").await;
        let table = ("V1__table.sql", "CREATE TABLE p10 (x INT);");
        let with_delimiter = (
            "V2__block.sql",
            "DELIMITER $$\nBEGIN NOT ATOMIC\n  INSERT INTO p10 VALUES (1);\n  \
             INSERT INTO p10 VALUES (2);\nEND$$\nDELIMITER ;\n",
        );
        block.migrate(&[table, with_delimiter]).await.unwrap();
        assert_eq!(block.numbers("SELECT COUNT(*) FROM p10").await, [2]);
        let without = (
            "V3__cut.sql",
            "BEGIN NOT ATOMIC\n  INSERT INTO p10 VALUES (3);\nEND;\n",
        );
        let error = migration_error(block.migrate(&[table, with_delimiter, without]).await);
        assert!(matches!(error, MigrationError::Failed { .. }), "{error:?}");
        block.lines();
    }
    say(
        server.dialect,
        "a statement left open, and BEGIN NOT ATOMIC: the database decides",
    );
}

/// No schema for the history: PostgreSQL's `search_path` empty, or a MySQL / MariaDB URL
/// naming no database. Flyway refuses it once connected, after its first two lines, as its
/// own error (`SchemaHistoryFactory`, `PostgreSQLConnection.doGetCurrentSchema`); the advice
/// names where ekbatan-rs takes the schema from.
async fn no_schema(server: &Server) {
    if server.dialect == Dialect::Sqlite {
        // SQLite's schema is always there: a file's `main`.
        return;
    }
    let db = Db::fresh(server, "no_schema_here").await;
    let name = format!("no_schema_{}", tag(server.dialect));
    let (config, message) = match server.dialect {
        Dialect::Postgres => {
            let mut config = server.config(&db.name);
            config
                .data_source_properties
                .push(("options".to_owned(), "-c search_path=".to_owned()));
            (
                config,
                "Unable to determine current schema as search_path is empty. Set the current \
                 schema in the connection's search_path.",
            )
        }
        Dialect::MySql | Dialect::MariaDb => (
            server.config(""),
            "Unable to determine schema for the schema history table. Set a default schema for \
             the connection (the database in the URL).",
        ),
        Dialect::Sqlite => unreachable!(),
    };
    let error = Migrator::builder()
        .with_target(Migrator::named_target(
            ShardIdentifier::new(0, 0),
            &name,
            config,
        ))
        .locations([db.folder(&[("V1__one.sql", "CREATE TABLE one (x INT);")])])
        .migrate()
        .await
        .unwrap_err();
    let label = format!("{name} (0:0)");
    match error {
        Error::Migration { target, source } => {
            assert_eq!(target, label);
            assert_eq!(source, MigrationError::Other(message.to_owned()));
        }
        other => panic!("expected Flyway's own error, got {other:?}"),
    }
    assert_eq!(
        shown(drain(&name)),
        [
            (Level::INFO, format!("Migrating {label}")),
            (Level::INFO, db.database_line().await),
            (Level::ERROR, format!("Migrating {label} failed")),
        ]
    );
    if server.dialect == Dialect::Postgres {
        missing_schema_is_not_created(server).await;
    }
    say(
        server.dialect,
        "no schema for the history: Flyway's refusal",
    );
}
