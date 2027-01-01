//! A throwaway database for the tests on real databases, with the round trip's migrations.

use std::any::Any;
use std::path::PathBuf;

use ekbatan::migration::Migrator;
use ekbatan::{DataSourceConfig, Dialect};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

/// A throwaway database with the round trip's migrations applied; its container stops, or its
/// file is deleted, when this is dropped.
pub struct Database {
    pub config: DataSourceConfig,
    _container: Option<Box<dyn Any + Send>>,
    file: Option<PathBuf>,
}

impl Drop for Database {
    fn drop(&mut self) {
        if let Some(file) = &self.file {
            for suffix in ["", "-wal", "-shm", "-journal"] {
                let mut path = file.clone().into_os_string();
                path.push(suffix);
                let _ = std::fs::remove_file(path);
            }
        }
    }
}

pub fn folder(name: &str) -> String {
    format!("{}/migrations/{name}", env!("CARGO_MANIFEST_DIR"))
}

/// The migration folders of a database: PostgreSQL's own table too.
fn folders(dialect: Dialect) -> Vec<String> {
    match dialect {
        Dialect::Postgres => vec![folder("postgres"), folder("postgres-only")],
        Dialect::MySql => vec![folder("mysql")],
        Dialect::MariaDb => vec![folder("mariadb")],
        Dialect::Sqlite => vec![folder("sqlite")],
    }
}

fn login(config: DataSourceConfig, username: &str, password: Option<&str>) -> DataSourceConfig {
    DataSourceConfig {
        username: Some(username.to_owned()),
        password: password.map(str::to_owned),
        ..config
    }
}

pub async fn start(dialect: Dialect) -> Database {
    let mut database = match dialect {
        Dialect::Postgres => {
            let container = Postgres::default()
                .with_tag("17-alpine")
                .start()
                .await
                .unwrap();
            let port = container.get_host_port_ipv4(5432).await.unwrap();
            let url = format!("postgres://127.0.0.1:{port}/postgres");
            Database {
                config: login(
                    DataSourceConfig::new(dialect, url, 2),
                    "postgres",
                    Some("postgres"),
                ),
                _container: Some(Box::new(container)),
                file: None,
            }
        }
        Dialect::MySql => {
            let container = Mysql::default().with_tag("8.4").start().await.unwrap();
            let port = container.get_host_port_ipv4(3306).await.unwrap();
            let url = format!("mysql://127.0.0.1:{port}/test");
            Database {
                config: login(DataSourceConfig::new(dialect, url, 2), "root", None),
                _container: Some(Box::new(container)),
                file: None,
            }
        }
        Dialect::MariaDb => {
            let container = Mariadb::default().with_tag("11.8").start().await.unwrap();
            let port = container.get_host_port_ipv4(3306).await.unwrap();
            let url = format!("mysql://127.0.0.1:{port}/test");
            Database {
                config: login(DataSourceConfig::new(dialect, url, 2), "root", None),
                _container: Some(Box::new(container)),
                file: None,
            }
        }
        Dialect::Sqlite => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let file = std::env::temp_dir().join(format!(
                "schemagen-roundtrip-{}-{nanos}.db",
                std::process::id()
            ));
            let url = format!("sqlite://{}", file.display());
            Database {
                config: DataSourceConfig::new(dialect, url, 1),
                _container: None,
                file: None,
            }
            .with_file(file)
        }
    };
    database.migrate(dialect).await;
    database
}

impl Database {
    fn with_file(mut self, file: PathBuf) -> Self {
        self.file = Some(file);
        self
    }

    async fn migrate(&mut self, dialect: Dialect) {
        Migrator::builder()
            .with_data_source(self.config.clone())
            .locations(folders(dialect))
            .migrate()
            .await
            .unwrap();
    }
}
