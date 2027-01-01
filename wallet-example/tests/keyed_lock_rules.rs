//! What the keyed-locks page promises beyond `keyed_locks.rs`: no provider lets a holder back in;
//! where a lock lives (PostgreSQL: one database; MySQL and MariaDB: the whole server; SQLite: one
//! file); a used-up lock pool; SQLite's lock row and a holder that died; how soon a waiter sees a
//! release; the warning logged at `max_hold`; and the in-process provider's order.

mod common;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use ekbatan::aio::{AsyncKeyedLockProvider, AsyncLease};
use ekbatan::keyed_lock::{
    InProcessKeyedLockProvider, RedisKeyedLockProvider, SQLITE_KEYED_LOCKS_TABLE,
    SqlKeyedLockProvider, lock_key_hash,
};
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error};
use testcontainers_modules::testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{GenericImage, ImageExt};

use common::{GLOBAL, capture_logs, logged, start};

const LONG: Duration = Duration::from_secs(60);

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
    capture_logs();
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let server = &cluster.shard(GLOBAL).server;
    let here = cluster.shard(GLOBAL).database.clone();
    // A second database on the same server; on SQLite, a second file in the same folder.
    let there = match dialect {
        Dialect::Sqlite => "locks_elsewhere.db".to_owned(),
        _ => {
            server
                .run_sql(&here, "CREATE DATABASE locks_elsewhere")
                .await;
            "locks_elsewhere".to_owned()
        }
    };
    if dialect == Dialect::Sqlite {
        server.run_sql(&here, SQLITE_KEYED_LOCKS_TABLE).await;
        server.run_sql(&there, SQLITE_KEYED_LOCKS_TABLE).await;
    }
    let provider = |config: DataSourceConfig| {
        SqlKeyedLockProvider::new(ConnectionProvider::from_config(&config).unwrap())
    };
    let locks = provider(server.config(&here));

    // Not re-entrant: the holder's own second try for its key waits like anyone else's.
    let held = locks.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        locks
            .try_acquire("wallet:1", Duration::from_millis(300), LONG)
            .await
            .unwrap()
            .is_none()
    );
    say("not re-entrant: the holder's own try for its key came back None");

    // Where the lock lives: another database on the same server (another file on SQLite).
    let elsewhere = provider(server.config(&there));
    let other = elsewhere
        .try_acquire("wallet:1", Duration::ZERO, LONG)
        .await
        .unwrap();
    match dialect {
        // GET_LOCK's names are the server's.
        Dialect::MySql | Dialect::MariaDb => assert!(other.is_none()),
        // An advisory lock is its database's; SQLite's row is its file's.
        _ => assert!(other.is_some()),
    }
    let shared = other.is_none();
    if let Some(other) = other {
        other.release().await;
    }
    held.release().await;
    say(&format!(
        "held in one database, the key in another database on the server was {}",
        if shared { "taken too" } else { "free" }
    ));

    // A waiter in another "instance" gets the key soon after the release.
    let held = locks.acquire("wallet:2", LONG).await.unwrap();
    let waiting = provider(server.config(&here));
    let waiter = tokio::spawn(async move {
        let lease = waiting.acquire("wallet:2", LONG).await.unwrap();
        let got = Instant::now();
        lease.release().await;
        got
    });
    tokio::time::sleep(Duration::from_millis(600)).await;
    let released = Instant::now();
    held.release().await;
    let after = waiter.await.unwrap().duration_since(released);
    assert!(after < Duration::from_millis(250), "{after:?}");
    say(&format!("a waiter got the key {after:?} after the release"));

    // A used-up lock pool: the next caller waits its pool_timeout for a connection, then gets
    // Error::Lock with the pool's error, even for a try with no wait for the key.
    let mut one = server.config(&here);
    one.maximum_pool_size = 1;
    one.pool_timeout = Some(Duration::from_millis(500));
    let tight = provider(one);
    let held = tight.acquire("wallet:3", LONG).await.unwrap();
    let started = Instant::now();
    let refused = tight.try_acquire("wallet:4", Duration::ZERO, LONG).await;
    let waited = started.elapsed();
    let Err(error) = refused else {
        panic!("{:?}", refused.map(|lease| lease.is_some()));
    };
    let text = error.to_string();
    assert!(
        text.starts_with("lock 'wallet:4' could not be acquired: no database connection: "),
        "{text}"
    );
    let Error::Lock { key, source } = error else {
        panic!("{text}");
    };
    assert_eq!(key, "wallet:4");
    assert!(
        matches!(source.downcast_ref::<Error>(), Some(Error::Pool(_))),
        "{source}"
    );
    assert!(
        waited >= Duration::from_millis(450) && waited < Duration::from_secs(5),
        "{waited:?}"
    );
    held.release().await;
    say(&format!(
        "pool of one in use: the next try waited {waited:?}, then: {text}"
    ));

    if dialect == Dialect::Sqlite {
        sqlite_rows(server, &here, &locks).await;
        say("the lock row: the key's number, an owner, max_hold from now in ms since 1970");
        say("a dead holder's row: the key stays taken until its time, then is taken over");
    }

    force_released(&locks, &format!("{dialect:?}:short")).await;
    say("at max_hold: is_held() false, and the warning logged");
}

