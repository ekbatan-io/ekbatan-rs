//! Java's keyed-lock tests, ported: `PostgresKeyedLockProviderTest`, `MySQLKeyedLockProviderTest`
//! and `MariaDBKeyedLockProviderTest` (Mockito), the three `*KeyedLockProviderIntegrationTest`s,
//! `WalletDepositLockingIntegrationTest` and `KeyedReentrantHolderTest`. Each case keeps Java's
//! name, in snake_case, and prints it as it passes.
//!
//! Java's Mockito cases check which JDBC calls a provider makes. Here each runs on a real server
//! and checks what those calls are seen to do: the statements the lock's connection sends, read
//! by a proxy between the pool and the server (Java's `verify`), the pool's counts (a connection
//! kept, given back, or closed) and the key's state. Where Java's mock answers a statement
//! (`thenReturn`, `doThrow`), the proxy sends the server another statement of the same length
//! instead: one that answers NULL or 0, or one that fails, on a live connection.
//!
//! Every case runs on Java's three databases, PostgreSQL, MySQL and MariaDB, and on SQLite where
//! it applies: Java has no SQLite lock, Rust's is a row of the app's `keyed_locks` table (no
//! proxy there: a failure is another connection holding the file's write lock). Rust's locks are
//! not re-entrant (Java's are, per thread): the re-entry cases show what Rust does instead.

mod common;

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, Once, OnceLock};
use std::time::{Duration, Instant};

use diesel::sql_types::BigInt;
use ekbatan::action::ActionRegistry;
use ekbatan::aio::{AsyncActionExecutor, AsyncKeyedLockProvider, AsyncLease, AsyncRepository};
use ekbatan::keyed_lock::{
    InProcessKeyedLockProvider, SQLITE_KEYED_LOCKS_TABLE, SqlKeyedLockProvider, lock_key_hash,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, ConnectionProvider, DataSourceConfig, Dialect, Error, Persistable, ShardedId,
    SystemClock,
};
use rust_decimal::Decimal;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use uuid::Uuid;
use wallet_example::action::{
    WalletCreateAction, WalletDepositMoneyAction, wallet_create_action, wallet_deposit_money_action,
};
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{Cluster, GLOBAL, Server, Session, ShardDatabase, port_of, start_one};

const ONE_SECOND: Duration = Duration::from_secs(1);
const FIVE_MIN: Duration = Duration::from_secs(300);
const ONE_HOUR: Duration = Duration::from_secs(3600);
const ALL: [Dialect; 4] = [
    Dialect::Postgres,
    Dialect::MySql,
    Dialect::MariaDb,
    Dialect::Sqlite,
];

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
    logs();
    let db = Db::start(dialect).await;
    let say = |class: &str, case: &str| println!("[{dialect:?}] {class}.{case}");
    let unit = match dialect {
        Dialect::Postgres => "PostgresKeyedLockProviderTest",
        Dialect::MySql => "MySQLKeyedLockProviderTest",
        Dialect::MariaDb => "MariaDBKeyedLockProviderTest",
        Dialect::Sqlite => "(SQLite, no Java class)",
    };
    let (postgres, mysql_family, server) = (
        dialect == Dialect::Postgres,
        matches!(dialect, Dialect::MySql | Dialect::MariaDb),
        dialect != Dialect::Sqlite,
    );

    // ---- The Mockito classes: what each mocked call is seen to do on the server.
    acquire_success_should_return_held_lease_and_keep_connection(&db).await;
    say(
        unit,
        "acquire_success_should_return_held_lease_and_keep_connection",
    );
    acquire_sql_failure_should_release_connection_and_throw(&db).await;
    say(
        unit,
        "acquire_sql_failure_should_release_connection_and_throw",
    );
    if server {
        acquire_should_wait_in_bounded_segments_not_forever(&db).await;
        say(unit, "acquire_should_wait_in_bounded_segments_not_forever");
    }
    if mysql_family {
        acquire_zero_response_should_retry_until_acquired(&db).await;
        say(unit, "acquire_zero_response_should_retry_until_acquired");
        acquire_null_response_should_release_and_throw(&db).await;
        say(unit, "acquire_null_response_should_release_and_throw");
    }
    if postgres {
        close_lease_should_unlock_and_release_connection(&db).await;
        say(unit, "close_lease_should_unlock_and_release_connection");
        close_lease_should_evict_connection_when_unlock_fails(&db).await;
        say(
            unit,
            "close_lease_should_evict_connection_when_unlock_fails",
        );
    } else {
        close_lease_should_release_lock_and_return_connection(&db).await;
        say(
            unit,
            "close_lease_should_release_lock_and_return_connection",
        );
        close_lease_should_evict_connection_when_release_lock_throws(&db).await;
        say(
            unit,
            "close_lease_should_evict_connection_when_release_lock_throws",
        );
        close_lease_should_return_connection_when_release_lock_returns_zero(&db).await;
        say(
            unit,
            "close_lease_should_return_connection_when_release_lock_returns_zero",
        );
    }
    if mysql_family {
        close_lease_should_return_connection_when_release_lock_returns_null(&db).await;
        say(
            unit,
            "close_lease_should_return_connection_when_release_lock_returns_null",
        );
    }
    try_acquire_zero_wait_acquired_should_return_held_lease(&db).await;
    say(
        unit,
        "try_acquire_zero_wait_acquired_should_return_held_lease",
    );
    try_acquire_zero_wait_not_acquired_should_release_connection(&db).await;
    say(
        unit,
        "try_acquire_zero_wait_not_acquired_should_release_connection",
    );
    if postgres {
        try_acquire_zero_wait_sql_failure_should_throw_and_release(&db).await;
        say(
            unit,
            "try_acquire_zero_wait_sql_failure_should_throw_and_release",
        );
        try_acquire_positive_wait_acquired_clean_should_return_held_lease(&db).await;
        say(
            unit,
            "try_acquire_positive_wait_acquired_clean_should_return_held_lease",
        );
        try_acquire_positive_wait_lock_not_available_should_return_empty(&db).await;
        say(
            unit,
            "try_acquire_positive_wait_lock_not_available_should_return_empty",
        );
        try_acquire_positive_wait_other_sql_error_should_throw(&db).await;
        say(
            unit,
            "try_acquire_positive_wait_other_sql_error_should_throw",
        );
        try_acquire_set_lock_timeout_failure_should_release_and_throw(&db).await;
        say(
            unit,
            "try_acquire_set_lock_timeout_failure_should_release_and_throw",
        );
        try_acquire_acquired_but_reset_fails_should_return_lease_that_evicts_on_close(&db).await;
        say(
            unit,
            "try_acquire_acquired_but_reset_fails_should_return_lease_that_evicts_on_close",
        );
        try_acquire_lock_failed_and_reset_fails_should_evict_immediately(&db).await;
        say(
            unit,
            "try_acquire_lock_failed_and_reset_fails_should_evict_immediately",
        );
        try_acquire_lock_not_available_with_reset_failure_should_return_empty_and_evict(&db).await;
        say(
            unit,
            "try_acquire_lock_not_available_with_reset_failure_should_return_empty_and_evict",
        );
    } else {
        try_acquire_sql_failure_should_throw_and_release(&db).await;
        say(unit, "try_acquire_sql_failure_should_throw_and_release");
        try_acquire_positive_wait_timed_out_should_return_empty(&db).await;
        say(
            unit,
            "try_acquire_positive_wait_timed_out_should_return_empty",
        );
    }
    if mysql_family {
        try_acquire_null_response_should_throw(&db).await;
        say(unit, "try_acquire_null_response_should_throw");
        try_acquire_positive_wait_acquired_should_pass_fractional_seconds(&db).await;
        say(
            unit,
            "try_acquire_positive_wait_acquired_should_pass_fractional_seconds",
        );
    }
    if server {
        try_acquire_sub_millisecond_wait_should_clamp_to_one_millisecond(&db).await;
        say(
            unit,
            "try_acquire_sub_millisecond_wait_should_clamp_to_one_millisecond",
        );
    }
    max_hold_expiration_should_release_lock_automatically(&db).await;
    say(
        unit,
        "max_hold_expiration_should_release_lock_automatically",
    );
    close_after_expire_should_be_no_op(&db).await;
    say(unit, "close_after_expire_should_be_no_op");
    interrupted_thread_should_still_re_enter_a_lock_it_already_holds(&db).await;
    say(
        unit,
        "interrupted_thread_should_still_re_enter_a_lock_it_already_holds (differs: not re-entrant)",
    );

    // ---- The integration classes.
    let it = match dialect {
        Dialect::Postgres => "PostgresKeyedLockProviderIntegrationTest",
        Dialect::MySql => "MySQLKeyedLockProviderIntegrationTest",
        Dialect::MariaDb => "MariaDBKeyedLockProviderIntegrationTest",
        Dialect::Sqlite => "(SQLite, no Java class)",
    };
    acquire_should_provide_mutual_exclusion_for_same_key(&db).await;
    say(it, "acquire_should_provide_mutual_exclusion_for_same_key");
    acquire_should_not_block_different_keys(&db).await;
    say(it, "acquire_should_not_block_different_keys");
    try_acquire_zero_wait_should_succeed_when_free(&db).await;
    say(it, "try_acquire_zero_wait_should_succeed_when_free");
    try_acquire_zero_wait_should_return_empty_when_held_by_another_thread(&db).await;
    say(
        it,
        "try_acquire_zero_wait_should_return_empty_when_held_by_another_thread",
    );
    try_acquire_with_max_wait_should_succeed_when_holder_releases_in_time(&db).await;
    say(
        it,
        "try_acquire_with_max_wait_should_succeed_when_holder_releases_in_time",
    );
    try_acquire_with_max_wait_should_return_empty_when_holder_does_not_release(&db).await;
    say(
        it,
        "try_acquire_with_max_wait_should_return_empty_when_holder_does_not_release",
    );
    if dialect == Dialect::MySql {
        try_acquire_max_wait_should_round_up_to_whole_seconds(&db).await;
        say(it, "try_acquire_max_wait_should_round_up_to_whole_seconds");
    } else {
        // MariaDB's case; PostgreSQL and SQLite keep the fraction too.
        try_acquire_should_honor_sub_second_max_wait(&db).await;
        let class = match dialect {
            Dialect::MariaDb => it,
            _ => "MariaDBKeyedLockProviderIntegrationTest (run here too)",
        };
        say(class, "try_acquire_should_honor_sub_second_max_wait");
    }
    max_hold_should_auto_release_the_lock(&db).await;
    say(it, "max_hold_should_auto_release_the_lock");
    close_lease_should_return_connection_to_pool(&db).await;
    say(it, "close_lease_should_return_connection_to_pool");
    concurrent_threads_should_serialize_increments_under_same_key(&db).await;
    say(
        it,
        "concurrent_threads_should_serialize_increments_under_same_key",
    );
    blocked_acquire_should_be_released_by_interrupt(&db).await;
    say(it, "blocked_acquire_should_be_released_by_interrupt");
    blocked_acquire_should_still_acquire_when_holder_releases(&db).await;
    say(
        it,
        "blocked_acquire_should_still_acquire_when_holder_releases",
    );
    reentry_same_thread_should_not_block_or_borrow_extra_connections(&db).await;
    say(
        it,
        "reentry_same_thread_should_not_block_or_borrow_extra_connections (differs)",
    );
    reentry_inner_close_should_not_release_underlying_lock(&db).await;
    say(
        it,
        "reentry_inner_close_should_not_release_underlying_lock (differs)",
    );
    reentry_outer_close_first_should_keep_lock_held_until_inner_closes(&db).await;
    say(
        it,
        "reentry_outer_close_first_should_keep_lock_held_until_inner_closes (differs)",
    );
    reentry_inner_max_hold_should_be_ignored(&db).await;
    say(it, "reentry_inner_max_hold_should_be_ignored (differs)");
    reentry_child_thread_should_be_a_different_identity_and_block(&db).await;
    say(
        it,
        "reentry_child_thread_should_be_a_different_identity_and_block",
    );
    reentry_try_acquire_should_succeed_immediately_with_zero_wait(&db).await;
    say(
        it,
        "reentry_try_acquire_should_succeed_immediately_with_zero_wait (differs)",
    );
    reentry_inner_close_should_be_idempotent(&db).await;
    say(it, "reentry_inner_close_should_be_idempotent (differs)");

    // ---- KeyedReentrantHolderTest: a watchdog whose release fails.
    watchdog_release_failure_does_not_escape_the_watchdog_thread(&db).await;
    say(
        "KeyedReentrantHolderTest",
        "watchdog_release_failure_does_not_escape_the_watchdog_thread",
    );

    // ---- WalletDepositLockingIntegrationTest (Java: PostgreSQL only).
    let app = WalletApp::start(&db).await;
    deposit_succeeds_when_lock_is_uncontested(&app).await;
    say(
        "WalletDepositLockingIntegrationTest",
        "deposit_succeeds_when_lock_is_uncontested",
    );
    broken_acquire_blocks_indefinitely_when_lock_held_elsewhere(&app).await;
    say(
        "WalletDepositLockingIntegrationTest",
        "broken_acquire_blocks_indefinitely_when_lock_held_elsewhere",
    );
}

