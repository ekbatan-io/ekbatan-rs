//! Twin runs: the same scenarios run by real Flyway 13.10.3 and by ekbatan-rs's migrator, each
//! on a fresh database (PostgreSQL 17, MySQL 8.4, MariaDB 11.8, SQLite), compared step by step: the
//! command's result or error, the log lines at INFO and up word for word, every column of
//! `flyway_schema_history` but `installed_on` and `execution_time`, the history table's
//! definition, the schema's tables and indexes, and each scenario's own queries.
//!
//! Each scenario also runs handed over at every step, both ways (Flyway first and ekbatan-rs
//! after, and the other way round), each tool's steps compared with its own run alone: what one
//! writes, the other carries on.
//!
//! Only the differences `docs/FLYWAY-LEDGER.md` allows pass (rows marked "left out" or "differs
//! by design", and Java Ekbatan's own lines around Flyway's); any other fails the test, shown
//! from both sides. Every output is written under `target/tmp/flyway-twins/`.
//!
//! Opt in: it runs when `EKBATAN_FLYWAY_TWINS_CLASSPATH` holds Flyway's classpath, as
//! `scripts/flyway-twins/run.sh` sets it. It needs a JDK (17 or newer; `JAVA_HOME` or the
//! `PATH`) and Docker. `EKBATAN_FLYWAY_TWINS_DATABASES=postgres,mysql,mariadb,sqlite` and
//! `EKBATAN_FLYWAY_TWINS_SCENARIOS=name,...` narrow the run.
//!
//! SQLite runs on a file in a temporary folder (no Docker), with Flyway on the SQLite JDBC driver
//! (xerial's `sqlite-jdbc` 3.55.0.0, which `classpath.sh` pins).

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, Once};

use ekbatan::migration::{MigrationError, MigrationOutput, Migrator, MigratorBuilder};
use ekbatan::{DataSourceConfig, Dialect, Error, ShardIdentifier};
use serde_json::{Value, json};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};

/// The database every run uses, made afresh for each run.
const DATABASE: &str = "twin";

#[tokio::test(flavor = "multi_thread", worker_threads = 6)]
async fn flyway_twins() {
    let Some(classpath) = std::env::var_os("EKBATAN_FLYWAY_TWINS_CLASSPATH") else {
        eprintln!(
            "flyway_twins skipped: set EKBATAN_FLYWAY_TWINS_CLASSPATH (scripts/flyway-twins/run.sh does)"
        );
        return;
    };
    let classpath = classpath.into_string().expect("a UTF-8 classpath");
    capture_logs();
    let out = Path::new(env!("CARGO_TARGET_TMPDIR")).join("flyway-twins");
    let _ = std::fs::remove_dir_all(&out);
    std::fs::create_dir_all(&out).unwrap();
    let classes = compile_harness(&classpath, &out);
    fn wanted(name: &str, variable: &str) -> bool {
        std::env::var(variable)
            .map(|list| list.split(',').any(|w| w.trim() == name))
            .unwrap_or(true)
    }
    let dialects: Vec<Dialect> = [
        Dialect::Postgres,
        Dialect::MySql,
        Dialect::MariaDb,
        Dialect::Sqlite,
    ]
    .into_iter()
    .filter(|d| wanted(dialect_name(*d), "EKBATAN_FLYWAY_TWINS_DATABASES"))
    .collect();
    assert!(
        !dialects.contains(&Dialect::Sqlite) || classpath.contains("sqlite-jdbc"),
        "the SQLite twins need org.xerial:sqlite-jdbc on the classpath \
         (scripts/flyway-twins/classpath.sh puts it there)"
    );
    // A task per database: each blocks on its own JVM's answers.
    let runs: Vec<_> = dialects
        .iter()
        .map(|dialect| {
            let classes = classes.clone();
            let classpath = classpath.clone();
            let out = out.clone();
            let dialect = *dialect;
            tokio::spawn(async move {
                let scenarios: Vec<Scenario> = scenarios(dialect)
                    .into_iter()
                    .filter(|s| wanted(s.name, "EKBATAN_FLYWAY_TWINS_SCENARIOS"))
                    .collect();
                run_dialect(dialect, &scenarios, &classes, &classpath, &out).await
            })
        })
        .collect();
    let mut reports = Vec::new();
    for run in runs {
        reports.push(run.await.expect("a database's runs end"));
    }
    let report = Report::merge(reports);
    let text = report.text();
    std::fs::write(out.join("report.txt"), &text).unwrap();
    println!("{text}");
    assert!(
        report.unexpected.is_empty(),
        "Flyway and ekbatan-rs differ outside the ledger's allowed differences; see above or {}",
        out.join("report.txt").display()
    );
}

fn dialect_name(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "postgres",
        Dialect::MySql => "mysql",
        Dialect::MariaDb => "mariadb",
        Dialect::Sqlite => "sqlite",
    }
}

// -- the databases -------------------------------------------------------------------------------

struct Server {
    dialect: Dialect,
    port: u16,
    user: &'static str,
    password: &'static str,
    admin_database: &'static str,
    /// SQLite's: the folder its database files are made in.
    sqlite_folder: Option<PathBuf>,
    _container: Box<dyn std::any::Any + Send + Sync>,
}

/// SQLite's folder, removed when the run ends.
struct SqliteFolder(PathBuf);

impl Drop for SqliteFolder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

async fn start(dialect: Dialect) -> Server {
    match dialect {
        Dialect::Postgres => {
            let container = Postgres::default()
                .with_tag("17-alpine")
                .start()
                .await
                .expect("PostgreSQL starts");
            Server {
                dialect,
                port: container.get_host_port_ipv4(5432).await.expect("a port"),
                user: "postgres",
                password: "postgres",
                admin_database: "postgres",
                sqlite_folder: None,
                _container: Box::new(container),
            }
        }
        Dialect::MySql => {
            let container = Mysql::default()
                .with_tag("8.4")
                .start()
                .await
                .expect("MySQL starts");
            Server {
                dialect,
                port: container.get_host_port_ipv4(3306).await.expect("a port"),
                user: "root",
                password: "",
                admin_database: "test",
                sqlite_folder: None,
                _container: Box::new(container),
            }
        }
        Dialect::MariaDb => {
            let container = Mariadb::default()
                .with_tag("11.8")
                .start()
                .await
                .expect("MariaDB starts");
            Server {
                dialect,
                port: container.get_host_port_ipv4(3306).await.expect("a port"),
                user: "root",
                password: "",
                admin_database: "test",
                sqlite_folder: None,
                _container: Box::new(container),
            }
        }
        Dialect::Sqlite => {
            let folder =
                std::env::temp_dir().join(format!("flyway-twins-sqlite-{}", std::process::id()));
            std::fs::create_dir_all(&folder).unwrap();
            Server {
                dialect,
                port: 0,
                user: "",
                password: "",
                admin_database: "",
                sqlite_folder: Some(folder.clone()),
                _container: Box::new(SqliteFolder(folder)),
            }
        }
    }
}

impl Server {
    /// The JDBC URL Java's Ekbatan would give Flyway.
    fn jdbc(&self, database: &str) -> String {
        let scheme = match self.dialect {
            Dialect::Postgres => "postgresql",
            Dialect::MySql => "mysql",
            Dialect::MariaDb => "mariadb",
            Dialect::Sqlite => return format!("jdbc:sqlite:{}", self.sqlite_file(database)),
        };
        // MariaDB Connector/J refuses `mysql_native_password` over TLS with the container's
        // self-signed certificate; the test servers are local.
        let options = if self.dialect == Dialect::MariaDb {
            "?sslMode=disable"
        } else {
            ""
        };
        format!(
            "jdbc:{scheme}://127.0.0.1:{}/{database}{options}",
            self.port
        )
    }

    /// SQLite's database file: the database's name in the run's folder.
    fn sqlite_file(&self, database: &str) -> String {
        let folder = self
            .sqlite_folder
            .as_ref()
            .expect("a SQLite server has its folder");
        folder.join(database).display().to_string()
    }

    /// A fresh SQLite database: its file, and the journal files beside it, removed.
    fn remove_sqlite_database(&self, database: &str) {
        let file = self.sqlite_file(database);
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let _ = std::fs::remove_file(format!("{file}{suffix}"));
        }
    }

    /// The settings an ekbatan-rs app would read from its config.
    fn config(&self, database: &str) -> DataSourceConfig {
        let scheme = match self.dialect {
            Dialect::Postgres => "postgres",
            Dialect::MySql | Dialect::MariaDb => "mysql",
            // SQLite has no login
            Dialect::Sqlite => {
                let url = format!("sqlite://{}", self.sqlite_file(database));
                return DataSourceConfig::new(self.dialect, url, 2);
            }
        };
        DataSourceConfig {
            username: Some(self.user.to_owned()),
            password: (!self.password.is_empty()).then(|| self.password.to_owned()),
            ..DataSourceConfig::new(
                self.dialect,
                format!("{scheme}://127.0.0.1:{}/{database}", self.port),
                2,
            )
        }
    }

    fn login(&self, database: &str) -> Vec<(&'static str, String)> {
        if self.dialect == Dialect::Sqlite {
            return vec![("url", self.jdbc(database))];
        }
        vec![
            ("url", self.jdbc(database)),
            ("user", self.user.to_owned()),
            ("password", self.password.to_owned()),
        ]
    }
}

// -- real Flyway, in a JVM of its own ----------------------------------------------------------------

/// Compiles `scripts/flyway-twins/FlywayTwin.java` against the classpath.
fn compile_harness(classpath: &str, out: &Path) -> PathBuf {
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../scripts/flyway-twins/FlywayTwin.java")
        .canonicalize()
        .expect("scripts/flyway-twins/FlywayTwin.java");
    let classes = out.join("classes");
    std::fs::create_dir_all(&classes).unwrap();
    let status = Command::new(jdk_tool("javac"))
        .arg("-d")
        .arg(&classes)
        .arg("-cp")
        .arg(classpath)
        .arg(&source)
        .status()
        .expect("javac runs");
    assert!(status.success(), "FlywayTwin.java compiles");
    classes
}

fn jdk_tool(name: &str) -> PathBuf {
    match std::env::var_os("JAVA_HOME") {
        Some(home) => Path::new(&home).join("bin").join(name),
        None => PathBuf::from(name),
    }
}

struct Flyway {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Flyway {
    fn start(classes: &Path, classpath: &str) -> Flyway {
        let separator = if cfg!(windows) { ";" } else { ":" };
        let mut child = Command::new(jdk_tool("java"))
            .arg("-cp")
            .arg(format!("{}{separator}{classpath}", classes.display()))
            .arg("FlywayTwin")
            // The same working folder as this test's, for `${flyway:workingDirectory}`.
            .current_dir(std::env::current_dir().unwrap())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("java runs");
        let stdin = child.stdin.take().unwrap();
        let stdout = BufReader::new(child.stdout.take().unwrap());
        Flyway {
            child,
            stdin,
            stdout,
        }
    }

    /// One request (`key=value` pairs) and its answer.
    fn call(&mut self, pairs: &[(&str, String)]) -> Value {
        let line: Vec<String> = pairs
            .iter()
            .map(|(key, value)| format!("{key}={}", escape(value)))
            .collect();
        tokio::task::block_in_place(|| {
            writeln!(self.stdin, "{}", line.join("\t")).expect("the harness reads");
            self.stdin.flush().unwrap();
            let mut answer = String::new();
            self.stdout
                .read_line(&mut answer)
                .expect("the harness answers");
            let value: Value = serde_json::from_str(&answer).expect("a JSON answer");
            if let Some(error) = value.get("harnessError") {
                panic!("the Java harness failed: {error}");
            }
            value
        })
    }

