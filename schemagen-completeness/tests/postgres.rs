//! PostgreSQL's awkward schema through the code schemagen generated from it.

mod common;

use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
use diesel::prelude::*;
use ekbatan::serde_json::json;
use ekbatan::{ConnectionProvider, DbAsText, DbCast, DbJson, DbUuid, Dialect, TableRecord};
use rust_decimal::Decimal;
use schemagen_completeness::WalletKind;
use schemagen_completeness::postgres::*;
// A table named `table`: its record has the name of ekbatan's trait, imported above.
use schemagen_completeness::postgres::TableRecord as TableTableRecord;
use uuid::Uuid;

use common::{new_id, round_trip, start};

rows!(
    PgNumbersRecord,
    PgTextsRecord,
    PgTimesRecord,
    PgPlacesRecord,
    PgArraysRecord,
    PgRequiredRecord,
    OddColumnsRecord,
    TypeRecord,
    T2faRecord,
    OrderItemsRecord,
    Wallets2Record,
    WalletsRecord,
    DieselTableRecord,
    TableTableRecord,
    ComputedRecord,
);

fn decimal(text: &str) -> Decimal {
    text.parse().unwrap()
}

fn s(text: &str) -> Option<String> {
    Some(text.to_owned())
}

fn at(y: i32, m: u32, d: u32, micros: u32) -> ekbatan::Instant {
    Utc.with_ymd_and_hms(y, m, d, 10, 30, 15).unwrap()
        + chrono::Duration::microseconds(micros.into())
}

fn numbers() -> [PgNumbersRecord; 3] {
    let full = PgNumbersRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        n_smallint: Some(i16::MIN),
        n_int: Some(i32::MIN),
        n_bigint: Some(i64::MAX),
        n_numeric: Some(decimal("1234567890.0123456789")),
        n_real: Some(1.5),
        n_double: Some(2.25),
        n_money: s("$1,234.56"),
        n_domain: Some(7),
        n_code: s("abc"),
        n_small: Some(999),
        n_oid: s("4294967295"),
    };
    let other = PgNumbersRecord {
        n_smallint: Some(i16::MAX),
        n_int: Some(i32::MAX),
        n_bigint: Some(i64::MIN),
        n_numeric: Some(decimal("-0.0000000001")),
        n_real: Some(-0.5),
        n_double: Some(1e300),
        n_money: s("-$0.01"),
        n_domain: Some(1),
        n_code: s("xy"),
        n_small: Some(1),
        n_oid: s("0"),
        ..full.clone()
    };
    let bare = PgNumbersRecord {
        id: new_id(),
        n_smallint: None,
        n_int: None,
        n_bigint: None,
        n_numeric: None,
        n_real: None,
        n_double: None,
        n_money: None,
        n_domain: None,
        n_code: None,
        n_small: None,
        n_oid: None,
        ..full.clone()
    };
    [full, other, bare]
}

fn texts() -> [PgTextsRecord; 3] {
    let full = PgTextsRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        t_varchar: s("hello"),
        t_char: s("ab   "),
        t_text: s("it's \"quoted\" \\ back"),
        t_citext: s("MiXeD"),
        t_char1: s("x"),
        t_name: s("a_name"),
        t_xml: s("<a>b</a>"),
        t_tsvector: s("'a' 'b'"),
        t_tsquery: s("'a' & 'b'"),
        t_jsonpath: s("$.\"a\""),
        t_json: Some(DbJson("{\"a\": [1, 2]}".to_owned())),
        t_jsonb: Some(json!({ "a": 1 })),
        t_hstore: s("\"a\"=>\"1\", \"b\"=>\"2\""),
        t_enum: s("BUSINESS"),
        t_composite: s("(\"Main St\",Tehran)"),
        t_bit: s("101"),
        t_varbit: s("1101"),
        t_bytea: Some(vec![0, 1, 255]),
        t_bool: Some(true),
        t_uuid: Some(new_id()),
    };
    let other = PgTextsRecord {
        t_varchar: s("x"),
        t_char: s("abcde"),
        t_text: s(""),
        t_citext: s("lower"),
        t_char1: s("y"),
        t_name: s("other"),
        t_xml: s("<b/>"),
        t_tsvector: s("'c'"),
        t_tsquery: s("'c' | 'd'"),
        t_jsonpath: s("$[*]"),
        t_json: Some(DbJson("[]".to_owned())),
        t_jsonb: Some(json!([1, "two"])),
        t_hstore: s("\"k\"=>NULL"),
        t_enum: s("PERSONAL"),
        t_composite: s("(,)"),
        t_bit: s("010"),
        t_varbit: s(""),
        t_bytea: Some(vec![]),
        t_bool: Some(false),
        t_uuid: Some(new_id()),
        ..full.clone()
    };
    let bare = PgTextsRecord {
        id: new_id(),
        t_varchar: None,
        t_char: None,
        t_text: None,
        t_citext: None,
        t_char1: None,
        t_name: None,
        t_xml: None,
        t_tsvector: None,
        t_tsquery: None,
        t_jsonpath: None,
        t_json: None,
        t_jsonb: None,
        t_hstore: None,
        t_enum: None,
        t_composite: None,
        t_bit: None,
        t_varbit: None,
        t_bytea: None,
        t_bool: None,
        t_uuid: None,
        ..full.clone()
    };
    [full, other, bare]
}

