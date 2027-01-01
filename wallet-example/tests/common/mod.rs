//! Test databases for the example's tests: two shards, migrated with the example's migration
//! files (`migrations/<database>`), as an app does at startup.
//!
//! PostgreSQL: one server, a database per shard. MySQL and MariaDB: a server per shard, since
//! their `eventlog` is a database of its own, one per server. SQLite: a folder of the test's
//! own, a file per shard, deleted when the test ends.

#![allow(dead_code)]

use std::any::Any;
use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use diesel::Connection as _;
use diesel::connection::SimpleConnection as _;

use diesel::sql_types::Text;
use ekbatan::aio::{AsyncDatabaseRegistry, AsyncTransactionManager};
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error, ShardIdentifier};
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

/// One more server of `dialect`, empty: a shard's replica, say. Its first database is
/// `first_database`.
pub async fn start_one(dialect: Dialect) -> Server {
    start_server(dialect, MYSQL_TAG).await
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
                host: format!("sqlite://{}", folder.display()),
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
            let folder = self.host.trim_start_matches("sqlite://");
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
/// refused. The URL is written under `url` in its database's form: MariaDB's is `mariadb://`,
/// which names it (the driver's `mysql://` names MySQL).
pub fn read_from_files(
    tag: &str,
    base: &DataSourceConfig,
    properties: &[(&str, &str)],
) -> Vec<(&'static str, Result<DataSourceConfig, ekbatan::Error>)> {
    let url = match base.dialect {
        Dialect::MariaDb => base.url.replacen("mysql://", "mariadb://", 1),
        _ => base.url.clone(),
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

// Shared by the tests of several hosts in one URL: connection_urls.rs (PostgreSQL) and
// mysql_hosts.rs (MySQL and MariaDB).

/// A real-looking password, which must show nowhere.
pub const PASSWORD: &str = "Wallet-Prod-7f3Kq!29xZ";

static LOG: Mutex<Vec<u8>> = Mutex::new(Vec::new());

struct Capture;

impl Write for Capture {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        LOG.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Every log line of the process, at every level, from here on.
pub fn capture_logs() {
    static INSTALLED: Once = Once::new();
    INSTALLED.call_once(|| {
        tracing::subscriber::set_global_default(
            tracing_subscriber::fmt()
                .with_writer(|| Capture)
                .with_ansi(false)
                .with_max_level(tracing::Level::TRACE)
                .finish(),
        )
        .unwrap();
    });
}

/// Everything logged since `capture_logs()`, as text.
pub fn logged() -> String {
    String::from_utf8_lossy(&LOG.lock().unwrap()).into_owned()
}

/// Fails when the password was logged.
pub fn no_password_logged() {
    let logged = String::from_utf8_lossy(&LOG.lock().unwrap()).into_owned();
    assert!(!logged.is_empty(), "nothing was logged");
    assert!(!logged.contains(PASSWORD), "the password was logged");
}

/// What `sql` is in a session of the app's pool.
pub async fn app_sees(config: &DataSourceConfig, sql: &str) -> Result<String, Error> {
    let provider = ConnectionProvider::from_config(config)?;
    let value = provider
        .db()
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(sql)))
        .await;
    provider.close().await;
    value
}

/// What `sql` was in the migrator's own session: a migration records it, the app reads it back.
pub async fn migrator_saw(
    config: &DataSourceConfig,
    sql: &str,
    name: &str,
) -> Result<String, Error> {
    // A folder of this process's own: the tests of several files run at once.
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("migrator-saw-{}-{name}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("V1__record_the_session.sql"),
        format!("CREATE TABLE seen_by_the_migrator AS SELECT {sql} AS seen;"),
    )
    .unwrap();
    Migrator::migrate(config, [dir]).await?;
    app_sees(config, "(SELECT seen FROM seen_by_the_migrator)").await
}

/// The port of a `scheme://host:port/...` URL.
pub fn port_of(url: &str) -> u16 {
    let after = url.split_once("://").map_or(url, |(_, after)| after);
    let address = after.split('/').next().unwrap_or(after);
    address.rsplit_once(':').unwrap().1.parse().unwrap()
}

/// A server that takes every connection and never answers; dropping the handle stops it.
pub async fn silent_server() -> (u16, tokio::task::JoinHandle<()>) {
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    let holder = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            held.push(socket);
        }
    });
    (port, holder)
}

/// The address of a test server's `scheme://127.0.0.1:port/...` URL.
pub fn address_of(cluster: &Cluster) -> SocketAddr {
    SocketAddr::from(([127, 0, 0, 1], port_of(&cluster.config(GLOBAL).url)))
}

