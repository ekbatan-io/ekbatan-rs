//! MySQL's and MariaDB's awkward schemas through the code schemagen generated from each.

mod common;

/// A spatial value as MySQL and MariaDB keep it: the SRID, then the well-known binary.
fn spatial(wkb: Vec<u8>) -> Vec<u8> {
    let mut value = 0u32.to_le_bytes().to_vec();
    value.extend(wkb);
    value
}

fn wkb(kind: u32, body: &[u8]) -> Vec<u8> {
    let mut value = vec![1u8];
    value.extend(kind.to_le_bytes());
    value.extend(body);
    value
}

fn coordinates(points: &[(f64, f64)]) -> Vec<u8> {
    let mut body = (points.len() as u32).to_le_bytes().to_vec();
    for (x, y) in points {
        body.extend(x.to_le_bytes());
        body.extend(y.to_le_bytes());
    }
    body
}

fn point(x: f64, y: f64) -> Vec<u8> {
    let mut body = x.to_le_bytes().to_vec();
    body.extend(y.to_le_bytes());
    wkb(1, &body)
}

fn linestring(points: &[(f64, f64)]) -> Vec<u8> {
    wkb(2, &coordinates(points))
}

fn polygon(ring: &[(f64, f64)]) -> Vec<u8> {
    let mut body = 1u32.to_le_bytes().to_vec();
    body.extend(coordinates(ring));
    wkb(3, &body)
}

fn collection(kind: u32, parts: &[Vec<u8>]) -> Vec<u8> {
    let mut body = (parts.len() as u32).to_le_bytes().to_vec();
    for part in parts {
        body.extend(part);
    }
    wkb(kind, &body)
}