// ================================================================== the Mockito classes

/// Java: the lease is held, the lock statement ran, and the connection was neither given back
/// nor closed.
async fn acquire_success_should_return_held_lease_and_keep_connection(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks.acquire(&key, ONE_HOUR).await.unwrap();
    assert!(lease.is_held().await);
    if let Some(proxy) = &proxy {
        assert_eq!(proxy.lock_statements(), db.sent_for_wait(&key, 5000));
    }
    // Kept: one connection open, lent to the lease.
    pool_settles(&pool, 1, 1).await;
    assert!(!db.other_can_acquire(&key).await);
    lease.release().await;
}

/// Java: the lock statement throws; a `LockAcquisitionException` for the key with the SQL
/// error as its cause; the connection is given back to the pool (`release`), never evicted.
/// Rust: `Error::Lock` for the key with the database's error; the connection is closed.
async fn acquire_sql_failure_should_release_connection_and_throw(db: &Db) {
    let key = unique_key();
    let (failed, pool) = match db.dialect {
        Dialect::Sqlite => {
            let (locks, pool) = db.fresh_with(4, &[("busy_timeout", "0")]);
            warm(&locks).await;
            let writer = db.write_lock().await;
            let failed = locks.acquire(&key, ONE_HOUR).await.map(drop);
            writer.run("ROLLBACK").await;
            (failed, pool)
        }
        _ => {
            let (locks, pool, proxy) = db.proxied(4).await;
            let proxy = proxy.unwrap();
            warm(&locks).await;
            proxy.clear();
            proxy.answer(db.lock_statement_marker(), db.failing());
            let failed = locks.acquire(&key, ONE_HOUR).await.map(drop);
            (failed, pool)
        }
    };
    let text = assert_lock_error(&failed, &key, |source| {
        matches!(source.downcast_ref::<Error>(), Some(Error::Database(_)))
    });
    println!("[{:?}]   acquire failed: {text}", db.dialect);
    // Closed, not given back (Java gives it back): the one warm connection is gone.
    pool_settles(&pool, 0, 0).await;
    assert!(db.other_can_acquire(&key).await);
}

/// Java: `acquire` sends five-second waits (`SET lock_timeout = 5000`, `GET_LOCK(?, 5.0)`).
async fn acquire_should_wait_in_bounded_segments_not_forever(db: &Db) {
    let (locks, _pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks.acquire(&key, ONE_HOUR).await.unwrap();
    assert_eq!(
        proxy.unwrap().lock_statements(),
        db.sent_for_wait(&key, 5000)
    );
    lease.release().await;
}

/// Java: `GET_LOCK` answers 0 (the round timed out), then 1: `acquire` asks again and gets it.
/// Here the key is held elsewhere for 5.5 s: the first five-second round answers 0.
async fn acquire_zero_response_should_retry_until_acquired(db: &Db) {
    let (locks, _pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    let key = unique_key();
    let held = db.lock.acquire(&key, ONE_HOUR).await.unwrap();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(5500)).await;
        held.release().await;
    });
    let started = Instant::now();
    let lease = locks.acquire(&key, ONE_HOUR).await.unwrap();
    assert!(
        started.elapsed() >= Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert!(lease.is_held().await);
    let five = db.get_lock(&key, "5");
    assert_eq!(proxy.lock_statements(), [five.clone(), five]);
    lease.release().await;
}

/// Java: `GET_LOCK` answers NULL (a server-side error): not retried; a
/// `LockAcquisitionException` saying "server-side error"; the connection given back. Here the
/// server is sent `SELECT CAST(NULL AS SIGNED) AS value` instead of the lock statement.
async fn acquire_null_response_should_release_and_throw(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    warm(&locks).await;
    proxy.clear();
    let key = unique_key();
    proxy.answer("GET_LOCK(", NULL_ANSWER);
    let failed = locks.acquire(&key, ONE_HOUR).await.map(drop);
    let text = assert_lock_error(&failed, &key, |source| {
        matches!(source.downcast_ref::<Error>(),
            Some(Error::Unexpected(m)) if m.contains("server-side error"))
    });
    println!("[{:?}]   NULL answer: {text}", db.dialect);
    // Asked once, not again and again.
    assert_eq!(
        proxy.lock_statements().len(),
        1,
        "{:?}",
        proxy.lock_statements()
    );
    // Closed, not given back (Java gives it back).
    pool_settles(&pool, 0, 0).await;
}

/// Java: closing unlocks (`pg_advisory_unlock`) and gives the connection back; `isHeld()` is
/// false after.
async fn close_lease_should_unlock_and_release_connection(db: &Db) {
    closed_lease_unlocks_and_gives_its_connection_back(db).await;
}

/// Java: closing runs `RELEASE_LOCK` and gives the connection back.
async fn close_lease_should_release_lock_and_return_connection(db: &Db) {
    closed_lease_unlocks_and_gives_its_connection_back(db).await;
}

async fn closed_lease_unlocks_and_gives_its_connection_back(db: &Db) {
    let (locks, pool, proxy) = db.proxied(1).await;
    let key = unique_key();
    let lease = locks.acquire(&key, ONE_HOUR).await.unwrap();
    let holder = db.holder_of(&key).await;
    // `release` takes the lease: `is_held()` after it doesn't compile, so the key's state says it.
    lease.release().await;
    if let Some(proxy) = &proxy {
        let sent = proxy.lock_statements();
        assert_eq!(sent.last(), Some(&db.unlock(&key)), "{sent:?}");
    }
    assert!(db.other_can_acquire(&key).await);
    // Given back, not closed: the pool's one connection is idle, and the same session is lent next.
    pool_settles(&pool, 1, 0).await;
    if let Some(holder) = holder {
        assert_eq!(db.next_borrower(&pool).await, holder);
    }
}

/// Java: the unlock throws: the connection is evicted, never given back.
async fn close_lease_should_evict_connection_when_unlock_fails(db: &Db) {
    release_that_fails_closes_the_connection(db).await;
}