fn times() -> [PgTimesRecord; 3] {
    let full = PgTimesRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        t_date: NaiveDate::from_ymd_opt(2026, 12, 31),
        t_time: NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999),
        t_timetz: s("10:30:15+02"),
        t_timestamp: Some(at(2026, 12, 31, 123_456)),
        t_timestamp3: Some(at(2026, 12, 31, 123_000)),
        t_timestamptz: Some(at(2026, 12, 30, 1)),
        t_interval: s("1 day 02:03:04"),
        t_tstzrange: s("[\"2026-12-31 10:00:00+00\",\"2027-01-01 00:00:00+00\")"),
        t_daterange: s("[2026-12-01,2026-12-31)"),
    };
    let other = PgTimesRecord {
        t_date: NaiveDate::from_ymd_opt(1970, 1, 1),
        t_time: NaiveTime::from_hms_opt(0, 0, 0),
        t_timetz: s("00:00:00-05:30"),
        t_timestamp: Some(at(1970, 1, 2, 0)),
        t_timestamp3: Some(at(1999, 12, 31, 999_000)),
        t_timestamptz: Some(at(2038, 1, 19, 0)),
        t_interval: s("3 mons 4 days"),
        t_tstzrange: s("empty"),
        t_daterange: s("(,)"),
        ..full.clone()
    };
    let bare = PgTimesRecord {
        id: new_id(),
        t_date: None,
        t_time: None,
        t_timetz: None,
        t_timestamp: None,
        t_timestamp3: None,
        t_timestamptz: None,
        t_interval: None,
        t_tstzrange: None,
        t_daterange: None,
        ..full.clone()
    };
    [full, other, bare]
}

fn places() -> [PgPlacesRecord; 3] {
    let full = PgPlacesRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        p_inet: s("192.168.0.1/24"),
        p_cidr: s("10.0.0.0/8"),
        p_macaddr: s("08:00:2b:01:02:03"),
        p_macaddr8: s("08:00:2b:01:02:03:04:05"),
        p_point: s("(1,2)"),
        p_line: s("{1,-1,0}"),
        p_lseg: s("[(0,0),(1,1)]"),
        p_box: s("(1,1),(0,0)"),
        p_path: s("((0,0),(1,1),(2,0))"),
        p_polygon: s("((0,0),(1,0),(1,1))"),
        p_circle: s("<(0,0),1>"),
        p_pg_lsn: s("16/B374D848"),
        p_txid: s("10:20:10,14,15"),
        p_regclass: s("pg_class"),
        p_int4range: s("[1,10)"),
        p_int4multirange: s("{[1,3),[5,7)}"),
    };
    let other = PgPlacesRecord {
        // PostgreSQL's cast to text writes an inet's mask in full: `::1` reads as `::1/128`.
        p_inet: s("::1/128"),
        p_cidr: s("2001:db8::/32"),
        p_macaddr: s("ff:ff:ff:ff:ff:ff"),
        p_macaddr8: s("00:00:00:00:00:00:00:00"),
        p_point: s("(-1.5,0)"),
        p_line: s("{0,1,-2}"),
        p_lseg: s("[(1,2),(3,4)]"),
        p_box: s("(2,2),(-1,-1)"),
        p_path: s("[(0,0),(3,4)]"),
        p_polygon: s("((0,0),(0,2),(2,2),(2,0))"),
        p_circle: s("<(1,1),0.5>"),
        p_pg_lsn: s("0/0"),
        p_txid: s("1:1:"),
        p_regclass: s("pg_type"),
        p_int4range: s("empty"),
        p_int4multirange: s("{}"),
        ..full.clone()
    };
    let bare = PgPlacesRecord {
        id: new_id(),
        p_inet: None,
        p_cidr: None,
        p_macaddr: None,
        p_macaddr8: None,
        p_point: None,
        p_line: None,
        p_lseg: None,
        p_box: None,
        p_path: None,
        p_polygon: None,
        p_circle: None,
        p_pg_lsn: None,
        p_txid: None,
        p_regclass: None,
        p_int4range: None,
        p_int4multirange: None,
        ..full.clone()
    };
    [full, other, bare]
}

