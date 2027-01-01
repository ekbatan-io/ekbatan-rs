//! Java's `InstantConverterTest`, `UuidStringConverterTest` and `UuidBinaryConverterTest`
//! (ekbatan-core's `persistence/jooq/converter`), ported case by case.
//!
//! Java's converters turn a jOOQ value in memory. In Rust the generated record does their work
//! on the column's own value: an instant on a zone-less `TIMESTAMP` or `DATETIME` (Java's
//! `InstantConverter`, schemagen's built-in `Kind::Instant`) is the column's `NaiveDateTime`
//! taken as UTC, and a UUID kept as text (Java's `UuidStringConverter`) is a `DbUuid`. Those turn
//! only what a database sends, so each case goes through the generated `ItemsRecord` on a real
//! database: PostgreSQL, MySQL, MariaDB and SQLite. Java's `null` cases are the nullable columns
//! `due_at` and `parent_id`. Java's binary UUID converter is MySQL's, so its cases run on MySQL
//! and MariaDB, on a `BINARY(16)` column read and written as a `DbUuid`. Java's `fromType()` and
//! `toType()` cases have no counterpart: the compiler checks a column's type.

use chrono::{DateTime, NaiveDate, TimeZone, Utc};
use diesel::prelude::*;
use diesel::sql_types::Text;
use ekbatan::serde_json::json;
use ekbatan::{ConnectionProvider, DbUuid, Dialect, TableRecord};
use rust_decimal::Decimal;
use schemagen_roundtrip::schema::ItemsRecord;
use schemagen_roundtrip::{Label, Money, Sku};
use uuid::Uuid;

mod common;

use common::start;

diesel::table! {
    use diesel::sql_types::*;
    use ekbatan::DbUuidSql;
    binary_ids (n) {
        n -> Integer,
        uid -> Nullable<DbUuidSql>,
    }
}

const WELL_KNOWN: &str = "550e8400-e29b-41d4-a716-446655440000";

#[derive(QueryableByName)]
struct Word {
    #[diesel(sql_type = Text)]
    value: String,
}

async fn word(provider: &ConnectionProvider, sql: &str) -> String {
    provider
        .db()
        .get_result::<Word, _>(diesel::sql_query(sql.to_owned()))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"))
        .value
}

async fn run_sql(provider: &ConnectionProvider, sql: &str) {
    provider
        .db()
        .execute(diesel::sql_query(sql.to_owned()))
        .await
        .unwrap_or_else(|e| panic!("{sql}: {e}"));
}

fn utc(year: i32, month: u32, day: u32, hour: u32, minute: u32, second: u32) -> DateTime<Utc> {
    Utc.with_ymd_and_hms(year, month, day, hour, minute, second)
        .unwrap()
}

/// A record with only what it must have: `due_at` and `parent_id` NULL.
fn record(id: Uuid, created_at: DateTime<Utc>) -> ItemsRecord {
    ItemsRecord {
        id: DbUuid(id),
        version: 1,
        state: "ACTIVE".to_owned(),
        sku: Sku::new("TEA-42").unwrap(),
        title: "Tea".to_owned(),
        note: None,
        label: Label("plain".to_owned()),
        price: Money(Decimal::new(15_000, 4)),
        created_at,
        due_at: None,
        local_at: NaiveDate::from_ymd_opt(2025, 1, 1)
            .unwrap()
            .and_hms_opt(0, 0, 0)
            .unwrap(),
        payload: json!({}),
        details: None,
        parent_id: None,
    }
}

/// A row written by SQL of the test's own, as another program writes it: the id and the time
/// in the database's own text, `due_at` and `parent_id` left NULL.
async fn insert_by_sql(provider: &ConnectionProvider, id: &str, created_at: &str) {
    run_sql(
        provider,
        &format!(
            "INSERT INTO items (id, version, state, sku, title, label, price, created_at, \
             local_at, payload) VALUES ('{id}', 1, 'ACTIVE', 'TEA-42', 'Tea', 'plain', '1.5000', \
             '{created_at}', '{created_at}', '{{}}')"
        ),
    )
    .await;
}

async fn read(provider: &ConnectionProvider, id: Uuid) -> ItemsRecord {
    ItemsRecord::find_by_id(&mut provider.db(), id)
        .await
        .unwrap()
        .expect("the row")
}

async fn write(provider: &ConnectionProvider, record: &ItemsRecord) {
    let written = ItemsRecord::insert(&mut provider.db(), std::slice::from_ref(record))
        .await
        .unwrap();
    assert_eq!(written, 1);
}

/// A column of a row as the database shows it in text: a time to the second, a UUID
/// hyphenated, `NULL` for NULL.
async fn stored(provider: &ConnectionProvider, dialect: Dialect, column: &str, id: Uuid) -> String {
    let shown = match (dialect, column) {
        (_, "due_at" | "parent_id") => {
            format!("CASE WHEN {column} IS NULL THEN 'NULL' ELSE 'a value' END")
        }
        (Dialect::Postgres, "created_at") => "to_char(created_at, 'YYYY-MM-DD HH24:MI:SS')".into(),
        (Dialect::MySql | Dialect::MariaDb, "created_at") => {
            "DATE_FORMAT(created_at, '%Y-%m-%d %H:%i:%s')".into()
        }
        (Dialect::Postgres, "id") => "id::text".into(),
        _ => column.to_owned(),
    };
    word(
        provider,
        &format!("SELECT {shown} AS value FROM items WHERE id = '{id}'"),
    )
    .await
}

