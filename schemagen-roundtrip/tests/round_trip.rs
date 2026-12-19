//! The generated code on real databases: each forced type's column written and read back through
//! the ready-made methods, on PostgreSQL, MySQL, MariaDB and SQLite.

use std::any::Any;
use std::path::PathBuf;

use chrono::{NaiveDate, NaiveDateTime};
use diesel::prelude::*;
use ekbatan::migration::Migrator;
use ekbatan::serde_json::json;
use ekbatan::{
    ConnectionProvider, DataSourceConfig, DbDecimal, DbJson, DbUuid, Dialect, Error, TableRecord,
};
use rust_decimal::Decimal;
use schemagen_roundtrip::schema::{ItemsRecord, MomentsRecord, items};
use schemagen_roundtrip::{Deadline, Details, Label, Money, Note, Sku};
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use uuid::Uuid;

include!("../forced_types.rs");

/// A throwaway database with the round trip's migrations applied; its container stops, or its
/// file is deleted, when this is dropped.
struct Database {
    config: DataSourceConfig,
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

fn folder(name: &str) -> String {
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

async fn start(dialect: Dialect) -> Database {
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

/// December 2026, to the microsecond every database keeps.
fn at(day: u32, micros: u32) -> NaiveDateTime {
    NaiveDate::from_ymd_opt(2026, 12, day)
        .unwrap()
        .and_hms_micro_opt(10, 30, 15, micros)
        .unwrap()
}

/// A row with every column given.
fn full() -> ItemsRecord {
    ItemsRecord {
        id: DbUuid(Uuid::new_v4()),
        version: 1,
        state: "ACTIVE".to_owned(),
        sku: Sku::new("TEA-42").unwrap(),
        title: "Green tea".to_owned(),
        note: Some(Note("Keep dry".to_owned())),
        label: Label("organic".to_owned()),
        price: Money(Decimal::new(123_456, 4)),
        created_at: at(19, 123_456).and_utc(),
        due_at: Some(Deadline(at(24, 1).and_utc())),
        local_at: at(20, 999_999),
        payload: json!({ "origin": "Gilan", "grades": [1, 2] }),
        details: Some(Details {
            color: "green".to_owned(),
            sizes: vec![100, 250],
        }),
        parent_id: Some(DbUuid(Uuid::new_v4())),
    }
}

/// A row with NULL in every column that allows it: the converters never see one.
fn bare() -> ItemsRecord {
    ItemsRecord {
        id: DbUuid(Uuid::new_v4()),
        version: 1,
        state: "ACTIVE".to_owned(),
        sku: Sku::new("MUG-7").unwrap(),
        title: "Mug".to_owned(),
        note: None,
        label: Label("plain".to_owned()),
        price: Money(Decimal::new(75, 1)),
        created_at: at(18, 0).and_utc(),
        due_at: None,
        local_at: at(18, 500_000),
        payload: json!([]),
        details: None,
        parent_id: None,
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    round_trip(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    round_trip(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    round_trip(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    round_trip(Dialect::Sqlite).await;
}

async fn round_trip(dialect: Dialect) {
    let database = start(dialect).await;
    let provider = ConnectionProvider::from_config(&database.config).unwrap();
    let mut db = provider.db();
    let (one, two) = (full(), bare());

    // Every converter's value, written and read back as it was; NULLs as None.
    let written = ItemsRecord::insert(&mut db, &[one.clone(), two.clone()])
        .await
        .unwrap();
    assert_eq!(written, 2);
    let read = ItemsRecord::find_by_id(&mut db, one.id.0).await.unwrap();
    assert_eq!(read.as_ref(), Some(&one), "{dialect:?}");
    let read = ItemsRecord::find_by_id(&mut db, two.id.0).await.unwrap();
    assert_eq!(read.as_ref(), Some(&two), "{dialect:?}");

    // A condition on a converted column is in the column's own values.
    let by_sku = ItemsRecord::find_where(&mut db, items::sku.eq(String::from(one.sku.clone())))
        .await
        .unwrap();
    assert_eq!(by_sku, ::std::slice::from_ref(&one));
    let dear = ItemsRecord::find_where(
        &mut db,
        items::price.gt(DbDecimal(Decimal::from(Money(Decimal::TEN)))),
    )
    .await
    .unwrap();
    assert_eq!(dear, ::std::slice::from_ref(&one));

    // A query written by hand reads the record by column name.
    let by_name: Vec<ItemsRecord> = db
        .load(diesel::sql_query("SELECT * FROM items ORDER BY title"))
        .await
        .unwrap();
    assert_eq!(by_name, [one.clone(), two.clone()], "{dialect:?}");

    // An update writes each converted value back.
    let mut changed = one.clone();
    changed.sku = Sku::new("TEA-43").unwrap();
    changed.note = None;
    changed.due_at = None;
    changed.price = Money(Decimal::new(99_990_001, 4));
    changed.payload = json!({ "origin": "Lahijan" });
    changed.details = Some(Details {
        color: "black".to_owned(),
        sizes: vec![],
    });
    changed.created_at = at(21, 7).and_utc();
    changed.local_at = at(21, 8);
    let updated = ItemsRecord::update(&mut db, &changed, one.id.0, 1)
        .await
        .unwrap();
    assert_eq!(updated, 1);
    changed.version = 2;
    let read = ItemsRecord::find_by_id(&mut db, one.id.0).await.unwrap();
    assert_eq!(read.as_ref(), Some(&changed), "{dialect:?}");

    // The bulk update too, NULLs and values swapped.
    let mut first = changed.clone();
    first.note = Some(Note("Back again".to_owned()));
    first.due_at = Some(Deadline(at(30, 30).and_utc()));
    first.details = None;
    let mut second = two.clone();
    second.note = Some(Note("Fragile".to_owned()));
    second.details = Some(Details {
        color: "white".to_owned(),
        sizes: vec![300],
    });
    second.parent_id = Some(first.id);
    let updated = ItemsRecord::update_all(&mut db, &[first.clone(), second.clone()])
        .await
        .unwrap();
    assert_eq!(updated, 2);
    first.version = 3;
    second.version = 2;
    let mut all = ItemsRecord::find_all(&mut db).await.unwrap();
    all.sort_by(|a, b| a.title.cmp(&b.title));
    assert_eq!(all, [first.clone(), second.clone()], "{dialect:?}");

    // RETURNING reads the rows back through the converters.
    let third = ItemsRecord {
        sku: Sku::new("POT-1").unwrap(),
        title: "Pot".to_owned(),
        ..full()
    };
    match dialect {
        Dialect::Postgres | Dialect::MariaDb => {
            let returned = ItemsRecord::insert_returning(&mut db, std::slice::from_ref(&third))
                .await
                .unwrap();
            assert_eq!(returned, ::std::slice::from_ref(&third), "{dialect:?}");
        }
        Dialect::MySql | Dialect::Sqlite => {
            ItemsRecord::insert(&mut db, std::slice::from_ref(&third))
                .await
                .unwrap();
        }
    }
    if dialect == Dialect::Postgres {
        let mut next = third.clone();
        next.note = None;
        next.details = None;
        let returned = ItemsRecord::update_returning(&mut db, &next, third.id.0, 1)
            .await
            .unwrap();
        next.version = 2;
        assert_eq!(returned.as_ref(), Some(&next));
        let returned = ItemsRecord::update_all_returning(&mut db, std::slice::from_ref(&next))
            .await
            .unwrap();
        next.version = 3;
        assert_eq!(returned, [next]);
    }

    // A value the converter refuses stops the read, with the converter's own words.
    db.execute(
        diesel::update(items::table.filter(items::id.eq(second.id)))
            .set(items::sku.eq("not a sku".to_owned())),
    )
    .await
    .unwrap();
    let refused = ItemsRecord::find_by_id(&mut db, second.id.0)
        .await
        .unwrap_err();
    assert!(
        matches!(refused, Error::Database(_)),
        "{dialect:?}: {refused:?}"
    );
    assert!(
        refused.to_string().contains(r#""not a sku" is not a SKU"#),
        "{dialect:?}: {refused}"
    );
    provider.close().await;
}

/// PostgreSQL's own column types: TIMESTAMPTZ as an Instant (and under a converter), plain JSON
/// as the default mapping's text and as a value.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_moments_and_plain_json() {
    let database = start(Dialect::Postgres).await;
    let provider = ConnectionProvider::from_config(&database.config).unwrap();
    let mut db = provider.db();
    let moment = MomentsRecord {
        id: DbUuid(Uuid::new_v4()),
        version: 1,
        state: "ACTIVE".to_owned(),
        at: at(19, 654_321).and_utc(),
        maybe_at: None,
        deadline: Some(Deadline(at(31, 1).and_utc())),
        doc: DbJson(r#"{"a": 1}"#.to_owned()),
        doc_value: Some(json!({ "b": [1, 2] })),
    };
    let returned = MomentsRecord::insert_returning(&mut db, std::slice::from_ref(&moment))
        .await
        .unwrap();
    assert_eq!(returned, ::std::slice::from_ref(&moment));
    let mut next = moment.clone();
    next.maybe_at = Some(at(20, 2).and_utc());
    next.deadline = None;
    next.doc = DbJson(r#"{"a": 2}"#.to_owned());
    next.doc_value = None;
    let returned = MomentsRecord::update_returning(&mut db, &next, moment.id.0, 1)
        .await
        .unwrap();
    next.version = 2;
    assert_eq!(returned.as_ref(), Some(&next));
    let returned = MomentsRecord::update_all_returning(&mut db, std::slice::from_ref(&next))
        .await
        .unwrap();
    next.version = 3;
    assert_eq!(returned, ::std::slice::from_ref(&next));
    let read = MomentsRecord::find_by_id(&mut db, moment.id.0)
        .await
        .unwrap();
    assert_eq!(read, Some(next));
    provider.close().await;
}

/// The module without its first line, which names the database.
fn body(code: &str) -> &str {
    code.split_once('\n').map_or(code, |(_, rest)| rest)
}

/// The same tables on each database, with the same forced types, give the same module, and no
/// warning: the rules for PostgreSQL's own table say `ignore_unused`.
#[tokio::test(flavor = "multi_thread")]
async fn the_four_databases_give_the_same_module() {
    let mut modules = Vec::new();
    // One after another: MySQL's container is slow to start beside the others.
    for (dialect, folder_name) in [
        (Dialect::Postgres, "postgres"),
        (Dialect::MySql, "mysql"),
        (Dialect::MariaDb, "mariadb"),
        (Dialect::Sqlite, "sqlite"),
    ] {
        let generated = with_forced_types(ekbatan_schemagen::Schemagen::new(dialect))
            .migrations(folder(folder_name))
            .generate_with_warnings_async()
            .await
            .unwrap();
        assert!(
            generated.warnings.is_empty(),
            "{dialect:?}: {:?}",
            generated.warnings
        );
        modules.push((dialect, generated.code));
    }
    let (_, postgres) = &modules[0];
    for (dialect, code) in &modules[1..] {
        assert_eq!(body(postgres), body(code), "{dialect:?} differs");
    }
    assert!(postgres.contains("pub price: crate::Money,"), "{postgres}");
}