    fn exec(&mut self, server: &Server, database: &str, statements: &[String]) {
        let mut pairs = vec![("op", "exec".to_owned())];
        pairs.extend(server.login(database));
        pairs.extend(statements.iter().map(|sql| ("sql", sql.clone())));
        self.call(&pairs);
    }
}

impl Drop for Flyway {
    fn drop(&mut self) {
        let _ = writeln!(self.stdin, "op=quit");
        let _ = self.stdin.flush();
        let _ = self.child.wait();
    }
}

fn escape(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('\t', "\\t")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

// -- the scenarios ---------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Cmd {
    Migrate,
    Validate,
    Repair,
    Baseline,
    Info,
}

impl Cmd {
    fn name(self) -> &'static str {
        match self {
            Cmd::Migrate => "migrate",
            Cmd::Validate => "validate",
            Cmd::Repair => "repair",
            Cmd::Baseline => "baseline",
            Cmd::Info => "info",
        }
    }
}

#[derive(Clone)]
struct Step {
    command: Cmd,
    /// The location's files at this step: (path inside it, text).
    files: Vec<(String, String)>,
    /// Flyway's settings by their property names, without `flyway.`.
    settings: Vec<(String, String)>,
    /// SQL run on the database before the step.
    before: Vec<String>,
    /// Flyway's DEBUG on (`-X`), and DEBUG on for ekbatan-rs.
    debug: bool,
    /// The location doesn't exist.
    no_folder: bool,
    /// Seconds a command may take before it counts as hung.
    timeout: u64,
    /// Connected with no schema: PostgreSQL's `search_path` empty, no database in a MySQL URL.
    no_schema: bool,
}

struct Scenario {
    name: &'static str,
    table: &'static str,
    steps: Vec<Step>,
    queries: Vec<String>,
    /// Real Flyway hangs on this scenario's one step (ledger row L10).
    flyway_hangs: bool,
}

fn step(command: Cmd, files: &[(&str, &str)]) -> Step {
    Step {
        command,
        files: files
            .iter()
            .map(|(p, t)| ((*p).to_owned(), (*t).to_owned()))
            .collect(),
        settings: Vec::new(),
        before: Vec::new(),
        debug: true,
        no_folder: false,
        timeout: 120,
        no_schema: false,
    }
}

impl Step {
    fn with(mut self, key: &str, value: &str) -> Step {
        self.settings.push((key.to_owned(), value.to_owned()));
        self
    }

    fn before(mut self, sql: &str) -> Step {
        self.before.push(sql.to_owned());
        self
    }

    fn quiet(mut self) -> Step {
        self.debug = false;
        self
    }

    fn no_folder(mut self) -> Step {
        self.no_folder = true;
        self
    }

    fn timeout(mut self, seconds: u64) -> Step {
        self.timeout = seconds;
        self
    }

    fn no_schema(mut self) -> Step {
        self.no_schema = true;
        self
    }
}

fn scenario(name: &'static str, steps: Vec<Step>, queries: &[&str]) -> Scenario {
    Scenario {
        name,
        table: "flyway_schema_history",
        steps,
        queries: queries.iter().map(|q| (*q).to_owned()).collect(),
        flyway_hangs: false,
    }
}

