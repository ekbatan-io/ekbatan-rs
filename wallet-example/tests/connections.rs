//! How the app's pooled connections behave (`ConnectionProvider`): reused, lent per statement,
//! held by a transaction or a lock, and what goes wrong when work that needs its own connection
//! runs on the pool.

use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use diesel::sql_types::{BigInt, Bool, Integer, Nullable, Text};
use ekbatan::aio::AsyncTransactionManager;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error, ShardIdentifier};
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use tokio::task::JoinSet;

fn pid() -> diesel::dsl::select<diesel::expression::SqlLiteral<Integer>> {
    diesel::select(diesel::dsl::sql::<Integer>("pg_backend_pid()"))
}

fn flag(sql: &'static str) -> diesel::dsl::select<diesel::expression::SqlLiteral<Bool>> {
    diesel::select(diesel::dsl::sql::<Bool>(sql))
}

fn number(
    sql: &'static str,
) -> diesel::dsl::select<diesel::expression::SqlLiteral<Nullable<BigInt>>> {
    diesel::select(diesel::dsl::sql::<Nullable<BigInt>>(sql))
}

#[derive(diesel::QueryableByName)]
struct Pid {
    #[diesel(sql_type = Integer)]
    pid: i32,
}

#[derive(diesel::QueryableByName)]
struct LockTimeout {
    #[diesel(sql_type = Text)]
    lock_timeout: String,
}

fn show_lock_timeout() -> diesel::query_builder::SqlQuery {
    diesel::sql_query("SHOW lock_timeout")
}