// ---------------------------------------------------------------- InstantConverterTest

async fn from_converts_local_date_time_to_instant_in_utc(provider: &ConnectionProvider) {
    let id = Uuid::new_v4();
    insert_by_sql(provider, &id.to_string(), "2025-06-15 10:30:00").await;
    assert_eq!(
        read(provider, id).await.created_at,
        utc(2025, 6, 15, 10, 30, 0)
    );
}

async fn instant_from_returns_null_for_null(provider: &ConnectionProvider) {
    let id = Uuid::new_v4();
    insert_by_sql(provider, &id.to_string(), "2025-06-15 10:30:00").await;
    assert_eq!(read(provider, id).await.due_at, None);
}

async fn to_converts_instant_to_local_date_time_in_utc(
    provider: &ConnectionProvider,
    dialect: Dialect,
) {
    let id = Uuid::new_v4();
    write(provider, &record(id, utc(2025, 6, 15, 10, 30, 0))).await;
    assert_eq!(
        stored(provider, dialect, "created_at", id).await,
        "2025-06-15 10:30:00"
    );
}

async fn instant_to_returns_null_for_null(provider: &ConnectionProvider, dialect: Dialect) {
    let id = Uuid::new_v4();
    write(provider, &record(id, utc(2025, 6, 15, 10, 30, 0))).await;
    assert_eq!(stored(provider, dialect, "due_at", id).await, "NULL");
}

async fn instant_round_trip_preserves_value(provider: &ConnectionProvider) {
    let id = Uuid::new_v4();
    let instant = utc(2025, 1, 1, 12, 0, 0);
    write(provider, &record(id, instant)).await;
    assert_eq!(read(provider, id).await.created_at, instant);
}

async fn round_trip_preserves_value_with_seconds(provider: &ConnectionProvider) {
    let id = Uuid::new_v4();
    let instant = utc(2025, 12, 31, 23, 59, 59);
    write(provider, &record(id, instant)).await;
    assert_eq!(read(provider, id).await.created_at, instant);
}

// ---------------------------------------------------------------- UuidStringConverterTest

async fn from_converts_string_to_uuid(provider: &ConnectionProvider) {
    insert_by_sql(provider, WELL_KNOWN, "2025-06-15 10:30:00").await;
    let id = Uuid::parse_str(WELL_KNOWN).unwrap();
    assert_eq!(read(provider, id).await.id, DbUuid(id));
}

async fn uuid_from_returns_null_for_null(provider: &ConnectionProvider) {
    let id = Uuid::new_v4();
    insert_by_sql(provider, &id.to_string(), "2025-06-15 10:30:00").await;
    assert_eq!(read(provider, id).await.parent_id, None);
}

async fn to_converts_uuid_to_string(provider: &ConnectionProvider, dialect: Dialect) {
    // A row of its own: the well-known id is the reading case's.
    let id = Uuid::parse_str("6ba7b810-9dad-11d1-80b4-00c04fd430c8").unwrap();
    write(provider, &record(id, utc(2025, 6, 15, 10, 30, 0))).await;
    assert_eq!(
        stored(provider, dialect, "id", id).await,
        "6ba7b810-9dad-11d1-80b4-00c04fd430c8"
    );
}

async fn uuid_to_returns_null_for_null(provider: &ConnectionProvider, dialect: Dialect) {
    let id = Uuid::new_v4();
    write(provider, &record(id, utc(2025, 6, 15, 10, 30, 0))).await;
    assert_eq!(stored(provider, dialect, "parent_id", id).await, "NULL");
}

async fn uuid_round_trip_preserves_value(provider: &ConnectionProvider) {
    let id = Uuid::new_v4();
    let mut written = record(id, utc(2025, 6, 15, 10, 30, 0));
    written.parent_id = Some(DbUuid(Uuid::new_v4()));
    write(provider, &written).await;
    let back = read(provider, id).await;
    assert_eq!((back.id, back.parent_id), (written.id, written.parent_id));
}

// ---------------------------------------------------------------- UuidBinaryConverterTest

async fn binary_uid(
    provider: &ConnectionProvider,
    n: i32,
) -> Result<Option<DbUuid>, ekbatan::Error> {
    provider
        .db()
        .get_result::<Option<DbUuid>, _>(
            binary_ids::table
                .filter(binary_ids::n.eq(n))
                .select(binary_ids::uid),
        )
        .await
}

async fn write_binary(
    provider: &ConnectionProvider,
    n: i32,
    uid: Option<DbUuid>,
) -> Result<usize, ekbatan::Error> {
    provider
        .db()
        .execute(
            diesel::insert_into(binary_ids::table)
                .values((binary_ids::n.eq(n), binary_ids::uid.eq(uid))),
        )
        .await
}