fn scenarios(dialect: Dialect) -> Vec<Scenario> {
    let pg = dialect == Dialect::Postgres;
    let sqlite = dialect == Dialect::Sqlite;
    // SQLite has no CREATE OR REPLACE VIEW: the view is dropped and made again.
    let view = |text: &'static str| -> &'static str {
        match text.strip_prefix("CREATE OR REPLACE VIEW ") {
            Some(rest) if sqlite => {
                let name = rest.split_whitespace().next().unwrap();
                Box::leak(
                    format!("DROP VIEW IF EXISTS {name};\nCREATE VIEW {rest}").into_boxed_str(),
                )
            }
            _ => text,
        }
    };
    let mut all = Vec::new();

    // V and R files; a repeatable changed runs again, after the versioned files.
    let v1 = (
        "V1__create_people.sql",
        "CREATE TABLE people (id INT PRIMARY KEY, name VARCHAR(50) NOT NULL);\n\
         INSERT INTO people (id, name) VALUES (1, 'Ada');\n\
         INSERT INTO people (id, name) VALUES (2, 'Brook');\n",
    );
    let v2 = (
        "V2__add_city.sql",
        "ALTER TABLE people ADD COLUMN city VARCHAR(50);\n\
         UPDATE people SET city = 'Hamadan' WHERE id = 1;\n",
    );
    let r_view_1 = (
        "R__people_view.sql",
        view("CREATE OR REPLACE VIEW people_view AS SELECT id, name FROM people;\n"),
    );
    let r_view_2 = (
        "R__people_view.sql",
        view("CREATE OR REPLACE VIEW people_view AS SELECT id, name, city FROM people;\n"),
    );
    let r_count = (
        "R__a_count_view.sql",
        view("CREATE OR REPLACE VIEW a_count_view AS SELECT COUNT(*) AS n FROM people;\n"),
    );
    let v3 = (
        "V3__more_people.sql",
        "INSERT INTO people (id, name, city) VALUES (3, 'Cyrus', 'Ecbatana');\n",
    );
    all.push(scenario(
        "versioned_and_repeatable",
        vec![
            step(Cmd::Migrate, &[v1, v2, r_view_1, r_count]),
            step(Cmd::Info, &[v1, v2, r_view_1, r_count]),
            step(Cmd::Validate, &[v1, v2, v3, r_view_2, r_count]),
            step(Cmd::Info, &[v1, v2, v3, r_view_2, r_count]),
            step(Cmd::Migrate, &[v1, v2, v3, r_view_2, r_count]),
            step(Cmd::Validate, &[v1, v2, v3, r_view_2, r_count]),
            step(Cmd::Info, &[v1, v2, v3, r_view_2, r_count]),
        ],
        &[
            "SELECT id, name, city FROM people ORDER BY id",
            "SELECT * FROM people_view ORDER BY id",
        ],
    ));

    // Dotted and underscored versions, subfolders, a hidden folder, `.SQL`.
    let folders = [
        ("V1__base.sql", "CREATE TABLE marks (v VARCHAR(20));\n"),
        ("V1.1__dotted.sql", "INSERT INTO marks VALUES ('1.1');\n"),
        (
            "sub/V1.2__in_a_folder.sql",
            "INSERT INTO marks VALUES ('1.2');\n",
        ),
        (
            "sub/deeper/V009_4__underscored.sql",
            "INSERT INTO marks VALUES ('009_4');\n",
        ),
        ("V1.10__ten.sql", "INSERT INTO marks VALUES ('1.10');\n"),
        (
            "V2.0.1__three_parts.sql",
            "INSERT INTO marks VALUES ('2.0.1');\n",
        ),
        (
            "V1.3__upper_case.SQL",
            "INSERT INTO marks VALUES ('1.3');\n",
        ),
        (
            "V0001.5__leading_zeros.sql",
            "INSERT INTO marks VALUES ('0001.5');\n",
        ),
        (
            ".hidden/V5__hidden.sql",
            "INSERT INTO marks VALUES ('5');\n",
        ),
    ];
    all.push(scenario(
        "versions_and_folders",
        vec![
            step(Cmd::Info, &folders),
            step(Cmd::Migrate, &folders),
            step(Cmd::Validate, &folders),
            step(Cmd::Info, &folders),
        ],
        &["SELECT v FROM marks ORDER BY v"],
    ));

    // Misnamed files: skipped, or refused with validateMigrationNaming; duplicates refused.
    let ok = ("V1__ok.sql", "CREATE TABLE n1 (id INT);\n");
    let misnamed = [
        ok,
        ("v2__lower_prefix.sql", "CREATE TABLE n2 (id INT);\n"),
        ("R1__repeatable_with_version.sql", "SELECT 1;\n"),
        ("V__no_version.sql", "SELECT 1;\n"),
        ("Xyz__unknown_prefix.sql", "SELECT 1;\n"),
        ("V3_single_separator.sql", "SELECT 1;\n"),
        ("notes.txt", "not a migration\n"),
    ];
    all.push(scenario(
        "file_names",
        vec![
            step(Cmd::Migrate, &misnamed),
            step(Cmd::Validate, &misnamed).with("validateMigrationNaming", "true"),
            step(Cmd::Migrate, &misnamed).with("validateMigrationNaming", "true"),
            step(
                Cmd::Migrate,
                &[
                    ok,
                    ("V2__first.sql", "SELECT 1;\n"),
                    ("V2.0__second.sql", "SELECT 2;\n"),
                ],
            ),
            step(
                Cmd::Migrate,
                &[
                    ok,
                    ("a/R__same.sql", "SELECT 1;\n"),
                    ("b/R__same.sql", "SELECT 2;\n"),
                ],
            ),
            step(
                Cmd::Migrate,
                &[
                    ok,
                    ("a/R__same.sql", "SELECT 1;\n"),
                    ("b/R__same.sql", "SELECT 1;\n"),
                ],
            ),
            step(Cmd::Info, &[ok, ("V__no_version.sql", "SELECT 1;\n")]),
        ],
        &[],
    ));

    // `.sql.conf` beside a file: outside a transaction; a failure there; an unknown key.
    let t = ("V1__table.sql", "CREATE TABLE t (id INT);\n");
    let outside = (
        "V2__outside.sql",
        "INSERT INTO t VALUES (1);\nINSERT INTO t VALUES (2);\n",
    );
    let outside_conf = ("V2__outside.sql.conf", "executeInTransaction=false\n");
    let fails = (
        "V3__fails_outside.sql",
        "INSERT INTO t VALUES (3);\nINSERT INTO missing_table VALUES (4);\n",
    );
    let fails_conf = ("V3__fails_outside.sql.conf", "executeInTransaction=false\n");
    let fixed = ("V3__fails_outside.sql", "INSERT INTO t VALUES (30);\n");
    all.push(scenario(
        "sql_conf",
        vec![
            step(Cmd::Migrate, &[t, outside, outside_conf]),
            step(Cmd::Validate, &[t, outside]),
            step(Cmd::Migrate, &[t, outside, outside_conf, fails, fails_conf]),
            step(
                Cmd::Validate,
                &[t, outside, outside_conf, fails, fails_conf],
            ),
            step(Cmd::Info, &[t, outside, outside_conf, fails, fails_conf]),
            step(Cmd::Repair, &[t, outside, outside_conf, fixed, fails_conf]),
            step(Cmd::Migrate, &[t, outside, outside_conf, fixed, fails_conf]),
            step(
                Cmd::Migrate,
                &[
                    t,
                    outside,
                    outside_conf,
                    fixed,
                    fails_conf,
                    ("V4__bad_conf.sql", "SELECT 1;\n"),
                    ("V4__bad_conf.sql.conf", "noSuchKey=true\n"),
                ],
            ),
        ],
        &["SELECT id FROM t ORDER BY id"],
    ));

    // An applied file edited, another renamed: validation refuses, repair aligns.
    let e1 = ("V1__first.sql", "CREATE TABLE e1 (id INT);\n");
    let e1_edited = ("V1__first.sql", "CREATE TABLE e1 (id INT);\n-- edited\n");
    let e2 = ("V2__second_name.sql", "CREATE TABLE e2 (id INT);\n");
    let e2_renamed = ("V2__renamed.sql", "CREATE TABLE e2 (id INT);\n");
    let er = (
        "R__e_view.sql",
        view("CREATE OR REPLACE VIEW e_view AS SELECT id FROM e1;\n"),
    );
    all.push(scenario(
        "edited_applied_file",
        vec![
            step(Cmd::Migrate, &[e1, e2, er]),
            step(Cmd::Validate, &[e1_edited, e2_renamed, er]),
            step(Cmd::Migrate, &[e1_edited, e2_renamed, er]),
            step(Cmd::Info, &[e1_edited, e2_renamed, er]),
            step(Cmd::Repair, &[e1_edited, e2_renamed, er]),
            step(Cmd::Validate, &[e1_edited, e2_renamed, er]),
            step(Cmd::Repair, &[e1_edited, e2_renamed, er]),
        ],
        &[],
    ));

    // An applied file deleted: validation refuses, repair marks it deleted.
    let d1 = ("V1__d_one.sql", "CREATE TABLE d1 (id INT);\n");
    let d2 = ("V2__d_two.sql", "CREATE TABLE d2 (id INT);\n");
    let d3 = ("V3__d_three.sql", "CREATE TABLE d3 (id INT);\n");
    all.push(scenario(
        "deleted_applied_file",
        vec![
            step(Cmd::Migrate, &[d1, d2, d3]),
            step(Cmd::Validate, &[d1, d3]),
            step(Cmd::Migrate, &[d1, d3]),
            step(Cmd::Repair, &[d1, d3]),
            step(Cmd::Validate, &[d1, d3]),
            step(Cmd::Info, &[d1, d3]),
            step(Cmd::Migrate, &[d1, d3]),
            step(Cmd::Repair, &[d1, d3]),
        ],
        &[],
    ));

    // A file failing halfway: PostgreSQL rolls it back; MySQL and MariaDB keep a failed row.
    let ok1 = ("V1__ok.sql", "CREATE TABLE ok1 (id INT);\n");
    let breaks = (
        "V2__breaks.sql",
        "CREATE TABLE half (id INT);\nINSERT INTO half VALUES (1);\n\
         INSERT INTO no_such_table VALUES (1);\n",
    );
    let mended = (
        "V2__breaks.sql",
        "CREATE TABLE IF NOT EXISTS half (id INT);\nINSERT INTO half VALUES (2);\n",
    );
    all.push(scenario(
        "failure_halfway",
        vec![
            step(Cmd::Migrate, &[ok1, breaks]),
            step(Cmd::Migrate, &[ok1, breaks]),
            step(Cmd::Info, &[ok1, breaks]),
            step(Cmd::Validate, &[ok1, breaks]),
            step(Cmd::Repair, &[ok1, mended]),
            step(Cmd::Migrate, &[ok1, mended]),
        ],
        &["SELECT COUNT(*) FROM ok1"],
    ));

    // The failed statement is shown only with DEBUG; without it, the hint.
    all.push(scenario(
        "failure_without_debug",
        vec![
            step(
                Cmd::Migrate,
                &[("V1__breaks.sql", "SELECT * FROM no_such_table;\n")],
            )
            .quiet(),
        ],
        &[],
    ));

    // A repeatable migration failing.
    let rr1 = ("V1__r_one.sql", "CREATE TABLE r1 (id INT);\n");
    let rbroken = (
        "R__broken.sql",
        "CREATE TABLE r2 (id INT);\nINSERT INTO no_such_table VALUES (1);\n",
    );
    let rmended = ("R__broken.sql", "CREATE TABLE IF NOT EXISTS r2 (id INT);\n");
    all.push(scenario(
        "repeatable_failure",
        vec![
            step(Cmd::Migrate, &[rr1, rbroken]),
            step(Cmd::Validate, &[rr1, rbroken]),
            step(Cmd::Migrate, &[rr1, rbroken]),
            step(Cmd::Info, &[rr1, rbroken]),
            step(Cmd::Repair, &[rr1, rmended]),
            step(Cmd::Migrate, &[rr1, rmended]),
        ],
        &[],
    ));

    // Out of order, and a version newer than every file.
    let o1 = ("V1__o_one.sql", "CREATE TABLE o1 (id INT);\n");
    let o2 = ("V2__o_two.sql", "CREATE TABLE o2 (id INT);\n");
    let o3 = ("V3__o_three.sql", "CREATE TABLE o3 (id INT);\n");
    let o4 = ("V4__o_four.sql", "CREATE TABLE o4 (id INT);\n");
    all.push(scenario(
        "out_of_order",
        vec![
            step(Cmd::Migrate, &[o1, o3]),
            step(Cmd::Migrate, &[o1, o2, o3]),
            step(Cmd::Info, &[o1, o2, o3]),
            step(Cmd::Validate, &[o1, o2, o3]),
            step(Cmd::Migrate, &[o1, o2, o3]).with("outOfOrder", "true"),
            step(Cmd::Info, &[o1, o2, o3]),
            step(Cmd::Migrate, &[o1, o2, o3, o4]),
            step(Cmd::Migrate, &[o1, o2, o3]),
            step(Cmd::Validate, &[o1, o2, o3]),
            step(Cmd::Info, &[o1, o2, o3]),
            step(Cmd::Validate, &[o1, o2, o3]).with("ignoreMigrationPatterns", "*:missing"),
            step(Cmd::Repair, &[o1, o2, o3]),
        ],
        &[],
    ));

    // baseline on a schema made before Flyway.
    let b1 = ("V1__b_one.sql", "CREATE TABLE b1 (id INT);\n");
    let b2 = ("V2__b_two.sql", "CREATE TABLE b2 (id INT);\n");
    let b3 = ("V3__b_three.sql", "CREATE TABLE b3 (id INT);\n");
    all.push(scenario(
        "baseline",
        vec![
            step(Cmd::Migrate, &[b1, b2, b3]).before("CREATE TABLE existing (id INT)"),
            step(Cmd::Info, &[b1, b2, b3]),
            step(Cmd::Baseline, &[b1, b2, b3])
                .with("baselineVersion", "2")
                .with("baselineDescription", "Before the tool"),
            step(Cmd::Baseline, &[b1, b2, b3])
                .with("baselineVersion", "2")
                .with("baselineDescription", "Before the tool"),
            step(Cmd::Baseline, &[b1, b2, b3]).with("baselineVersion", "3"),
            step(Cmd::Info, &[b1, b2, b3]).with("baselineVersion", "2"),
            step(Cmd::Migrate, &[b1, b2, b3]).with("baselineVersion", "2"),
            step(Cmd::Info, &[b1, b2, b3]),
            step(Cmd::Baseline, &[b1, b2, b3]),
        ],
        &[],
    ));

    all.push(scenario(
        "baseline_on_migrate",
        vec![
            step(Cmd::Migrate, &[b1, b2])
                .before("CREATE TABLE existing (id INT)")
                .with("baselineOnMigrate", "true"),
            step(Cmd::Info, &[b1, b2]),
            step(Cmd::Migrate, &[b1, b2, b3]).with("baselineOnMigrate", "true"),
            step(Cmd::Validate, &[b1, b2, b3]),
        ],
        &[],
    ));

    all.push(scenario(
        "baseline_on_empty_schema",
        vec![
            step(Cmd::Migrate, &[b1]).with("baselineOnMigrate", "true"),
            step(Cmd::Info, &[b1]),
        ],
        &[],
    ));

    all.push(scenario(
        "baseline_first",
        vec![
            step(Cmd::Baseline, &[b1, b2]),
            step(Cmd::Info, &[b1, b2]),
            step(Cmd::Migrate, &[b1, b2]),
            step(Cmd::Validate, &[b1, b2]),
        ],
        &[],
    ));

    // target.
    let g = [
        ("V1__g_one.sql", "CREATE TABLE g1 (id INT);\n"),
        ("V2__g_two.sql", "CREATE TABLE g2 (id INT);\n"),
        ("V3__g_three.sql", "CREATE TABLE g3 (id INT);\n"),
        ("V4__g_four.sql", "CREATE TABLE g4 (id INT);\n"),
    ];
    all.push(scenario(
        "target",
        vec![
            step(Cmd::Migrate, &g).with("target", "2"),
            step(Cmd::Info, &g).with("target", "2"),
            step(Cmd::Validate, &g).with("target", "2"),
            step(Cmd::Migrate, &g).with("target", "7"),
            step(Cmd::Migrate, &g).with("target", "3?"),
            step(Cmd::Migrate, &g).with("target", "current"),
            step(Cmd::Migrate, &g).with("target", "next"),
            step(Cmd::Migrate, &g).with("target", "7?"),
            step(Cmd::Info, &g).with("target", "1.5"),
        ],
        &[],
    ));

    // Placeholders, and Flyway's own.
    let notes = "CREATE TABLE notes (k VARCHAR(40), v VARCHAR(500));\n\
         INSERT INTO notes VALUES ('owner', '${owner}');\n\
         INSERT INTO notes VALUES ('greeting', '${GREETING}');\n\
         INSERT INTO notes VALUES ('schema', '${flyway:defaultSchema}');\n\
         INSERT INTO notes VALUES ('user', '${flyway:user}');\n\
         INSERT INTO notes VALUES ('database', '${flyway:database}');\n\
         INSERT INTO notes VALUES ('filename', '${flyway:filename}');\n\
         INSERT INTO notes VALUES ('table', '${flyway:table}');\n\
         INSERT INTO notes VALUES ('environment', '${flyway:environment}');\n\
         INSERT INTO notes VALUES ('workdir', '${flyway:workingDirectory}');\n\
         INSERT INTO notes VALUES ('timestamp', '${flyway:timestamp}');\n";
    let p1 = ("V1__notes.sql", notes);
    let pr = (
        "R__notes_view.sql",
        view("CREATE OR REPLACE VIEW notes_view AS SELECT k, v, '${owner}' AS owner FROM notes;\n"),
    );
    let p2 = (
        "V2__missing.sql",
        "INSERT INTO notes VALUES ('missing', '${missing}');\n",
    );
    all.push(scenario(
        "placeholders",
        vec![
            step(Cmd::Migrate, &[p1, pr])
                .with("placeholders.owner", "Ada")
                .with("placeholders.Greeting", "hello"),
            step(Cmd::Info, &[p1, pr])
                .with("placeholders.owner", "Ada")
                .with("placeholders.Greeting", "hello"),
            step(Cmd::Validate, &[p1, pr])
                .with("placeholders.owner", "Brook")
                .with("placeholders.Greeting", "hello"),
            step(Cmd::Migrate, &[p1, pr])
                .with("placeholders.owner", "Brook")
                .with("placeholders.Greeting", "hello"),
            step(Cmd::Migrate, &[p1, pr, p2])
                .with("placeholders.owner", "Brook")
                .with("placeholders.Greeting", "hello"),
            step(Cmd::Migrate, &[p1, pr, p2]).with("placeholderReplacement", "false"),
            step(Cmd::Validate, &[p1, pr, p2])
                .with("placeholders.owner", "Brook")
                .with("placeholders.Greeting", "hello"),
        ],
        &[
            "SELECT k, v FROM notes WHERE k <> 'timestamp' ORDER BY k",
            "SELECT LENGTH(v) FROM notes WHERE k = 'timestamp'",
            "SELECT k, owner FROM notes_view WHERE k = 'owner'",
        ],
    ));

    // outputQueryResults.
    let q1 = (
        "V1__data.sql",
        "CREATE TABLE q (id INT, name VARCHAR(20), note VARCHAR(20));\n\
         INSERT INTO q VALUES (1, 'one', NULL);\n\
         INSERT INTO q VALUES (2, 'two', 'second');\n",
    );
    let q2 = (
        "V2__queries.sql",
        "SELECT id, name, note FROM q ORDER BY id;\n\
         SELECT COUNT(*) AS total FROM q;\n\
         SELECT id FROM q WHERE id < 0;\n\
         SELECT name AS label, id + 1 FROM q ORDER BY id;\n",
    );
    let qr = ("R__show.sql", "SELECT id FROM q ORDER BY id;\n");
    all.push(scenario(
        "query_results",
        vec![
            step(Cmd::Migrate, &[q1, q2]),
            step(Cmd::Migrate, &[q1, q2, qr]).with("outputQueryResults", "false"),
        ],
        &[],
    ));

    // What the database warns of.
    let warn_file = if pg {
        (
            "V1__notices.sql",
            "DO $$ BEGIN RAISE NOTICE 'hello from a notice'; END $$;\n\
             DO $$ BEGIN RAISE WARNING 'careful now'; END $$;\n\
             DROP TABLE IF EXISTS nothing_here;\n\
             CREATE TABLE w (id INT);\n",
        )
    } else {
        (
            "V1__warnings.sql",
            "DROP TABLE IF EXISTS nothing_here;\n\
             CREATE TABLE w (id INT);\n\
             CREATE TABLE IF NOT EXISTS w (id INT);\n\
             INSERT INTO w VALUES (1);\n",
        )
    };
    all.push(scenario(
        "warnings",
        vec![step(Cmd::Migrate, &[warn_file])],
        &[],
    ));

    // No migrations at all, and a location that isn't there.
    all.push(scenario(
        "no_migrations",
        vec![
            step(Cmd::Migrate, &[]),
            step(Cmd::Validate, &[]),
            step(Cmd::Info, &[]),
            step(Cmd::Migrate, &[]).no_folder(),
            step(Cmd::Validate, &[]).no_folder(),
            step(Cmd::Migrate, &[])
                .no_folder()
                .with("failOnMissingLocations", "true"),
        ],
        &[],
    ));

    // Connected with no schema (PostgreSQL's search_path empty, no database in a MySQL URL):
    // every command is refused once connected, after its first two lines; nothing written.
    let n1 = ("V1__n_one.sql", "CREATE TABLE n1 (id INT);\n");
    // (SQLite is never without its schema, "main")
    if !sqlite {
        all.push(scenario(
            "no_schema_at_all",
            vec![
                step(Cmd::Migrate, &[n1]).no_schema(),
                step(Cmd::Info, &[n1]).no_schema(),
                step(Cmd::Validate, &[n1]).no_schema(),
                step(Cmd::Baseline, &[n1]).no_schema(),
                step(Cmd::Repair, &[n1]).no_schema(),
                step(Cmd::Migrate, &[n1]),
            ],
            &[],
        ));
    }

    // ignoreMigrationPatterns and validateOnMigrate.
    let i1 = ("V1__i_one.sql", "CREATE TABLE i1 (id INT);\n");
    let i1_edited = ("V1__i_one.sql", "CREATE TABLE i1 (id INT); -- edited\n");
    let i2 = ("V2__i_two.sql", "CREATE TABLE i2 (id INT);\n");
    let i3 = ("V3__i_three.sql", "CREATE TABLE i3 (id INT);\n");
    all.push(scenario(
        "ignore_patterns",
        vec![
            step(Cmd::Migrate, &[i1, i2]),
            step(Cmd::Validate, &[i1]).with("ignoreMigrationPatterns", "*:missing"),
            step(Cmd::Migrate, &[i1_edited, i2]).with("validateOnMigrate", "false"),
            step(Cmd::Validate, &[i1, i2, i3]),
            step(Cmd::Validate, &[i1, i2, i3]).with("ignoreMigrationPatterns", "*:pending"),
            step(Cmd::Validate, &[i1, i2, i3]).with("ignoreMigrationPatterns", "*:bogus"),
            step(Cmd::Validate, &[i1, i2, i3]).with(
                "ignoreMigrationPatterns",
                "versioned:pending,repeatable:missing",
            ),
        ],
        &[],
    ));

    // Settings Flyway refuses when a command reads them (a pattern, a target, a baseline
    // version), on every command: where the refusal comes, and what was done before it.
    let bad_pattern = |s: Step| s.with("ignoreMigrationPatterns", "*:bogus");
    let bad_target = |s: Step| s.with("target", "abc");
    let bad_baseline = |s: Step| s.with("baselineVersion", "abc");
    all.push(scenario(
        "refused_settings",
        vec![
            bad_pattern(step(Cmd::Info, &[i1])),
            bad_target(step(Cmd::Info, &[i1])),
            bad_baseline(step(Cmd::Info, &[i1])),
            bad_pattern(step(Cmd::Validate, &[i1])),
            bad_target(step(Cmd::Validate, &[i1])),
            bad_baseline(step(Cmd::Validate, &[i1])),
            bad_pattern(step(Cmd::Repair, &[i1])),
            bad_target(step(Cmd::Repair, &[i1])),
            bad_baseline(step(Cmd::Repair, &[i1])),
            bad_pattern(step(Cmd::Migrate, &[i1])),
            bad_target(step(Cmd::Migrate, &[i1])),
            bad_baseline(step(Cmd::Migrate, &[i1])),
            bad_baseline(step(Cmd::Baseline, &[i1])),
            bad_pattern(step(Cmd::Baseline, &[i1])),
            bad_target(step(Cmd::Baseline, &[i1])),
            step(Cmd::Migrate, &[i1, i2]),
            bad_pattern(step(Cmd::Migrate, &[i1, i2])),
            bad_target(step(Cmd::Migrate, &[i1, i2])),
            bad_baseline(step(Cmd::Migrate, &[i1, i2])),
            bad_baseline(step(Cmd::Baseline, &[i1, i2])),
            bad_baseline(step(Cmd::Migrate, &[i1, i2]))
                .before("DROP TABLE flyway_schema_history")
                .with("baselineOnMigrate", "true"),
        ],
        &[],
    ));

    // installedBy and another table name.
    let mut custom = scenario(
        "installed_by_and_table",
        vec![
            step(
                Cmd::Migrate,
                &[("V1__c_one.sql", "CREATE TABLE c1 (id INT);\n")],
            )
            .with("table", "my_history")
            .with("installedBy", "deployer"),
            step(
                Cmd::Info,
                &[("V1__c_one.sql", "CREATE TABLE c1 (id INT);\n")],
            )
            .with("table", "my_history"),
        ],
        &[],
    );
    custom.table = "my_history";
    all.push(custom);

    // Baseline migrations (`B` files).
    let s = [
        (
            "B2__snapshot.sql",
            "CREATE TABLE s1 (id INT);\nCREATE TABLE s2 (id INT);\n",
        ),
        ("V1__s_one.sql", "CREATE TABLE s1 (id INT);\n"),
        ("V2__s_two.sql", "CREATE TABLE s2 (id INT);\n"),
        ("V3__s_three.sql", "CREATE TABLE s3 (id INT);\n"),
    ];
    let mut s_later = s.to_vec();
    s_later.push(("B3__later.sql", "CREATE TABLE s3 (id INT);\n"));
    all.push(scenario(
        "baseline_migrations",
        vec![
            step(Cmd::Info, &s),
            step(Cmd::Migrate, &s),
            step(Cmd::Info, &s),
            step(Cmd::Migrate, &s_later),
            step(Cmd::Validate, &s_later),
        ],
        &[],
    ));

    if pg {
        // Statements PostgreSQL can't run in a transaction.
        let c1 = ("V1__c_table.sql", "CREATE TABLE c (id INT);\n");
        let c2 = (
            "V2__c_index.sql",
            "CREATE INDEX CONCURRENTLY c_idx ON c (id);\n",
        );
        let c3 = (
            "V3__mixed.sql",
            "CREATE TABLE c2 (id INT);\nCREATE INDEX CONCURRENTLY c2_idx ON c2 (id);\n",
        );
        let c4 = ("V4__vacuum.sql", "VACUUM c;\n");
        let c5 = (
            "V5__fails.sql",
            "VACUUM c;\nCREATE INDEX CONCURRENTLY c5_idx ON nope (id);\n",
        );
        let c5_fixed = ("V5__fails.sql", "VACUUM c;\n");
        let c6 = (
            "V6__fails_too.sql",
            "VACUUM c;\nCREATE INDEX CONCURRENTLY c6_idx ON nope (id);\n",
        );
        // Under Flyway's default lock (a transaction kept open on its other connection), real
        // Flyway 13.10.3 waits forever on CREATE INDEX CONCURRENTLY; this step shows it.
        let mut hangs = scenario(
            "concurrently_default_lock",
            vec![step(Cmd::Migrate, &[c1, c2]).timeout(20)],
            &[],
        );
        hangs.flyway_hangs = true;
        all.push(hangs);
        // The rest under the session lock, Flyway's documented setting for such files.
        let session = |s: Step| s.with("postgresql.transactional.lock", "false");
        all.push(scenario(
            "concurrently",
            vec![
                session(step(Cmd::Migrate, &[c1, c2])),
                session(step(Cmd::Migrate, &[c1, c2, c3])),
                session(step(Cmd::Migrate, &[c1, c2, c3]).with("mixed", "true")),
                session(step(Cmd::Migrate, &[c1, c2, c3, c4])),
                session(step(Cmd::Info, &[c1, c2, c3, c4])),
                session(step(Cmd::Repair, &[c1, c2, c3, c4])),
                session(step(Cmd::Baseline, &[c1, c2, c3, c4])),
                // A file outside a transaction fails: under the session lock its failed row
                // stays, and repair removes it.
                session(step(Cmd::Migrate, &[c1, c2, c3, c4, c5])),
                session(step(Cmd::Info, &[c1, c2, c3, c4, c5])),
                session(step(Cmd::Migrate, &[c1, c2, c3, c4, c5])),
                session(step(Cmd::Repair, &[c1, c2, c3, c4, c5_fixed])),
                session(step(Cmd::Migrate, &[c1, c2, c3, c4, c5_fixed])),
                // The same failure under the default lock.
                step(Cmd::Migrate, &[c1, c2, c3, c4, c5_fixed, c6]),
                step(Cmd::Info, &[c1, c2, c3, c4, c5_fixed, c6]),
            ],
            &[],
        ));

        // An error with the fields PgJDBC writes after its message: Detail, Hint, Where.
        all.push(scenario(
            "pg_error_fields",
            vec![
                step(
                    Cmd::Migrate,
                    &[(
                        "V1__raise.sql",
                        "DO $$ BEGIN RAISE EXCEPTION 'boom' USING DETAIL = 'the detail', \
                         HINT = 'the hint'; END $$;\n",
                    )],
                ),
                step(
                    Cmd::Migrate,
                    &[(
                        "V1__raise.sql",
                        "CREATE TABLE twice (id INT PRIMARY KEY);\n\
                         INSERT INTO twice VALUES (1);\nINSERT INTO twice VALUES (1);\n",
                    )],
                ),
            ],
            &[],
        ));

        // The connection's search_path names a schema that isn't there; then it is. Flyway's
        // default creates it; ekbatan-rs's doesn't, so both sides are told (`createSchemas`).
        let a1 = ("V1__a_one.sql", "CREATE TABLE a1 (id INT);\n");
        all.push(scenario(
            "no_schema",
            vec![
                step(Cmd::Migrate, &[a1])
                    .before("ALTER DATABASE twin SET search_path = app")
                    .with("createSchemas", "true"),
                step(Cmd::Info, &[a1]),
                step(Cmd::Migrate, &[a1]).with("createSchemas", "false"),
                step(Cmd::Migrate, &[a1]).before("CREATE SCHEMA IF NOT EXISTS app"),
                step(Cmd::Info, &[a1]),
            ],
            &["SELECT current_schema()"],
        ));

        // `search_path = ''` names a schema called `""` (it is not an empty path): both create
        // it, when told to (`createSchemas`), and carry on there.
        all.push(scenario(
            "quoted_empty_search_path",
            vec![
                step(Cmd::Migrate, &[a1])
                    .before("ALTER DATABASE twin SET search_path = ''")
                    .with("createSchemas", "true"),
                step(Cmd::Info, &[a1]).with("createSchemas", "true"),
                step(Cmd::Validate, &[a1]).with("createSchemas", "true"),
                step(Cmd::Baseline, &[a1]).with("createSchemas", "true"),
                step(Cmd::Repair, &[a1]).with("createSchemas", "true"),
            ],
            &[],
        ));

        all.push(scenario(
            "no_schema_not_created",
            vec![
                step(Cmd::Migrate, &[a1])
                    .before("ALTER DATABASE twin SET search_path = app")
                    .with("createSchemas", "false"),
                step(Cmd::Info, &[a1]).with("createSchemas", "false"),
            ],
            &[],
        ));

        // COPY ... FROM STDIN with its data in the file.
        all.push(scenario(
            "copy",
            vec![step(
                Cmd::Migrate,
                &[(
                    "V1__copy.sql",
                    "CREATE TABLE cp (id INT, name TEXT);\n\
                     COPY cp (id, name) FROM STDIN;\n\
                     1\tone\n\
                     2\ttwo\n\
                     \\.\n\
                     INSERT INTO cp VALUES (3, 'three');\n",
                )],
            )],
            &["SELECT id, name FROM cp ORDER BY id"],
        ));

        // Bodies and strings with semicolons in them.
        all.push(scenario(
            "pg_bodies",
            vec![step(
                Cmd::Migrate,
                &[(
                    "V1__function.sql",
                    "CREATE TABLE f (v TEXT);\n\
                     CREATE FUNCTION add_f(x TEXT) RETURNS void AS $$\n\
                     BEGIN\n\
                     \x20 INSERT INTO f VALUES (x); -- a semicolon in the body\n\
                     END;\n\
                     $$ LANGUAGE plpgsql;\n\
                     SELECT add_f('from a function');\n\
                     INSERT INTO f VALUES (E'it\\'s escaped; really');\n\
                     CREATE FUNCTION tagged() RETURNS TEXT AS $body$ SELECT 'a;b'::TEXT $body$ LANGUAGE sql;\n\
                     INSERT INTO f SELECT tagged();\n\
                     /* a comment; with a semicolon */\n\
                     INSERT INTO f VALUES ('after the comment');\n",
                )],
            )],
            &["SELECT v FROM f ORDER BY v"],
        ));
    } else if sqlite {
        // A trigger's body, with semicolons in it, and CASE ... END inside BEGIN ... END.
        all.push(scenario(
            "sqlite_bodies",
            vec![step(
                Cmd::Migrate,
                &[(
                    "V1__trigger.sql",
                    "CREATE TABLE f (v TEXT);\n\
                     CREATE TABLE seen (v TEXT);\n\
                     CREATE TRIGGER f_seen AFTER INSERT ON f\n\
                     BEGIN\n\
                     \x20 INSERT INTO seen VALUES (CASE WHEN new.v LIKE '%;%' THEN 'semicolon' ELSE 'plain' END); -- a semicolon\n\
                     \x20 INSERT INTO seen VALUES ('second; statement');\n\
                     END;\n\
                     INSERT INTO f VALUES ('it''s; quoted');\n\
                     /* a comment; with a semicolon */\n\
                     INSERT INTO f VALUES ('after the comment');\n",
                )],
            )],
            &["SELECT v FROM f ORDER BY v", "SELECT v FROM seen ORDER BY v"],
        ));

        // PRAGMA foreign_keys can't change inside a transaction: Flyway runs a file of it alone
        // outside one, and refuses it beside other statements unless mixed is on.
        let k1 = (
            "V1__keys.sql",
            "CREATE TABLE parent (id INT PRIMARY KEY);\n\
             CREATE TABLE child (id INT, parent_id INT REFERENCES parent (id));\n",
        );
        let k2 = ("V2__keys_off.sql", "PRAGMA foreign_keys = OFF;\n");
        let k3 = ("V3__orphan.sql", "INSERT INTO child VALUES (1, 99);\n");
        let k4 = (
            "V4__mixed.sql",
            "INSERT INTO parent VALUES (1);\nPRAGMA foreign_keys = ON;\n",
        );
        all.push(scenario(
            "sqlite_foreign_keys_pragma",
            vec![
                step(Cmd::Migrate, &[k1, k2, k3]),
                step(Cmd::Info, &[k1, k2, k3]),
                step(Cmd::Migrate, &[k1, k2, k3, k4]),
                step(Cmd::Migrate, &[k1, k2, k3, k4]).with("mixed", "true"),
                step(Cmd::Validate, &[k1, k2, k3, k4]),
            ],
            &[
                "SELECT id, parent_id FROM child ORDER BY id",
                "SELECT id FROM parent",
            ],
        ));

        // SQLite's own tables don't make a schema non-empty: sqlite_sequence (left when a table
        // with AUTOINCREMENT is dropped) and Android's android_metadata.
        let y1 = ("V1__y_one.sql", "CREATE TABLE y1 (id INT);\n");
        all.push(scenario(
            "sqlite_system_tables",
            vec![
                step(Cmd::Migrate, &[y1])
                    .before("CREATE TABLE gone (id INTEGER PRIMARY KEY AUTOINCREMENT)")
                    .before("INSERT INTO gone DEFAULT VALUES")
                    .before("DROP TABLE gone")
                    .before("CREATE TABLE android_metadata (locale TEXT)"),
                step(Cmd::Info, &[y1]),
            ],
            &["SELECT name FROM sqlite_sequence"],
        ));
    } else {
        // DELIMITER and a stored procedure.
        all.push(scenario(
            "delimiter",
            vec![step(
                Cmd::Migrate,
                &[(
                    "V1__procedure.sql",
                    "CREATE TABLE calls (n INT);\n\
                     DELIMITER $$\n\
                     CREATE PROCEDURE add_call(IN x INT)\n\
                     BEGIN\n\
                     \x20 INSERT INTO calls VALUES (x);\n\
                     \x20 INSERT INTO calls VALUES (x + 1);\n\
                     END $$\n\
                     DELIMITER ;\n\
                     CALL add_call(10);\n\
                     # a hash comment; with a semicolon\n\
                     INSERT INTO calls VALUES (99);\n\
                     /*!40101 INSERT INTO calls VALUES (7) */;\n",
                )],
            )],
            &["SELECT n FROM calls ORDER BY n"],
        ));
    }
    all
}

