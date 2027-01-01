//! Keyed locks across "instances" (two pools on one database) on real databases.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ekbatan::aio::AsyncKeyedLockProvider;
use ekbatan::keyed_lock::{SQLITE_KEYED_LOCKS_TABLE, SqlKeyedLockProvider, lock_key_hash};
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};
use futures_util::FutureExt;
use testcontainers_modules::testcontainers::core::{IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{GenericImage, ImageExt};

use common::{Cluster, GLOBAL, start};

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

const LONG: Duration = Duration::from_secs(60);

async fn run(dialect: Dialect) {
    logs();
    let cluster = start(dialect).await;
    if dialect == Dialect::Sqlite {
        sqlite_table(&cluster).await;
    }
    let instance = || {
        let mut config = cluster.config(GLOBAL);
        config.maximum_pool_size = 12;
        SqlKeyedLockProvider::new(ConnectionProvider::from_config(&config).unwrap())
    };
    let (a, b) = (instance(), instance());
    let say = |what: &str| println!("[{dialect:?}] {what}");

    // Held by A: B can't have it, but can have another key.
    let held = a.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        b.try_acquire("wallet:1", Duration::ZERO, LONG)
            .await
            .unwrap()
            .is_none()
    );
    let other = b
        .try_acquire("wallet:2", Duration::ZERO, LONG)
        .await
        .unwrap();
    assert!(other.is_some());
    other.unwrap().release().await;
    let before = statements(&cluster).await;
    let started = Instant::now();
    assert!(
        b.try_acquire("wallet:1", Duration::from_millis(300), LONG)
            .await
            .unwrap()
            .is_none()
    );
    let waited = started.elapsed();
    let sent = statements(&cluster).await.zip(before).map(|(a, b)| a - b);
    match dialect {
        // MySQL rounds GET_LOCK's wait to whole seconds, so 0.3 s is no wait at all. It is
        // asked once, as Java and Python ask it, not again and again until the time is up.
        Dialect::MySql => assert!(waited < Duration::from_millis(250), "{waited:?}"),
        // MariaDB's GET_LOCK keeps the fraction: 0.3 s, not rounded to a second.
        Dialect::MariaDb => assert!(
            waited >= Duration::from_millis(250) && waited < Duration::from_millis(900),
            "{waited:?}"
        ),
        _ => assert!(
            waited >= Duration::from_millis(250) && waited < Duration::from_secs(3),
            "{waited:?}"
        ),
    }
    if let Some(sent) = sent {
        assert!(sent < 10, "a 300 ms wait sent {sent} statements");
    }
    let started = Instant::now();
    assert!(
        b.try_acquire("wallet:1", Duration::from_millis(700), LONG)
            .await
            .unwrap()
            .is_none()
    );
    let waited = started.elapsed();
    // MySQL rounds 0.7 s up to a second; the others wait what they're told.
    let least = match dialect {
        Dialect::MySql => Duration::from_millis(900),
        _ => Duration::from_millis(650),
    };
    assert!(
        waited >= least && waited < Duration::from_secs(3),
        "{waited:?}"
    );
    held.release().await;
    let mine = b
        .try_acquire("wallet:1", Duration::ZERO, LONG)
        .await
        .unwrap()
        .unwrap();
    mine.release().await;
    say("held by one instance: the other waits, times out, gets it once released; other keys free");

    // max_hold: never released, freed anyway.
    let forgotten = a
        .acquire("wallet:3", Duration::from_millis(300))
        .await
        .unwrap();
    let started = Instant::now();
    let next = b.acquire("wallet:3", LONG).await.unwrap();
    assert!(
        started.elapsed() < Duration::from_secs(6),
        "{:?}",
        started.elapsed()
    );
    // SQLite's row runs out by the clock, as a Redis key does, a moment before the lease's own
    // watchdog lets go; elsewhere the watchdog's release is what lets the waiter in.
    let watchdog = Instant::now() + Duration::from_secs(1);
    while forgotten.is_held().await && Instant::now() < watchdog {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert!(!forgotten.is_held().await);
    next.release().await;
    say("never released: freed by max_hold, the waiter gets it");

    // A dropped lease frees the lock.
    drop(a.acquire("wallet:4", LONG).await.unwrap());
    assert!(
        b.try_acquire("wallet:4", Duration::from_secs(2), LONG)
            .await
            .unwrap()
            .is_some()
    );
    say("dropped lease: lock freed");

    // A waiter given up (its future dropped) doesn't leak a lock granted later.
    let held = a.acquire("wallet:5", LONG).await.unwrap();
    let given_up =
        tokio::time::timeout(Duration::from_millis(200), b.acquire("wallet:5", LONG)).await;
    assert!(given_up.is_err());
    held.release().await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(
        instance()
            .try_acquire("wallet:5", Duration::from_secs(2), LONG)
            .await
            .unwrap()
            .is_some()
    );
    say("waiter given up mid-wait: its connection closed, no lock leaked");

    // Twenty tasks, two instances, one key: never two inside at once.
    let (a, b) = (Arc::new(a), Arc::new(b));
    let inside = Arc::new(AtomicU32::new(0));
    let most = Arc::new(AtomicU32::new(0));
    let mut tasks = Vec::new();
    for n in 0..20 {
        let locks = if n % 2 == 0 { a.clone() } else { b.clone() };
        let (inside, most) = (inside.clone(), most.clone());
        tasks.push(tokio::spawn(async move {
            let lease = locks.acquire("wallet:hot", LONG).await.unwrap();
            let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(20)).await;
            inside.fetch_sub(1, Ordering::SeqCst);
            lease.release().await;
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(most.load(Ordering::SeqCst), 1);
    say("20 tasks on 2 instances, one key: never two inside at once");

    // A lease dropped where no runtime can run its release (a plain thread) still frees the
    // lock: its connection is closed, not put back in the pool still holding it.
    let lease = a.acquire("wallet:7", LONG).await.unwrap();
    std::thread::spawn(move || drop(lease)).join().unwrap();
    assert!(
        b.try_acquire("wallet:7", Duration::from_secs(3), LONG)
            .await
            .unwrap()
            .is_some()
    );
    say("lease dropped on a thread with no runtime: lock freed");

    // A release cancelled part way (its future dropped mid-query) still frees the lock. The
    // first poll sends the query, and on a busy machine the answer can arrive within it: then
    // the release just finished. So try until one is cut off before the database answers.
    let cut_off = async {
        for _ in 0..20 {
            let lease = a.acquire("wallet:8", LONG).await.unwrap();
            if lease.release().now_or_never().is_none() {
                return true;
            }
        }
        false
    };
    assert!(cut_off.await, "a release waits for the database");
    assert!(
        b.try_acquire("wallet:8", Duration::from_secs(3), LONG)
            .await
            .unwrap()
            .is_some()
    );
    say("release cancelled part way: lock freed");

    // A wait too long to count is no limit, not a panic.
    assert!(
        b.try_acquire("wallet:9", Duration::MAX, LONG)
            .await
            .unwrap()
            .is_some()
    );
    say("Duration::MAX as the wait: no limit");

    // The holder's session killed: others get in, the lease can't know, its release logs it.
    // (SQLite has no session: its row is deleted instead, and the release finds it gone.)
    let lease = a.acquire("wallet:10", LONG).await.unwrap();
    kill_holder(&cluster, "wallet:10").await;
    assert!(
        b.try_acquire("wallet:10", Duration::from_secs(3), LONG)
            .await
            .unwrap()
            .is_some()
    );
    assert!(lease.is_held().await);
    lease.release().await;
    let logged = logged_about("wallet:10");
    let (level, says) = match dialect {
        Dialect::Sqlite => ("WARN", "was no longer held by its connection"),
        _ => ("ERROR", "could not be released"),
    };
    assert!(
        logged
            .iter()
            .any(|l| l.starts_with(level) && l.contains(says)),
        "{logged:?}"
    );
    say("holder's session killed: the others get in, and its release logs it");
}

/// SQLite's lock rows need the app's table: without it a lock says so, with the statement
/// that makes it; then the test makes it.
async fn sqlite_table(cluster: &Cluster) {
    let provider = SqlKeyedLockProvider::new(
        ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap(),
    );
    let refused = provider.acquire("wallet:0", LONG).await;
    let Err(ekbatan::Error::Lock { source, .. }) = refused else {
        panic!("a lock without its table: {:?}", refused.map(|_| ()));
    };
    assert!(
        matches!(
            source.downcast_ref::<ekbatan::Error>(),
            Some(ekbatan::Error::Invalid(m)) if m.contains(SQLITE_KEYED_LOCKS_TABLE)
        ),
        "{source}"
    );
    cluster.run_sql(GLOBAL, SQLITE_KEYED_LOCKS_TABLE).await;
}

/// SQLite's lock is a row a wait inserts: a wait given up while its INSERT runs may have taken
/// the row without ever hearing so. Such a row is deleted in the background, so the key is free
/// again at once, not only when its max hold runs out.
#[tokio::test(flavor = "multi_thread")]
async fn sqlite_waits_given_up_mid_insert_leave_no_row() {
    let cluster = start(Dialect::Sqlite).await;
    cluster.run_sql(GLOBAL, SQLITE_KEYED_LOCKS_TABLE).await;
    let locks = SqlKeyedLockProvider::new(
        ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap(),
    );
    let mut taken_unheard = 0;
    for round in 0..300u64 {
        let key = format!("wallet:given-up-{round}");
        // Given up somewhere in the first milliseconds: before, during or after the INSERT.
        let pause = Duration::from_micros(100 * (round % 20));
        if tokio::time::timeout(pause, locks.acquire(&key, LONG))
            .await
            .is_err()
        {
            let rows = number(
                &cluster,
                &format!(
                    "SELECT count(*) FROM keyed_locks WHERE lock_key = {}",
                    lock_key_hash(&key)
                ),
            )
            .await;
            taken_unheard += rows;
            // Free again soon: well before the minute the lock would hold.
            let free = locks
                .try_acquire(&key, Duration::from_secs(2), LONG)
                .await
                .unwrap();
            assert!(
                free.is_some(),
                "round {round}: the given-up wait kept the lock"
            );
            free.unwrap().release().await;
        }
    }
    println!("waits whose INSERT took the row unheard: {taken_unheard}");
}

/// A PostgreSQL answering in German (the stock image, with the German locale built inside it
/// before the server starts): a timed-out wait is still "busy", because the lock reads the
/// error's code (55P03), not its English message.
#[tokio::test(flavor = "multi_thread")]
async fn postgres_with_german_messages() {
    let ready = "database system is ready to accept connections";
    let container = GenericImage::new("postgres", "17")
        .with_entrypoint("sh")
        .with_exposed_port(5432.tcp())
        .with_wait_for(WaitFor::message_on_stderr(ready))
        .with_wait_for(WaitFor::message_on_stdout(ready))
        .with_env_var("POSTGRES_PASSWORD", "postgres")
        .with_cmd([
            "-c",
            "localedef -i de_DE -c -f UTF-8 de_DE.UTF-8 && exec docker-entrypoint.sh postgres",
        ])
        .start()
        .await
        .expect("PostgreSQL starts");
    let port = container.get_host_port_ipv4(5432).await.expect("a port");
    let url = format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres");
    let connect = || async {
        let (client, connection) = tokio_postgres::connect(&url, tokio_postgres::NoTls)
            .await
            .unwrap();
        tokio::spawn(connection);
        client
    };
    connect()
        .await
        .batch_execute("ALTER DATABASE postgres SET lc_messages TO 'de_DE.UTF-8'")
        .await
        .unwrap();
    // The server does answer in German now.
    let (one, two) = (connect().await, connect().await);
    one.batch_execute("SELECT pg_advisory_lock(7)")
        .await
        .unwrap();
    two.batch_execute("SET lock_timeout = 100").await.unwrap();
    let refused = two
        .batch_execute("SELECT pg_advisory_lock(7)")
        .await
        .unwrap_err();
    let refused = refused
        .as_db_error()
        .map_or_else(|| refused.to_string(), |e| e.message().to_owned());
    assert!(
        refused.contains("Sperre") && !refused.contains("lock timeout"),
        "{refused}"
    );

    let instance = || {
        let config = DataSourceConfig {
            username: Some("postgres".to_owned()),
            password: Some("postgres".to_owned()),
            ..DataSourceConfig::new(
                Dialect::Postgres,
                format!("postgres://127.0.0.1:{port}/postgres"),
                4,
            )
        };
        SqlKeyedLockProvider::new(ConnectionProvider::from_config(&config).unwrap())
    };
    let (a, b) = (instance(), instance());
    let held = a
        .acquire("wallet:de", Duration::from_secs(6))
        .await
        .unwrap();
    let busy = b
        .try_acquire("wallet:de", Duration::from_millis(300), LONG)
        .await;
    assert!(
        matches!(busy, Ok(None)),
        "{:?}",
        busy.as_ref().map(|l| l.is_some())
    );
    // `acquire` waits on through a timed-out five-second round; max_hold frees it at 6 s.
    let started = Instant::now();
    let next = b.acquire("wallet:de", LONG).await.unwrap();
    assert!(
        started.elapsed() >= Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
    assert!(!held.is_held().await);
    next.release().await;
}

// ------------------------------------------------------------------ helpers

fn mysql_name(key: &str) -> String {
    format!("{:x}", lock_key_hash(key) as u64)
}

async fn number(cluster: &Cluster, sql: &str) -> i64 {
    let s = cluster.shard(GLOBAL);
    s.server.numbers(&s.database, sql).await[0]
}

/// Ends the database session holding `key`, as a crash or a network cut would.
async fn kill_holder(cluster: &Cluster, key: &str) {
    match cluster.dialect {
        Dialect::Postgres => {
            let h = lock_key_hash(key) as u64;
            let ended = number(
                cluster,
                &format!(
                    "SELECT count(pg_terminate_backend(pid))::int8 FROM pg_locks \
                     WHERE locktype = 'advisory' AND granted AND classid = '{}'::oid \
                     AND objid = '{}'::oid AND objsubid = 1",
                    h >> 32,
                    h & 0xffff_ffff
                ),
            )
            .await;
            assert_eq!(ended, 1);
        }
        Dialect::MySql | Dialect::MariaDb => {
            let id = number(
                cluster,
                &format!("SELECT CAST(IS_USED_LOCK('{}') AS SIGNED)", mysql_name(key)),
            )
            .await;
            cluster.run_sql(GLOBAL, &format!("KILL {id}")).await;
        }
        // No session to end: the lock's row goes, as when its time has run out and another
        // took it over.
        Dialect::Sqlite => {
            cluster
                .run_sql(
                    GLOBAL,
                    &format!(
                        "DELETE FROM keyed_locks WHERE lock_key = {}",
                        lock_key_hash(key)
                    ),
                )
                .await;
        }
    }
}

/// How many statements the server has run so far (MySQL and MariaDB), to see what a wait sends.
async fn statements(cluster: &Cluster) -> Option<i64> {
    let sql = match cluster.dialect {
        Dialect::Postgres | Dialect::Sqlite => return None,
        Dialect::MySql => {
            "SELECT CAST(VARIABLE_VALUE AS SIGNED) FROM performance_schema.global_status \
             WHERE VARIABLE_NAME = 'Questions'"
        }
        Dialect::MariaDb => {
            "SELECT CAST(VARIABLE_VALUE AS SIGNED) FROM information_schema.GLOBAL_STATUS \
             WHERE VARIABLE_NAME = 'QUESTIONS'"
        }
    };
    Some(number(cluster, sql).await)
}

// ------------------------------------------------------------------ the log lines

static LOGS: OnceLock<Arc<Mutex<Vec<String>>>> = OnceLock::new();

/// Every log line of this test binary, as "LEVEL target: message".
fn logs() -> Arc<Mutex<Vec<String>>> {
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