/// `localhost`'s addresses, in the order a lookup gives them; a test of a name's addresses needs
/// two (IPv6's and IPv4's).
pub async fn localhost_addresses() -> Vec<IpAddr> {
    let addresses: Vec<IpAddr> = tokio::net::lookup_host(("localhost", 0))
        .await
        .unwrap()
        .map(|address| address.ip())
        .collect();
    assert!(
        addresses.len() >= 2,
        "localhost has one address here ({addresses:?}): this test needs two"
    );
    addresses
}

/// What a name's first address does, in a test of a name with two.
#[derive(Clone, Copy, Debug)]
pub enum FirstAddress {
    /// Takes the connection and never answers.
    Silent,
    /// Gives a connection attempt no reply at all, as a host that drops it does (broken IPv6,
    /// say): a listener whose queue is full.
    NoReply,
    /// Answers the startup message: "the database system is starting up" (57P03).
    StartingUp,
    /// Passes the connection on to this server.
    LeadsTo(SocketAddr),
}

/// A server at `address` (port 0: any) that does what `first` says; holds what it needs until
/// its task is stopped.
pub async fn first_address_at(
    address: SocketAddr,
    first: FirstAddress,
) -> std::io::Result<(u16, tokio::task::JoinHandle<()>)> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    if let FirstAddress::NoReply = first {
        let socket = match address {
            SocketAddr::V4(_) => tokio::net::TcpSocket::new_v4()?,
            SocketAddr::V6(_) => tokio::net::TcpSocket::new_v6()?,
        };
        socket.bind(address)?;
        let listener = socket.listen(1)?;
        let bound = listener.local_addr()?;
        // Filled until an attempt gets no reply; never accepted.
        let mut fillers = Vec::new();
        while let Ok(Ok(filler)) = tokio::time::timeout(
            Duration::from_millis(300),
            tokio::net::TcpStream::connect(bound),
        )
        .await
        {
            fillers.push(filler);
            assert!(fillers.len() < 64, "the queue never filled");
        }
        let holder = tokio::spawn(async move {
            let _kept = (listener, fillers);
            std::future::pending::<()>().await;
        });
        return Ok((bound.port(), holder));
    }
    let listener = tokio::net::TcpListener::bind(address).await?;
    let port = listener.local_addr()?.port();
    let server = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((mut socket, _)) = listener.accept().await {
            match first {
                FirstAddress::NoReply | FirstAddress::Silent => held.push(socket),
                FirstAddress::LeadsTo(target) => {
                    tokio::spawn(async move {
                        if let Ok(mut server) = tokio::net::TcpStream::connect(target).await {
                            let _ = tokio::io::copy_bidirectional(&mut socket, &mut server).await;
                        }
                    });
                }
                FirstAddress::StartingUp => {
                    tokio::spawn(async move {
                        // A request for TLS (80877103): "no"; then the startup message.
                        loop {
                            let mut head = [0u8; 8];
                            if socket.read_exact(&mut head).await.is_err() {
                                return;
                            }
                            let length = u32::from_be_bytes([head[0], head[1], head[2], head[3]]);
                            if u32::from_be_bytes([head[4], head[5], head[6], head[7]]) == 80877103
                            {
                                let _ = socket.write_all(b"N").await;
                                continue;
                            }
                            let mut rest = vec![0u8; (length as usize).saturating_sub(8)];
                            if socket.read_exact(&mut rest).await.is_err() {
                                return;
                            }
                            break;
                        }
                        let body = "SFATAL\0VFATAL\0C57P03\0Mthe database system is starting \
                                    up\0\0";
                        let mut out = vec![b'E'];
                        out.extend((body.len() as u32 + 4).to_be_bytes());
                        out.extend(body.as_bytes());
                        let _ = socket.write_all(&out).await;
                    });
                }
            }
        }
    });
    Ok((port, server))
}

/// `localhost` as a name with two addresses on one port: the first does what `first` says, the
/// second passes each connection on to `second`. The port, and what to stop afterwards.
pub async fn name_with_two_addresses(
    addresses: &[IpAddr],
    first: FirstAddress,
    second: SocketAddr,
) -> (u16, [tokio::task::JoinHandle<()>; 2]) {
    // The same port on both addresses: a few tries, in case another program holds it on one.
    for _ in 0..20 {
        let (port, first_server) = first_address_at((addresses[0], 0).into(), first)
            .await
            .unwrap();
        match first_address_at((addresses[1], port).into(), FirstAddress::LeadsTo(second)).await {
            Ok((_, second_server)) => return (port, [first_server, second_server]),
            Err(_) => first_server.abort(),
        }
    }
    panic!("no port free on both of localhost's addresses");
}
