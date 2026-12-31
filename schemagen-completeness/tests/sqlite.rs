//! SQLite's awkward schema through the code schemagen generated from it.

mod common;

use diesel::prelude::*;
use ekbatan::{ConnectionProvider, DbUuid, Dialect, TableRecord};
use rust_decimal::Decimal;
use schemagen_completeness::sqlite::*;
// A table named `table`: its record has the name of ekbatan's trait, imported above.
use ekbatan::serde_json::json;
use schemagen_completeness::sqlite::TableRecord as TableTableRecord;
use uuid::Uuid;

use common::{new_id, round_trip, start};

rows!(
    SlTypesRecord,
    OddColumnsRecord,
    TypeRecord,
    T2faRecord,
    OrderItemsRecord,
    WalletsRecord,
    DieselTableRecord,
    TableTableRecord,
    ComputedRecord,
);

fn s(text: &str) -> Option<String> {
    Some(text.to_owned())
}

/// Declared types by SQLite's affinity: integers, text, floats, bytes, and the declared types
/// that hold anything (none, or a NUMERIC affinity one), as their text.
fn types() -> [SlTypesRecord; 3] {
    let full = SlTypesRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        s_tinyint: Some(300),
        s_int8: Some(i64::MAX),
        s_ubig: Some(i64::MIN),
        s_mediumint: Some(1),
        s_varchar2: s("v"),
        s_nvarchar: s("n"),
        s_clob: s("c"),
        s_float8: Some(1.5),
        s_double: Some(2.25),
        s_mediumblob: Some(vec![1, 2]),
        s_none: s("anything"),
        s_money: s("12.5"),
        s_datetime2: s("2026-12-31 10:30:15"),
        s_bool: Some(true),
        s_decimal: Some("123.4500".parse::<Decimal>().unwrap()),
    };
    let other = SlTypesRecord {
        s_tinyint: Some(-1),
        s_int8: Some(0),
        s_ubig: Some(42),
        s_mediumint: Some(-7),
        s_varchar2: s(""),
        s_nvarchar: s("日本"),
        s_clob: s("long"),
        s_float8: Some(-0.5),
        s_double: Some(1e300),
        s_mediumblob: Some(vec![]),
        s_none: s("5"),
        s_money: s("USD"),
        s_datetime2: s("later"),
        s_bool: Some(false),
        s_decimal: Some("-0.0001".parse::<Decimal>().unwrap()),
        ..full.clone()
    };
    let bare = SlTypesRecord {
        id: new_id(),
        s_tinyint: None,
        s_int8: None,
        s_ubig: None,
        s_mediumint: None,
        s_varchar2: None,
        s_nvarchar: None,
        s_clob: None,
        s_float8: None,
        s_double: None,
        s_mediumblob: None,
        s_none: None,
        s_money: None,
        s_datetime2: None,
        s_bool: None,
        s_decimal: None,
        ..full.clone()
    };
    [full, other, bare]
}

fn odd_columns() -> [OddColumnsRecord; 3] {
    let full = OddColumnsRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        r#type: s("type"),
        self_: s("self"),
        crate_: s("crate"),
        super_: s("super"),
        r#final: s("final"),
        r#try: s("try"),
        _2fa: s("2fa"),
        a_b_2: s("a b"),
        a_b: s("a_b"),
        a_b_3: s("a-b"),
        na_ve: s("naïve"),
        column: s("日本"),
        column_2: s("😀"),
        column_3: s("_"),
        odd_columns_column: s("odd_columns"),
        table_column: s("table"),
        star_column: s("star"),
        say_hi: s("say \"hi\""),
    };
    let other = OddColumnsRecord {
        r#type: s("1"),
        self_: s("2"),
        crate_: s("3"),
        super_: s("4"),
        r#final: s("5"),
        r#try: s("6"),
        _2fa: s("7"),
        a_b_2: s("8"),
        a_b: s("9"),
        a_b_3: s("10"),
        na_ve: s("11"),
        column: s("12"),
        column_2: s("13"),
        column_3: s("14"),
        odd_columns_column: s("15"),
        table_column: s("16"),
        star_column: s("17"),
        say_hi: s("18"),
        ..full.clone()
    };
    let bare = OddColumnsRecord {
        id: new_id(),
        r#type: None,
        self_: None,
        crate_: None,
        super_: None,
        r#final: None,
        r#try: None,
        _2fa: None,
        a_b_2: None,
        a_b: None,
        a_b_3: None,
        na_ve: None,
        column: None,
        column_2: None,
        column_3: None,
        odd_columns_column: None,
        table_column: None,
        star_column: None,
        say_hi: None,
        ..full.clone()
    };
    [full, other, bare]
}