// -- running ---------------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tool {
    Flyway,
    Ekbatan,
}

impl Tool {
    fn letter(self) -> char {
        match self {
            Tool::Flyway => 'F',
            Tool::Ekbatan => 'E',
        }
    }
}

/// One step of a run: what the tool said, and the database after it.
struct Done {
    tool: Tool,
    raw: Value,
    said: Value,
    state: Value,
}

struct Context<'a> {
    dialect: Dialect,
    server: &'a Server,
    flyway: Flyway,
    out: PathBuf,
    target: String,
}

async fn run_dialect(
    dialect: Dialect,
    scenarios: &[Scenario],
    classes: &Path,
    classpath: &str,
    out: &Path,
) -> Report {
    let server = start(dialect).await;
    let mut ctx = Context {
        dialect,
        server: &server,
        flyway: Flyway::start(classes, classpath),
        out: out.join(dialect_name(dialect)),
        target: format!("twin_{}", dialect_name(dialect)),
    };
    let mut report = Report::default();
    for scenario in scenarios {
        let n = scenario.steps.len();
        let flyway = run(&mut ctx, scenario, &vec![Tool::Flyway; n]).await;
        let ekbatan = run(&mut ctx, scenario, &vec![Tool::Ekbatan; n]).await;
        report.saw(&[&flyway, &ekbatan]);
        if scenario.flyway_hangs && allowed(L10) {
            report.seen.insert(L10.to_owned());
        }
        report.add(
            dialect,
            scenario.name,
            "twins",
            compare_twins(dialect, scenario, &flyway, &ekbatan),
        );
        let mut handovers = Vec::new();
        for first in [Tool::Flyway, Tool::Ekbatan] {
            let then = if first == Tool::Flyway {
                Tool::Ekbatan
            } else {
                Tool::Flyway
            };
            let mut differences = Vec::new();
            for k in 1..n {
                let tools: Vec<Tool> = (0..n).map(|j| if j < k { first } else { then }).collect();
                let mixed = run(&mut ctx, scenario, &tools).await;
                report.saw(&[&mixed]);
                differences.extend(compare_handover(
                    dialect, scenario, &tools, &mixed, &flyway, &ekbatan,
                ));
            }
            let direction = if first == Tool::Flyway {
                "flyway->ekbatan"
            } else {
                "ekbatan->flyway"
            };
            handovers.push((direction, differences));
        }
        for (direction, differences) in handovers {
            report.add(dialect, scenario.name, direction, differences);
        }
        println!("[{}] {} done", dialect_name(dialect), scenario.name);
    }
    report
}