async fn from_converts_bytes_to_uuid(provider: &ConnectionProvider) {
    run_sql(
        provider,
        &format!(
            "INSERT INTO binary_ids VALUES (1, UNHEX('{}'))",
            WELL_KNOWN.replace('-', "")
        ),
    )
    .await;
    // Differs: the 16 bytes are refused, where Java reads the UUID.
    let refused = binary_uid(provider, 1).await.unwrap_err();
    assert_eq!(
        refused.to_string(),
        "database error: Error deserializing field 'uid'"
    );
    assert!(
        format!("{refused:?}").contains("failed to parse a UUID"),
        "{refused:?}"
    );
}

async fn binary_from_returns_null_for_null(provider: &ConnectionProvider) {
    run_sql(provider, "INSERT INTO binary_ids VALUES (2, NULL)").await;
    assert_eq!(binary_uid(provider, 2).await.unwrap(), None);
}

/// `DbUuid` writes a UUID as its 36 characters of text (docs/reference/multi-database.md:
/// "`BINARY(16)` is not supported for writing"), which a `BINARY(16)` refuses.
fn assert_too_long(written: Result<usize, ekbatan::Error>) {
    let refused = written.unwrap_err().to_string();
    assert!(
        refused.contains("Data too long for column 'uid' at row 1"),
        "{refused}"
    );
}

/// Differs: Java writes 16 bytes; Rust writes the text, refused.
async fn to_converts_uuid_to_16_bytes(provider: &ConnectionProvider) {
    assert_too_long(write_binary(provider, 3, Some(DbUuid(Uuid::new_v4()))).await);
}

async fn binary_to_returns_null_for_null(provider: &ConnectionProvider) {
    write_binary(provider, 4, None).await.unwrap();
    assert_eq!(
        word(
            provider,
            "SELECT CASE WHEN uid IS NULL THEN 'NULL' ELSE 'a value' END AS value \
             FROM binary_ids WHERE n = 4"
        )
        .await,
        "NULL"
    );
}

/// Differs: the write is refused, so nothing comes back.
async fn binary_round_trip_preserves_value(provider: &ConnectionProvider) {
    assert_too_long(write_binary(provider, 5, Some(DbUuid(Uuid::new_v4()))).await);
}

/// Differs, as above, for the nil UUID.
async fn round_trip_preserves_well_known_uuid(provider: &ConnectionProvider) {
    assert_too_long(write_binary(provider, 6, Some(DbUuid(Uuid::nil()))).await);
}

async fn run(dialect: Dialect) {
    let say = |case: &str| println!("[{dialect:?}] {case}");
    let database = start(dialect).await;
    let provider = ConnectionProvider::from_config(&database.config).unwrap();
    let provider = &provider;

    say("InstantConverterTest.from_converts_local_date_time_to_instant_in_utc");
    from_converts_local_date_time_to_instant_in_utc(provider).await;
    say("InstantConverterTest.from_returns_null_for_null");
    instant_from_returns_null_for_null(provider).await;
    say("InstantConverterTest.to_converts_instant_to_local_date_time_in_utc");
    to_converts_instant_to_local_date_time_in_utc(provider, dialect).await;
    say("InstantConverterTest.to_returns_null_for_null");
    instant_to_returns_null_for_null(provider, dialect).await;
    say("InstantConverterTest.round_trip_preserves_value");
    instant_round_trip_preserves_value(provider).await;
    say("InstantConverterTest.round_trip_preserves_value_with_seconds");
    round_trip_preserves_value_with_seconds(provider).await;

    say("UuidStringConverterTest.from_converts_string_to_uuid");
    from_converts_string_to_uuid(provider).await;
    say("UuidStringConverterTest.from_returns_null_for_null");
    uuid_from_returns_null_for_null(provider).await;
    say("UuidStringConverterTest.to_converts_uuid_to_string");
    to_converts_uuid_to_string(provider, dialect).await;
    say("UuidStringConverterTest.to_returns_null_for_null");
    uuid_to_returns_null_for_null(provider, dialect).await;
    say("UuidStringConverterTest.round_trip_preserves_value");
    uuid_round_trip_preserves_value(provider).await;

    if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
        run_sql(
            provider,
            "CREATE TABLE binary_ids (n INT PRIMARY KEY, uid BINARY(16))",
        )
        .await;
        say("UuidBinaryConverterTest.from_converts_bytes_to_uuid");
        from_converts_bytes_to_uuid(provider).await;
        say("UuidBinaryConverterTest.from_returns_null_for_null");
        binary_from_returns_null_for_null(provider).await;
        say("UuidBinaryConverterTest.to_converts_uuid_to_16_bytes");
        to_converts_uuid_to_16_bytes(provider).await;
        say("UuidBinaryConverterTest.to_returns_null_for_null");
        binary_to_returns_null_for_null(provider).await;
        say("UuidBinaryConverterTest.round_trip_preserves_value");
        binary_round_trip_preserves_value(provider).await;
        say("UuidBinaryConverterTest.round_trip_preserves_well_known_uuid");
        round_trip_preserves_well_known_uuid(provider).await;
    }
    provider.close().await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}