/// SQLite's lock row, and a holder that died without releasing.
async fn sqlite_rows(server: &common::Server, database: &str, locks: &SqlKeyedLockProvider) {
    let before = epoch_millis();
    let lease = locks
        .acquire("wallet:abc", Duration::from_secs(10))
        .await
        .unwrap();
    let after = epoch_millis();
    let rows = server
        .rows(
            database,
            "SELECT lock_key, owner, locked_until FROM keyed_locks",
        )
        .await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    let number = |i: usize| -> i64 { rows[0][i].as_deref().unwrap().parse().unwrap() };
    assert_eq!(number(0), lock_key_hash("wallet:abc"));
    assert_eq!(number(0), -9133792321015084474);
    assert_ne!(number(1), 0);
    assert!(
        (before + 10_000..=after + 10_000).contains(&number(2)),
        "{} not in {}..={}",
        number(2),
        before + 10_000,
        after + 10_000
    );
    lease.release().await;
    assert!(
        server
            .rows(database, "SELECT lock_key FROM keyed_locks")
            .await
            .is_empty()
    );

    // A holder that died: its row stays until its time runs out, then the key is taken over.
    let dead = lock_key_hash("wallet:dead");
    let until = epoch_millis() + 1_500;
    server
        .run_sql(
            database,
            &format!(
                "INSERT INTO keyed_locks (lock_key, owner, locked_until) \
                 VALUES ({dead}, 42, {until})"
            ),
        )
        .await;
    assert!(
        locks
            .try_acquire("wallet:dead", Duration::ZERO, LONG)
            .await
            .unwrap()
            .is_none()
    );
    let lease = locks
        .try_acquire("wallet:dead", Duration::from_secs(5), LONG)
        .await
        .unwrap()
        .expect("taken over once its time ran out");
    assert!(epoch_millis() >= until);
    let owner = server
        .numbers(
            database,
            &format!("SELECT owner FROM keyed_locks WHERE lock_key = {dead}"),
        )
        .await;
    assert_eq!(owner.len(), 1);
    assert_ne!(owner[0], 42);
    lease.release().await;
}

/// At `max_hold` the lease is taken back, with a warning naming the key.
async fn force_released<P: AsyncKeyedLockProvider>(locks: &P, key: &str) {
    let lease: AsyncLease = locks
        .acquire(key, Duration::from_millis(200))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(700)).await;
    assert!(!lease.is_held().await);
    let line = format!("Lock '{key}' force-released: held longer than its max hold");
    assert!(
        logged()
            .lines()
            .any(|l| l.contains("WARN") && l.contains(&line)),
        "{}",
        logged()
    );
    lease.release().await;
}

fn epoch_millis() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64
}

/// The in-process provider: not re-entrant either, callers of one key served in the order they
/// came, and the same warning at `max_hold`.
#[tokio::test(flavor = "multi_thread")]
async fn in_process() {
    capture_logs();
    let locks = Arc::new(InProcessKeyedLockProvider::new());
    let held = locks.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        locks
            .try_acquire("wallet:1", Duration::from_millis(200), LONG)
            .await
            .unwrap()
            .is_none()
    );
    let order = Arc::new(Mutex::new(Vec::new()));
    let mut waiters = Vec::new();
    for i in 0..5 {
        let (locks, order) = (locks.clone(), order.clone());
        waiters.push(tokio::spawn(async move {
            let lease = locks.acquire("wallet:1", LONG).await.unwrap();
            order.lock().unwrap().push(i);
            tokio::time::sleep(Duration::from_millis(10)).await;
            lease.release().await;
        }));
        // In the queue before the next one comes.
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    held.release().await;
    for waiter in waiters {
        waiter.await.unwrap();
    }
    assert_eq!(*order.lock().unwrap(), vec![0, 1, 2, 3, 4]);
    force_released(&*locks, "in-process:short").await;
    println!(
        "[in-process] not re-entrant; five waiters served in the order they came; warning at max_hold"
    );
}

/// The Redis provider: not re-entrant either, and the same warning at `max_hold`.
#[tokio::test(flavor = "multi_thread")]
async fn on_redis() {
    capture_logs();
    let container = GenericImage::new("redis", "8.12-alpine")
        .with_exposed_port(6379.tcp())
        .with_wait_for(WaitFor::message_on_stdout("Ready to accept connections"))
        .with_cmd(["redis-server"])
        .start()
        .await
        .expect("Redis starts");
    let port = container.get_host_port_ipv4(6379).await.unwrap();
    let client = ekbatan::redis::Client::open(format!("redis://127.0.0.1:{port}/")).unwrap();
    let locks = RedisKeyedLockProvider::new(client);
    let held = locks.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        locks
            .try_acquire("wallet:1", Duration::from_millis(300), LONG)
            .await
            .unwrap()
            .is_none()
    );
    held.release().await;
    force_released(&locks, "redis:short").await;
    println!("[redis] not re-entrant; warning at max_hold");
}
