//! The database tests: PostgreSQL 17, MySQL 8.4, the current MySQL (26.7) and MariaDB 11.8, each
//! in a container (Docker must be running), and SQLite, in a file of its own. One test per
//! database runs every case against it, each case on a table of its own, and reports all the
//! failing cases together.
//! `DB_SCHEDULER_CASE=<name>[,<name>...]` runs only those cases. With `--nocapture`, each case's
//! time is printed.
//!
//! The cases are the repository's ([`crate::jdbc`]'s tests), the client's ([`crate::client`]'s),
//! the polling strategies' ([`crate::poll`]'s), the scheduler's ([`crate::scheduler`]'s) and the
//! manual scheduler's ([`crate::testhelper`]'s); each module lists its own.

use std::any::Any;
use std::panic::AssertUnwindSafe;
use std::sync::Arc;

use chrono::{TimeDelta, TimeZone, Utc};
use diesel_async::SimpleAsyncConnection;
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

use crate::Instant;
use crate::jdbc::{
    DataSource, Database, DbConnection, JdbcCustomization, JdbcTaskRepository,
    JdbcTaskRepositoryBuilder, PooledDataSource, schema,
};
use crate::resolver::TaskResolver;

/// The name the repositories of the cases pick under.
pub(crate) const SCHEDULER_NAME: &str = "scheduler1";

/// Taken by the load cases (`test_concurrency_*`), so they run one database at a time. The four
/// database tests run side by side, and four of those loads at once on a 4-CPU CI runner left
/// them short of their own time limits (10,000 runs in a minute; no heartbeat missed), which they
/// meet with the machine to themselves. The light cases still run side by side.
static LOAD: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[tokio::test]
async fn on_postgresql() {
    run_all(Server::Postgresql).await;
}

#[tokio::test]
async fn on_mysql_8_4() {
    run_all(Server::Mysql84).await;
}

#[tokio::test]
async fn on_the_current_mysql() {
    run_all(Server::MysqlCurrent).await;
}

#[tokio::test]
async fn on_mariadb() {
    run_all(Server::Mariadb).await;
}

#[tokio::test]
async fn on_sqlite() {
    run_all(Server::Sqlite).await;
}

// ---------------------------------------------------------------- the servers and the cases

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Server {
    Postgresql,
    Mysql84,
    MysqlCurrent,
    Mariadb,
    Sqlite,
}

/// A database server in a container; the container stops when this is dropped. (SQLite's is a
/// file, deleted when this is dropped.)
struct Db {
    database: Database,
    url: String,
    _container: Box<dyn Any + Send + Sync>,
}

/// The image tag, unless the environment names another (`DB_SCHEDULER_<NAME>_TAG`).
fn tag(variable: &str, default: &str) -> String {
    std::env::var(variable).unwrap_or_else(|_| default.to_owned())
}

async fn start(server: Server) -> Db {
    match server {
        Server::Postgresql => {
            let container = Postgres::default()
                .with_tag(tag("DB_SCHEDULER_POSTGRES_TAG", "17-alpine"))
                .start()
                .await
                .expect("PostgreSQL starts");
            let port = container.get_host_port_ipv4(5432).await.expect("a port");
            Db {
                database: Database::Postgresql,
                url: format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres"),
                _container: Box::new(container),
            }
        }
        Server::Mysql84 | Server::MysqlCurrent => {
            let image_tag = if server == Server::Mysql84 {
                tag("DB_SCHEDULER_MYSQL_TAG", "8.4")
            } else {
                tag("DB_SCHEDULER_MYSQL_CURRENT_TAG", "26.7")
            };
            let container = Mysql::default()
                .with_tag(image_tag)
                .start()
                .await
                .expect("MySQL starts");
            let port = container.get_host_port_ipv4(3306).await.expect("a port");
            Db {
                database: Database::Mysql,
                url: format!("mysql://root@127.0.0.1:{port}/test"),
                _container: Box::new(container),
            }
        }
        Server::Mariadb => {
            let container = Mariadb::default()
                .with_tag(tag("DB_SCHEDULER_MARIADB_TAG", "11.8"))
                .start()
                .await
                .expect("MariaDB starts");
            let port = container.get_host_port_ipv4(3306).await.expect("a port");
            Db {
                database: Database::Mariadb,
                url: format!("mariadb://root@127.0.0.1:{port}/test"),
                _container: Box::new(container),
            }
        }
        Server::Sqlite => {
            let file = SqliteFile::new();
            Db {
                database: Database::Sqlite,
                url: format!("sqlite://{}", file.0.display()),
                _container: Box::new(file),
            }
        }
    }
}

/// A SQLite database file of a test's own, deleted (with its WAL files) when dropped.
pub(crate) struct SqliteFile(pub(crate) std::path::PathBuf);

impl SqliteFile {
    pub(crate) fn new() -> Self {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or_default();
        SqliteFile(std::env::temp_dir().join(format!(
            "db-scheduler-test-{}-{nanos}.db",
            std::process::id()
        )))
    }
}

