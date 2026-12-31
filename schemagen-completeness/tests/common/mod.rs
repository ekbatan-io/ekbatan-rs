//! The databases the awkward schemas run on, and the round trip every model table takes.

#![allow(dead_code)]

use std::any::Any;
use std::fmt::Debug;
use std::path::PathBuf;

use ekbatan::aio::AsyncDb;
use ekbatan::migration::Migrator;
use ekbatan::{DataSourceConfig, DbUuid, Dialect, TableRecord};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use uuid::Uuid;

/// A throwaway database with its awkward schema applied; its container stops, or its file is
/// deleted, when this is dropped.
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

fn login(config: DataSourceConfig, username: &str, password: Option<&str>) -> DataSourceConfig {
    DataSourceConfig {
        username: Some(username.to_owned()),
        password: password.map(str::to_owned),
        ..config
    }
}

pub async fn start(dialect: Dialect) -> Database {
    let (config, container, file): (_, Option<Box<dyn Any + Send>>, _) = match dialect {
        Dialect::Postgres => {
            let container = Postgres::default()
                .with_tag("17-alpine")
                .start()
                .await
                .unwrap();
            let port = container.get_host_port_ipv4(5432).await.unwrap();
            let url = format!("postgres://127.0.0.1:{port}/postgres");
            (
                login(
                    DataSourceConfig::new(dialect, url, 2),
                    "postgres",
                    Some("postgres"),
                ),
                Some(Box::new(container)),
                None,
            )
        }
        Dialect::MySql => {
            let container = Mysql::default().with_tag("8.4").start().await.unwrap();
            let port = container.get_host_port_ipv4(3306).await.unwrap();
            let url = format!("mysql://127.0.0.1:{port}/test");
            (
                login(DataSourceConfig::new(dialect, url, 2), "root", None),
                Some(Box::new(container)),
                None,
            )
        }
        Dialect::MariaDb => {
            let container = Mariadb::default().with_tag("11.8").start().await.unwrap();
            let port = container.get_host_port_ipv4(3306).await.unwrap();
            let url = format!("mysql://127.0.0.1:{port}/test");
            (
                login(DataSourceConfig::new(dialect, url, 2), "root", None),
                Some(Box::new(container)),
                None,
            )
        }
        Dialect::Sqlite => {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let file = std::env::temp_dir().join(format!(
                "schemagen-completeness-{}-{nanos}.db",
                std::process::id()
            ));
            let url = format!("sqlite://{}", file.display());
            (DataSourceConfig::new(dialect, url, 1), None, Some(file))
        }
    };
    let database = Database {
        config,
        _container: container,
        file,
    };
    let folder = match dialect {
        Dialect::Postgres => "postgres",
        Dialect::MySql => "mysql",
        Dialect::MariaDb => "mariadb",
        Dialect::Sqlite => "sqlite",
    };
    Migrator::builder()
        .with_data_source(database.config.clone())
        .locations(vec![format!(
            "{}/migrations/{folder}",
            env!("CARGO_MANIFEST_DIR")
        )])
        .migrate()
        .await
        .unwrap();
    database
}

/// A model table's record, as the round trip needs it.
pub trait Row: TableRecord + Clone + PartialEq + Debug {
    fn id(&self) -> Uuid;
    /// This row with another id and version.
    fn at(&self, id: Uuid, version: i64) -> Self;
}

/// `Row` for records with `id: DbUuid` and `version: i64`.
#[macro_export]
macro_rules! rows {
    ($($record:ty),* $(,)?) => {
        $(impl $crate::common::Row for $record {
            fn id(&self) -> ::uuid::Uuid {
                self.id.0
            }
            fn at(&self, id: ::uuid::Uuid, version: i64) -> Self {
                Self { id: ::ekbatan::DbUuid(id), version, ..self.clone() }
            }
        })*
    };
}

fn by_id<R: Row>(mut rows: Vec<R>) -> Vec<R> {
    rows.sort_by_key(|row| row.id());
    rows
}

/// `rows` written and read back as they were through every ready-made method: insert, update
/// one by one to `changed`, the bulk update back, and where the database has RETURNING the
/// methods that read back what they wrote.
pub async fn round_trip<R: Row>(db: &mut AsyncDb<'_>, dialect: Dialect, rows: &[R], changed: &[R]) {
    let what = std::any::type_name::<R>();
    assert_eq!(rows.len(), changed.len());
    assert_eq!(R::insert(db, rows).await.unwrap(), rows.len(), "{what}");
    for row in rows {
        let read = R::find_by_id(db, row.id()).await.unwrap();
        assert_eq!(read.as_ref(), Some(row), "{what}: insert");
    }
    for (row, new) in rows.iter().zip(changed) {
        let new = new.at(row.id(), 2);
        assert_eq!(R::update(db, &new, row.id(), 1).await.unwrap(), 1, "{what}");
        let read = R::find_by_id(db, row.id()).await.unwrap();
        assert_eq!(read, Some(new), "{what}: update");
    }
    let back: Vec<R> = rows.iter().map(|row| row.at(row.id(), 2)).collect();
    assert_eq!(
        R::update_all(db, &back).await.unwrap(),
        rows.len(),
        "{what}"
    );
    for row in rows {
        let read = R::find_by_id(db, row.id()).await.unwrap();
        assert_eq!(read, Some(row.at(row.id(), 3)), "{what}: update_all");
    }
    if dialect == Dialect::Postgres {
        let next: Vec<R> = rows
            .iter()
            .zip(changed)
            .map(|(row, new)| new.at(row.id(), 3))
            .collect();
        let returned = R::update_all_returning(db, &next).await.unwrap();
        let expected: Vec<R> = next.iter().map(|row| row.at(row.id(), 4)).collect();
        assert_eq!(
            by_id(returned),
            by_id(expected),
            "{what}: update_all_returning"
        );
        let first = rows[0].at(rows[0].id(), 4);
        let returned = R::update_returning(db, &first, first.id(), 4)
            .await
            .unwrap();
        assert_eq!(
            returned,
            Some(first.at(first.id(), 5)),
            "{what}: update_returning"
        );
    }
    if matches!(dialect, Dialect::Postgres | Dialect::MariaDb) {
        let fresh: Vec<R> = rows.iter().map(|row| row.at(Uuid::new_v4(), 1)).collect();
        let returned = R::insert_returning(db, &fresh).await.unwrap();
        assert_eq!(by_id(returned), by_id(fresh), "{what}: insert_returning");
    }
}

pub fn new_id() -> DbUuid {
    DbUuid(Uuid::new_v4())
}

/// The generated module of a database, as text.
pub fn generated(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => include_str!(concat!(env!("OUT_DIR"), "/postgres.rs")),
        Dialect::MySql => include_str!(concat!(env!("OUT_DIR"), "/mysql.rs")),
        Dialect::MariaDb => include_str!(concat!(env!("OUT_DIR"), "/mariadb.rs")),
        Dialect::Sqlite => include_str!(concat!(env!("OUT_DIR"), "/sqlite.rs")),
    }
}

/// What the generated module says about foreign keys: Diesel's join for `children` only.
pub fn joins_are_diesel_s(dialect: Dialect) {
    let code = generated(dialect);
    let joins: Vec<&str> = code.lines().filter(|l| l.contains("joinable!")).collect();
    assert_eq!(
        joins,
        ["::diesel::joinable!(children -> parents (parent_id));"],
        "{dialect:?}"
    );
}
