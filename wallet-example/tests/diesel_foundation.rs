//! The Diesel foundation (docs/DIESEL-REWRITE.md, step 2): a Diesel connection from
//! `ConnectionProvider`, and every column type the records use, on each database.

mod common;

use chrono::{NaiveDateTime, Timelike};
use common::{GLOBAL, start};
use diesel::prelude::*;
use diesel_async::RunQueryDsl;
use ekbatan::{ConnectionProvider, DbDecimal, DbUuid, Dialect};
use rust_decimal::Decimal;
use uuid::Uuid;

diesel::table! {
    use diesel::sql_types::*;
    use ekbatan::DbUuidSql;

    wallets (id) {
        id -> DbUuidSql,
        version -> BigInt,
        state -> Text,
        owner_id -> DbUuidSql,
        currency -> Text,
        balance -> Numeric,
        created_date -> Timestamp,
        updated_date -> Timestamp,
    }
}

#[derive(Clone, Debug, PartialEq, Queryable, Selectable)]
#[diesel(table_name = wallets)]
struct WalletRow {
    id: DbUuid,
    version: i64,
    state: String,
    owner_id: DbUuid,
    currency: String,
    balance: Decimal,
    created_date: NaiveDateTime,
    updated_date: NaiveDateTime,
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
    let cluster = start(dialect).await;
    cluster.migrate().await;
    let provider = ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap();
    let mut conn = provider.acquire().await.unwrap();
    let now = chrono::Utc::now().naive_utc();
    let now = now.with_nanosecond(now.nanosecond() / 1000 * 1000).unwrap();
    let row = WalletRow {
        id: DbUuid(Uuid::new_v4()),
        version: 7,
        state: "OPENED".to_owned(),
        owner_id: DbUuid(Uuid::new_v4()),
        currency: "EUR".to_owned(),
        balance: Decimal::new(123_456_789, 4),
        created_date: now,
        updated_date: now,
    };
    // As the generated per-table code will insert: DECIMAL bound as `DbDecimal`.
    diesel::insert_into(wallets::table)
        .values((
            wallets::id.eq(row.id),
            wallets::version.eq(row.version),
            wallets::state.eq(&row.state),
            wallets::owner_id.eq(row.owner_id),
            wallets::currency.eq(&row.currency),
            wallets::balance.eq(DbDecimal(row.balance)),
            wallets::created_date.eq(row.created_date),
            wallets::updated_date.eq(row.updated_date),
        ))
        .execute(conn.connection())
        .await
        .unwrap();
    let read: WalletRow = wallets::table
        .filter(wallets::id.eq(row.id))
        .select(WalletRow::as_select())
        .first(conn.connection())
        .await
        .unwrap();
    assert_eq!(read, row);

    // Each typed column in a condition: DECIMAL, UUID, text.
    let matched: Vec<DbUuid> = wallets::table
        .filter(wallets::balance.ge(Decimal::new(12_345, 0)))
        .filter(wallets::owner_id.eq(row.owner_id))
        .filter(wallets::currency.eq("EUR"))
        .select(wallets::id)
        .load(conn.connection())
        .await
        .unwrap();
    assert_eq!(matched, [row.id]);

    // BOOLEAN, which the event tables use.
    let yes: bool = diesel::select(diesel::dsl::sql::<diesel::sql_types::Bool>("1 = 1"))
        .get_result(conn.connection())
        .await
        .unwrap();
    assert!(yes);
    println!(
        "[{dialect:?}] Diesel connection from ConnectionProvider: UUID, DECIMAL(19,4) 12345.6789, \
         microsecond timestamp, text, bigint and BOOLEAN read back equal"
    );
}