impl Drop for SqliteFile {
    fn drop(&mut self) {
        for suffix in ["", "-wal", "-shm", "-journal"] {
            let mut path = self.0.clone().into_os_string();
            path.push(suffix);
            let _ = std::fs::remove_file(path);
        }
    }
}

/// What a case gets: the database, a pool, and a table of its own (already created).
#[derive(Clone)]
pub(crate) struct Ctx {
    pub(crate) server: Server,
    pub(crate) database: Database,
    pub(crate) url: String,
    pub(crate) data_source: Arc<PooledDataSource>,
    pub(crate) table: String,
}

pub(crate) type Case = fn(Ctx) -> BoxFuture<'static, ()>;

macro_rules! cases {
    ($($name:ident),* $(,)?) => {
        vec![$((stringify!($name), (|ctx| Box::pin($name(ctx))) as Case)),*]
    };
}

pub(crate) use cases;

async fn run_all(server: Server) {
    let only = std::env::var("DB_SCHEDULER_CASE").ok();
    let db = start(server).await;
    let data_source = Arc::new(PooledDataSource::connect(&db.url, 8).await.expect("a pool"));
    let mut cases = crate::jdbc::tests::cases();
    cases.extend(crate::client::tests::cases());
    cases.extend(crate::poll::tests::cases());
    cases.extend(crate::scheduler::tests::cases());
    cases.extend(crate::testhelper::tests::cases());
    let total = cases.len();
    let mut failures = Vec::new();
    let mut ran = 0;
    for (index, (name, case)) in cases.into_iter().enumerate() {
        if only
            .as_deref()
            .is_some_and(|only| !only.split(',').any(|one| one.trim() == name))
        {
            continue;
        }
        ran += 1;
        let ctx = Ctx {
            server,
            database: db.database,
            url: db.url.clone(),
            data_source: data_source.clone(),
            table: format!("t{index}"),
        };
        let _load = if name.starts_with("test_concurrency_") {
            Some(LOAD.lock().await)
        } else {
            None
        };
        let began = std::time::Instant::now();
        let outcome = AssertUnwindSafe(async move {
            ctx.create_table().await;
            case(ctx).await;
        })
        .catch_unwind()
        .await;
        eprintln!("{name}: {} ms", began.elapsed().as_millis());
        if let Err(panic) = outcome {
            let message = panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| (*s).to_owned()))
                .unwrap_or_default();
            failures.push(format!("{name}: {message}"));
        }
    }
    assert!(ran > 0, "no case is named {only:?}");
    eprintln!("{ran} of {total} cases ran on {server:?}");
    assert!(
        failures.is_empty(),
        "{} of {ran} cases failed on {server:?}:\n{}",
        failures.len(),
        failures.join("\n")
    );
}

impl Ctx {
    /// Runs SQL as it is (several statements are fine).
    pub(crate) async fn sql(&self, sql: &str) {
        let mut lent = self.data_source.connection().await.expect("a connection");
        let result = match lent.get() {
            DbConnection::Postgresql(c) => c.batch_execute(sql).await,
            DbConnection::Mysql(c) => c.batch_execute(sql).await,
            DbConnection::Mariadb(c) => c.batch_execute(sql).await,
            DbConnection::Sqlite(c) => c.batch_execute(sql).await,
        };
        result.unwrap_or_else(|e| panic!("{sql}: {e}"));
    }

    pub(crate) async fn create_table_named(&self, table: &str) {
        for statement in schema::statements(self.database, table).unwrap() {
            self.sql(&statement).await;
        }
    }

    pub(crate) async fn create_table(&self) {
        self.create_table_named(&self.table).await;
    }

    pub(crate) fn supports_lock_and_fetch(&self) -> bool {
        !matches!(self.database, Database::Mariadb | Database::Sqlite)
    }

    pub(crate) fn customization(&self) -> JdbcCustomization {
        match self.server {
            Server::Postgresql => JdbcCustomization::POSTGRESQL,
            Server::Mysql84 | Server::MysqlCurrent => JdbcCustomization::MySql8,
            Server::Mariadb => JdbcCustomization::MariaDb,
            Server::Sqlite => JdbcCustomization::Sqlite,
        }
    }

    pub(crate) fn builder(&self, resolver: Arc<TaskResolver>) -> JdbcTaskRepositoryBuilder {
        JdbcTaskRepository::builder(self.data_source.clone(), resolver, SCHEDULER_NAME)
            .table_name(&self.table)
            .customization(self.customization())
    }

    pub(crate) async fn repository(
        &self,
        resolver: Arc<TaskResolver>,
        order_by_priority: bool,
    ) -> JdbcTaskRepository {
        self.builder(resolver)
            .order_by_priority(order_by_priority)
            .build()
            .await
            .unwrap()
    }
}

/// 2026-03-01T12:00:00.123456Z: a time with microseconds, which every column keeps.
pub(crate) fn now() -> Instant {
    Utc.with_ymd_and_hms(2026, 3, 1, 12, 0, 0).unwrap() + TimeDelta::microseconds(123_456)
}