/// One run of a scenario on a fresh database, each step by the tool given for it.
async fn run(ctx: &mut Context<'_>, scenario: &Scenario, tools: &[Tool]) -> Vec<Done> {
    let server = ctx.server;
    let reset: Vec<String> = match ctx.dialect {
        Dialect::Postgres => vec![
            format!("DROP DATABASE IF EXISTS {DATABASE} WITH (FORCE)"),
            format!("CREATE DATABASE {DATABASE}"),
        ],
        Dialect::MySql | Dialect::MariaDb => vec![
            format!("DROP DATABASE IF EXISTS {DATABASE}"),
            format!("CREATE DATABASE {DATABASE}"),
        ],
        // a file, made by the first connection to it
        Dialect::Sqlite => {
            server.remove_sqlite_database(DATABASE);
            Vec::new()
        }
    };
    if !reset.is_empty() {
        ctx.flyway.exec(server, server.admin_database, &reset);
    }
    let label: String = tools.iter().map(|t| t.letter()).collect();
    let mut done = Vec::new();
    for (j, (step, tool)) in scenario.steps.iter().zip(tools).enumerate() {
        let folder = ctx.out.join(scenario.name).join(format!("step{}", j + 1));
        let _ = std::fs::remove_dir_all(&folder);
        if !step.no_folder {
            std::fs::create_dir_all(&folder).unwrap();
            for (file, text) in &step.files {
                let path = folder.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, text).unwrap();
            }
        }
        if !step.before.is_empty() {
            ctx.flyway.exec(server, DATABASE, &step.before);
        }
        let raw = match tool {
            Tool::Flyway => {
                let mut pairs = vec![("op", "flyway".to_owned())];
                pairs.extend(server.login(DATABASE));
                if step.no_schema {
                    pairs[1].1 = match ctx.dialect {
                        Dialect::Postgres => {
                            format!("{}?options=-c%20search_path%3D", server.jdbc(DATABASE))
                        }
                        Dialect::MySql | Dialect::MariaDb => server.jdbc(""),
                        Dialect::Sqlite => unreachable!("no scenario without a schema on SQLite"),
                    };
                }
                pairs.push(("command", step.command.name().to_owned()));
                pairs.push(("location", folder.display().to_string()));
                pairs.push(("debug", step.debug.to_string()));
                pairs.push(("timeout", step.timeout.to_string()));
                let keys: Vec<String> = step
                    .settings
                    .iter()
                    .map(|(k, _)| format!("flyway.{k}"))
                    .collect();
                for ((_, value), key) in step.settings.iter().zip(&keys) {
                    pairs.push((key.as_str(), value.clone()));
                }
                ctx.flyway.call(&pairs)
            }
            Tool::Ekbatan => ours(ctx, step, &folder).await,
        };
        let said = normalize(ctx.dialect, *tool, &raw, &folder);
        let mut pairs = vec![("op", "read".to_owned())];
        pairs.extend(server.login(DATABASE));
        pairs.push(("dialect", dialect_kind(ctx.dialect).to_owned()));
        pairs.push(("table", scenario.table.to_owned()));
        pairs.extend(scenario.queries.iter().map(|q| ("query", q.clone())));
        let state = ctx.flyway.call(&pairs);
        done.push(Done {
            tool: *tool,
            raw,
            said,
            state,
        });
    }
    let file = ctx.out.join(scenario.name).join(format!("{label}.json"));
    let dump: Vec<Value> = done
        .iter()
        .enumerate()
        .map(|(j, d)| {
            json!({
                "step": j + 1,
                "command": scenario.steps[j].command.name(),
                "tool": d.tool.letter().to_string(),
                "raw": d.raw,
                "compared": d.said,
                "state": d.state,
            })
        })
        .collect();
    std::fs::write(file, serde_json::to_string_pretty(&dump).unwrap()).unwrap();
    done
}