fn arrays() -> [PgArraysRecord; 3] {
    let full = PgArraysRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        a_int: s("{1,2,3}"),
        a_text: s("{a,\"b c\",NULL}"),
        a_enum: s("{PERSONAL,BUSINESS}"),
        a_int_2d: s("{{1,2},{3,4}}"),
        a_uuid: s("{0f9a2b4c-1d2e-4f30-8a1b-2c3d4e5f6a7b}"),
        a_numeric: s("{1.50,2.25}"),
        a_varchar: s("{ab,cd}"),
        a_tags: s("{x,y}"),
    };
    let other = PgArraysRecord {
        a_int: s("{}"),
        a_text: s("{\"\"}"),
        a_enum: s("{}"),
        a_int_2d: s("{{5}}"),
        a_uuid: s("{}"),
        a_numeric: s("{NULL}"),
        a_varchar: s("{\"a,b\"}"),
        a_tags: s("{}"),
        ..full.clone()
    };
    let bare = PgArraysRecord {
        id: new_id(),
        a_int: None,
        a_text: None,
        a_enum: None,
        a_int_2d: None,
        a_uuid: None,
        a_numeric: None,
        a_varchar: None,
        a_tags: None,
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
        self_2: s("Self"),
        crate_: s("crate"),
        super_: s("super"),
        r#final: s("final"),
        r#try: s("try"),
        _2fa: s("2fa"),
        name_2: s("Name"),
        name: s("name"),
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
        self_2: s("3"),
        crate_: s("4"),
        super_: s("5"),
        r#final: s("6"),
        r#try: s("7"),
        _2fa: s("8"),
        name_2: s("9"),
        name: s("10"),
        a_b_2: s("11"),
        a_b: s("12"),
        a_b_3: s("13"),
        na_ve: s("14"),
        column: s("15"),
        column_2: s("16"),
        column_3: s("17"),
        odd_columns_column: s("18"),
        table_column: s("19"),
        star_column: s("20"),
        say_hi: s("21"),
        ..full.clone()
    };
    let bare = OddColumnsRecord {
        id: new_id(),
        r#type: None,
        self_: None,
        self_2: None,
        crate_: None,
        super_: None,
        r#final: None,
        r#try: None,
        _2fa: None,
        name_2: None,
        name: None,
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
    let database = start(Dialect::Postgres).await;
    let provider = ConnectionProvider::from_config(&database.config).unwrap();
    let mut db = provider.db();
    let dialect = Dialect::Postgres;

    // Every type, written and read back through the ready-made methods.
    let [full, other, bare] = numbers();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other.clone(), full.clone()],
    )
    .await;
    let [full, other, bare] = texts();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other.clone(), full.clone()],
    )
    .await;
    let [full, other, bare] = times();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other.clone(), full.clone()],
    )
    .await;
    let [full, other, bare] = places();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other.clone(), full.clone()],
    )
    .await;
    let short = PgPlacesRecord {
        id: new_id(),
        p_inet: s("::1"),
        ..bare.clone()
    };
    PgPlacesRecord::insert(&mut db, std::slice::from_ref(&short))
        .await
        .unwrap();
    let read = PgPlacesRecord::find_by_id(&mut db, short.id.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(read.p_inet.as_deref(), Some("::1/128"));
    let [full, other, bare] = arrays();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other.clone(), full.clone()],
    )
    .await;

    // A column kept as text, NOT NULL; compared through DbCast, selected through DbAsText.
    let one = PgRequiredRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        kind: WalletKind("PERSONAL".to_owned()),
        amounts: "{1}".to_owned(),
        team: "red".to_owned(),
    };
    let two = PgRequiredRecord {
        id: new_id(),
        kind: WalletKind("BUSINESS".to_owned()),
        amounts: "{2,3}".to_owned(),
        team: "blue".to_owned(),
        ..one.clone()
    };
    round_trip(
        &mut db,
        dialect,
        &[one.clone(), two.clone()],
        &[two.clone(), one.clone()],
    )
    .await;
    let business = PgRequiredRecord::find_where(
        &mut db,
        pg_required::kind.eq(DbCast::new("BUSINESS".to_owned(), "wallet_kind")),
    )
    .await
    .unwrap();
    // After the round trip only the fresh copy of `two` is BUSINESS.
    assert_eq!(business.len(), 1);
    assert_eq!(business[0].kind, WalletKind("BUSINESS".to_owned()));
    let kinds: Vec<String> = db
        .load(
            pg_required::table
                .filter(pg_required::id.eq(one.id))
                .select(DbAsText(pg_required::kind)),
        )
        .await
        .unwrap();
    assert_eq!(kinds, ["PERSONAL"]);

    // Odd column and table names.
    let [full, other, bare] = odd_columns();
    round_trip(
        &mut db,
        dialect,
        &[full.clone(), bare.clone()],
        &[other.clone(), full.clone()],
    )
    .await;
    let (rows, changed) = notes!(TypeRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (rows, changed) = notes!(T2faRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (rows, changed) = notes!(OrderItemsRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (upper, changed) = notes!(Wallets2Record);
    round_trip(&mut db, dialect, &upper, &changed).await;
    let (lower, changed) = notes!(WalletsRecord);
    round_trip(&mut db, dialect, &lower, &changed).await;
    let (rows, changed) = notes!(DieselTableRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    let (rows, changed) = notes!(TableTableRecord);
    round_trip(&mut db, dialect, &rows, &changed).await;
    // `Wallets` and `wallets` are two tables.
    assert!(
        Wallets2Record::find_by_id(&mut db, lower[0].id.0)
            .await
            .unwrap()
            .is_none()
    );

    // Views, read like tables; a materialized view once refreshed.
    let live: Vec<LiveWalletsRecord> = db
        .load(
            live_wallets::table
                .filter(live_wallets::id.eq(lower[0].id))
                .select(LiveWalletsRecord::as_select()),
        )
        .await
        .unwrap();
    assert_eq!(live.len(), 1);
    assert_eq!(live[0].state.as_deref(), Some("ACTIVE"));
    db.execute(diesel::sql_query("REFRESH MATERIALIZED VIEW wallet_counts"))
        .await
        .unwrap();
    let counts: Vec<WalletCountsRecord> = db
        .load(wallet_counts::table.select(WalletCountsRecord::as_select()))
        .await
        .unwrap();
    assert_eq!(
        counts,
        [WalletCountsRecord {
            state: s("ACTIVE"),
            n: Some(4)
        }]
    );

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
    keys(&mut db).await;
    computed(&mut db, dialect).await;
    joins(&mut db).await;

    // Comments as doc comments.
    let code = common::generated(dialect);
    assert!(code.contains("/// A parent row"), "{dialect:?}");
    assert!(
        code.contains("/// Free text about the parent"),
        "{dialect:?}"
    );

    // A partitioned table and its partition, each a table.
    let n: i64 = db.get_result(measures::table.count()).await.unwrap();
    let m: i64 = db.get_result(measures_2026::table.count()).await.unwrap();
    assert_eq!((n, m), (0, 0));
}

/// Diesel's `find` looks a row up by the table's own primary key, one column or two.
async fn keys(db: &mut ekbatan::aio::AsyncDb<'_>) {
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
    db.execute(
        diesel::insert_into(no_pk::table)
            .values((no_pk::note.eq(s("loose")), no_pk::n.eq(Some(3)))),
    )
    .await
    .unwrap();
    let all: Vec<NoPkRecord> = db
        .load(no_pk::table.select(NoPkRecord::as_select()))
        .await
        .unwrap();
    assert_eq!(
        all,
        [NoPkRecord {
            note: s("loose"),
            n: Some(3)
        }]
    );
}

/// Columns the database fills: never written, read back as it filled them.
async fn computed(db: &mut ekbatan::aio::AsyncDb<'_>, dialect: Dialect) {
    let row = |qty: i32, seq: i64, given: i64| ComputedRecord {
        id: new_id(),
        version: 1,
        state: "ACTIVE".to_owned(),
        qty,
        doubled: Some(-1),
        seq,
        given,
    };
    let (one, two) = (row(2, -1, 10), row(3, -1, 20));
    assert_eq!(
        ComputedRecord::insert(db, &[one.clone(), two.clone()])
            .await
            .unwrap(),
        2
    );
    let read = ComputedRecord::find_by_id(db, one.id.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((read.doubled, read.seq, read.given), (Some(4), 1, 10));
    let changed = ComputedRecord {
        qty: 5,
        given: 11,
        ..read.clone()
    };
    ComputedRecord::update(db, &changed, one.id.0, 1)
        .await
        .unwrap();
    let read = ComputedRecord::find_by_id(db, one.id.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        (read.qty, read.doubled, read.seq, read.given),
        (5, Some(10), 1, 11)
    );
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
    ComputedRecord::update_all(db, &both).await.unwrap();
    let read = ComputedRecord::find_by_id(db, two.id.0)
        .await
        .unwrap()
        .unwrap();
    assert_eq!((read.qty, read.doubled, read.seq), (7, Some(14), 2));
    if dialect == Dialect::Postgres {
        let fresh = row(8, -1, 30);
        let returned = ComputedRecord::insert_returning(db, std::slice::from_ref(&fresh))
            .await
            .unwrap();
        assert_eq!((returned[0].doubled, returned[0].seq), (Some(16), 3));
    }
}

/// `joinable!` lets Diesel join a child to its parent on its foreign key.
async fn joins(db: &mut ekbatan::aio::AsyncDb<'_>) {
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
    assert_eq!(pairs[0].1.note.as_deref(), Some("mother"));
    common::joins_are_diesel_s(Dialect::Postgres);
}