/// Java: `RELEASE_LOCK` throws: the connection is evicted, never given back.
async fn close_lease_should_evict_connection_when_release_lock_throws(db: &Db) {
    release_that_fails_closes_the_connection(db).await;
}

async fn release_that_fails_closes_the_connection(db: &Db) {
    let key = unique_key();
    let pool = match db.dialect {
        Dialect::Sqlite => {
            let (locks, pool) = db.fresh_with(4, &[("busy_timeout", "0")]);
            // A hold of a second: SQLite's row outlives a failed release until its time runs out.
            let lease = locks.acquire(&key, ONE_SECOND).await.unwrap();
            let writer = db.write_lock().await;
            lease.release().await;
            writer.run("ROLLBACK").await;
            pool
        }
        _ => {
            let (locks, pool, proxy) = db.proxied(4).await;
            let lease = locks.acquire(&key, ONE_HOUR).await.unwrap();
            proxy.unwrap().answer(db.unlock_marker(), db.failing());
            lease.release().await;
            pool
        }
    };
    assert_logged(&key, "ERROR", "could not be released").await;
    pool_settles(&pool, 0, 0).await;
    if db.dialect == Dialect::Sqlite {
        // No session holds SQLite's lock: closing the connection leaves the row, and the log
        // says so.
        assert_logged(&key, "ERROR", "it stays held until its max_hold runs out").await;
        assert!(
            !logged_about(&key)
                .iter()
                .any(|l| l.contains("database frees it")),
            "{:?}",
            logged_about(&key)
        );
        assert!(!db.other_can_acquire(&key).await);
    }
    // Closed: the database frees what its session held (SQLite: the row's time runs out).
    assert!(db.freed(&key).await);
}

/// Java: `RELEASE_LOCK` answers 0 (not this session's): a WARN, and the connection is given
/// back. Rust: a WARN, and the connection is closed. The server is sent `SELECT CAST(0 AS
/// SIGNED) AS value` instead of the unlock (on SQLite, the lock's row is deleted from outside).
async fn close_lease_should_return_connection_when_release_lock_returns_zero(db: &Db) {
    unlock_answered_not_held(db, "0").await;
}

/// Java: `RELEASE_LOCK` answers NULL (no such lock): the connection is given back. Rust: a
/// WARN, and the connection is closed.
async fn close_lease_should_return_connection_when_release_lock_returns_null(db: &Db) {
    unlock_answered_not_held(db, "NULL").await;
}

async fn unlock_answered_not_held(db: &Db, answer: &str) {
    let key = unique_key();
    let (locks, pool, proxy) = db.proxied(4).await;
    let lease = locks.acquire(&key, ONE_HOUR).await.unwrap();
    match &proxy {
        Some(proxy) => proxy.answer(
            "RELEASE_LOCK(",
            if answer == "0" {
                ZERO_ANSWER
            } else {
                NULL_ANSWER
            },
        ),
        None => {
            db.run_sql(&format!(
                "DELETE FROM keyed_locks WHERE lock_key = {}",
                lock_key_hash(&key)
            ))
            .await
        }
    }
    lease.release().await;
    let said = format!("(the database answered {answer}); closing the connection");
    assert_logged(&key, "WARN", &said).await;
    // Closed, not given back (Java gives it back): its session, and what it held, are gone.
    pool_settles(&pool, 0, 0).await;
    assert!(db.freed(&key).await);
}

/// Java: a zero wait uses `pg_try_advisory_lock` / `GET_LOCK(?, 0)`; the lease is held and the
/// connection kept.
async fn try_acquire_zero_wait_acquired_should_return_held_lease(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks
        .try_acquire(&key, Duration::ZERO, ONE_HOUR)
        .await
        .unwrap()
        .expect("free");
    assert!(lease.is_held().await);
    if let Some(proxy) = &proxy {
        let expected = match db.dialect {
            Dialect::Postgres => vec![format!(
                "SELECT pg_try_advisory_lock({})::int::int8 AS value",
                lock_key_hash(&key)
            )],
            _ => vec![db.get_lock(&key, "0")],
        };
        assert_eq!(proxy.lock_statements(), expected);
    }
    pool_settles(&pool, 1, 1).await;
    lease.release().await;
}

/// Java: a zero wait on a held key: empty, and the connection given back, not evicted.
async fn try_acquire_zero_wait_not_acquired_should_release_connection(db: &Db) {
    let (locks, pool) = db.fresh(4);
    let key = unique_key();
    let held = db.lock.acquire(&key, ONE_HOUR).await.unwrap();
    let started = Instant::now();
    assert!(
        locks
            .try_acquire(&key, Duration::ZERO, ONE_HOUR)
            .await
            .unwrap()
            .is_none()
    );
    assert!(started.elapsed() < ONE_SECOND, "{:?}", started.elapsed());
    pool_settles(&pool, 1, 0).await;
    held.release().await;
}

/// Java: `pg_try_advisory_lock` throws: an exception with the SQL cause; the connection given
/// back, never evicted. Rust: `Error::Lock`, the connection closed.
async fn try_acquire_zero_wait_sql_failure_should_throw_and_release(db: &Db) {
    zero_wait_statement_fails(db).await;
}

/// Java: a zero-wait `GET_LOCK` throws: an exception with the SQL cause; the connection given
/// back. Rust: `Error::Lock`, the connection closed.
async fn try_acquire_sql_failure_should_throw_and_release(db: &Db) {
    zero_wait_statement_fails(db).await;
}

async fn zero_wait_statement_fails(db: &Db) {
    let key = unique_key();
    let (failed, pool) = match db.dialect {
        Dialect::Sqlite => {
            let (locks, pool) = db.fresh_with(4, &[("busy_timeout", "0")]);
            warm(&locks).await;
            let writer = db.write_lock().await;
            let failed = locks.try_acquire(&key, Duration::ZERO, ONE_HOUR).await;
            writer.run("ROLLBACK").await;
            (failed.map(|lease| lease.is_some()), pool)
        }
        _ => {
            let (locks, pool, proxy) = db.proxied(4).await;
            warm(&locks).await;
            let marker = match db.dialect {
                Dialect::Postgres => "pg_try_advisory_lock(",
                _ => "GET_LOCK(",
            };
            proxy.unwrap().answer(marker, db.failing());
            let failed = locks.try_acquire(&key, Duration::ZERO, ONE_HOUR).await;
            (failed.map(|lease| lease.is_some()), pool)
        }
    };
    let text = assert_lock_error(&failed, &key, |source| {
        matches!(source.downcast_ref::<Error>(), Some(Error::Database(_)))
    });
    println!("[{:?}]   zero-wait try failed: {text}", db.dialect);
    pool_settles(&pool, 0, 0).await;
}

/// Java: a one-second wait on a free key: `SET lock_timeout = 1000`, the lock, `SET
/// lock_timeout = 0`; held; the connection kept.
async fn try_acquire_positive_wait_acquired_clean_should_return_held_lease(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks
        .try_acquire(&key, ONE_SECOND, ONE_HOUR)
        .await
        .unwrap()
        .expect("free");
    assert!(lease.is_held().await);
    assert_eq!(
        proxy.unwrap().lock_statements(),
        db.sent_for_wait(&key, 1000)
    );
    pool_settles(&pool, 1, 1).await;
    lease.release().await;
}

/// Java: the wait runs out (55P03): empty, `lock_timeout` set back to 0, the connection given
/// back.
async fn try_acquire_positive_wait_lock_not_available_should_return_empty(db: &Db) {
    let (locks, pool, proxy) = db.proxied(1).await;
    let key = unique_key();
    let held = db.lock.acquire(&key, ONE_HOUR).await.unwrap();
    assert!(
        locks
            .try_acquire(&key, ONE_SECOND, ONE_HOUR)
            .await
            .unwrap()
            .is_none()
    );
    assert_eq!(
        proxy.unwrap().lock_statements(),
        db.sent_for_wait(&key, 1000)
    );
    pool_settles(&pool, 1, 0).await;
    // The next borrower of that connection finds lock_timeout back at 0.
    assert_eq!(lock_timeout_seen(&pool).await, "0");
    held.release().await;
}

/// Java: the lock statement fails otherwise (connection lost): an exception, `lock_timeout` set
/// back, the connection given back. Rust: `Error::Lock`, the reset sent, the connection closed.
async fn try_acquire_positive_wait_other_sql_error_should_throw(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    warm(&locks).await;
    proxy.clear();
    let key = unique_key();
    proxy.answer(&pg_lock(&key), db.failing());
    let failed = locks
        .try_acquire(&key, ONE_SECOND, ONE_HOUR)
        .await
        .map(|lease| lease.is_some());
    assert_lock_error(&failed, &key, |source| {
        matches!(source.downcast_ref::<Error>(), Some(Error::Database(_)))
    });
    assert_eq!(proxy.lock_statements(), db.sent_for_wait(&key, 1000));
    pool_settles(&pool, 0, 0).await;
}

/// Java: `SET lock_timeout = 1000` throws: an exception, the lock never asked, the connection
/// given back. Rust: `Error::Lock`, the lock never asked, the connection closed.
async fn try_acquire_set_lock_timeout_failure_should_release_and_throw(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    warm(&locks).await;
    proxy.clear();
    let key = unique_key();
    proxy.answer("SET lock_timeout = 1000", db.failing());
    let failed = locks
        .try_acquire(&key, ONE_SECOND, ONE_HOUR)
        .await
        .map(|lease| lease.is_some());
    assert_lock_error(&failed, &key, |source| {
        matches!(source.downcast_ref::<Error>(), Some(Error::Database(_)))
    });
    assert_eq!(
        proxy.lock_statements(),
        ["SET lock_timeout = 1000".to_owned()]
    );
    pool_settles(&pool, 0, 0).await;
}