fn dialect_kind(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "postgres",
        Dialect::MySql | Dialect::MariaDb => "mysql",
        Dialect::Sqlite => "sqlite",
    }
}

/// ekbatan-rs's migrator on the step, answering as the Java harness answers.
async fn ours(ctx: &Context<'_>, step: &Step, folder: &Path) -> Value {
    {
        let mut quiet = QUIET.lock().unwrap();
        quiet.retain(|t| t != &ctx.target);
        if !step.debug {
            quiet.push(ctx.target.clone());
        }
    }
    let config = match (step.no_schema, ctx.dialect) {
        (false, _) => ctx.server.config(DATABASE),
        (true, Dialect::Postgres) => {
            let mut config = ctx.server.config(DATABASE);
            config
                .data_source_properties
                .push(("options".to_owned(), "-c search_path=".to_owned()));
            config
        }
        (true, Dialect::MySql | Dialect::MariaDb) => ctx.server.config(""),
        (true, Dialect::Sqlite) => unreachable!("no scenario without a schema on SQLite"),
    };
    let target = Migrator::named_target(ShardIdentifier::new(0, 0), &ctx.target, config);
    let mut builder = Migrator::builder().with_target(target).locations([folder]);
    builder = apply(builder, &step.settings);
    let run = async {
        match step.command {
            Cmd::Migrate => builder.migrate().await.map(|mut r| {
                let r = r.remove(0);
                json!({
                    "command": "migrate",
                    "initialSchemaVersion": r.initial_schema_version,
                    "targetSchemaVersion": r.target_schema_version,
                    "migrationsExecuted": r.migrations_executed,
                    "migrations": r.migrations.iter().map(|m| json!({
                        "version": m.version,
                        "description": m.description,
                        "script": m.script,
                    })).collect::<Vec<_>>(),
                    "warnings": [],
                })
            }),
            Cmd::Validate => builder.validate().await.map(|mut r| {
                let r = r.remove(0);
                json!({
                    "command": "validate",
                    "validateCount": r.validate_count,
                    "warnings": r.warnings,
                })
            }),
            Cmd::Repair => builder.repair().await.map(|mut r| {
                let r = r.remove(0);
                let outputs = |list: &[MigrationOutput]| -> Vec<Value> {
                    list.iter()
                        .map(|m| json!({"version": m.version, "description": m.description}))
                        .collect()
                };
                json!({
                    "command": "repair",
                    "repairActions": r.repair_actions,
                    "migrationsRemoved": outputs(&r.migrations_removed),
                    "migrationsDeleted": outputs(&r.migrations_deleted),
                    "migrationsAligned": outputs(&r.migrations_aligned),
                    "warnings": [],
                })
            }),
            Cmd::Baseline => builder.baseline().await.map(|mut r| {
                let r = r.remove(0);
                json!({
                    "command": "baseline",
                    "successfullyBaselined": r.successfully_baselined,
                    "baselineVersion": r.baseline_version,
                    "warnings": [],
                })
            }),
            Cmd::Info => builder.info().await.map(|mut r| {
                let r = r.remove(0);
                json!({
                    "command": "info",
                    "current": r.schema_version,
                    "all": r.migrations.iter().map(|m| json!({
                        "version": m.version,
                        "description": m.description,
                        "type": m.kind,
                        "script": m.script,
                        "checksum": m.checksum,
                        "installedRank": m.installed_rank,
                        "installedBy": m.installed_by,
                        "state": m.state.display_name(),
                    })).collect::<Vec<_>>(),
                })
            }),
        }
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(step.timeout), run).await;
    let (outcome, error) = match result {
        Err(_) => (
            Value::Null,
            json!({"kind": "timeout", "message": format!("no answer within {} s", step.timeout)}),
        ),
        Ok(Ok(outcome)) => (outcome, Value::Null),
        Ok(Err(Error::Migration { source, .. })) => {
            let kind = match &source {
                MigrationError::Validate { .. } => "validate",
                MigrationError::Failed { .. } => "failed",
                _ => "other",
            };
            (
                Value::Null,
                json!({"kind": kind, "message": source.to_string()}),
            )
        }
        Ok(Err(other)) => (
            Value::Null,
            json!({"kind": "error", "message": other.to_string()}),
        ),
    };
    let logs: Vec<Value> = drain(&ctx.target)
        .into_iter()
        .map(|(level, message)| json!({"level": level.to_string(), "message": message}))
        .collect();
    json!({"outcome": outcome, "error": error, "logs": logs})
}

/// Flyway's settings, by their property names, on the builder.
fn apply(mut b: MigratorBuilder, settings: &[(String, String)]) -> MigratorBuilder {
    for (key, value) in settings {
        let on = value == "true";
        b = match key.as_str() {
            "outOfOrder" => b.out_of_order(on),
            "baselineOnMigrate" => b.baseline_on_migrate(on),
            "baselineVersion" => b.baseline_version(value),
            "baselineDescription" => b.baseline_description(value),
            "target" => b.target(value),
            "outputQueryResults" => b.output_query_results(on),
            "validateOnMigrate" => b.validate_on_migrate(on),
            "ignoreMigrationPatterns" => {
                b.ignore_migration_patterns(value.split(',').map(str::trim))
            }
            "executeInTransaction" => b.execute_in_transaction(on),
            "mixed" => b.mixed(on),
            "installedBy" => b.installed_by(value),
            "validateMigrationNaming" => b.validate_migration_naming(on),
            "table" => b.table(value),
            "placeholderReplacement" => b.placeholder_replacement(on),
            "failOnMissingLocations" => b.fail_on_missing_locations(on),
            "createSchemas" => b.create_schemas(on),
            "postgresql.transactional.lock" => b.postgresql_transactional_lock(on),
            other => match other.strip_prefix("placeholders.") {
                Some(name) => b.placeholder(name, value),
                None => panic!("no builder method for Flyway's {other}"),
            },
        };
    }
    b
}

// -- what is compared, and the differences the ledger allows ------------------------------------

/// Differences the twin runs found that `docs/FLYWAY-LEDGER.md` doesn't list yet, each with a
/// rule written for it below. A rule named here is not applied, so its difference fails the
/// test; take the name out once the difference is decided as allowed (and its ledger row
/// written), or delete the rule once ekbatan-rs matches Flyway. Empty: every difference found
/// so far is either matched or a ledger row.
const NOT_IN_LEDGER_YET: &[&str] = &[];

/// R24: of two files with one version (or one repeatable description), Flyway names first the
/// one its hash set gives first, which changes from one start of Java to the next.
const R24: &str = "R24 a duplicate's files in Flyway's hash-set order";

/// L10: under its default (transactional) PostgreSQL lock, real Flyway waits forever on a file
/// with `CREATE INDEX CONCURRENTLY`; ekbatan-rs runs it.
const L10: &str = "L10 Flyway hangs on CREATE INDEX CONCURRENTLY under its default lock";

fn allowed(rule: &str) -> bool {
    !NOT_IN_LEDGER_YET.contains(&rule)
}

/// Applies a ledger rule: when `apply` changes the text, the rule is counted as seen.
struct Rules {
    seen: BTreeSet<&'static str>,
}

/// What a tool said, as compared: the result or error, and its lines at INFO and up, each
/// with the execution times read as `<time>`, and the differences the ledger allows taken out.
fn normalize(dialect: Dialect, tool: Tool, raw: &Value, folder: &Path) -> Value {
    let mut rules = Rules {
        seen: BTreeSet::new(),
    };
    let folder_text = format!("{}/", folder.display());
    // Both tools read the same folder: its path is shown as <dir>, so a difference seen on
    // several databases and scenarios reads the same.
    let folder_path = folder.display().to_string();
    let dir = |text: &str| text.replace(&folder_path, "<dir>");
    let outcome = match raw.get("outcome") {
        Some(Value::Null) | None => Value::Null,
        Some(outcome) => normalize_outcome(outcome, &folder_text),
    };
    let error = match raw.get("error") {
        Some(Value::Null) | None => Value::Null,
        Some(error) => {
            let message = error["message"].as_str().unwrap_or_default();
            let message = match tool {
                Tool::Flyway => flyway_text(dialect, message, &mut rules),
                Tool::Ekbatan => message.to_owned(),
            };
            let message = placeholder_position(&message, &mut rules);
            let message = offenders(&message, &mut rules);
            json!({"kind": error["kind"].clone(), "message": dir(&without_times(&message))})
        }
    };
    let mut lines = Vec::new();
    for line in raw["logs"].as_array().into_iter().flatten() {
        let level = line["level"].as_str().unwrap_or_default();
        let message = line["message"].as_str().unwrap_or_default();
        if level == "DEBUG" || level == "TRACE" {
            continue;
        }
        let kept = match tool {
            Tool::Flyway => flyway_line(dialect, level, message, &mut rules),
            Tool::Ekbatan => ours_line(message, &mut rules),
        };
        if let Some(message) = kept {
            let message = if dialect == Dialect::Sqlite {
                sqlite_version(&message, &mut rules)
            } else {
                message
            };
            lines.push(Value::String(format!(
                "{level} {}",
                dir(&without_times(&message))
            )));
        }
    }
    json!({
        "outcome": outcome,
        "error": error,
        "logs": lines,
        "allowed": rules.seen.iter().collect::<Vec<_>>(),
    })
}

fn normalize_outcome(outcome: &Value, folder: &str) -> Value {
    let mut outcome = outcome.clone();
    let Some(map) = outcome.as_object_mut() else {
        return outcome;
    };
    // Flyway's results have more fields than both have; only the shared ones are compared.
    map.remove("schemaName");
    map.remove("success");
    if let Some(Value::Array(list)) = map.get_mut("migrations") {
        for m in list.iter_mut() {
            let Some(m) = m.as_object_mut() else { continue };
            if let Some(Value::String(path)) = m.remove("filepath") {
                // Flyway's `filepath` is the file's absolute path; ekbatan-rs's `script` is
                // the path inside the location.
                m.insert(
                    "script".to_owned(),
                    Value::String(path.strip_prefix(folder).unwrap_or(&path).to_owned()),
                );
            }
            m.remove("category");
            m.remove("type");
            m.remove("executionTime");
        }
    }
    for key in [
        "migrationsRemoved",
        "migrationsDeleted",
        "migrationsAligned",
    ] {
        if let Some(Value::Array(list)) = map.get_mut(key) {
            for m in list.iter_mut() {
                if let Some(m) = m.as_object_mut() {
                    m.remove("filepath");
                }
            }
        }
    }
    if let Some(Value::Null) = map.get("warnings") {
        map.insert("warnings".to_owned(), json!([]));
    }
    outcome
}

