//! Test databases for the example's tests: two shards, migrated with the example's migration
//! files (`migrations/<database>`), as an app does at startup.
//!
//! PostgreSQL: one server, a database per shard. MySQL and MariaDB: a server per shard, since
//! their `eventlog` is a database of its own, one per server. SQLite: a folder of the test's
//! own, a file per shard, deleted when the test ends.

#![allow(dead_code)]

use std::any::Any;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use diesel::Connection as _;
use diesel::connection::SimpleConnection as _;

use ekbatan::aio::{AsyncDatabaseRegistry, AsyncTransactionManager};
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, ShardIdentifier};
use mysql_async::prelude::Queryable;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

pub const GLOBAL: ShardIdentifier = ShardIdentifier::new(0, 0);
pub const MEXICO: ShardIdentifier = ShardIdentifier::new(1, 0);

/// A test database server: where it listens, and how to log in. Holds its container; the
/// container stops when the last reference is dropped.
pub struct Server {
    pub dialect: Dialect,
    pub host: String,
    pub username: &'static str,
    pub password: Option<&'static str>,
    pub first_database: &'static str,
    _container: Box<dyn Any + Send + Sync>,
}

/// The event log's table as raw SQL names it: `eventlog.<table>`, or `<table>` on SQLite,
/// where the event log is in the app's own file (the framework's own queries name it
/// `eventlog.<table>` everywhere; Ekbatan's SQLite connection drops the `eventlog.`).
pub fn eventlog_table(dialect: Dialect, table: &str) -> String {
    if dialect == Dialect::Sqlite {
        table.to_owned()
    } else {
        format!("eventlog.{table}")
    }
}

/// SQLite's "server": a folder of the test's own, deleted with its files when dropped.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One shard: a database on a server.
pub struct ShardDatabase {
    pub shard: ShardIdentifier,
    pub server: Arc<Server>,
    pub database: String,
}

/// The two shards of a test.
pub struct Cluster {
    pub dialect: Dialect,
    pub shards: Vec<ShardDatabase>,
}

/// The MySQL release `start` runs; `start_current_mysql` runs the newest one.
pub const MYSQL_TAG: &str = "8.4";
/// The newest MySQL, which the db-scheduler port is tested on too.
pub const CURRENT_MYSQL_TAG: &str = "26.7";

/// Starts the servers for `dialect`'s two shards (empty databases, nothing migrated yet).
pub async fn start(dialect: Dialect) -> Cluster {
    start_tagged(dialect, MYSQL_TAG).await
}

/// `start(Dialect::MySql)` on the newest MySQL.
pub async fn start_current_mysql() -> Cluster {
    start_tagged(Dialect::MySql, CURRENT_MYSQL_TAG).await
}

async fn start_tagged(dialect: Dialect, mysql_tag: &str) -> Cluster {
    let shards = match dialect {
        Dialect::Postgres => {
            let server = Arc::new(start_server(dialect, mysql_tag).await);
            server
                .run_sql(server.first_database, "CREATE DATABASE shard_1_0")
                .await;
            vec![
                ShardDatabase {
                    shard: GLOBAL,
                    server: server.clone(),
                    database: server.first_database.to_owned(),
                },
                ShardDatabase {
                    shard: MEXICO,
                    server,
                    database: "shard_1_0".to_owned(),
                },
            ]
        }
        Dialect::Sqlite => {
            let server = Arc::new(start_server(dialect, mysql_tag).await);
            vec![
                ShardDatabase {
                    shard: GLOBAL,
                    server: server.clone(),
                    database: server.first_database.to_owned(),
                },
                ShardDatabase {
                    shard: MEXICO,
                    server,
                    database: "shard_1_0.db".to_owned(),
                },
            ]
        }
        Dialect::MySql | Dialect::MariaDb => {
            let (global, mexico) = tokio::join!(
                start_server(dialect, mysql_tag),
                start_server(dialect, mysql_tag)
            );
            [(GLOBAL, global), (MEXICO, mexico)]
                .into_iter()
                .map(|(shard, server)| ShardDatabase {
                    shard,
                    database: server.first_database.to_owned(),
                    server: Arc::new(server),
                })
                .collect()
        }
    };
    Cluster { dialect, shards }
}

