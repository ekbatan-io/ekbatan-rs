//! The Diesel executor and transactions (docs/DIESEL-REWRITE.md, step 3), on each database:
//! statements on a pool, commit, rollback, a transaction dropped unended, isolation, and one
//! query on every shard at once.

mod common;

use chrono::{NaiveDateTime, Timelike};
use common::{GLOBAL, MEXICO, start};
use diesel::prelude::*;
use ekbatan::aio::DieselDbs;
use ekbatan::{DbDecimal, DbUuid, Dialect, Error};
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

fn now() -> NaiveDateTime {
    let now = chrono::Utc::now().naive_utc();
    now.with_nanosecond(now.nanosecond() / 1000 * 1000).unwrap()
}

/// An INSERT of one wallet, as the generated per-table code will write it.
fn insert(
    id: DbUuid,
    owner: DbUuid,
    balance: Decimal,
) -> impl diesel_async::methods::ExecuteDsl<ekbatan::AnyConnection>
+ diesel_async::RunQueryDsl<ekbatan::AnyConnection>
+ Send {
    diesel::insert_into(wallets::table).values((
        wallets::id.eq(id),
        wallets::version.eq(1_i64),
        wallets::state.eq("OPENED"),
        wallets::owner_id.eq(owner),
        wallets::currency.eq("EUR"),
        wallets::balance.eq(DbDecimal(balance)),
        wallets::created_date.eq(now()),
        wallets::updated_date.eq(now()),
    ))
}

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    exercise(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    exercise(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    exercise(Dialect::MariaDb).await;
}

async fn exercise(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let databases = registry.as_async();
    let owner = DbUuid(Uuid::new_v4());
    let ids_of = |owner: DbUuid| {
        wallets::table
            .filter(wallets::owner_id.eq(owner))
            .select(wallets::id)
    };

    // Statements on a pool: each borrows a connection while it runs.
    let mut db = databases.diesel_primary(GLOBAL).unwrap();
    let pooled = DbUuid(Uuid::new_v4());
    assert_eq!(
        db.execute(insert(pooled, owner, Decimal::new(5, 0)))
            .await
            .unwrap(),
        1
    );
    assert_eq!(db.load::<DbUuid, _>(ids_of(owner)).await.unwrap(), [pooled]);
    let balance: Decimal = db
        .get_result(
            wallets::table
                .filter(wallets::id.eq(pooled))
                .select(wallets::balance),
        )
        .await
        .unwrap();
    assert_eq!(balance, Decimal::new(5, 0));
    let missing = db
        .get_optional::<DbUuid, _>(
            wallets::table
                .filter(wallets::id.eq(DbUuid(Uuid::new_v4())))
                .select(wallets::id),
        )
        .await
        .unwrap();
    assert_eq!(missing, None);
    say("pool: execute, load, get_result, get_optional (none) each on a borrowed connection");

    let manager = databases.transaction_manager(GLOBAL).unwrap();

    // Commit.
    let committed = DbUuid(Uuid::new_v4());
    manager
        .in_diesel_transaction(async |tx| {
            tx.db()
                .execute(insert(committed, owner, Decimal::new(10, 0)))
                .await?;
            Ok(())
        })
        .await
        .unwrap();
    let mut seen = databases
        .diesel_primary(GLOBAL)
        .unwrap()
        .load::<DbUuid, _>(ids_of(owner))
        .await
        .unwrap();
    seen.sort_by_key(|id| id.0);
    let mut expected = vec![pooled, committed];
    expected.sort_by_key(|id| id.0);
    assert_eq!(seen, expected);
    say("in_diesel_transaction: committed when the block returns Ok");

    // Rollback: the block fails, its insert is gone, its error comes back.
    let rolled_back = DbUuid(Uuid::new_v4());
    let failed = manager
        .in_diesel_transaction(async |tx| {
            tx.db()
                .execute(insert(rolled_back, owner, Decimal::new(20, 0)))
                .await?;
            Err::<(), _>(Error::Invalid("the block failed".to_owned()))
        })
        .await
        .unwrap_err();
    assert!(matches!(failed, Error::Invalid(_)), "{failed}");
    let exists = databases
        .diesel_primary(GLOBAL)
        .unwrap()
        .get_optional::<DbUuid, _>(
            wallets::table
                .filter(wallets::id.eq(rolled_back))
                .select(wallets::id),
        )
        .await
        .unwrap();
    assert_eq!(exists, None);
    say("in_diesel_transaction: rolled back when the block returns Err, with the block's error");

    // Isolation: an uncommitted insert is invisible to another connection.
    let mut tx = manager.begin_diesel().await.unwrap();
    let pending = DbUuid(Uuid::new_v4());
    tx.db()
        .execute(insert(pending, owner, Decimal::new(30, 0)))
        .await
        .unwrap();
    let from_outside = databases
        .diesel_primary(GLOBAL)
        .unwrap()
        .get_optional::<DbUuid, _>(
            wallets::table
                .filter(wallets::id.eq(pending))
                .select(wallets::id),
        )
        .await
        .unwrap();
    assert_eq!(from_outside, None);
    let from_inside = tx
        .db()
        .get_optional::<DbUuid, _>(
            wallets::table
                .filter(wallets::id.eq(pending))
                .select(wallets::id),
        )
        .await
        .unwrap();
    assert_eq!(from_inside, Some(pending));
    say("isolation: an uncommitted insert is seen inside its transaction only");

    // Dropped without commit or rollback: nothing stays, and the pool keeps working.
    drop(tx);
    let after_drop = databases
        .diesel_primary(GLOBAL)
        .unwrap()
        .get_optional::<DbUuid, _>(
            wallets::table
                .filter(wallets::id.eq(pending))
                .select(wallets::id),
        )
        .await
        .unwrap();
    assert_eq!(after_drop, None);
    for _ in 0..3 {
        let mut tx = manager.begin_diesel().await.unwrap();
        assert_eq!(
            tx.db()
                .load::<DbUuid, _>(ids_of(owner))
                .await
                .unwrap()
                .len(),
            2
        );
        tx.commit().await.unwrap();
    }
    say("a transaction dropped unended leaves nothing, and later transactions start clean");

    // Every shard at once.
    let mexican = DbUuid(Uuid::new_v4());
    databases
        .diesel_primary(MEXICO)
        .unwrap()
        .execute(insert(mexican, owner, Decimal::new(40, 0)))
        .await
        .unwrap();
    let all: Vec<DbUuid> = databases
        .diesel_primaries()
        .load(ids_of(owner))
        .await
        .unwrap();
    assert_eq!(all.len(), 3);
    assert!(all.contains(&mexican));
    let counts: Vec<i64> = DieselDbs(vec![
        databases.diesel_primary(GLOBAL).unwrap(),
        databases.diesel_primary(MEXICO).unwrap(),
    ])
    .get_results(wallets::table.filter(wallets::owner_id.eq(owner)).count())
    .await
    .unwrap();
    assert_eq!(counts, [2, 1]);
    say("every shard at once: load gathers 3 rows from two shards; counts per shard [2, 1]");
}