#[tokio::test(flavor = "multi_thread")]
async fn postgres_connections() {
    let server = Postgres::default()
        .with_tag("17-alpine")
        .start()
        .await
        .expect("PostgreSQL starts");
    let port = server.get_host_port_ipv4(5432).await.unwrap();
    let pool = |size: u32| {
        let config = DataSourceConfig {
            username: Some("postgres".to_owned()),
            password: Some("postgres".to_owned()),
            pool_timeout: Some(Duration::from_secs(1)),
            ..DataSourceConfig::new(
                Dialect::Postgres,
                format!("postgres://127.0.0.1:{port}/postgres"),
                size,
            )
        };
        ConnectionProvider::from_config(&config).unwrap()
    };

    // 1. A statement borrows a connection only while it runs, so a few serve many.
    let provider = pool(3);
    let mut statements = JoinSet::new();
    for _ in 0..30 {
        let provider = provider.clone();
        statements.spawn(async move {
            let row: Pid = provider
                .db()
                .get_result(diesel::sql_query(
                    "SELECT pg_backend_pid() AS pid FROM pg_sleep(0.05)",
                ))
                .await
                .unwrap();
            row.pid
        });
    }
    let used: BTreeSet<i32> = statements.join_all().await.into_iter().collect();
    println!(
        "1. 30 statements at once on a pool of 3: all ran, on {} connections",
        used.len()
    );
    assert!(used.len() <= 3);

    // 2. A transaction holds one connection until it ends; the rest keep serving statements.
    let manager = AsyncTransactionManager::new(ShardIdentifier::DEFAULT, provider.clone(), None);
    let mut first = manager.begin().await.unwrap();
    let mut second = manager.begin().await.unwrap();
    let first_pid: i32 = first.db().get_result(pid()).await.unwrap();
    let second_pid: i32 = second.db().get_result(pid()).await.unwrap();
    let mut others = BTreeSet::new();
    for _ in 0..10 {
        others.insert(provider.db().get_result::<i32, _>(pid()).await.unwrap());
    }
    println!(
        "2. two open transactions hold connections {first_pid} and {second_pid}; \
         10 statements meanwhile ran on {others:?}"
    );
    assert!(!others.contains(&first_pid) && !others.contains(&second_pid));
    first.commit().await.unwrap();
    second.rollback().await.unwrap();

    // 3. When every connection is held, the next statement waits, then gives up.
    let small = pool(2);
    let small_manager = AsyncTransactionManager::new(ShardIdentifier::DEFAULT, small.clone(), None);
    let held = (
        small_manager.begin().await.unwrap(),
        small_manager.begin().await.unwrap(),
    );
    let started = Instant::now();
    let starved = small.db().get_result::<i32, _>(pid()).await;
    let waited = started.elapsed();
    println!(
        "3. pool of 2, both held by transactions: the next statement waited {:.1}s, then: {}",
        waited.as_secs_f32(),
        starved.as_ref().unwrap_err()
    );
    assert!(matches!(starved, Err(Error::Pool(_))), "{starved:?}");
    // The message names the setting that ended the wait, and how long it was.
    assert!(
        starved.as_ref().unwrap_err().to_string().ends_with(
            "no database connection: timed out waiting for a connection from the pool after 1s \
             (pool_timeout)"
        ),
        "{starved:?}"
    );
    assert!(waited >= Duration::from_millis(900), "{waited:?}");
    drop(held);

    // 4. A session lock belongs to its connection: unlocking from another one does nothing.
    let mut holder = provider.acquire().await.unwrap();
    let mut other = provider.acquire().await.unwrap();
    let taken: bool = holder
        .db()
        .get_result(flag("pg_try_advisory_lock(42)"))
        .await
        .unwrap();
    let unlock_elsewhere: bool = other
        .db()
        .get_result(flag("pg_advisory_unlock(42)"))
        .await
        .unwrap();
    let lockable_elsewhere: bool = other
        .db()
        .get_result(flag("pg_try_advisory_lock(42)"))
        .await
        .unwrap();
    let unlock_on_holder: bool = holder
        .db()
        .get_result(flag("pg_advisory_unlock(42)"))
        .await
        .unwrap();
    println!(
        "4. lock taken on connection A ({taken}): unlock from B -> {unlock_elsewhere}, B can \
         take it -> {lockable_elsewhere}; unlock from A -> {unlock_on_holder}"
    );
    assert!(taken && !unlock_elsewhere && !lockable_elsewhere && unlock_on_holder);
    drop((holder, other));

    // 5. Taken through the pool, the lock goes back into the pool with its connection.
    let taken: bool = provider
        .db()
        .get_result(flag("pg_try_advisory_lock(7)"))
        .await
        .unwrap();
    let (outsider, connection) = tokio_postgres::connect(
        &format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres"),
        tokio_postgres::NoTls,
    )
    .await
    .unwrap();
    tokio::spawn(connection);
    let free: bool = outsider
        .query_one("SELECT pg_try_advisory_lock(7)", &[])
        .await
        .unwrap()
        .get(0);
    println!(
        "5. lock taken through the pool ({taken}): its connection went back idle still holding \
         it; another session can take it -> {free}"
    );
    assert!(taken && !free);

    // 6. A session setting also goes back into the pool with its connection, to the next user.
    let single = pool(1);
    single
        .db()
        .execute(diesel::sql_query("SET lock_timeout = '1234ms'"))
        .await
        .unwrap();
    let inherited: LockTimeout = single.db().get_result(show_lock_timeout()).await.unwrap();
    println!(
        "6. SET lock_timeout through the pool; the next statement on the pool sees {}",
        inherited.lock_timeout
    );
    assert_eq!(inherited.lock_timeout, "1234ms");

    // 7. Evicting: close a connection instead of returning it (Java's ConnectionProvider.evict).
    let mut doomed = single.acquire().await.unwrap();
    let doomed_pid: i32 = doomed.db().get_result(pid()).await.unwrap();
    doomed.evict();
    let next_pid: i32 = single.db().get_result(pid()).await.unwrap();
    let fresh: LockTimeout = single.db().get_result(show_lock_timeout()).await.unwrap();
    println!(
        "7. evict: connection {doomed_pid} was closed, not reused; the next one is {next_pid}, \
         with lock_timeout {}",
        fresh.lock_timeout
    );
    assert!(doomed_pid != next_pid && fresh.lock_timeout == "0");
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_session_lock() {
    let server = Mysql::default()
        .with_tag("8.4")
        .start()
        .await
        .expect("MySQL starts");
    let port = server.get_host_port_ipv4(3306).await.unwrap();
    let config = DataSourceConfig {
        username: Some("root".to_owned()),
        ..DataSourceConfig::new(Dialect::MySql, format!("mysql://127.0.0.1:{port}/test"), 3)
    };
    let provider = ConnectionProvider::from_config(&config).unwrap();
    let mut holder = provider.acquire().await.unwrap();
    let mut other = provider.acquire().await.unwrap();
    let taken: Option<i64> = holder
        .db()
        .get_result(number("GET_LOCK('wallet-42', 0)"))
        .await
        .unwrap();
    let released_elsewhere: Option<i64> = other
        .db()
        .get_result(number("RELEASE_LOCK('wallet-42')"))
        .await
        .unwrap();
    let released_on_holder: Option<i64> = holder
        .db()
        .get_result(number("RELEASE_LOCK('wallet-42')"))
        .await
        .unwrap();
    println!(
        "MySQL: GET_LOCK on connection A -> {taken:?}; RELEASE_LOCK from B -> \
         {released_elsewhere:?} (not its lock); from A -> {released_on_holder:?}"
    );
    assert_eq!(
        (taken, released_elsewhere, released_on_holder),
        (Some(1), Some(0), Some(1))
    );
}