/// Java: the lock is taken but `SET lock_timeout = 0` throws: the lease is returned; closing it
/// unlocks, then evicts the connection.
async fn try_acquire_acquired_but_reset_fails_should_return_lease_that_evicts_on_close(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    let key = unique_key();
    proxy.answer("SET lock_timeout = 0", db.failing());
    let lease = locks
        .try_acquire(&key, ONE_SECOND, ONE_HOUR)
        .await
        .unwrap()
        .expect("held, though lock_timeout stayed set");
    assert!(lease.is_held().await);
    assert_logged(&key, "WARN", "lock_timeout could not be set back to 0").await;
    pool_settles(&pool, 1, 1).await;
    assert!(!db.other_can_acquire(&key).await);
    lease.release().await;
    let sent = proxy.lock_statements();
    assert_eq!(sent.last(), Some(&db.unlock(&key)), "{sent:?}");
    pool_settles(&pool, 0, 0).await;
    assert!(db.other_can_acquire(&key).await);
}

/// Java: the lock statement fails and so does the reset: the connection is evicted at once.
async fn try_acquire_lock_failed_and_reset_fails_should_evict_immediately(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    warm(&locks).await;
    proxy.clear();
    let key = unique_key();
    proxy.answer(&pg_lock(&key), db.failing());
    proxy.answer("SET lock_timeout = 0", db.failing());
    let failed = locks
        .try_acquire(&key, ONE_SECOND, ONE_HOUR)
        .await
        .map(|lease| lease.is_some());
    assert_lock_error(&failed, &key, |source| {
        matches!(source.downcast_ref::<Error>(), Some(Error::Database(_)))
    });
    assert_logged(&key, "WARN", "lock_timeout could not be set back to 0").await;
    pool_settles(&pool, 0, 0).await;
}

/// Java: the wait runs out (55P03) and the reset fails: empty, and the connection evicted.
async fn try_acquire_lock_not_available_with_reset_failure_should_return_empty_and_evict(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    warm(&locks).await;
    proxy.clear();
    let key = unique_key();
    let held = db.lock.acquire(&key, ONE_HOUR).await.unwrap();
    proxy.answer("SET lock_timeout = 0", db.failing());
    assert!(
        locks
            .try_acquire(&key, ONE_SECOND, ONE_HOUR)
            .await
            .unwrap()
            .is_none()
    );
    assert_logged(&key, "WARN", "lock_timeout could not be set back to 0").await;
    pool_settles(&pool, 0, 0).await;
    held.release().await;
}

/// Java: a bounded `GET_LOCK` answers 0: empty, the connection given back.
async fn try_acquire_positive_wait_timed_out_should_return_empty(db: &Db) {
    let (locks, pool) = db.fresh(4);
    let key = unique_key();
    let held = db.lock.acquire(&key, ONE_HOUR).await.unwrap();
    let started = Instant::now();
    assert!(
        locks
            .try_acquire(&key, ONE_SECOND, ONE_HOUR)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        started.elapsed() >= Duration::from_millis(900),
        "{:?}",
        started.elapsed()
    );
    pool_settles(&pool, 1, 0).await;
    held.release().await;
}

/// Java: a bounded `GET_LOCK` answers NULL: a `LockAcquisitionException` saying "server-side
/// error", not an empty result; the connection given back. Rust: `Error::Lock`, closed.
async fn try_acquire_null_response_should_throw(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let proxy = proxy.unwrap();
    warm(&locks).await;
    proxy.clear();
    let key = unique_key();
    proxy.answer("GET_LOCK(", NULL_ANSWER);
    let failed = locks
        .try_acquire(&key, ONE_SECOND, ONE_HOUR)
        .await
        .map(|lease| lease.is_some());
    assert_lock_error(&failed, &key, |source| {
        matches!(source.downcast_ref::<Error>(),
            Some(Error::Unexpected(m)) if m.contains("server-side error"))
    });
    pool_settles(&pool, 0, 0).await;
}

/// Java: 2500 ms goes to `GET_LOCK` as 2.5 seconds.
async fn try_acquire_positive_wait_acquired_should_pass_fractional_seconds(db: &Db) {
    let (locks, _pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks
        .try_acquire(&key, Duration::from_millis(2500), ONE_HOUR)
        .await
        .unwrap()
        .expect("free");
    assert_eq!(proxy.unwrap().lock_statements(), [db.get_lock(&key, "2.5")]);
    lease.release().await;
}

/// Java: 500 ns is asked as 1 ms (`SET lock_timeout = 1`, `GET_LOCK(?, 0.001)`), not as a try.
async fn try_acquire_sub_millisecond_wait_should_clamp_to_one_millisecond(db: &Db) {
    let (locks, _pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks
        .try_acquire(&key, Duration::from_nanos(500), ONE_HOUR)
        .await
        .unwrap()
        .expect("free");
    let expected = match db.dialect {
        Dialect::Postgres => db.sent_for_wait(&key, 1),
        _ => vec![db.get_lock(&key, "0.001")],
    };
    assert_eq!(proxy.unwrap().lock_statements(), expected);
    lease.release().await;
}

/// Java: a 50 ms hold: within 2 s the lock is unlocked, the connection given back, the lease
/// not held.
async fn max_hold_expiration_should_release_lock_automatically(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks
        .acquire(&key, Duration::from_millis(50))
        .await
        .unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    while lease.is_held().await {
        assert!(Instant::now() < until, "still held after 2 s");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pool_settles(&pool, 1, 0).await;
    if let Some(proxy) = &proxy {
        let sent = proxy.lock_statements();
        assert_eq!(sent.last(), Some(&db.unlock(&key)), "{sent:?}");
    }
    assert_logged(
        &key,
        "WARN",
        "force-released: held longer than its max hold",
    )
    .await;
    assert!(db.other_can_acquire(&key).await);
    lease.release().await;
}

/// Java: closing a lease its watchdog already released unlocks nothing more.
async fn close_after_expire_should_be_no_op(db: &Db) {
    let (locks, pool, proxy) = db.proxied(4).await;
    let key = unique_key();
    let lease = locks
        .acquire(&key, Duration::from_millis(50))
        .await
        .unwrap();
    let until = Instant::now() + Duration::from_secs(2);
    while lease.is_held().await {
        assert!(Instant::now() < until, "still held after 2 s");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    pool_settles(&pool, 1, 0).await;
    // Someone else holds the key now; the late close must leave them be.
    let next = db.lock.acquire(&key, ONE_HOUR).await.unwrap();
    let sent = proxy.as_ref().map(Proxy::lock_statements);
    let logged = logged_about(&key).len();
    lease.release().await;
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert_eq!(proxy.as_ref().map(Proxy::lock_statements), sent);
    assert_eq!(logged_about(&key).len(), logged);
    pool_settles(&pool, 1, 0).await;
    assert!(next.is_held().await);
    assert!(!db.other_can_acquire(&key).await);
    next.release().await;
}

/// Java: a thread whose interrupt flag is set still re-enters a key it holds. Rust has no
/// interrupt flag, and is not re-entrant: the task that holds a key waits for it like any
/// other caller.
async fn interrupted_thread_should_still_re_enter_a_lock_it_already_holds(db: &Db) {
    let key = unique_key();
    let outer = db.lock.acquire(&key, ONE_HOUR).await.unwrap();
    let again =
        tokio::time::timeout(Duration::from_millis(500), db.lock.acquire(&key, ONE_HOUR)).await;
    assert!(again.is_err(), "the holder's own acquire waits");
    assert!(
        db.lock
            .try_acquire(&key, Duration::ZERO, ONE_HOUR)
            .await
            .unwrap()
            .is_none()
    );
    println!(
        "[{:?}]   the holder's own acquire: still waiting after 500 ms; its try: None",
        db.dialect
    );
    outer.release().await;
}

// ================================================================== the integration classes

async fn acquire_should_provide_mutual_exclusion_for_same_key(db: &Db) {
    let key = unique_key();
    let first = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(first.is_held().await);
    assert!(!db.other_can_acquire(&key).await);
    first.release().await;
    let third = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(third.is_held().await);
    third.release().await;
}

async fn acquire_should_not_block_different_keys(db: &Db) {
    let (key1, key2) = (unique_key(), unique_key());
    let l1 = db.lock.acquire(&key1, FIVE_MIN).await.unwrap();
    let l2 = tokio::time::timeout(Duration::from_secs(10), db.lock.acquire(&key2, FIVE_MIN))
        .await
        .expect("not blocked by the other key")
        .unwrap();
    assert!(l1.is_held().await);
    assert!(l2.is_held().await);
    l1.release().await;
    l2.release().await;
}

async fn try_acquire_zero_wait_should_succeed_when_free(db: &Db) {
    let lease = db
        .lock
        .try_acquire(&unique_key(), Duration::ZERO, FIVE_MIN)
        .await
        .unwrap()
        .expect("free");
    assert!(lease.is_held().await);
    lease.release().await;
}

async fn try_acquire_zero_wait_should_return_empty_when_held_by_another_thread(db: &Db) {
    let key = unique_key();
    let held = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(!db.other_can_acquire(&key).await);
    held.release().await;
}

async fn try_acquire_with_max_wait_should_succeed_when_holder_releases_in_time(db: &Db) {
    let key = unique_key();
    let holder = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(200)).await;
        holder.release().await;
    });
    let started = Instant::now();
    let lease = db
        .lock
        .try_acquire(&key, Duration::from_secs(5), FIVE_MIN)
        .await
        .unwrap();
    let elapsed = started.elapsed();
    assert!(lease.is_some());
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    lease.unwrap().release().await;
}

async fn try_acquire_with_max_wait_should_return_empty_when_holder_does_not_release(db: &Db) {
    let key = unique_key();
    let held = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    let (got, elapsed) = db.other_tries(&key, Duration::from_millis(200)).await;
    assert!(!got);
    assert!(elapsed < Duration::from_secs(5), "{elapsed:?}");
    held.release().await;
}

/// MySQL rounds `GET_LOCK`'s 0.5 s up to a second.
async fn try_acquire_max_wait_should_round_up_to_whole_seconds(db: &Db) {
    let key = unique_key();
    let held = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    let (got, elapsed) = db.other_tries(&key, Duration::from_millis(500)).await;
    assert!(!got);
    assert!(
        elapsed >= Duration::from_millis(900) && elapsed <= Duration::from_millis(1500),
        "elapsed={elapsed:?} - MySQL rounds GET_LOCK timeout up to whole seconds"
    );
    println!("[{:?}]   a 500 ms wait took {elapsed:?}", db.dialect);
    held.release().await;
}

/// MariaDB keeps `GET_LOCK`'s fraction: a 0.5 s wait takes about 0.5 s (so do PostgreSQL's and
/// SQLite's).
async fn try_acquire_should_honor_sub_second_max_wait(db: &Db) {
    let key = unique_key();
    let held = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    let (got, elapsed) = db.other_tries(&key, Duration::from_millis(500)).await;
    assert!(!got);
    assert!(
        elapsed >= Duration::from_millis(200) && elapsed <= Duration::from_millis(950),
        "elapsed={elapsed:?} - sub-second precision means about 500 ms"
    );
    println!("[{:?}]   a 500 ms wait took {elapsed:?}", db.dialect);
    held.release().await;
}

async fn max_hold_should_auto_release_the_lock(db: &Db) {
    let key = unique_key();
    let lease = db
        .lock
        .acquire(&key, Duration::from_millis(200))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(600)).await;
    assert!(!lease.is_held().await);
    let next = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(next.is_held().await);
    next.release().await;
    // Releasing after the watchdog did is safe.
    lease.release().await;
}

