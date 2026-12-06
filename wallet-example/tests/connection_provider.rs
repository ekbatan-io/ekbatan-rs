//! The connection structs on PostgreSQL, logged in with a real password: `DataSourceConfig`,
//! `ConnectionProvider`, `Connection`, `AsyncTransaction`, `AsyncTransactionManager`.

use std::collections::BTreeSet;
use std::time::Duration;

use diesel::prelude::*;
use diesel::sql_types::{Bool, Integer};
use ekbatan::aio::AsyncTransactionManager;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, ShardIdentifier};
use sqlx::Connection as _;
use sqlx::postgres::PgConnection;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;

const PASSWORD: &str = "Wallet-Secret-77";

diesel::table! {
    notes (id) {
        id -> Integer,
    }
}

fn pid() -> diesel::dsl::select<diesel::expression::SqlLiteral<Integer>> {
    diesel::select(diesel::dsl::sql::<Integer>("pg_backend_pid()"))
}

fn advisory(function: &'static str) -> diesel::dsl::select<diesel::expression::SqlLiteral<Bool>> {
    diesel::select(diesel::dsl::sql::<Bool>(&format!("{function}(42)")))
}

/// The pids of every connection the pool hands out, taking them all at once.
async fn pids_in_pool(provider: &ConnectionProvider, pool_size: usize) -> BTreeSet<i32> {
    let mut held = Vec::new();
    let mut pids = BTreeSet::new();
    for _ in 0..pool_size {
        let mut connection = provider.acquire().await.unwrap();
        pids.insert(connection.db().get_result::<i32, _>(pid()).await.unwrap());
        held.push(connection);
    }
    pids
}

#[tokio::test(flavor = "multi_thread")]
async fn connection_structs_on_postgres() {
    let container = Postgres::default()
        .with_password(PASSWORD)
        .with_tag("17-alpine")
        .start()
        .await
        .expect("PostgreSQL starts");
    let port = container.get_host_port_ipv4(5432).await.unwrap();
    let mut setup = PgConnection::connect(&format!(
        "postgres://postgres:{PASSWORD}@127.0.0.1:{port}/postgres"
    ))
    .await
    .unwrap();
    sqlx::raw_sql("CREATE TABLE notes (id INT PRIMARY KEY)")
        .execute(&mut setup)
        .await
        .unwrap();

    // 1. The config logs in with the password, and nothing prints it.
    let config = DataSourceConfig {
        username: Some("postgres".to_owned()),
        password: Some(PASSWORD.to_owned()),
        connection_timeout: Some(Duration::from_secs(2)),
        ..DataSourceConfig::new(
            Dialect::Postgres,
            format!("postgres://127.0.0.1:{port}/postgres"),
            3,
        )
    };
    let provider = ConnectionProvider::from_config(&config).unwrap();
    let shown = format!("{config:?} {provider:?}");
    assert!(!shown.contains(PASSWORD), "{shown}");
    println!("1. the password is in neither: {shown}");

    // 2. Nothing is opened until the first use; a statement borrows a connection and returns it.
    assert_eq!(provider.size(), 0);
    let first_pid: i32 = provider.db().get_result(pid()).await.unwrap();
    println!(
        "2. before the first statement the pool had 0 connections; the statement ran on \
         {first_pid}, and now: {provider:?}"
    );

    // 3. A held Connection keeps a session lock; another connection can't take it.
    let mut held = provider.acquire().await.unwrap();
    let mut other = provider.acquire().await.unwrap();
    let taken: bool = held
        .db()
        .get_result(advisory("pg_try_advisory_lock"))
        .await
        .unwrap();
    let taken_elsewhere: bool = other
        .db()
        .get_result(advisory("pg_try_advisory_lock"))
        .await
        .unwrap();
    let released: bool = held
        .db()
        .get_result(advisory("pg_advisory_unlock"))
        .await
        .unwrap();
    assert!(taken && !taken_elsewhere && released);
    drop((held, other));
    println!(
        "3. lock on a held Connection: taken {taken}, by another connection {taken_elsewhere}, \
         released on the holder {released}; after dropping both: {provider:?}"
    );

    // 4. evict(): the connection is closed, never handed out again.
    let mut doomed = provider.acquire().await.unwrap();
    let doomed_pid: i32 = doomed.db().get_result(pid()).await.unwrap();
    doomed.evict();
    let handed_out = pids_in_pool(&provider, 3).await;
    assert!(!handed_out.contains(&doomed_pid));
    println!("4. evicted {doomed_pid}; the pool now hands out {handed_out:?}");

    // 5. A connection the server closed while it sat in the pool is not handed out: one unused
    //    for more than half a second is asked `SELECT 1` first, and a dead one is replaced.
    let idle_pid: i32 = provider.db().get_result(pid()).await.unwrap();
    let pids = pids_in_pool(&provider, 3).await;
    for pid in &pids {
        sqlx::query("SELECT pg_terminate_backend($1)")
            .bind(pid)
            .execute(&mut setup)
            .await
            .unwrap();
    }
    tokio::time::sleep(Duration::from_millis(700)).await;
    let after: i32 = provider.db().get_result(pid()).await.unwrap();
    assert!(!pids.contains(&after));
    println!(
        "5. the server closed the pooled connections {pids:?} (one had run on {idle_pid}); \
         the next statement ran on a new one, {after}"
    );

    // 6. Transactions: commit keeps, rollback drops, and a transaction dropped without either
    //    has its connection closed, so the database rolls it back.
    let manager = AsyncTransactionManager::new(ShardIdentifier::DEFAULT, provider.clone(), None);
    let note = |id: i32| diesel::insert_into(notes::table).values(notes::id.eq(id));

    let mut committed = manager.begin().await.unwrap();
    committed.db().execute(note(1)).await.unwrap();
    committed.commit().await.unwrap();

    let mut rolled_back = manager.begin().await.unwrap();
    rolled_back.db().execute(note(2)).await.unwrap();
    rolled_back.rollback().await.unwrap();

    let mut abandoned = manager.begin().await.unwrap();
    let abandoned_pid: i32 = abandoned.db().get_result(pid()).await.unwrap();
    abandoned.db().execute(note(3)).await.unwrap();
    drop(abandoned);

    let count: i64 = provider
        .db()
        .get_result(notes::table.count())
        .await
        .unwrap();
    let handed_out = pids_in_pool(&provider, 3).await;
    assert_eq!(count, 1);
    assert!(!handed_out.contains(&abandoned_pid));
    println!(
        "6. committed note 1, rolled back note 2, abandoned note 3 on {abandoned_pid}: \
         {count} note saved; {abandoned_pid} was closed, the pool hands out {handed_out:?}"
    );
}