/// Two rows of a `(id, version, state, note)` table, and their changes.
macro_rules! notes {
    ($record:ident) => {{
        let one = $record {
            id: new_id(),
            version: 1,
            state: "ACTIVE".to_owned(),
            note: s(stringify!($record)),
        };
        let two = $record {
            id: new_id(),
            note: None,
            ..one.clone()
        };
        let changed = [
            $record {
                note: None,
                ..one.clone()
            },
            $record {
                note: s("now set"),
                ..one.clone()
            },
        ];
        ([one, two], changed)
    }};
}

#[tokio::test(flavor = "multi_thread")]
async fn every_type_name_and_shape_round_trips() {
    let dialect = Dialect::Sqlite;
    let database = start(dialect).await;
    let provider = ConnectionProvider::from_config(&database.config).unwrap();
    let mut db = provider.db();

    let [full, other, bare] = types();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other, full],
    )
    .await;
    let [full, other, bare] = odd_columns();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other, full],
    )
    .await;
    let (rows, changed) = notes!(TypeRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (rows, changed) = notes!(T2faRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (rows, changed) = notes!(OrderItemsRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (lower, changed) = notes!(WalletsRecord);
    round_trip(&mut db, dialect, &lower, &changed).await;
    let (rows, changed) = notes!(DieselTableRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (rows, changed) = notes!(TableTableRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;

    // A view, read like a table.
    let live: Vec<LiveWalletsRecord> = db
        .load(
            live_wallets::table
                .filter(live_wallets::id.eq(lower[0].id))
                .select(LiveWalletsRecord::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(live.len(), 1);

    // A view over a decimal, a uuid, JSON and bytes reads them as its table does.
    let row = TypedRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        amount: Some("123.4500".parse::<Decimal>().unwrap()),
        ref_id: Some(new_id()),
        doc: Some(json!({ "a": [1, 2.5], "b": "x" })),
        data: Some(vec![0, 255, 7]),
    };
    TypedRecord::insert(&mut db, std::slice::from_ref(&row))
        .await
        .unwrap();
    let seen: TypedViewRecord = db
        .get_result(
            typed_view::table
                .filter(typed_view::id.eq(row.id))
                .select(TypedViewRecord::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(
        (seen.amount, seen.ref_id, seen.doc, seen.data),
        (row.amount, row.ref_id, row.doc, row.data)
    );

    // Diesel's `find` by the table's own primary key, one column or two.
    db.execute(diesel::insert_into(pk_code::table).values((
        pk_code::name.eq("one".to_owned()),
        pk_code::code.eq("C1".to_owned()),
    )))
    .await
    .unwrap();
    let found: PkCodeRecord = db
        .get_result(
            pk_code::table
                .find("C1".to_owned())
                .select(PkCodeRecord::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(found.name, "one");
    db.execute(diesel::insert_into(pk_pair::table).values((
        pk_pair::a.eq(1),
        pk_pair::b.eq(2),
        pk_pair::note.eq(s("pair")),
    )))
    .await
    .unwrap();
    let found: PkPairRecord = db
        .get_result(
            pk_pair::table
                .find((1, 2))
                .select(PkPairRecord::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(found.note.as_deref(), Some("pair"));

    // Generated columns: never written, read back as SQLite filled them.
    let row = |qty: i32| ComputedRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        qty,
        doubled: Some(-1),
        tripled: Some(-1),
    };
    let (one, two) = (row(2), row(3));
    ComputedRecord::insert(&mut db, &[one.clone(), two.clone()])
        .await
        .unwrap();
    let read = ComputedRecord::find_by_id(&mut db, one.id.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((read.doubled, read.tripled), (Some(4), Some(6)));
    ComputedRecord::update(
        &mut db,
        &ComputedRecord {
            qty: 5,
            ..read.clone()
        },
        one.id.0,
        1,
    )
    .await
    .unwrap();
    let both = [
        ComputedRecord {
            qty: 6,
            version: 2,
            ..read.clone()
        },
        ComputedRecord {
            qty: 7,
            ..two.clone()
        },
    ];
    ComputedRecord::update_all(&mut db, &both).await.unwrap();
    let read = ComputedRecord::find_by_id(&mut db, two.id.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (read.qty, read.doubled, read.tripled),
        (7, Some(14), Some(21))
    );

    // `joinable!` lets Diesel join a child to its parent on its foreign key.
    let parent = DbUuid(Uuid::new_v4());
    db.execute(
        diesel::insert_into(parents::table)
            .values((parents::id.eq(parent), parents::note.eq(s("mother")))),
    )
    .await
    .unwrap();
    db.execute(diesel::insert_into(children::table).values((
        children::id.eq(new_id()),
        children::parent_id.eq(parent),
        children::note.eq(s("child")),
    )))
    .await
    .unwrap();
    let pairs: Vec<(ChildrenRecord, ParentsRecord)> = db
        .load(
            children::table
                .inner_join(parents::table)
                .select((ChildrenRecord::as_select(), ParentsRecord::as_select())),
        )
        .await
        .unwrap();
    assert_eq!(pairs.len(), 1);
    common::joins_are_diesel_s(dialect);
}