async fn close_lease_should_return_connection_to_pool(db: &Db) {
    let before = in_use(&db.provider);
    for _ in 0..50 {
        let lease = db.lock.acquire(&unique_key(), FIVE_MIN).await.unwrap();
        lease.release().await;
    }
    pool_settles(&db.provider, db.provider.size(), before).await;
}

/// Java's 8 threads of 25 increments, as a read then a write that only the lock keeps apart:
/// here 8 threads through the blocking API.
async fn concurrent_threads_should_serialize_increments_under_same_key(db: &Db) {
    let key = unique_key();
    let counter = Arc::new(AtomicU32::new(0));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (lock, key, counter) = (db.lock.clone(), key.clone(), counter.clone());
            std::thread::spawn(move || {
                for _ in 0..25 {
                    let lease =
                        ekbatan::blocking::KeyedLockProvider::acquire(&*lock, &key, FIVE_MIN)
                            .unwrap();
                    counter.store(counter.load(Ordering::SeqCst) + 1, Ordering::SeqCst);
                    lease.release();
                }
            })
        })
        .collect();
    let joined = tokio::task::spawn_blocking(move || {
        for thread in threads {
            thread.join().unwrap();
        }
    });
    tokio::time::timeout(Duration::from_secs(60), joined)
        .await
        .expect("done within 60 s")
        .unwrap();
    assert_eq!(counter.load(Ordering::SeqCst), 8 * 25);
}

