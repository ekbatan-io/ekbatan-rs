//! What a held keyed lock costs, as docs/learn/going-to-production.md, wiring-a-service.md and
//! blocking-or-async.md say, on real databases:
//!
//! - each held lock keeps one connection of the lock pool, so with every connection holding a
//!   lock, another key waits `pool_timeout` and is refused with the pool's error;
//! - a lock is not re-entrant: its holder asking for it again waits like anyone else;
//! - one `SqlKeyedLockProvider` serves the blocking and the async API, and a holder of one kind
//!   keeps a caller of the other out.
//!
//! The ledger of these claims is docs/DOCS-CLAIMS-LEDGER-learn.md.

mod common;

use std::sync::Arc;
use std::time::Duration;

use ekbatan::aio::AsyncKeyedLockProvider;
use ekbatan::blocking::KeyedLockProvider;
use ekbatan::keyed_lock::{SQLITE_KEYED_LOCKS_TABLE, SqlKeyedLockProvider};
use ekbatan::{ConnectionProvider, Dialect};

use common::{GLOBAL, start};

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

async fn run(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    if dialect == Dialect::Sqlite {
        cluster.run_sql(GLOBAL, SQLITE_KEYED_LOCKS_TABLE).await;
    }
    let hold = Duration::from_secs(60);
    let mut config = cluster.config(GLOBAL);
    config.maximum_pool_size = 2;
    config.pool_timeout = Some(Duration::from_secs(1));
    let locks = Arc::new(SqlKeyedLockProvider::new(
        ConnectionProvider::from_config(&config).unwrap(),
    ));

    // Two locks held on a lock pool of 2: a third key gets no connection.
    let first = AsyncKeyedLockProvider::acquire(&*locks, "one", hold)
        .await
        .unwrap();
    let second = AsyncKeyedLockProvider::acquire(&*locks, "two", hold)
        .await
        .unwrap();
    let third = AsyncKeyedLockProvider::try_acquire(&*locks, "three", Duration::ZERO, hold).await;
    let refused = third.err().map(|e| e.to_string()).unwrap_or_default();
    assert!(
        refused.starts_with("lock 'three' could not be acquired: no database connection")
            && refused.contains("after 1s (pool_timeout)"),
        "{refused}"
    );
    first.release().await;
    let third = AsyncKeyedLockProvider::try_acquire(&*locks, "three", Duration::ZERO, hold)
        .await
        .unwrap()
        .expect("a connection came free");
    third.release().await;
    say("each held lock keeps a connection: a third key on a pool of 2 waited pool_timeout");

    // Not re-entrant: the holder of "two" asking again waits, and gets nothing.
    let again =
        AsyncKeyedLockProvider::try_acquire(&*locks, "two", Duration::from_millis(300), hold)
            .await
            .unwrap();
    assert!(again.is_none());
    second.release().await;
    say("not re-entrant: the holder asking again got nothing");

    // A blocking holder and an async caller, and the other way round, on one key.
    let blocking_locks = locks.clone();
    let lease = tokio::task::spawn_blocking(move || {
        KeyedLockProvider::acquire(&*blocking_locks, "shared", hold).unwrap()
    })
    .await
    .unwrap();
    assert!(
        AsyncKeyedLockProvider::try_acquire(&*locks, "shared", Duration::ZERO, hold)
            .await
            .unwrap()
            .is_none()
    );
    tokio::task::spawn_blocking(move || lease.release())
        .await
        .unwrap();
    let held = AsyncKeyedLockProvider::acquire(&*locks, "shared", hold)
        .await
        .unwrap();
    let blocking_locks = locks.clone();
    let blocked = tokio::task::spawn_blocking(move || {
        KeyedLockProvider::try_acquire(&*blocking_locks, "shared", Duration::ZERO, hold)
            .unwrap()
            .is_none()
    })
    .await
    .unwrap();
    assert!(blocked);
    held.release().await;
    say("a blocking holder keeps an async caller out, and the other way round");
}