macro_rules! mysql_like {
    ($module:ident) => {
        mod $module {
            use chrono::{NaiveDate, NaiveTime, TimeZone, Utc};
            use diesel::prelude::*;
            use ekbatan::serde_json::json;
            use ekbatan::{ConnectionProvider, DbUuid, Dialect, TableRecord};
            use rust_decimal::Decimal;
            use schemagen_completeness::$module::*;
            // A table named `table`: its record has the name of ekbatan's trait, imported above.
            use schemagen_completeness::$module::TableRecord as TableTableRecord;
            use uuid::Uuid;

            use super::common::{new_id, round_trip, start};
            use super::{collection, linestring, point, polygon, spatial};

            crate::rows!(
                MyNumbersRecord,
                MyTextsRecord,
                MyTimesRecord,
                MySpatialRecord,
                OddColumnsRecord,
                TypeRecord,
                T2faRecord,
                OrderItemsRecord,
                Wallets2Record,
                WalletsRecord,
                DieselTableRecord,
                TableTableRecord,
                InvisibleRecord,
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

            fn numbers() -> [MyNumbersRecord; 3] {
                let full = MyNumbersRecord {
                    id: new_id(),
                    version: 1,
                    state: "ACTIVE".to_owned(),
                    n_tinyint: Some(-128),
                    n_tinyint_u: Some(255),
                    n_bool: Some(true),
                    n_smallint: Some(i16::MIN),
                    n_smallint_u: Some(65_535),
                    n_mediumint: Some(-8_388_608),
                    n_mediumint_u: Some(16_777_215),
                    n_int: Some(i32::MIN),
                    n_int_u: Some(4_294_967_295),
                    n_zerofill: Some(42),
                    n_bigint: Some(i64::MIN),
                    n_bigint_u: Some(decimal("18446744073709551615")),
                    n_decimal: Some(decimal("1234567890.0123456789")),
                    n_float: Some(1.5),
                    n_double: Some(2.25),
                    n_bit1: Some(true),
                    n_bit: Some(vec![0x02, 0xff]),
                    n_year: Some(2026),
                };
                let other = MyNumbersRecord {
                    n_tinyint: Some(127),
                    n_tinyint_u: Some(0),
                    n_bool: Some(false),
                    n_smallint: Some(i16::MAX),
                    n_smallint_u: Some(0),
                    n_mediumint: Some(8_388_607),
                    n_mediumint_u: Some(0),
                    n_int: Some(i32::MAX),
                    n_int_u: Some(0),
                    n_zerofill: Some(7),
                    n_bigint: Some(i64::MAX),
                    n_bigint_u: Some(decimal("0")),
                    n_decimal: Some(decimal("-0.0000000001")),
                    n_float: Some(-0.5),
                    n_double: Some(1e300),
                    n_bit1: Some(false),
                    n_bit: Some(vec![0x00, 0x01]),
                    n_year: Some(1901),
                    ..full.clone()
                };
                let bare = MyNumbersRecord {
                    id: new_id(),
                    n_tinyint: None,
                    n_tinyint_u: None,
                    n_bool: None,
                    n_smallint: None,
                    n_smallint_u: None,
                    n_mediumint: None,
                    n_mediumint_u: None,
                    n_int: None,
                    n_int_u: None,
                    n_zerofill: None,
                    n_bigint: None,
                    n_bigint_u: None,
                    n_decimal: None,
                    n_float: None,
                    n_double: None,
                    n_bit1: None,
                    n_bit: None,
                    n_year: None,
                    ..full.clone()
                };
                [full, other, bare]
            }

            fn texts() -> [MyTextsRecord; 3] {
                let full = MyTextsRecord {
                    id: new_id(),
                    version: 1,
                    state: "ACTIVE".to_owned(),
                    t_char: s("ab"),
                    t_varchar: s("hello"),
                    t_tinytext: s("tiny"),
                    t_text: s("it's \"quoted\" \\ back"),
                    t_mediumtext: s("medium"),
                    t_longtext: s("long"),
                    t_enum: s("b"),
                    t_set: s("a,c"),
                    t_binary: Some(vec![1, 2, 3, 4]),
                    t_varbinary: Some(vec![0, 255]),
                    t_tinyblob: Some(vec![1]),
                    t_blob: Some(vec![2, 3]),
                    t_mediumblob: Some(vec![4]),
                    t_longblob: Some(vec![5, 6, 7]),
                    t_json: Some(json!({ "a": 1 })),
                };
                let other = MyTextsRecord {
                    t_char: s("abcde"),
                    t_varchar: s(""),
                    t_tinytext: s(""),
                    t_text: s("x"),
                    t_mediumtext: s("y"),
                    t_longtext: s("z"),
                    t_enum: s("a"),
                    t_set: s(""),
                    t_binary: Some(vec![0, 0, 0, 0]),
                    t_varbinary: Some(vec![]),
                    t_tinyblob: Some(vec![]),
                    t_blob: Some(vec![0]),
                    t_mediumblob: Some(vec![255]),
                    t_longblob: Some(vec![]),
                    t_json: Some(json!([])),
                    ..full.clone()
                };
                let bare = MyTextsRecord {
                    id: new_id(),
                    t_char: None,
                    t_varchar: None,
                    t_tinytext: None,
                    t_text: None,
                    t_mediumtext: None,
                    t_longtext: None,
                    t_enum: None,
                    t_set: None,
                    t_binary: None,
                    t_varbinary: None,
                    t_tinyblob: None,
                    t_blob: None,
                    t_mediumblob: None,
                    t_longblob: None,
                    t_json: None,
                    ..full.clone()
                };
                [full, other, bare]
            }

            fn times() -> [MyTimesRecord; 3] {
                let full = MyTimesRecord {
                    id: new_id(),
                    version: 1,
                    state: "ACTIVE".to_owned(),
                    t_date: NaiveDate::from_ymd_opt(2026, 12, 31),
                    t_time: NaiveTime::from_hms_micro_opt(23, 59, 59, 999_999),
                    t_datetime: Some(at(2026, 12, 31, 123_456)),
                    t_timestamp: Some(at(2026, 12, 30, 1)),
                };
                let other = MyTimesRecord {
                    t_date: NaiveDate::from_ymd_opt(1000, 1, 1),
                    t_time: NaiveTime::from_hms_opt(0, 0, 0),
                    t_datetime: Some(at(1000, 1, 1, 0)),
                    t_timestamp: Some(at(2038, 1, 18, 999_999)),
                    ..full.clone()
                };
                let bare = MyTimesRecord {
                    id: new_id(),
                    t_date: None,
                    t_time: None,
                    t_datetime: None,
                    t_timestamp: None,
                    ..full.clone()
                };
                [full, other, bare]
            }

            fn places() -> [MySpatialRecord; 3] {
                let full = MySpatialRecord {
                    id: new_id(),
                    version: 1,
                    state: "ACTIVE".to_owned(),
                    g_geometry: Some(spatial(point(1.0, 2.0))),
                    g_point: Some(spatial(point(-1.5, 0.25))),
                    g_linestring: Some(spatial(linestring(&[(0.0, 0.0), (1.0, 1.0)]))),
                    g_polygon: Some(spatial(polygon(&[
                        (0.0, 0.0),
                        (1.0, 0.0),
                        (1.0, 1.0),
                        (0.0, 0.0),
                    ]))),
                    g_multipoint: Some(spatial(collection(4, &[point(1.0, 1.0), point(2.0, 2.0)]))),
                    g_collection: Some(spatial(collection(7, &[point(3.0, 4.0)]))),
                };
                let other = MySpatialRecord {
                    g_geometry: Some(spatial(linestring(&[(5.0, 5.0), (6.0, 7.0)]))),
                    g_point: Some(spatial(point(0.0, 0.0))),
                    g_linestring: Some(spatial(linestring(&[(1.0, 2.0), (3.0, 4.0), (5.0, 6.0)]))),
                    g_polygon: Some(spatial(polygon(&[
                        (0.0, 0.0),
                        (0.0, 2.0),
                        (2.0, 2.0),
                        (2.0, 0.0),
                        (0.0, 0.0),
                    ]))),
                    g_multipoint: Some(spatial(collection(4, &[point(9.0, 9.0)]))),
                    g_collection: Some(spatial(collection(7, &[]))),
                    ..full.clone()
                };
                let bare = MySpatialRecord {
                    id: new_id(),
                    g_geometry: None,
                    g_point: None,
                    g_linestring: None,
                    g_polygon: None,
                    g_multipoint: None,
                    g_collection: None,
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
                    column_2: s("_"),
                    odd_columns_column: s("odd_columns"),
                    table_column: s("table"),
                    star_column: s("star"),
                    tick_ed: s("tick`ed"),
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
                    odd_columns_column: s("14"),
                    table_column: s("15"),
                    star_column: s("16"),
                    tick_ed: s("17"),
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
                    odd_columns_column: None,
                    table_column: None,
                    star_column: None,
                    tick_ed: None,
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

            pub async fn every_type_name_and_shape_round_trips(dialect: Dialect) {
                let database = start(dialect).await;
                let provider = ConnectionProvider::from_config(&database.config).unwrap();
                let mut db = provider.db();

                // Every type, written and read back through the ready-made methods.
                let [full, other, bare] = numbers();
                round_trip(&mut db, dialect, &[full.clone(), bare.clone()], &[other, full]).await;
                let [full, other, bare] = texts();
                round_trip(&mut db, dialect, &[full.clone(), bare.clone()], &[other, full]).await;
                let [full, other, bare] = times();
                round_trip(&mut db, dialect, &[full.clone(), bare.clone()], &[other, full]).await;
                let [full, other, bare] = places();
                round_trip(&mut db, dialect, &[full.clone(), bare.clone()], &[other, full]).await;
                super::own_types(&mut db, dialect).await;

                // Odd column and table names.
                let [full, other, bare] = odd_columns();
                round_trip(&mut db, dialect, &[full.clone(), bare.clone()], &[other, full]).await;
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
                let (rows, changed) = notes!(InvisibleRecord);
                round_trip(&mut db, dialect, &rows, &changed).await;
                // `Wallets` and `wallets` are two tables.
                assert!(
                    Wallets2Record::find_by_id(&mut db, lower[0].id.0)
                        .await
                        .unwrap()
                        .is_none()
                );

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
                assert_eq!(live[0].state, "ACTIVE");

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
                    (seen.amount, seen.ref_id, super::AsJson::as_json(&seen.doc), seen.data),
                    (row.amount, row.ref_id, row.doc, row.data)
                );
                keys(&mut db).await;
                computed(&mut db, dialect).await;
                joins(&mut db, dialect).await;

                // Comments as doc comments.
                let code = super::common::generated(dialect);
                assert!(code.contains("/// A parent row"), "{dialect:?}");
                assert!(code.contains("/// Free text about the parent"), "{dialect:?}");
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
                    .get_result(pk_pair::table.find((1, 2)).select(PkPairRecord::as_select()))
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

            /// Generated columns: never written, read back as the database filled them; an
            /// AUTO_INCREMENT column takes the value given.
            async fn computed(db: &mut ekbatan::aio::AsyncDb<'_>, dialect: Dialect) {
                let row = |qty: i32, given: i64| ComputedRecord {
                    id: new_id(),
                    version: 1,
                    state: "ACTIVE".to_owned(),
                    qty,
                    doubled: Some(-1),
                    tripled: Some(-1),
                    given,
                };
                let (one, two) = (row(2, 10), row(3, 20));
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
                assert_eq!((read.doubled, read.tripled, read.given), (Some(4), Some(6), 10));
                let changed = ComputedRecord {
                    qty: 5,
                    given: 11,
                    ..read.clone()
                };
                ComputedRecord::update(db, &changed, one.id.0, 1).await.unwrap();
                let read = ComputedRecord::find_by_id(db, one.id.0)
                    .await
                    .unwrap()
                    .unwrap();
                assert_eq!((read.qty, read.doubled, read.tripled, read.given), (5, Some(10), Some(15), 11));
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
                assert_eq!((read.qty, read.doubled, read.tripled), (7, Some(14), Some(21)));
                if dialect == Dialect::MariaDb {
                    let fresh = row(8, 30);
                    let returned = ComputedRecord::insert_returning(db, std::slice::from_ref(&fresh))
                        .await
                        .unwrap();
                    assert_eq!((returned[0].doubled, returned[0].tripled), (Some(16), Some(24)));
                }
            }

            /// `joinable!` lets Diesel join a child to its parent on its foreign key.
            async fn joins(db: &mut ekbatan::aio::AsyncDb<'_>, dialect: Dialect) {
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
                super::common::joins_are_diesel_s(dialect);
            }
        }
    };
}

mysql_like!(mysql);
mysql_like!(mariadb);

mod mariadb_own {
    use ekbatan::DbUuid;
    use schemagen_completeness::mariadb::MaTypesRecord;
    use uuid::Uuid;

    use super::common::new_id;

    crate::rows!(MaTypesRecord);

    fn s(text: &str) -> Option<String> {
        Some(text.to_owned())
    }

    fn vector(values: [f32; 3]) -> Vec<u8> {
        values.iter().flat_map(|v| v.to_le_bytes()).collect()
    }

    pub fn rows() -> [MaTypesRecord; 3] {
        let full = MaTypesRecord {
            id: new_id(),
            version: 1,
            state: "ACTIVE".to_owned(),
            m_inet4: s("192.168.0.1"),
            m_inet6: s("2001:db8::1"),
            m_uuid: Some(DbUuid(Uuid::new_v4())),
            m_vector: Some(vector([1.0, 2.0, 3.0])),
        };
        let other = MaTypesRecord {
            m_inet4: s("0.0.0.0"),
            m_inet6: s("::"),
            m_uuid: Some(DbUuid(Uuid::new_v4())),
            m_vector: Some(vector([0.5, -1.0, 0.0])),
            ..full.clone()
        };
        let bare = MaTypesRecord {
            id: new_id(),
            m_inet4: None,
            m_inet6: None,
            m_uuid: None,
            m_vector: None,
            ..full.clone()
        };
        [full, other, bare]
    }
}

/// MariaDB's own types (INET4, INET6, UUID, VECTOR); MySQL has none of them.
async fn own_types(db: &mut ekbatan::aio::AsyncDb<'_>, dialect: ekbatan::Dialect) {
    if dialect == ekbatan::Dialect::MariaDb {
        let [full, other, bare] = mariadb_own::rows();
        common::round_trip(db, dialect, &[full.clone(), bare.clone()], &[other, full]).await;
    }
}

use ekbatan::Dialect;

/// A view's JSON column as JSON: MySQL's view keeps the JSON type; MariaDB's is its text, as
/// MariaDB marks a JSON column by a check on its table only.
trait AsJson {
    fn as_json(&self) -> Option<ekbatan::serde_json::Value>;
}

impl AsJson for Option<ekbatan::serde_json::Value> {
    fn as_json(&self) -> Option<ekbatan::serde_json::Value> {
        self.clone()
    }
}

impl AsJson for Option<String> {
    fn as_json(&self) -> Option<ekbatan::serde_json::Value> {
        self.as_ref()
            .map(|text| ekbatan::serde_json::from_str(text).expect("JSON"))
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    mysql::every_type_name_and_shape_round_trips(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    mariadb::every_type_name_and_shape_round_trips(Dialect::MariaDb).await;
}