/// Java interrupts a thread waiting in `acquire`. A Rust task has no interrupt: it is cancelled
/// (`abort`), which drops its acquire mid-wait.
async fn blocked_acquire_should_be_released_by_interrupt(db: &Db) {
    let key = unique_key();
    let before = in_use(&db.provider);
    let acquired = Arc::new(AtomicBool::new(false));
    let held = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(held.is_held().await);
    let waiter = {
        let (lock, key, acquired) = (db.lock.clone(), key.clone(), acquired.clone());
        tokio::spawn(async move {
            let lease = lock.acquire(&key, FIVE_MIN).await.unwrap();
            acquired.store(true, Ordering::SeqCst);
            lease.release().await;
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    // The waiter waits on a connection of its own.
    assert_eq!(in_use(&db.provider), before + 2);
    let started = Instant::now();
    waiter.abort();
    let ended = tokio::time::timeout(Duration::from_secs(30), waiter)
        .await
        .expect("it unwinds instead of waiting out the holder");
    assert!(ended.unwrap_err().is_cancelled());
    assert!(!acquired.load(Ordering::SeqCst));
    println!(
        "[{:?}]   the cancelled waiter ended {:?} after the abort",
        db.dialect,
        started.elapsed()
    );
    held.release().await;
    // The cancelled waiter left nothing behind.
    let after = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(after.is_held().await);
    after.release().await;
    pool_settles(&db.provider, db.provider.size(), before).await;
}

/// The holder lets go after 7 s, past the first five-second round: the waiter still gets it.
async fn blocked_acquire_should_still_acquire_when_holder_releases(db: &Db) {
    let key = unique_key();
    let held = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    let waiter = {
        let (lock, key) = (db.lock.clone(), key.clone());
        tokio::spawn(async move {
            let lease = lock.acquire(&key, FIVE_MIN).await.unwrap();
            lease.release().await;
        })
    };
    tokio::time::sleep(Duration::from_secs(7)).await;
    assert!(!waiter.is_finished());
    held.release().await;
    tokio::time::timeout(Duration::from_secs(30), waiter)
        .await
        .expect("the waiter got it")
        .unwrap();
}

/// Java: the same thread's second acquire is held at once, on the outer's connection. Rust: it
/// waits like any other caller's, on a connection of its own.
async fn reentry_same_thread_should_not_block_or_borrow_extra_connections(db: &Db) {
    let (locks, pool) = db.fresh(4);
    let key = unique_key();
    let outer = locks.acquire(&key, FIVE_MIN).await.unwrap();
    assert_eq!(in_use(&pool), 1);
    let (inner, during) = tokio::join!(
        tokio::time::timeout(Duration::from_secs(1), locks.acquire(&key, FIVE_MIN)),
        async {
            tokio::time::sleep(Duration::from_millis(500)).await;
            in_use(&pool)
        }
    );
    assert!(inner.is_err(), "the same task's second acquire waited");
    assert_eq!(during, 2);
    assert!(outer.is_held().await);
    println!(
        "[{:?}]   inner acquire: still waiting after 1 s, {during} connections lent meanwhile",
        db.dialect
    );
    outer.release().await;
    pool_settles(&pool, pool.size(), 0).await;
}

/// Java: an inner lease closed leaves the outer's lock held. Rust: there is no inner lease (the
/// same task's try gets `None`); the outer's lock stays held.
async fn reentry_inner_close_should_not_release_underlying_lock(db: &Db) {
    let key = unique_key();
    let outer = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(no_inner_lease(db, &key, FIVE_MIN).await);
    assert!(outer.is_held().await);
    assert!(!db.other_can_acquire(&key).await);
    outer.release().await;
}

/// Java: the outer closed first, the inner still holds the key until it closes. Rust: no inner
/// lease; the outer's release frees the key at once.
async fn reentry_outer_close_first_should_keep_lock_held_until_inner_closes(db: &Db) {
    let key = unique_key();
    let outer = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(no_inner_lease(db, &key, FIVE_MIN).await);
    outer.release().await;
    assert!(db.other_can_acquire(&key).await);
}

/// Java: an inner 50 ms hold is ignored. Rust: no inner lease to hold it; the outer still holds
/// the key after 200 ms.
async fn reentry_inner_max_hold_should_be_ignored(db: &Db) {
    let key = unique_key();
    let outer = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(no_inner_lease(db, &key, Duration::from_millis(50)).await);
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert!(outer.is_held().await);
    assert!(!db.other_can_acquire(&key).await);
    outer.release().await;
}

/// A task of its own (and a thread, through the blocking API) is another holder: it can't have
/// the key.
async fn reentry_child_thread_should_be_a_different_identity_and_block(db: &Db) {
    let key = unique_key();
    let outer = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(!db.other_can_acquire(&key).await);
    let (lock, k) = (db.lock.clone(), key.clone());
    let child = tokio::task::spawn_blocking(move || {
        std::thread::spawn(move || {
            ekbatan::blocking::KeyedLockProvider::try_acquire(&*lock, &k, Duration::ZERO, FIVE_MIN)
                .unwrap()
                .is_some()
        })
        .join()
        .unwrap()
    })
    .await
    .unwrap();
    assert!(!child);
    assert!(outer.is_held().await);
    outer.release().await;
}

/// Java: the same thread's zero-wait try gets a lease at once. Rust: `None`.
async fn reentry_try_acquire_should_succeed_immediately_with_zero_wait(db: &Db) {
    let key = unique_key();
    let outer = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(no_inner_lease(db, &key, FIVE_MIN).await);
    assert!(outer.is_held().await);
    outer.release().await;
}

/// Java: an inner lease closed three times counts down once. Rust: no inner lease, and a lease
/// can't be released twice (`release` takes it); the outer's one release frees the key.
async fn reentry_inner_close_should_be_idempotent(db: &Db) {
    let key = unique_key();
    let outer = db.lock.acquire(&key, FIVE_MIN).await.unwrap();
    assert!(no_inner_lease(db, &key, FIVE_MIN).await);
    assert!(outer.is_held().await);
    assert!(!db.other_can_acquire(&key).await);
    outer.release().await;
    assert!(db.other_can_acquire(&key).await);
}

/// The task holding `key` asks for it again, without waiting: `None` (Java's re-entry would
/// give a lease).
async fn no_inner_lease(db: &Db, key: &str, max_hold: Duration) -> bool {
    db.lock
        .try_acquire(key, Duration::ZERO, max_hold)
        .await
        .unwrap()
        .is_none()
}

// ================================================================== KeyedReentrantHolderTest

/// Java: the watchdog releases at `maxHold` with the WATCHDOG reason; the lease is no longer
/// held and the key can't be re-entered. Rust's watchdog is the lease's own: the reason shows in
/// its WARN, and the key is free to the next caller. No database: the in-process provider.
#[tokio::test(flavor = "multi_thread")]
async fn watchdog_fires_with_the_watchdog_reason() {
    logs();
    let locks = InProcessKeyedLockProvider::new();
    let key = unique_key();
    let lease = locks
        .acquire(&key, Duration::from_millis(50))
        .await
        .unwrap();
    let until = Instant::now() + Duration::from_secs(10);
    while lease.is_held().await {
        assert!(Instant::now() < until, "the watchdog never fired");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_logged(
        &key,
        "WARN",
        "force-released: held longer than its max hold",
    )
    .await;
    let next = locks
        .try_acquire(&key, Duration::ZERO, FIVE_MIN)
        .await
        .unwrap();
    assert!(next.is_some());
}

/// Java: a release that fails inside the watchdog is logged, not thrown out of its thread. Here
/// the watchdog's unlock fails on a live connection: an ERROR naming the key, through the log;
/// no panic; the provider still works.
async fn watchdog_release_failure_does_not_escape_the_watchdog_thread(db: &Db) {
    let key = unique_key();
    let panics = PANICS.load(Ordering::SeqCst);
    // The proxy stays up to the end: the provider's next connection goes through it.
    let (pool, locks, _proxy) = match db.dialect {
        Dialect::Sqlite => {
            let (locks, pool) = db.fresh_with(4, &[("busy_timeout", "0")]);
            let lease = locks
                .acquire(&key, Duration::from_millis(300))
                .await
                .unwrap();
            let writer = db.write_lock().await;
            wait_until_released(&lease).await;
            writer.run("ROLLBACK").await;
            (pool, locks, None)
        }
        _ => {
            let (locks, pool, proxy) = db.proxied(4).await;
            let lease = locks
                .acquire(&key, Duration::from_millis(300))
                .await
                .unwrap();
            let proxy = proxy.unwrap();
            proxy.answer(db.unlock_marker(), db.failing());
            wait_until_released(&lease).await;
            (pool, locks, Some(proxy))
        }
    };
    assert_logged(&key, "ERROR", "could not be released").await;
    // Then the watchdog's own WARN, as after any release at max_hold: the failed release's
    // connection is closed, and the lock is free (SQLite's row ran out at max_hold).
    assert_logged(&key, "WARN", "force-released").await;
    assert_eq!(PANICS.load(Ordering::SeqCst), panics, "a panic escaped");
    pool_settles(&pool, 0, 0).await;
    let after = locks
        .try_acquire(&unique_key(), Duration::ZERO, ONE_HOUR)
        .await
        .unwrap();
    assert!(after.is_some(), "the provider still works");
    after.unwrap().release().await;
}

async fn wait_until_released(lease: &AsyncLease) {
    let until = Instant::now() + Duration::from_secs(10);
    while lease.is_held().await {
        assert!(Instant::now() < until, "the watchdog never fired");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

// ================================================================== WalletDepositLockingIntegrationTest

/// Java's setup: the wallet's repository and actions on a migrated database, and the lock on a
/// pool of its own.
struct WalletApp {
    wallets: Arc<WalletRepository>,
    executor: Arc<AsyncActionExecutor>,
    locks: Arc<SqlKeyedLockProvider>,
}

impl WalletApp {
    async fn start(db: &Db) -> WalletApp {
        let registry = db.cluster.registry().await;
        let wallets = Arc::new(WalletRepository::new(registry.clone()));
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let actions = ActionRegistry::builder()
            .with_action(WalletCreateAction {
                clock: clock.clone(),
            })
            .with_action(WalletDepositMoneyAction {
                wallet_repository: wallets.clone(),
            })
            .build();
        let executor = AsyncActionExecutor::builder()
            .namespace("test.keyed_lock_provider")
            .database_registry(registry)
            .action_registry(actions)
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets.clone())
                    .build(),
            )
            .clock(clock)
            .build()
            .expect("an executor");
        let (locks, _pool) = db.fresh(16);
        WalletApp {
            wallets,
            executor: Arc::new(executor),
            locks: Arc::new(locks),
        }
    }

    async fn create_wallet(&self, initial_balance: Decimal) -> Wallet {
        self.executor
            .execute::<WalletCreateAction>(
                Some("test-user"),
                wallet_create_action::Params {
                    country_code: None,
                    owner_id: Uuid::new_v4(),
                    currency: "EUR".to_owned(),
                    initial_balance,
                },
            )
            .await
            .unwrap()
    }
}

fn deposit(wallet_id: ShardedId<Wallet>, amount: Decimal) -> wallet_deposit_money_action::Params {
    wallet_deposit_money_action::Params {
        wallet_id,
        amount,
        recipient: None,
    }
}

/// The lease wraps the whole `execute`: the action and its commit.
async fn deposit_succeeds_when_lock_is_uncontested(app: &WalletApp) {
    let wallet = app.create_wallet(Decimal::new(10000, 2)).await;
    let lease = app
        .locks
        .acquire(&format!("wallet:{}", wallet.id()), Duration::from_secs(10))
        .await
        .unwrap();
    let updated = app
        .executor
        .execute::<WalletDepositMoneyAction>(
            Some("test-user"),
            deposit(*wallet.id(), Decimal::new(2550, 2)),
        )
        .await
        .unwrap();
    lease.release().await;
    assert_eq!(*updated.balance(), Decimal::new(12550, 2));
    let stored = app.wallets.get_by_id(wallet.id()).await.unwrap();
    assert_eq!(*stored.balance(), Decimal::new(12550, 2));
}

/// `acquire` has no wait limit: a deposit behind another holder waits until it lets go.
async fn broken_acquire_blocks_indefinitely_when_lock_held_elsewhere(app: &WalletApp) {
    let wallet = app.create_wallet(Decimal::new(10000, 2)).await;
    let key = format!("wallet:{}", wallet.id());
    let held_by_other = app
        .locks
        .acquire(&key, Duration::from_secs(60))
        .await
        .unwrap();
    let deposit = {
        let (locks, executor, wallet_id) = (app.locks.clone(), app.executor.clone(), *wallet.id());
        tokio::spawn(async move {
            let lease = locks.acquire(&key, Duration::from_secs(10)).await.unwrap();
            let updated = executor
                .execute::<WalletDepositMoneyAction>(
                    Some("test-user"),
                    deposit(wallet_id, Decimal::new(1000, 2)),
                )
                .await;
            lease.release().await;
            updated
        })
    };
    tokio::time::sleep(Duration::from_millis(750)).await;
    assert!(
        !deposit.is_finished(),
        "the caller should still be blocked while the other holder owns the lock"
    );
    held_by_other.release().await;
    let updated = tokio::time::timeout(Duration::from_secs(10), deposit)
        .await
        .expect("done within 10 s")
        .unwrap()
        .unwrap();
    assert_eq!(*updated.balance(), Decimal::new(11000, 2));
}

// ================================================================== no database

/// Providers of a database nobody listens on (for SQLite, a file in a folder that doesn't
/// exist): anything that reaches for a connection fails.
fn nowhere(dialect: Dialect) -> SqlKeyedLockProvider {
    let url = match dialect {
        Dialect::Postgres => "postgres://127.0.0.1:1/none",
        Dialect::MySql | Dialect::MariaDb => "mysql://127.0.0.1:1/none",
        Dialect::Sqlite => "sqlite:///no/such/folder/locks.db",
    };
    let mut config = DataSourceConfig::new(dialect, url, 1);
    if dialect != Dialect::Sqlite {
        config.username = Some("nobody".to_owned());
    }
    config.pool_timeout = Some(Duration::from_secs(2));
    SqlKeyedLockProvider::new(ConnectionProvider::from_config(&config).unwrap())
}

/// Java: `IllegalArgumentException` naming maxHold. Rust: `Error::Invalid` naming max_hold,
/// before any connection is taken (these providers have none to give).
#[tokio::test(flavor = "multi_thread")]
async fn acquire_should_reject_zero_max_hold() {
    for dialect in ALL {
        let refused = nowhere(dialect).acquire("k", Duration::ZERO).await;
        assert!(
            matches!(&refused, Err(Error::Invalid(m)) if m.contains("max_hold")),
            "{dialect:?}: {:?}",
            refused.map(drop)
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn try_acquire_should_reject_zero_max_hold() {
    for dialect in ALL {
        let refused = nowhere(dialect)
            .try_acquire("k", ONE_SECOND, Duration::ZERO)
            .await;
        assert!(
            matches!(&refused, Err(Error::Invalid(m)) if m.contains("max_hold")),
            "{dialect:?}: {:?}",
            refused.map(|lease| lease.is_some())
        );
    }
}

/// Java: an unreachable database is a `LockAcquisitionException` naming the key, with the
/// pool's failure as its cause. Rust: `Error::Lock` for the key, with `Error::Pool`.
#[tokio::test(flavor = "multi_thread")]
async fn connection_acquisition_failure_should_surface_as_lock_acquisition_exception() {
    for dialect in ALL {
        let failed = nowhere(dialect)
            .try_acquire("k", ONE_SECOND, ONE_HOUR)
            .await
            .map(|lease| lease.is_some());
        let text = assert_lock_error(&failed, "k", |source| {
            matches!(source.downcast_ref::<Error>(), Some(Error::Pool(_)))
        });
        println!("[{dialect:?}] {text}");
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn acquire_should_translate_connection_acquisition_failure_too() {
    for dialect in ALL {
        let failed = nowhere(dialect).acquire("k", ONE_HOUR).await.map(drop);
        assert_lock_error(&failed, "k", |source| {
            matches!(source.downcast_ref::<Error>(), Some(Error::Pool(_)))
        });
    }
}

// ================================================================== helpers

/// Java's `uniqueKey()`.
fn unique_key() -> String {
    format!("test-key-{}", Uuid::new_v4())
}

/// A pool's connections lent out now: Hikari's active connections.
fn in_use(pool: &ConnectionProvider) -> u32 {
    pool.size() - pool.idle() as u32
}

/// Waits up to 2 s (Java's `assertActiveConnectionsEventually`) for the pool to have `open`
/// connections open, `lent` of them lent out.
async fn pool_settles(pool: &ConnectionProvider, open: u32, lent: u32) {
    let until = Instant::now() + Duration::from_secs(2);
    while (pool.size(), in_use(pool)) != (open, lent) {
        assert!(
            Instant::now() < until,
            "the pool has {} open, {} lent; expected {open} and {lent}",
            pool.size(),
            in_use(pool)
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Opens the pool's connection before a case makes a statement fail, so that what happens to
/// it shows.
async fn warm(locks: &SqlKeyedLockProvider) {
    let lease = locks
        .try_acquire(&unique_key(), Duration::ZERO, ONE_HOUR)
        .await
        .unwrap()
        .expect("free");
    lease.release().await;
}

/// `result` is `Error::Lock` for `key`, whose source passes `source_is`; its text names the key.
fn assert_lock_error<T: std::fmt::Debug>(
    result: &Result<T, Error>,
    key: &str,
    source_is: impl Fn(&(dyn std::error::Error + Send + Sync + 'static)) -> bool,
) -> String {
    match result {
        Err(error @ Error::Lock { key: named, source }) => {
            assert_eq!(named, key);
            assert!(source_is(&**source), "{source:?}");
            let text = error.to_string();
            assert!(text.contains(&format!("'{key}'")), "{text}");
            text
        }
        other => panic!("not a lock error: {other:?}"),
    }
}

/// The pool's next borrower's `lock_timeout` (PostgreSQL).
async fn lock_timeout_seen(pool: &ConnectionProvider) -> String {
    pool.db()
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
            "current_setting('lock_timeout')",
        )))
        .await
        .unwrap()
}

fn pg_lock(key: &str) -> String {
    format!("SELECT pg_advisory_lock({})", lock_key_hash(key))
}

fn mysql_name(key: &str) -> String {
    format!("{:x}", lock_key_hash(key) as u64)
}

/// What the server is sent instead of a statement to answer NULL in its `value`, or 0.
const NULL_ANSWER: &str = "SELECT CAST(NULL AS SIGNED) AS value";
const ZERO_ANSWER: &str = "SELECT CAST(0 AS SIGNED) AS value";

/// The test's database: one server, the wallet example's tables migrated, with Java's
/// `provider` and `lock` on it.
struct Db {
    dialect: Dialect,
    /// The one database, as a cluster of one shard, for the wallet cases.
    cluster: Cluster,
    server: Arc<Server>,
    database: String,
    /// Java's `provider`: the pool the shared `lock` runs on, 16 connections.
    provider: ConnectionProvider,
    /// Java's `lock`.
    lock: Arc<SqlKeyedLockProvider>,
}

impl Db {
    async fn start(dialect: Dialect) -> Db {
        let server = Arc::new(start_one(dialect).await);
        let database = server.first_database.to_owned();
        let cluster = Cluster {
            dialect,
            shards: vec![ShardDatabase {
                shard: GLOBAL,
                server: server.clone(),
                database: database.clone(),
            }],
        };
        // The wallet's tables first: the migrator refuses a database with tables of its own.
        cluster.migrate().await;
        if dialect == Dialect::Sqlite {
            // SQLite's lock is a row of the app's own table.
            server.run_sql(&database, SQLITE_KEYED_LOCKS_TABLE).await;
        }
        let mut config = server.config(&database);
        config.maximum_pool_size = 16;
        let provider = ConnectionProvider::from_config(&config).unwrap();
        Db {
            dialect,
            cluster,
            lock: Arc::new(SqlKeyedLockProvider::new(provider.clone())),
            provider,
            server,
            database,
        }
    }

    fn fresh(&self, size: u32) -> (SqlKeyedLockProvider, ConnectionProvider) {
        self.fresh_with(size, &[])
    }

    /// A provider on a pool of its own (Java's `newProvider(jdbc.connection)`), so its counts
    /// are the case's alone.
    fn fresh_with(
        &self,
        size: u32,
        properties: &[(&str, &str)],
    ) -> (SqlKeyedLockProvider, ConnectionProvider) {
        let mut config = self.server.config(&self.database);
        config.maximum_pool_size = size;
        for (name, value) in properties {
            config
                .data_source_properties
                .push(((*name).to_owned(), (*value).to_owned()));
        }
        let pool = ConnectionProvider::from_config(&config).unwrap();
        (SqlKeyedLockProvider::new(pool.clone()), pool)
    }

    /// As `fresh`, with the proxy between the pool and the server (none on SQLite).
    async fn proxied(
        &self,
        size: u32,
    ) -> (SqlKeyedLockProvider, ConnectionProvider, Option<Proxy>) {
        if self.dialect == Dialect::Sqlite {
            let (locks, pool) = self.fresh(size);
            return (locks, pool, None);
        }
        let mut config = self.server.config(&self.database);
        config.maximum_pool_size = size;
        let port = port_of(&config.url);
        let proxy = Proxy::start(self.dialect, port).await;
        config.url = config
            .url
            .replacen(&format!(":{port}/"), &format!(":{}/", proxy.port), 1);
        // No TLS, so the proxy can read the statements.
        let off = match self.dialect {
            Dialect::Postgres => "disable",
            _ => "DISABLED",
        };
        config
            .data_source_properties
            .push(("sslmode".to_owned(), off.to_owned()));
        let pool = ConnectionProvider::from_config(&config).unwrap();
        (SqlKeyedLockProvider::new(pool.clone()), pool, Some(proxy))
    }

    async fn run_sql(&self, sql: &str) {
        self.server.run_sql(&self.database, sql).await;
    }

    async fn numbers(&self, sql: &str) -> Vec<i64> {
        self.server.numbers(&self.database, sql).await
    }

    /// SQLite: another connection holds the file's write lock until it rolls back.
    async fn write_lock(&self) -> Session {
        let session = self.server.session(&self.database).await;
        session.run("BEGIN IMMEDIATE").await;
        session
    }

    /// Whether another caller can take `key` now (Java's `otherThreadCanAcquire`): a task of its
    /// own, on the shared provider, taking it without waiting and letting go.
    async fn other_can_acquire(&self, key: &str) -> bool {
        self.other_tries(key, Duration::ZERO).await.0
    }

    /// Whether another caller gets `key` within 2 s: the server frees a closed connection's
    /// locks a moment after the close.
    async fn freed(&self, key: &str) -> bool {
        self.other_tries(key, Duration::from_secs(2)).await.0
    }

    /// Another task tries for `key`, waiting up to `wait`: whether it got it, and how long it took.
    async fn other_tries(&self, key: &str, wait: Duration) -> (bool, Duration) {
        let (lock, key) = (self.lock.clone(), key.to_owned());
        tokio::spawn(async move {
            let started = Instant::now();
            let lease = lock.try_acquire(&key, wait, FIVE_MIN).await.unwrap();
            let elapsed = started.elapsed();
            let got = lease.is_some();
            if let Some(lease) = lease {
                lease.release().await;
            }
            (got, elapsed)
        })
        .await
        .unwrap()
    }

    /// The session holding `key`: PostgreSQL's backend pid, MySQL's and MariaDB's connection
    /// id. SQLite's lock is a row, held by no session.
    async fn holder_of(&self, key: &str) -> Option<i64> {
        let sql = match self.dialect {
            Dialect::Postgres => {
                let h = lock_key_hash(key) as u64;
                format!(
                    "SELECT pid::int8 FROM pg_locks WHERE locktype = 'advisory' AND granted \
                     AND classid = '{}'::oid AND objid = '{}'::oid AND objsubid = 1",
                    h >> 32,
                    h & 0xffff_ffff
                )
            }
            Dialect::MySql | Dialect::MariaDb => {
                format!("SELECT CAST(IS_USED_LOCK('{}') AS SIGNED)", mysql_name(key))
            }
            Dialect::Sqlite => return None,
        };
        Some(self.numbers(&sql).await[0])
    }

    /// The session a pool of one connection lends next.
    async fn next_borrower(&self, pool: &ConnectionProvider) -> i64 {
        let sql = match self.dialect {
            Dialect::Postgres => "pg_backend_pid()::int8",
            _ => "CAST(CONNECTION_ID() AS SIGNED)",
        };
        pool.db()
            .get_result::<i64, _>(diesel::select(diesel::dsl::sql::<BigInt>(sql)))
            .await
            .unwrap()
    }

    /// What a lock on a free `key` sends for a wait of `millis` (Java's `verify(setStmt)` and
    /// `verify(getLockStmt).setDouble(2, ...)`).
    fn sent_for_wait(&self, key: &str, millis: u64) -> Vec<String> {
        match self.dialect {
            Dialect::Postgres => vec![
                format!("SET lock_timeout = {millis}"),
                pg_lock(key),
                "SET lock_timeout = 0".to_owned(),
            ],
            _ => vec![self.get_lock(key, &(millis as f64 / 1000.0).to_string())],
        }
    }

    fn get_lock(&self, key: &str, seconds: &str) -> String {
        format!(
            "SELECT CAST(GET_LOCK('{}', {seconds}) AS SIGNED) AS value",
            mysql_name(key)
        )
    }

    fn unlock(&self, key: &str) -> String {
        match self.dialect {
            Dialect::Postgres => format!(
                "SELECT pg_advisory_unlock({})::int::int8 AS value",
                lock_key_hash(key)
            ),
            _ => format!(
                "SELECT CAST(RELEASE_LOCK('{}') AS SIGNED) AS value",
                mysql_name(key)
            ),
        }
    }

    /// A piece of every statement that asks for a lock with a wait.
    fn lock_statement_marker(&self) -> &'static str {
        match self.dialect {
            Dialect::Postgres => "SELECT pg_advisory_lock(",
            _ => "GET_LOCK(",
        }
    }

    fn unlock_marker(&self) -> &'static str {
        match self.dialect {
            Dialect::Postgres => "pg_advisory_unlock(",
            _ => "RELEASE_LOCK(",
        }
    }

    /// A short statement that fails on a live connection: Java's `doThrow(new SQLException())`.
    fn failing(&self) -> &'static str {
        match self.dialect {
            Dialect::Postgres => "SELECT 1/0",
            _ => "SELECT 1 FROM nowhere",
        }
    }
}

// ================================================================== the proxy

/// A TCP proxy between a lock provider's pool and the server: Java's `JdbcMocks`. It reads each
/// statement every connection sends (Java's `verify`), and can send the server another
/// statement instead, padded to the same length (Java's `thenReturn` and `doThrow`: one that
/// answers NULL or 0, or one that fails). PostgreSQL's and MySQL's wire formats, TLS off.
struct Proxy {
    port: u16,
    seen: Arc<Mutex<Seen>>,
    accepting: tokio::task::JoinHandle<()>,
}

#[derive(Default)]
struct Seen {
    /// Each statement sent through, as the client sent it, with its connection's number.
    statements: Vec<(usize, String)>,
    /// Each rule answers the next statement containing its first text with its second, once.
    answers: Vec<(String, String)>,
    connections: usize,
}

impl Drop for Proxy {
    fn drop(&mut self) {
        self.accepting.abort();
    }
}

impl Proxy {
    async fn start(dialect: Dialect, server_port: u16) -> Proxy {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Seen::default()));
        let shared = seen.clone();
        let accepting = tokio::spawn(async move {
            while let Ok((client, _)) = listener.accept().await {
                let seen = shared.clone();
                tokio::spawn(async move {
                    if let Ok(server) = TcpStream::connect(("127.0.0.1", server_port)).await {
                        relay(dialect, client, server, seen).await;
                    }
                });
            }
        });
        Proxy {
            port,
            seen,
            accepting,
        }
    }

    /// The statements sent so far about a lock, in order.
    fn lock_statements(&self) -> Vec<String> {
        self.seen
            .lock()
            .unwrap()
            .statements
            .iter()
            .filter(|(_, sql)| {
                let upper = sql.to_ascii_uppercase();
                ["ADVISORY", "LOCK_TIMEOUT", "GET_LOCK", "RELEASE_LOCK"]
                    .iter()
                    .any(|word| upper.contains(word))
            })
            .map(|(_, sql)| sql.clone())
            .collect()
    }

    /// Forgets the statements sent so far.
    fn clear(&self) {
        self.seen.lock().unwrap().statements.clear();
    }

    /// The next statement containing `containing` reaches the server as `instead`.
    fn answer(&self, containing: &str, instead: &str) {
        self.seen
            .lock()
            .unwrap()
            .answers
            .push((containing.to_owned(), instead.to_owned()));
    }
}

async fn relay(dialect: Dialect, client: TcpStream, server: TcpStream, seen: Arc<Mutex<Seen>>) {
    let number = {
        let mut seen = seen.lock().unwrap();
        seen.connections += 1;
        seen.connections
    };
    let (mut from_client, mut to_client) = client.into_split();
    let (mut from_server, mut to_server) = server.into_split();
    let back = tokio::spawn(async move {
        let _ = tokio::io::copy(&mut from_server, &mut to_client).await;
    });
    let mut pending = Vec::new();
    // PostgreSQL's first messages (TLS request, startup) have no type byte.
    let mut started = false;
    let mut chunk = vec![0u8; 64 * 1024];
    'reading: loop {
        let read = match from_client.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(read) => read,
        };
        pending.extend_from_slice(&chunk[..read]);
        while let Some(length) = message_length(dialect, &pending, started) {
            let mut message: Vec<u8> = pending.drain(..length).collect();
            if dialect == Dialect::Postgres && !started {
                let code = u32::from_be_bytes(message[4..8].try_into().unwrap());
                started = !matches!(code, 80877103 | 80877104);
            }
            if let Some((start, end)) = sql_span(dialect, &message) {
                let sql = String::from_utf8_lossy(&message[start..end]).into_owned();
                let instead = {
                    let mut seen = seen.lock().unwrap();
                    let rule = seen
                        .answers
                        .iter()
                        .position(|(containing, _)| sql.contains(containing.as_str()));
                    let instead = rule.map(|i| seen.answers.remove(i).1);
                    seen.statements.push((number, sql));
                    instead
                };
                if let Some(instead) = instead {
                    let mut text = instead.into_bytes();
                    assert!(text.len() <= end - start, "the answer is longer");
                    text.resize(end - start, b' ');
                    message[start..end].copy_from_slice(&text);
                }
            }
            if to_server.write_all(&message).await.is_err() {
                break 'reading;
            }
        }
    }
    back.abort();
}

/// The length of the first whole message in `bytes`, once it has all arrived.
fn message_length(dialect: Dialect, bytes: &[u8], started: bool) -> Option<usize> {
    let length = match dialect {
        // A length counting itself, after the type byte once past the startup message.
        Dialect::Postgres if !started => {
            u32::from_be_bytes(bytes.get(0..4)?.try_into().ok()?) as usize
        }
        Dialect::Postgres => 1 + u32::from_be_bytes(bytes.get(1..5)?.try_into().ok()?) as usize,
        // MySQL's packets: a three-byte length, a sequence number, then the rest.
        _ => {
            let head = bytes.get(0..4)?;
            4 + (head[0] as usize | (head[1] as usize) << 8 | (head[2] as usize) << 16)
        }
    };
    (bytes.len() >= length).then_some(length)
}

/// Where the SQL of a message is: PostgreSQL's Query and Parse, MySQL's COM_QUERY and
/// COM_STMT_PREPARE (a command begins its exchange, sequence 0).
fn sql_span(dialect: Dialect, message: &[u8]) -> Option<(usize, usize)> {
    match dialect {
        Dialect::Postgres => {
            let start = match *message.first()? {
                b'Q' => 5,
                b'P' => 5 + message.get(5..)?.iter().position(|b| *b == 0)? + 1,
                _ => return None,
            };
            let end = start + message.get(start..)?.iter().position(|b| *b == 0)?;
            Some((start, end))
        }
        _ => (message.get(3) == Some(&0) && matches!(message.get(4), Some(0x03 | 0x16)))
            .then_some((5, message.len())),
    }
}

// ================================================================== the log lines

static LOGS: OnceLock<Arc<Mutex<Vec<String>>>> = OnceLock::new();
/// Panics anywhere in this test binary, counted (and printed as usual).
static PANICS: AtomicUsize = AtomicUsize::new(0);

/// Every log line of this test binary, as "LEVEL target: message".
fn logs() -> Arc<Mutex<Vec<String>>> {
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            PANICS.fetch_add(1, Ordering::SeqCst);
            previous(info);
        }));
    });
    LOGS.get_or_init(|| {
        let logs = Arc::new(Mutex::new(Vec::new()));
        tracing::subscriber::set_global_default(Capture(logs.clone())).unwrap();
        logs
    })
    .clone()
}

fn logged_about(key: &str) -> Vec<String> {
    let logs = logs();
    let logs = logs.lock().unwrap();
    logs.iter().filter(|l| l.contains(key)).cloned().collect()
}

/// A line at `level` about `key` saying `says` is logged within 2 s.
async fn assert_logged(key: &str, level: &str, says: &str) {
    let until = Instant::now() + Duration::from_secs(2);
    loop {
        let logged = logged_about(key);
        if logged
            .iter()
            .any(|l| l.starts_with(level) && l.contains(says))
        {
            return;
        }
        assert!(
            Instant::now() < until,
            "no {level} line saying {says:?}: {logged:?}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

struct Capture(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for Capture {
    fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
        true
    }
    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }
    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
    fn event(&self, event: &tracing::Event<'_>) {
        struct Message(String);
        impl tracing::field::Visit for Message {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }
        let mut message = Message(String::new());
        event.record(&mut message);
        let line = format!(
            "{} {}: {}",
            event.metadata().level(),
            event.metadata().target(),
            message.0
        );
        self.0.lock().unwrap().push(line);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}