/// A Flyway line as compared, or `None` when the ledger leaves it out.
fn flyway_line(dialect: Dialect, level: &str, message: &str, rules: &mut Rules) -> Option<String> {
    // M27: Redgate's advert for a file only its paid editions read ("Detected a MySQL option
    // file. Upgrade to use this for database authentication. Try Redgate Edition for free:
    // <link>"), logged when the machine has such a file and the login has no password, as the
    // MySQL test server's root has none. GitHub's Ubuntu runners have /etc/mysql/my.cnf.
    if level == "INFO"
        && message.starts_with("Detected ")
        && message.contains(". Upgrade to ")
        && message.contains(". Try Redgate Edition for free: ")
    {
        rules
            .seen
            .insert("M27 Redgate's advert for a file only its paid editions read");
        return None;
    }
    // W1: Flyway's environment line; ekbatan-rs has no environments.
    if level == "INFO" && message == "Environment: default" {
        rules
            .seen
            .insert("W1 Flyway's Environment line (ekbatan-rs has no environments)");
        return None;
    }
    let mut message = flyway_text(dialect, message, rules);
    // W2: the Database line shows the URL's scheme in Rust's form, as the dialect gives it.
    let (jdbc, scheme) = match dialect {
        Dialect::Postgres => ("jdbc:postgresql:", "postgres://"),
        Dialect::MySql => ("jdbc:mysql:", "mysql://"),
        Dialect::MariaDb => ("jdbc:mariadb:", "mariadb://"),
        Dialect::Sqlite => ("jdbc:sqlite:", "sqlite://"),
    };
    if level == "INFO"
        && let Some(rest) = message.strip_prefix(&format!("Database: {jdbc}******** ("))
    {
        message = format!("Database: {scheme}******** ({rest}");
        rules
            .seen
            .insert("W2 the Database line's URL scheme in Rust's form");
    }
    // W5: the table of settings, under the builder's names.
    if level == "INFO"
        && let Some(table) = settings_table(&message)
    {
        message = table;
        rules
            .seen
            .insert("W5 the settings table under the builder's names");
    }
    if dialect != Dialect::Postgres && level == "WARN" && message.starts_with("DB: ") {
        // X14: MySQL Connector/J gives a warning an SQL state from its own table; MariaDB's
        // driver gives none, as ekbatan-rs gives none.
        if let Some(at) = message.find("(SQL State: ") {
            let rest = &message[at + "(SQL State: ".len()..];
            if let Some(end) = rest.find(" - Error Code: ")
                && end > 0
            {
                message = format!("{}(SQL State: {}", &message[..at], &rest[end..]);
                rules
                    .seen
                    .insert("X14 a MySQL warning's SQL state (Connector/J's table)");
            }
        }
    }
    Some(message)
}

/// Text Flyway wrote (a line or an error), with the allowed differences taken out.
fn flyway_text(dialect: Dialect, text: &str, rules: &mut Rules) -> String {
    let mut text = text.to_owned();
    if dialect == Dialect::MariaDb {
        // X15: MariaDB Connector/J's "(conn=N) " before a server's message.
        let mut out = String::new();
        let mut rest = text.as_str();
        while let Some(at) = rest.find("(conn=") {
            let after = &rest[at + "(conn=".len()..];
            let digits = after.chars().take_while(char::is_ascii_digit).count();
            if digits > 0 && after[digits..].starts_with(") ") {
                out.push_str(&rest[..at]);
                rest = &after[digits + 2..];
                rules.seen.insert("X15 MariaDB Connector/J's '(conn=N) '");
            } else {
                out.push_str(&rest[..at + 1]);
                rest = &rest[at + 1..];
            }
        }
        out.push_str(rest);
        text = out;
    }
    // S4: where to set a schema. Flyway names its own settings (`currentSchema` in the JDBC URL,
    // `schemas`, `defaultSchema`); ekbatan-rs has none of them and names the connection's.
    for (flyway, ours) in [
        (
            "Set the current schema in currentSchema parameter of the JDBC URL or in Flyway's \
             schemas property.",
            "Set the current schema in the connection's search_path.",
        ),
        (
            "Set a default schema for the connection or specify one using the 'defaultSchema' \
             property",
            "Set a default schema for the connection (the database in the URL).",
        ),
    ] {
        if text.contains(flyway) {
            text = text.replace(flyway, ours);
            rules
                .seen
                .insert("S4 where to set a schema: the connection's, not Flyway's settings");
        }
    }
    let ours = "Enable DEBUG logging for ekbatan::migration to see the actual statement causing the \
                problem";
    let flyway = "Run Flyway with -X option to see the actual statement causing the problem";
    if text.contains(flyway) {
        text = text.replace(flyway, ours);
        rules
            .seen
            .insert("X19 the -X hint names ekbatan::migration's DEBUG");
    }
    // W3: Flyway's settings and command-line flags named by the builder's methods, in quotes;
    // and the migrator, not Flyway, configured not to create schemas.
    for (flyway, ours) in [
        (
            "Set 'validateMigrationNaming' to true",
            "Set 'validate_migration_naming' to true",
        ),
        (
            "The configuration option 'createSchemas' is false.",
            "The configuration option 'create_schemas' is false.",
        ),
        (
            "Even though Flyway is configured not to create any schemas,",
            "Even though the migrator is configured not to create any schemas,",
        ),
        (
            "Use baseline() or set baselineOnMigrate to true",
            "Use baseline() or set 'baseline_on_migrate' to true",
        ),
        (
            "outOfOrder mode is active.",
            "'out_of_order' mode is active.",
        ),
        (
            "set -ignoreMigrationPatterns='*:ignored'.",
            "set 'ignore_migration_patterns' to '*:ignored'.",
        ),
        (
            "set -ignoreMigrationPatterns='*:pending'.",
            "set 'ignore_migration_patterns' to '*:pending'.",
        ),
        ("set -outOfOrder=true.", "set 'out_of_order' to true."),
        (
            "with the 'lockRetryCount' configuration option",
            "with the 'lock_retry_count' configuration option",
        ),
    ] {
        if text.contains(flyway) {
            text = text.replace(flyway, ours);
            rules
                .seen
                .insert("W3 the builder's names for Flyway's settings and flags");
        }
    }
    // W4: one schema, the connection's, where Flyway speaks of its configured schemas.
    let flyway = "All configured schemas are empty;";
    let flyway_check = "Check the Schemas parameter if this is not intended.";
    if text.contains(flyway) && text.contains(flyway_check) {
        text = text
            .replace(
                flyway,
                &format!("Schema {} is empty;", twin_schema(dialect)),
            )
            .replace(
                flyway_check,
                "Check the connection's schema if this is not intended.",
            );
        rules
            .seen
            .insert("W4 the connection's one schema, not Flyway's configured ones");
    }
    // W6: no link to Flyway's parser's known limitations; ekbatan-rs doesn't run that parser.
    let flyway = " See https://help.red-gate.com/help/flyway-cli13/help_10.aspx?topic=\
                  learn-more-about-flyway/troubleshooting/known-parser-limitations for more \
                  information.";
    if text.contains(flyway) {
        text = text.replace(flyway, "");
        rules
            .seen
            .insert("W6 no link to Flyway's parser limitations");
    }
    text
}

/// W4: the schema the twins' connections use where Flyway's "All configured schemas are empty"
/// line comes (`baseline_on_empty_schema`), as both tools quote it.
fn twin_schema(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "\"public\"",
        Dialect::MySql | Dialect::MariaDb => "`twin`",
        Dialect::Sqlite => "\"main\"",
    }
}

/// W5: Flyway's table of settings (logged when no migration is found) as ekbatan-rs shows it:
/// the builder's names, the locations without Flyway's `filesystem:`, no `callbackLocations`
/// (ekbatan-rs runs no callbacks), and the working directory under that name (Flyway's
/// `workingDirectory` setting). `None` for any other line.
fn settings_table(message: &str) -> Option<String> {
    let table = message.strip_prefix('\n')?;
    if !table.starts_with("+-") || !table.contains("\n| sqlMigrationPrefix ") {
        return None;
    }
    let mut rows: Vec<(String, String)> = Vec::new();
    for line in table.lines().filter(|line| line.starts_with("| ")) {
        let cells: Vec<&str> = line.split('|').map(str::trim).collect();
        let (name, value) = (cells[1], cells[2]);
        let name = match name {
            "callbackLocations" if value.is_empty() => continue,
            "workingDirectory" => "working directory",
            "repeatableSqlMigrationPrefix" => "repeatable_sql_migration_prefix",
            "sqlMigrationPrefix" => "sql_migration_prefix",
            "baselineMigrationPrefix" => "baseline_migration_prefix",
            "sqlMigrationSeparator" => "sql_migration_separator",
            "sqlMigrationSuffixes" => "sql_migration_suffixes",
            other => other,
        };
        let value = if name == "locations" {
            value
                .split(", ")
                .map(|location| location.strip_prefix("filesystem:").unwrap_or(location))
                .collect::<Vec<_>>()
                .join(", ")
        } else {
            value.to_owned()
        };
        rows.push((name.to_owned(), value));
    }
    // Drawn again as Flyway draws a table (`AsciiTable`): each column as wide as its widest
    // cell. The values here are ASCII, so a character is one of Java's units.
    let name_width = rows.iter().map(|(n, _)| n.len()).max()?;
    let value_width = rows.iter().map(|(_, v)| v.len()).max()?;
    let ruler = format!(
        "+-{}-+-{}-+\n",
        "-".repeat(name_width),
        "-".repeat(value_width)
    );
    let row = |(name, value): &(String, String)| {
        format!("| {name:<name_width$} | {value:<value_width$} |\n")
    };
    let mut out = format!("\n{ruler}{}{ruler}", row(&rows[0]));
    for each in &rows[1..] {
        out.push_str(&row(each));
    }
    out.push_str(&ruler);
    Some(out)
}

/// P19: a placeholder with no value; Flyway names where its statement starts, ekbatan-rs the
/// placeholder itself: "at line L col C" read as "at line <L> col <C>".
fn placeholder_position(message: &str, rules: &mut Rules) -> String {
    // Flyway's two wordings: a placeholder of the user's, and one of its own that has no value
    // (`${flyway:database}` on SQLite).
    if !message.contains("No value provided for placeholder: ")
        && !message.contains("Failed to populate value for default placeholder: ")
    {
        return message.to_owned();
    }
    let Some(at) = message.find(" at line ") else {
        return message.to_owned();
    };
    let rest = &message[at + " at line ".len()..];
    let Some(dot) = rest.find(". ") else {
        return message.to_owned();
    };
    rules
        .seen
        .insert("P19 a placeholder error's line and column");
    format!("{} at line <L> col <C>{}", &message[..at], &rest[dot..])
}

/// R24: the two files of a duplicate in name order, and the version as `<V>`.
fn offenders(message: &str, rules: &mut Rules) -> String {
    let versioned = "Found more than one migration with version ";
    let repeatable = "Found more than one repeatable migration with description ";
    if !allowed(R24) || !(message.starts_with(versioned) || message.starts_with(repeatable)) {
        return message.to_owned();
    }
    let mut lines: Vec<&str> = message.lines().collect();
    if lines.len() != 4 || lines[1] != "Offenders:" {
        return message.to_owned();
    }
    rules.seen.insert(R24);
    lines[2..].sort_unstable();
    let head = if message.starts_with(versioned) {
        format!("{versioned}<V>")
    } else {
        lines[0].to_owned()
    };
    format!("{head}\n{}", lines[1..].join("\n"))
}

/// An ekbatan-rs line as compared, or `None` for Java Ekbatan's own lines around Flyway's.
fn ours_line(message: &str, rules: &mut Rules) -> Option<String> {
    let label = " (0:0)";
    let doing = [
        "Migrating twin_",
        "Validating twin_",
        "Repairing twin_",
        "Baselining twin_",
        "Reading twin_",
    ];
    let java_line = (doing.iter().any(|d| message.starts_with(d))
        && (message.ends_with(label) || message.ends_with(" (0:0) failed")))
        || (message.starts_with("twin_") && message.contains(" (0:0) is at version "))
        || message.starts_with("Stopped at twin_");
    if java_line {
        rules.seen.insert("J2/J3 Java Ekbatan's own lines");
        return None;
    }
    Some(message.to_owned())
}

