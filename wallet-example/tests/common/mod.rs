//! Test databases for the example's tests: two shards, migrated with the example's migration
//! files (`migrations/<database>`), as an app does at startup.
//!
//! PostgreSQL: one server, a database per shard. MySQL and MariaDB: a server per shard, since
//! their `eventlog` is a database of its own, one per server.

#![allow(dead_code)]

use std::any::Any;
use std::sync::Arc;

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
        DataSourceConfig {
            username: Some(self.username.to_owned()),
            password: self.password.map(str::to_owned),
            ..DataSourceConfig::new(self.dialect, format!("{}/{database}", self.host), 5)
        }
    }

    /// A URL with the login in it, for the drivers on their own.
    pub fn url(&self, database: &str) -> String {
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
}

impl Session {
    /// Runs SQL: one statement or several.
    pub async fn run(&self, sql: &str) {
        match self {
            Session::Postgres(client) => client.batch_execute(sql).await.expect("SQL runs"),
            Session::MySql(conn) => conn.lock().await.query_drop(sql).await.expect("SQL runs"),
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
        }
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
