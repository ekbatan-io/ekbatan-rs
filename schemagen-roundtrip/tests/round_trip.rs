//! The generated code on real databases: each forced type's column written and read back through
//! the ready-made methods, on PostgreSQL, MySQL, MariaDB and SQLite.

use chrono::{NaiveDate, NaiveDateTime};
use diesel::prelude::*;
use ekbatan::serde_json::json;
use ekbatan::{ConnectionProvider, DbDecimal, DbJson, DbUuid, Dialect, Error, TableRecord};
use rust_decimal::Decimal;
use schemagen_roundtrip::schema::{ItemsRecord, MomentsRecord, items};
use schemagen_roundtrip::{Deadline, Details, Label, Money, Note, Sku};
use uuid::Uuid;

mod common;

use common::{folder, start};

include!("../forced_types.rs");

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

    // A bulk update with NULL in every row of the nullable columns (Java's
    // should_updateAll_when_a_nullable_column_is_null_in_every_row), then one with the NULL row
    // first and one with it in the middle, the other rows keeping their microseconds (Java's
    // should_keep_fractions_of_a_second_when_updateAll_has_null_times_in_some_rows).
    let ids = [first.id, second.id, third.id];
    for due in [
        [None, None, None],
        [None, Some(at(27, 111_111)), Some(at(28, 999_999))],
        [Some(at(27, 222_222)), None, Some(at(28, 1))],
    ] {
        let mut rows = Vec::new();
        for (id, due) in ids.iter().zip(due) {
            let mut row = ItemsRecord::find_by_id(&mut db, id.0)
                .await
                .unwrap()
                .unwrap();
            row.due_at = due.map(|at| Deadline(at.and_utc()));
            if due.is_none() {
                row.note = None;
                row.details = None;
                row.parent_id = None;
            }
            rows.push(row);
        }
        let updated = ItemsRecord::update_all(&mut db, &rows).await.unwrap();
        assert_eq!(updated, 3, "{dialect:?} {due:?}");
        for mut row in rows {
            row.version += 1;
            let read = ItemsRecord::find_by_id(&mut db, row.id.0).await.unwrap();
            assert_eq!(read.as_ref(), Some(&row), "{dialect:?} {due:?}");
        }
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