/// Q7: each tool reports its own SQLite library's version (xerial's bundled one, ekbatan-rs's
/// `libsqlite3-sys`'s): "(SQLite 3.55)" read as "(SQLite <version>)".
fn sqlite_version(line: &str, rules: &mut Rules) -> String {
    let Some(rest) = line.strip_prefix("Database: sqlite://") else {
        return line.to_owned();
    };
    let Some(at) = rest.rfind(" (SQLite ") else {
        return line.to_owned();
    };
    rules
        .seen
        .insert("Q7 each tool's own SQLite library version");
    format!("Database: sqlite://{} (SQLite <version>)", &rest[..at])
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

/// The history rows without `installed_on` and `execution_time`.
fn history(state: &Value) -> Value {
    match &state["history"] {
        Value::Array(rows) => Value::Array(
            rows.iter()
                .map(|row| Value::Array(row.as_array().unwrap().iter().take(8).cloned().collect()))
                .collect(),
        ),
        other => other.clone(),
    }
}

struct Difference {
    /// Where: database, scenario, run, step.
    at: String,
    /// What: outcome, error, logs, history, shape, objects, queries.
    aspect: &'static str,
    /// The two sides, or a line one side has and the other hasn't.
    detail: String,
}

fn compare_twins(
    dialect: Dialect,
    scenario: &Scenario,
    flyway: &[Done],
    ekbatan: &[Done],
) -> Vec<Difference> {
    let mut differences = Vec::new();
    if scenario.flyway_hangs && allowed(L10) {
        // Flyway hung, ekbatan-rs applied the files: that, and nothing else, is expected.
        let hung = flyway[0].said["error"]["kind"] == "timeout";
        let ran = ekbatan[0].said["error"].is_null()
            && ekbatan[0].said["outcome"]["migrationsExecuted"] == json!(scenario_files(scenario));
        if !(hung && ran) {
            differences.push(Difference {
                at: format!("{} {}", dialect_name(dialect), scenario.name),
                aspect: "outcome",
                detail: format!(
                    "expected Flyway to hang and ekbatan-rs to apply every file\nFlyway: {}\nekbatan-rs: {}",
                    pretty(&flyway[0].said),
                    pretty(&ekbatan[0].said)
                ),
            });
        }
        return differences;
    }
    for (j, (f, e)) in flyway.iter().zip(ekbatan).enumerate() {
        let at = format!(
            "{} {} twins step {} ({})",
            dialect_name(dialect),
            scenario.name,
            j + 1,
            scenario.steps[j].command.name()
        );
        compare_said(
            &at,
            &f.said,
            &e.said,
            "Flyway",
            "ekbatan-rs",
            &mut differences,
        );
        compare_state(&at, &f.state, &e.state, true, &mut differences);
    }
    differences
}

/// How many migration files the scenario's first step has.
fn scenario_files(scenario: &Scenario) -> usize {
    scenario.steps[0]
        .files
        .iter()
        .filter(|(path, _)| path.ends_with(".sql"))
        .count()
}

/// A run handed over from one tool to the other: each step against the same tool's own run.
fn compare_handover(
    dialect: Dialect,
    scenario: &Scenario,
    tools: &[Tool],
    mixed: &[Done],
    flyway: &[Done],
    ekbatan: &[Done],
) -> Vec<Difference> {
    let label: String = tools.iter().map(|t| t.letter()).collect();
    let mut differences = Vec::new();
    for (j, done) in mixed.iter().enumerate() {
        let alone = match done.tool {
            Tool::Flyway => &flyway[j],
            Tool::Ekbatan => &ekbatan[j],
        };
        let at = format!(
            "{} {} {label} step {} ({} by {})",
            dialect_name(dialect),
            scenario.name,
            j + 1,
            scenario.steps[j].command.name(),
            match done.tool {
                Tool::Flyway => "Flyway",
                Tool::Ekbatan => "ekbatan-rs",
            }
        );
        compare_said(
            &at,
            &alone.said,
            &done.said,
            "alone",
            "handed over",
            &mut differences,
        );
        compare_state(&at, &alone.state, &done.state, false, &mut differences);
    }
    differences
}

fn compare_said(
    at: &str,
    left: &Value,
    right: &Value,
    left_name: &str,
    right_name: &str,
    differences: &mut Vec<Difference>,
) {
    for aspect in ["outcome", "error"] {
        if left[aspect] != right[aspect] {
            differences.push(Difference {
                at: at.to_owned(),
                aspect: if aspect == "outcome" {
                    "outcome"
                } else {
                    "error"
                },
                detail: format!(
                    "{left_name}: {}\n{right_name}: {}",
                    pretty(&left[aspect]),
                    pretty(&right[aspect])
                ),
            });
        }
    }
    let left_lines: Vec<String> = strings(&left["logs"]);
    let right_lines: Vec<String> = strings(&right["logs"]);
    for line in diff(&left_lines, &right_lines) {
        differences.push(Difference {
            at: at.to_owned(),
            aspect: "logs",
            detail: line
                .replacen("- ", &format!("only {left_name}: "), 1)
                .replacen("+ ", &format!("only {right_name}: "), 1),
        });
    }
}

fn compare_state(
    at: &str,
    left: &Value,
    right: &Value,
    shape: bool,
    differences: &mut Vec<Difference>,
) {
    let mut aspects: Vec<(&'static str, Value, Value)> = vec![
        ("history", history(left), history(right)),
        ("objects", left["objects"].clone(), right["objects"].clone()),
        ("queries", left["queries"].clone(), right["queries"].clone()),
    ];
    if shape {
        aspects.push(("shape", left["shape"].clone(), right["shape"].clone()));
    }
    for (aspect, l, r) in aspects {
        if l != r {
            differences.push(Difference {
                at: at.to_owned(),
                aspect,
                detail: format!("first: {}\nsecond: {}", pretty(&l), pretty(&r)),
            });
        }
    }
}

fn strings(value: &Value) -> Vec<String> {
    value
        .as_array()
        .into_iter()
        .flatten()
        .map(|v| v.as_str().unwrap_or_default().to_owned())
        .collect()
}

fn pretty(value: &Value) -> String {
    serde_json::to_string(value).unwrap()
}

/// The lines only one side has: "- " on the left, "+ " on the right (a longest common
/// subsequence diff).
fn diff(left: &[String], right: &[String]) -> Vec<String> {
    let (n, m) = (left.len(), right.len());
    let mut lcs = vec![vec![0usize; m + 1]; n + 1];
    for i in (0..n).rev() {
        for j in (0..m).rev() {
            lcs[i][j] = if left[i] == right[j] {
                lcs[i + 1][j + 1] + 1
            } else {
                lcs[i + 1][j].max(lcs[i][j + 1])
            };
        }
    }
    let (mut i, mut j) = (0, 0);
    let mut out = Vec::new();
    while i < n || j < m {
        if i < n && j < m && left[i] == right[j] {
            i += 1;
            j += 1;
        } else if j < m && (i == n || lcs[i][j + 1] >= lcs[i + 1][j]) {
            out.push(format!("+ {}", right[j]));
            j += 1;
        } else {
            out.push(format!("- {}", left[i]));
            i += 1;
        }
    }
    out
}

// -- the report ------------------------------------------------------------------------------------

#[derive(Default)]
struct Report {
    /// The allowed differences that were seen, by rule.
    seen: BTreeSet<String>,
    /// (scenario, database, direction) -> differences found.
    cells: BTreeMap<(String, String, String), usize>,
    /// (aspect, detail) -> where it was seen.
    unexpected: BTreeMap<(String, String), Vec<String>>,
}

impl Report {
    fn saw(&mut self, runs: &[&[Done]]) {
        for done in runs.iter().flat_map(|run| run.iter()) {
            for rule in strings(&done.said["allowed"]) {
                self.seen.insert(rule);
            }
        }
    }

    fn add(
        &mut self,
        dialect: Dialect,
        scenario: &str,
        direction: &str,
        differences: Vec<Difference>,
    ) {
        self.cells.insert(
            (
                scenario.to_owned(),
                dialect_name(dialect).to_owned(),
                direction.to_owned(),
            ),
            differences.len(),
        );
        for d in differences {
            self.unexpected
                .entry((d.aspect.to_owned(), d.detail))
                .or_default()
                .push(d.at);
        }
    }

    fn merge(reports: Vec<Report>) -> Report {
        let mut all = Report::default();
        for r in reports {
            all.seen.extend(r.seen);
            all.cells.extend(r.cells);
            for (key, mut at) in r.unexpected {
                all.unexpected.entry(key).or_default().append(&mut at);
            }
        }
        all
    }

    fn text(&self) -> String {
        let mut text =
            String::from("scenario | database | twins | flyway->ekbatan | ekbatan->flyway\n");
        let mut rows: BTreeMap<(String, String), [String; 3]> = BTreeMap::new();
        for ((scenario, database, direction), count) in &self.cells {
            let column = match direction.as_str() {
                "twins" => 0,
                "flyway->ekbatan" => 1,
                _ => 2,
            };
            rows.entry((scenario.clone(), database.clone()))
                .or_default()[column] = if *count == 0 {
                "same".to_owned()
            } else {
                format!("differ ({count})")
            };
        }
        for ((scenario, database), cells) in &rows {
            text.push_str(&format!(
                "{scenario} | {database} | {} | {} | {}\n",
                cells[0], cells[1], cells[2]
            ));
        }
        text.push_str("\nallowed differences seen:\n");
        for rule in &self.seen {
            text.push_str(&format!("- {rule}\n"));
        }
        text.push_str(&format!(
            "\n{} distinct differences outside the ledger's allowed ones\n",
            self.unexpected.len()
        ));
        for ((aspect, detail), at) in &self.unexpected {
            text.push_str(&format!(
                "\n--- {aspect}, seen {} times, first at {}\n{detail}\n",
                at.len(),
                at[0]
            ));
        }
        text
    }
}

// -- the log ---------------------------------------------------------------------------------------

/// (target name, level, message) of each line the migrator logged; the target is the
/// `ekbatanTarget` field of the span the line was logged in.
static LINES: Mutex<Vec<(String, Level, String)>> = Mutex::new(Vec::new());
static SPANS: Mutex<Option<HashMap<u64, String>>> = Mutex::new(None);
/// The targets whose DEBUG lines are off (Flyway without `-X`); DEBUG is on for the others.
static QUIET: Mutex<Vec<String>> = Mutex::new(Vec::new());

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
        if !metadata.target().starts_with("ekbatan::migration") {
            return false;
        }
        match *metadata.level() {
            Level::TRACE => false,
            Level::DEBUG => !QUIET.lock().unwrap().contains(&current_target()),
            _ => true,
        }
    }

    fn max_level_hint(&self) -> Option<tracing::level_filters::LevelFilter> {
        // DEBUG is on for some targets only: no hint, so `enabled` is always asked.
        None
    }

    fn register_callsite(&self, _: &'static Metadata<'static>) -> tracing::subscriber::Interest {
        tracing::subscriber::Interest::sometimes()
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
        LINES
            .lock()
            .unwrap()
            .push((current_target(), *event.metadata().level(), fields.message));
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

/// The `ekbatanTarget` of the innermost span entered on this thread.
fn current_target() -> String {
    let entered = ENTERED.with(|entered| entered.borrow().clone());
    let spans = SPANS.lock().unwrap();
    entered
        .iter()
        .rev()
        .find_map(|id| spans.as_ref().and_then(|spans| spans.get(id).cloned()))
        .unwrap_or_default()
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

/// Takes the lines logged for the target `name` so far.
fn drain(name: &str) -> Vec<(Level, String)> {
    let mut all = LINES.lock().unwrap();
    let mut mine = Vec::new();
    all.retain(|(target, level, message)| {
        if target == name {
            mine.push((*level, message.clone()));
            false
        } else {
            true
        }
    });
    mine
}
