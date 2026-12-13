//! The migrator's rules on real databases, as Flyway 13.10.3's: the history rows it writes, what
//! runs and in what order, what is refused and with which words, failures halfway and `repair`,
//! repeatable migrations, `baseline`, `validate` and `info`, statements PostgreSQL can't run in a
//! transaction, the lock, a process killed halfway, several processes at once, and a real
//! password that never shows - each on a fresh database, on PostgreSQL, MySQL and MariaDB.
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

use ekbatan::migration::{
    MigrationError, MigrationResult, MigrationState, MigrationTarget, Migrator, MigratorBuilder,
};
use ekbatan::{Dialect, Error, ShardIdentifier};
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
    validation(server).await;
    file_names(server).await;
    failure_and_repair(server).await;
    repair_records_what_was_meant(server).await;
    repeatables(server).await;
    baseline(server).await;
    commands(server).await;
    statements(server).await;
    outside_a_transaction(server).await;
    lock(server).await;
    killed_halfway(server).await;
    several_at_once(&cluster).await;
    password_never_shown(server).await;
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

    fn dialect(&self) -> Dialect {
        self.server.dialect
    }

    fn mysql(&self) -> bool {
        self.dialect() != Dialect::Postgres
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

    /// The schema as Flyway writes it: `"public"`, or `` `the_database` ``.
    fn schema(&self) -> String {
        match self.dialect() {
            Dialect::Postgres => "\"public\"".to_owned(),
            Dialect::MySql | Dialect::MariaDb => format!("`{}`", self.name),
        }
    }

    /// The history table as Flyway writes it.
    fn table(&self) -> String {
        match self.dialect() {
            Dialect::Postgres => "\"public\".\"flyway_schema_history\"".to_owned(),
            Dialect::MySql | Dialect::MariaDb => {
                format!("`{}`.`flyway_schema_history`", self.name)
            }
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

    /// A table or a view of this name exists.
    async fn has(&self, table: &str) -> bool {
        let schema = match self.dialect() {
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
    let expected: Vec<(Level, String)> = vec![
        (Level::INFO, format!("Migrating {label}")),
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
                           ignore this migration, set -ignoreMigrationPatterns='*:ignored'. To \
                           allow executing this migration, set -outOfOrder=true."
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
            "outOfOrder mode is active. Migration of schema {} may not be reproducible.",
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
             baselineOnMigrate to true to initialize the schema history table.",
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
        "Set 'validateMigrationNaming' to true to fail fast and see a list of the invalid file \
         names.",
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

/// A file failing halfway: PostgreSQL rolls it back; MySQL and MariaDB keep what ran and a
/// failed row, which repair removes.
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
    let view = (
        "R__view.sql",
        "CREATE OR REPLACE VIEW a_view AS SELECT x FROM first_table;",
    );
    db.migrate(&[v1, view]).await.unwrap();
    assert_eq!(
        db.migrate(&[v1, view]).await.unwrap().migrations_executed,
        0
    );
    let changed = (
        "R__view.sql",
        "CREATE OR REPLACE VIEW a_view AS SELECT x, x AS y FROM first_table;",
    );
    assert_eq!(
        db.migrate(&[v1, changed])
            .await
            .unwrap()
            .migrations_executed,
        1
    );
    // A placeholder's value is part of the checksum.
    let placed = (
        "R__placed.sql",
        "CREATE OR REPLACE VIEW p_view AS SELECT ${n} AS n;",
    );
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
        Some(flyway_checksum(
            "CREATE OR REPLACE VIEW p_view AS SELECT 2 AS n;"
        ))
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
        "All configured schemas are empty; a baseline marker will not be added to Flyway's \
         schema history table. A baseline or migration script with a lower version than the \
         baseline version may execute if available. Check the Schemas parameter if this is not \
         intended. See https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=\
         baseline-on-migrate for more info",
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
             either run migrate, or set -ignoreMigrationPatterns='*:pending'."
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
        assert_eq!(
            copy.numbers("SELECT a FROM c ORDER BY a").await,
            [1, 2, 3]
        );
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

/// PostgreSQL's statements that can't run in a transaction run outside one, marked so; a file
/// mixing both kinds is refused; `.sql.conf` decides too.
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
/// is waited for, and on PostgreSQL given up after `lock_retry_count`.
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
                     lock. Configure the number of retries with the 'lockRetryCount' \
                     configuration option: https://help.red-gate.com/help/flyway-cli13/\
                     help_10.aspx?topic=reference/configuration/flyway-namespace/\
                     flyway-lock-retry-count-setting"
                        .to_owned()
                )
            );
            assert!(started.elapsed() >= Duration::from_secs(1));
            // Waited for while held, then taken.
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
            let waiting = tokio::spawn(db.builder(&[v1]).migrate());
            tokio::time::sleep(Duration::from_secs(2)).await;
            assert!(!waiting.is_finished(), "ran while the lock was held");
            holder.run(&format!("SELECT RELEASE_LOCK('{name}')")).await;
            assert_eq!(waiting.await.unwrap().unwrap()[0].migrations_executed, 1);
        }
    }
    db.lines();
    say(server.dialect, "the lock: Flyway's own, waited for");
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
    };
    let running = tokio::spawn(db.builder(&[v1, slow]).migrate());
    let deadline = Instant::now() + Duration::from_secs(30);
    while db.numbers(sleeping).await != [1] {
        assert!(Instant::now() < deadline, "the file never started");
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    running.abort();
    assert!(running.await.unwrap_err().is_cancelled());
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

/// A real password, in no line logged and in no error, on a failure of each kind.
async fn password_never_shown(server: &Server) {
    let db = Db::fresh(server, "password").await;
    let password = "Sup3r-S3cret-Pa55word-x7Q";
    let user = format!("migrator_{}", tag(server.dialect));
    match server.dialect {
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
    let target = |password: &str| {
        let mut config = server.config(&db.name);
        config.username = Some(user.clone());
        config.password = Some(password.to_owned());
        Migrator::named_target(ShardIdentifier::new(0, 0), &db.name, config)
    };
    let dir = db.folder(&[
        ("V1__first.sql", "CREATE TABLE first_table (x BIGINT);"),
        ("V2__bad.sql", "INSERT INTO nope VALUES (1);"),
    ]);
    let failed = Migrator::builder()
        .with_target(target(password))
        .locations([dir.clone()])
        .migrate()
        .await;
    let wrong = "Wr0ng-Pa55word-Not-This-One-z9";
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
    let mut texts = vec![format!("{failed:?}"), format!("{refused:?}")];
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