async fn start_server(dialect: Dialect, mysql_tag: &str) -> Server {
    match dialect {
        Dialect::Postgres => {
            let container = Postgres::default()
                .with_tag("17-alpine")
                .start()
                .await
                .expect("PostgreSQL starts");
            let port = container.get_host_port_ipv4(5432).await.expect("a port");
            Server {
                dialect,
                host: format!("postgres://127.0.0.1:{port}"),
                username: "postgres",
                password: Some("postgres"),
                first_database: "postgres",
                _container: Box::new(container),
            }
        }
        Dialect::MySql => {
            let container = Mysql::default()
                .with_tag(mysql_tag)
                .start()
                .await
                .expect("MySQL starts");
            let port = container.get_host_port_ipv4(3306).await.expect("a port");
            Server {
                dialect,
                host: format!("mysql://127.0.0.1:{port}"),
                username: "root",
                password: None,
                first_database: "test",
                _container: Box::new(container),
            }
        }
        Dialect::Sqlite => {
            static FOLDERS: AtomicU64 = AtomicU64::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("a clock after 1970")
                .as_nanos();
            let folder = std::env::temp_dir().join(format!(
                "wallet-example-{}-{nanos}-{}",
                std::process::id(),
                FOLDERS.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&folder).expect("a folder for the files");
            Server {
                dialect,
                host: format!("jdbc:sqlite:{}", folder.display()),
                username: "",
                password: None,
                first_database: "shard_0_0.db",
                _container: Box::new(Folder(folder)),
            }
        }
        Dialect::MariaDb => {
            let container = Mariadb::default()
                .with_tag("11.8")
                .start()
                .await
                .expect("MariaDB starts");
            let port = container.get_host_port_ipv4(3306).await.expect("a port");
            Server {
                dialect,
                host: format!("mysql://127.0.0.1:{port}"),
                username: "root",
                password: None,
                first_database: "test",
                _container: Box::new(container),
            }
        }
    }
}

impl Server {
    /// The settings an app would read from its config, for one database on this server.
    pub fn config(&self, database: &str) -> DataSourceConfig {
        if self.dialect == Dialect::Sqlite {
            // A file: no login.
            return DataSourceConfig::new(self.dialect, format!("{}/{database}", self.host), 5);
        }
        DataSourceConfig {
            username: Some(self.username.to_owned()),
            password: self.password.map(str::to_owned),
            ..DataSourceConfig::new(self.dialect, format!("{}/{database}", self.host), 5)
        }
    }

    /// A URL with the login in it, for the drivers on their own.
    pub fn url(&self, database: &str) -> String {
        if self.dialect == Dialect::Sqlite {
            // The file's path.
            let folder = self.host.trim_start_matches("jdbc:sqlite:");
            return format!("{folder}/{database}");
        }
        let login = match self.password {
            Some(password) => format!("{}:{password}@", self.username),
            None => format!("{}@", self.username),
        };
        let host = self.host.replacen("://", &format!("://{login}"), 1);
        format!("{host}/{database}")
    }

    /// A connection of the test's own, outside ekbatan: to hold a lock while ekbatan runs, say.
    pub async fn session(&self, database: &str) -> Session {
        let url = self.url(database);
        match self.dialect {
            Dialect::Postgres => {
                let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
                    .await
                    .expect("connects");
                tokio::spawn(connection);
                Session::Postgres(client)
            }
            Dialect::MySql | Dialect::MariaDb => Session::MySql(tokio::sync::Mutex::new(
                mysql_async::Conn::from_url(url).await.expect("connects"),
            )),
            Dialect::Sqlite => {
                let conn = tokio::task::spawn_blocking(move || {
                    let mut conn = diesel::SqliteConnection::establish(&url).expect("opens");
                    // Waits for a writer, as Ekbatan's connections do.
                    conn.batch_execute("PRAGMA busy_timeout = 5000")
                        .expect("sets the busy timeout");
                    ekbatan::persistence::sqlite::register_decimal_collation(&mut conn)
                        .expect("adds the decimal collation");
                    conn
                })
                .await
                .expect("opens");
                Session::Sqlite(Arc::new(std::sync::Mutex::new(conn)))
            }
        }
    }

    /// Every column of every row a query returns, as text (`None` for NULL), on a connection
    /// of its own.
    pub async fn rows(&self, database: &str, sql: &str) -> Vec<Vec<Option<String>>> {
        self.session(database).await.rows(sql).await
    }

    /// The first column of each row a query returns, as whole numbers.
    pub async fn numbers(&self, database: &str, sql: &str) -> Vec<i64> {
        self.texts(database, sql)
            .await
            .iter()
            .map(|text| text.parse().expect("a whole number"))
            .collect()
    }

    /// The first column of each row a query returns, as text.
    pub async fn texts(&self, database: &str, sql: &str) -> Vec<String> {
        self.session(database).await.texts(sql).await
    }

    /// SQL outside ekbatan: one statement or several.
    pub async fn run_sql(&self, database: &str, sql: &str) {
        self.session(database).await.run(sql).await;
    }
}

/// A connection of a test's own, outside ekbatan, on the database's own driver. Closed when
/// dropped, which gives back what it held.
pub enum Session {
    Postgres(tokio_postgres::Client),
    MySql(tokio::sync::Mutex<mysql_async::Conn>),
    /// Diesel's own SQLite connection, run on blocking threads.
    Sqlite(Arc<std::sync::Mutex<diesel::SqliteConnection>>),
}

impl Session {
    /// Runs SQL: one statement or several.
    pub async fn run(&self, sql: &str) {
        match self {
            Session::Postgres(client) => client.batch_execute(sql).await.expect("SQL runs"),
            Session::MySql(conn) => conn.lock().await.query_drop(sql).await.expect("SQL runs"),
            Session::Sqlite(conn) => {
                let (conn, sql) = (conn.clone(), sql.to_owned());
                tokio::task::spawn_blocking(move || {
                    conn.lock()
                        .expect("the session")
                        .batch_execute(&sql)
                        .unwrap_or_else(|e| panic!("SQL runs: {e}"))
                })
                .await
                .expect("SQL runs")
            }
        }
    }

    /// The first column of each row a query returns, as text.
    pub async fn texts(&self, sql: &str) -> Vec<String> {
        self.rows(sql)
            .await
            .into_iter()
            .map(|row| row.into_iter().next().flatten().expect("a value"))
            .collect()
    }

    /// Every column of every row a query returns, as text (`None` for NULL).
    pub async fn rows(&self, sql: &str) -> Vec<Vec<Option<String>>> {
        match self {
            Session::Postgres(client) => client
                .simple_query(sql)
                .await
                .expect("the query runs")
                .into_iter()
                .filter_map(|message| match message {
                    tokio_postgres::SimpleQueryMessage::Row(row) => Some(
                        (0..row.len())
                            .map(|i| row.get(i).map(str::to_owned))
                            .collect(),
                    ),
                    _ => None,
                })
                .collect(),
            Session::MySql(conn) => {
                let rows: Vec<mysql_async::Row> =
                    conn.lock().await.query(sql).await.expect("the query runs");
                rows.into_iter()
                    .map(|row| {
                        row.unwrap()
                            .into_iter()
                            .map(|value| match value {
                                mysql_async::Value::NULL => None,
                                mysql_async::Value::Bytes(bytes) => {
                                    Some(String::from_utf8(bytes).expect("text"))
                                }
                                other => Some(format!("{other:?}")),
                            })
                            .collect()
                    })
                    .collect()
            }
            Session::Sqlite(conn) => {
                let (conn, sql) = (conn.clone(), sql.to_owned());
                tokio::task::spawn_blocking(move || {
                    let mut conn = conn.lock().expect("the session");
                    // SAFETY: the pointer is used only inside the call, while the connection is
                    // locked.
                    unsafe { conn.with_raw_connection(|db| sqlite_rows(db, &sql)) }
                })
                .await
                .expect("the query runs")
            }
        }
    }
}

/// Every row `sql` gives, each column as SQLite's text for it (`None` for NULL).
///
/// # Safety
/// `db` must be an open connection that nothing else uses meanwhile.
unsafe fn sqlite_rows(db: *mut libsqlite3_sys::sqlite3, sql: &str) -> Vec<Vec<Option<String>>> {
    use libsqlite3_sys as ffi;
    let text = std::ffi::CString::new(sql).expect("no NUL in the SQL");
    let mut statement = std::ptr::null_mut();
    // SAFETY: as the function asks; `text` outlives the statement.
    unsafe {
        let code =
            ffi::sqlite3_prepare_v2(db, text.as_ptr(), -1, &mut statement, std::ptr::null_mut());
        if code != ffi::SQLITE_OK {
            let message = std::ffi::CStr::from_ptr(ffi::sqlite3_errmsg(db)).to_string_lossy();
            panic!("the query runs: {message}");
        }
        let columns = ffi::sqlite3_column_count(statement);
        let mut rows = Vec::new();
        loop {
            match ffi::sqlite3_step(statement) {
                ffi::SQLITE_ROW => rows.push(
                    (0..columns)
                        .map(|i| {
                            if ffi::sqlite3_column_type(statement, i) == ffi::SQLITE_NULL {
                                return None;
                            }
                            let text = ffi::sqlite3_column_text(statement, i);
                            let length = ffi::sqlite3_column_bytes(statement, i) as usize;
                            Some(
                                String::from_utf8_lossy(std::slice::from_raw_parts(text, length))
                                    .into_owned(),
                            )
                        })
                        .collect(),
                ),
                ffi::SQLITE_DONE => break,
                _ => {
                    let message =
                        std::ffi::CStr::from_ptr(ffi::sqlite3_errmsg(db)).to_string_lossy();
                    ffi::sqlite3_finalize(statement);
                    panic!("the query runs: {message}");
                }
            }
        }
        ffi::sqlite3_finalize(statement);
        rows
    }
}

impl Cluster {
    pub fn shard(&self, shard: ShardIdentifier) -> &ShardDatabase {
        self.shards
            .iter()
            .find(|s| s.shard == shard)
            .expect("a test shard")
    }

    pub fn config(&self, shard: ShardIdentifier) -> DataSourceConfig {
        let s = self.shard(shard);
        s.server.config(&s.database)
    }

    pub async fn run_sql(&self, shard: ShardIdentifier, sql: &str) {
        let s = self.shard(shard);
        s.server.run_sql(&s.database, sql).await;
    }

    /// The example's migration folder for this database.
    pub fn migrations(&self) -> String {
        let folder = match self.dialect {
            Dialect::Postgres => "postgres",
            Dialect::MySql => "mysql",
            Dialect::MariaDb => "mariadb",
            Dialect::Sqlite => "sqlite",
        };
        format!("{}/migrations/{folder}", env!("CARGO_MANIFEST_DIR"))
    }

    /// Migrates every shard, as an app does at startup.
    pub async fn migrate(&self) {
        Migrator::builder()
            .with_targets(
                self.shards
                    .iter()
                    .map(|s| Migrator::target(s.shard, s.server.config(&s.database))),
            )
            .locations([self.migrations()])
            .migrate()
            .await
            .expect("migrations apply");
    }

    /// Migrates, then builds what an async app builds from its config: per shard, a primary
    /// pool and a replica pool in an `AsyncTransactionManager`, all in an
    /// `AsyncDatabaseRegistry`. A second pool on the same database stands in for the replica.
    /// Blocking code takes `.blocking()` of it.
    pub async fn registry(&self) -> AsyncDatabaseRegistry {
        self.migrate().await;
        let mut transaction_managers = Vec::new();
        for s in &self.shards {
            let config = s.server.config(&s.database);
            let primary = ConnectionProvider::from_config(&config).expect("a pool");
            let secondary = ConnectionProvider::from_config(&config).expect("a pool");
            transaction_managers.push(AsyncTransactionManager::new(
                s.shard,
                primary,
                Some(secondary),
            ));
        }
        AsyncDatabaseRegistry::new(GLOBAL, transaction_managers).expect("a registry")
    }
}

/// `base` (its URL and login) with `properties` under `data-source-properties`, written as a YAML
/// file and as a TOML file - each value as both formats write it: `"text"`, `10`, `true` - and
/// read back by `EkbatanConfig::load`: per format, the datasource it holds, or why the file was
/// refused. The URL is written under `url` in Java's JDBC form, which a file reads too.
pub fn read_from_files(
    tag: &str,
    base: &DataSourceConfig,
    properties: &[(&str, &str)],
) -> Vec<(&'static str, Result<DataSourceConfig, ekbatan::Error>)> {
    let url = match base.dialect {
        Dialect::Postgres => base.url.replacen("postgres://", "jdbc:postgresql://", 1),
        Dialect::MySql => base.url.replacen("mysql://", "jdbc:mysql://", 1),
        Dialect::MariaDb => base.url.replacen("mysql://", "jdbc:mariadb://", 1),
        Dialect::Sqlite => base.url.clone(),
    };
    let indent = " ".repeat(16);
    let (mut yaml_login, mut toml_login) = (String::new(), String::new());
    for (key, value) in [("username", &base.username), ("password", &base.password)] {
        if let Some(value) = value {
            yaml_login += &format!("{indent}{key}: \"{value}\"\n");
            toml_login += &format!("{key} = \"{value}\"\n");
        }
    }
    let (mut yaml_properties, mut toml_properties) = (String::new(), String::new());
    if !properties.is_empty() {
        yaml_properties = format!("{indent}data-source-properties:\n");
        toml_properties =
            "\n[ekbatan.sharding.groups.members.configs.primary-config.data-source-properties]\n"
                .to_owned();
    }
    for (name, value) in properties {
        yaml_properties += &format!("{indent}  \"{name}\": {value}\n");
        toml_properties += &format!("\"{name}\" = {value}\n");
    }
    let yaml = format!(
        "ekbatan:\n  namespace: example.wallet\n  sharding:\n    default-shard:\n      group: 0\n      \
         member: 0\n    groups:\n      - group: 0\n        name: global\n        members:\n          \
         - member: 0\n            name: global\n            configs:\n              \
         primary-config:\n{indent}url: \"{url}\"\n{yaml_login}{yaml_properties}"
    );
    let toml = format!(
        "[ekbatan]\nnamespace = \"example.wallet\"\n\n[ekbatan.sharding.default-shard]\ngroup = 0\n\
         member = 0\n\n[[ekbatan.sharding.groups]]\ngroup = 0\nname = \"global\"\n\n\
         [[ekbatan.sharding.groups.members]]\nmember = 0\nname = \"global\"\n\n\
         [ekbatan.sharding.groups.members.configs.primary-config]\nurl = \"{url}\"\n\
         {toml_login}{toml_properties}"
    );
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    [("YAML", "yaml", yaml), ("TOML", "toml", toml)]
        .into_iter()
        .map(|(format, extension, text)| {
            let path = dir.join(format!("{tag}-{:?}.{extension}", base.dialect));
            std::fs::write(&path, text).unwrap();
            let read = ekbatan::EkbatanConfig::load(&path).map(|config| {
                config.sharding.expect("a sharding section").groups[0].members[0]
                    .primary_config()
                    .clone()
            });
            (format, read)
        })
        .collect()
}

/// Runs `work`, which takes a PostgreSQL `CREATE INDEX CONCURRENTLY` through the migrator under
/// its default (transactional) lock, failing after 30 s instead of hanging. The index build waits
/// for every other transaction that keeps a view of the data, the lock's included; the migrator
/// keeps none there, as its queries go as plain text (`PgConn::rows`). Real Flyway's do not, and
/// it never finishes (FLYWAY-LEDGER L10): if that came back, CI would sit until its job limit.
pub async fn concurrently_finishes<T>(work: impl Future<Output = T>) -> T {
    match tokio::time::timeout(std::time::Duration::from_secs(30), work).await {
        Ok(done) => done,
        Err(_) => panic!(
            "the migration with CREATE INDEX CONCURRENTLY did not finish within 30 s: the \
             migrator's lock transaction keeps a view of the data the index build waits for. \
             Its queries must go as plain text (`simple_query` in `PgConn::rows`)"
        ),
    }
}
