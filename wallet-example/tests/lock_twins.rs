//! The keyed-lock twin check, this port's side: the cases of Java Ekbatan's lock probe (ekbatan-py's
//! `parity-probes/E-jobs-locks/ParityELocksProbeTest.java`) on PostgreSQL, MySQL and MariaDB,
//! printing the same `PROBE key: value` lines. Each run compares them with Java's, recorded in
//! `tests/fixtures/locks-twins/java.<db>.out`; a difference fails the test unless
//! `known-differences.txt` lists it, with Rust's value and why, and a listed difference that is
//! gone fails too.
//!
//! The lock names a database shows for `wallet:abc` and `caf\u{e9}:1`, how long a bounded wait
//! takes (Java's 250 ms buckets), what a lease does after `max_hold`, after its session is killed
//! and after its provider is closed, and what the next borrower of a pooled connection sees.

mod common;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Display;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use diesel::sql_types::Text;
use ekbatan::aio::AsyncKeyedLockProvider;
use ekbatan::keyed_lock::SqlKeyedLockProvider;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error};
use uuid::Uuid;

use common::{Cluster, GLOBAL, start};

const FIVE_MIN: Duration = Duration::from_secs(300);

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres, "pg").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql, "mysql").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb, "mariadb").await;
}

#[derive(Default)]
struct Probe(Vec<String>);

impl Probe {
    fn p(&mut self, key: &str, value: impl Display) {
        let line = format!("PROBE {key}: {value}");
        println!("{line}");
        self.0.push(line);
    }
}

async fn run(dialect: Dialect, db: &str) {
    let cluster = start(dialect).await;
    if dialect == Dialect::MariaDb {
        // Java lists MariaDB's user locks through this plugin's table.
        cluster
            .run_sql(GLOBAL, "INSTALL SONAME 'metadata_lock_info'")
            .await;
    }
    let (l, _pool) = provider(&cluster, 12);
    let l = Arc::new(l);
    let mut out = Probe::default();
    let uk = || format!("parity:{db}:{}", Uuid::new_v4());

    // 1. The names the database shows.
    let lease = l
        .acquire("wallet:abc", Duration::from_secs(30))
        .await
        .unwrap();
    out.p("name.wallet_abc", held_names(&cluster).await);
    lease.release().await;
    let lease = l
        .acquire("caf\u{e9}:1", Duration::from_secs(30))
        .await
        .unwrap();
    out.p("name.unicode_cafe", held_names(&cluster).await);
    lease.release().await;
    out.p("name.after_release", held_names(&cluster).await);

    // 6. Released (once: `release` takes the lease, so a second call doesn't compile).
    let k = uk();
    let lease = l.acquire(&k, FIVE_MIN).await.unwrap();
    lease.release().await;
    out.p(
        "close_twice.other_can_acquire",
        other_can_acquire(&l, &k).await,
    );

    // 7. Bounded waits on a held key.
    let k = uk();
    let lease = l.acquire(&k, FIVE_MIN).await.unwrap();
    for wait in [0u64, 500, 1000, 1500] {
        let (got, ms) = other_try_timed(&l, &k, Duration::from_millis(wait)).await;
        out.p(&format!("try_held.wait_{wait}ms.got"), got);
        out.p(
            &format!("try_held.wait_{wait}ms.elapsed_bucket_ms"),
            bucket(ms),
        );
    }
    lease.release().await;

    // 8. A bounded wait gets the key when the holder lets go in time.
    let k = uk();
    let lease = l.acquire(&k, FIVE_MIN).await.unwrap();
    let waiter = {
        let (l, k) = (l.clone(), k.clone());
        tokio::spawn(async move { other_try_timed(&l, &k, Duration::from_secs(5)).await })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    lease.release().await;
    let (got, ms) = waiter.await.unwrap();
    out.p("try_released_in_time.got", got);
    out.p("try_released_in_time.under_1500ms", ms < 1500);

    // 9. An unbounded acquire waits, then gets it.
    let k = uk();
    let lease = l.acquire(&k, FIVE_MIN).await.unwrap();
    let got = Arc::new(AtomicBool::new(false));
    let waiter = {
        let (l, k, got) = (l.clone(), k.clone(), got.clone());
        tokio::spawn(async move {
            let lease = l.acquire(&k, FIVE_MIN).await.unwrap();
            got.store(true, Ordering::SeqCst);
            lease.release().await;
        })
    };
    tokio::time::sleep(Duration::from_millis(500)).await;
    out.p(
        "blocking_acquire.got_while_held",
        got.load(Ordering::SeqCst),
    );
    lease.release().await;
    let _ = tokio::time::timeout(Duration::from_secs(3), waiter).await;
    out.p(
        "blocking_acquire.got_after_release",
        got.load(Ordering::SeqCst),
    );

    // 10. max_hold passes.
    let k = uk();
    let lease = l.acquire(&k, Duration::from_millis(500)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    out.p("expiry.held", lease.is_held().await);
    out.p("expiry.other_can_acquire", other_can_acquire(&l, &k).await);
    lease.release().await;
    out.p("expiry.close_after", "no-error");

    // 11. After max_hold, taking the key again holds it afresh.
    let k = uk();
    let first = l.acquire(&k, Duration::from_millis(300)).await.unwrap();
    tokio::time::sleep(Duration::from_millis(900)).await;
    let again = l.acquire(&k, FIVE_MIN).await.unwrap();
    out.p("reenter_after_expiry.held", again.is_held().await);
    out.p(
        "reenter_after_expiry.other_can_acquire",
        other_can_acquire(&l, &k).await,
    );
    first.release().await;
    again.release().await;

    // 14. A lease released by another task than the one that took it.
    let k = uk();
    let lease = l.acquire(&k, FIVE_MIN).await.unwrap();
    tokio::spawn(lease.release()).await.unwrap();
    out.p("close_from_other_thread", "no-error");
    out.p(
        "close_from_other_thread.other_can_acquire",
        other_can_acquire(&l, &k).await,
    );

    // 15. The provider and its pool closed while a lease is held.
    let k = uk();
    let (p2, pool2) = provider(&cluster, 4);
    let lease = p2.acquire(&k, FIVE_MIN).await.unwrap();
    drop(p2);
    pool2.close().await;
    out.p("provider_close.lease_held", lease.is_held().await);
    out.p(
        "provider_close.other_can_acquire",
        other_can_acquire(&l, &k).await,
    );
    lease.release().await;

    // 16. Argument checks (a Duration can't be negative).
    let refused = |result: Result<(), Error>| {
        if result.is_err() {
            "refused"
        } else {
            "accepted"
        }
    };
    out.p(
        "validate.blank_key",
        refused(l.acquire("  ", FIVE_MIN).await.map(drop)),
    );
    out.p(
        "validate.empty_key",
        refused(l.acquire("", FIVE_MIN).await.map(drop)),
    );
    out.p(
        "validate.zero_max_hold",
        refused(l.acquire("k", Duration::ZERO).await.map(drop)),
    );
    out.p(
        "validate.try_zero_max_hold",
        refused(
            l.try_acquire("k", Duration::ZERO, Duration::ZERO)
                .await
                .map(drop),
        ),
    );
    out.p(
        "validate.type_blank_key",
        kind(&l.acquire("  ", FIVE_MIN).await.map(drop).unwrap_err()),
    );

    // 17. The holder's session killed, as a crash or a network cut would.
    let k = uk();
    let lease = l.acquire(&k, FIVE_MIN).await.unwrap();
    kill_holders(&cluster).await;
    tokio::time::sleep(Duration::from_millis(500)).await;
    out.p(
        "conn_drop.other_can_acquire",
        other_can_acquire(&l, &k).await,
    );
    out.p("conn_drop.lease_held", lease.is_held().await);
    lease.release().await;
    out.p("conn_drop.close", "no-error");
    let after = l
        .try_acquire(&uk(), Duration::ZERO, FIVE_MIN)
        .await
        .unwrap();
    out.p("conn_drop.provider_still_works", after.is_some());
    if let Some(after) = after {
        after.release().await;
    }

    if dialect == Dialect::Postgres {
        pg_only(&cluster, &mut out).await;
    }
    compare(db, &out.0);
}

/// Java's `pgOnly`: what the next borrower of a one-connection pool sees after a bounded wait,
/// and a backend that can't be reached.
async fn pg_only(cluster: &Cluster, out: &mut Probe) {
    let (holder, _holder_pool) = provider(cluster, 4);
    let (p1, pool1) = provider(cluster, 1);
    let k = format!("parity:pg:{}", Uuid::new_v4());
    let lease = holder.acquire(&k, FIVE_MIN).await.unwrap();
    let res = p1
        .try_acquire(&k, Duration::from_millis(200), FIVE_MIN)
        .await
        .unwrap();
    out.p("lock_timeout_after_timed_out_try.got", res.is_some());
    out.p(
        "lock_timeout_after_timed_out_try.next_borrower_sees",
        lock_timeout(&pool1).await,
    );
    lease.release().await;
    let ok = p1
        .try_acquire(&k, Duration::from_millis(200), FIVE_MIN)
        .await
        .unwrap();
    out.p("lock_timeout_after_acquired_try.got", ok.is_some());
    if let Some(ok) = ok {
        ok.release().await;
    }
    out.p(
        "lock_timeout_after_acquired_try.next_borrower_sees",
        lock_timeout(&pool1).await,
    );

    let mut config = DataSourceConfig::new(
        Dialect::Postgres,
        "postgres://localhost:1/none".to_owned(),
        1,
    );
    config.username = Some("test".to_owned());
    config.pool_timeout = Some(Duration::from_secs(2));
    let dead = SqlKeyedLockProvider::new(ConnectionProvider::from_config(&config).unwrap());
    match dead.try_acquire("k", Duration::ZERO, FIVE_MIN).await {
        Ok(_) => out.p("backend_down.raises", "nothing"),
        Err(error) => {
            out.p(
                "backend_down.is_lock_acquisition_error",
                matches!(error, Error::Lock { .. }),
            );
            out.p("backend_down.type", kind(&error));
        }
    }
}

// ------------------------------------------------------------------ helpers

fn provider(cluster: &Cluster, size: u32) -> (SqlKeyedLockProvider, ConnectionProvider) {
    let mut config = cluster.config(GLOBAL);
    config.maximum_pool_size = size;
    let pool = ConnectionProvider::from_config(&config).unwrap();
    (SqlKeyedLockProvider::new(pool.clone()), pool)
}

/// Java's `Math.round(ms / 250.0) * 250`.
fn bucket(ms: u128) -> u128 {
    ((ms as f64 / 250.0).round() as u128) * 250
}

/// The error's variant, as Java prints the exception's class.
fn kind(error: &Error) -> String {
    let debug = format!("{error:?}");
    debug
        .split(|c: char| !c.is_alphanumeric())
        .next()
        .unwrap_or_default()
        .to_owned()
}

async fn other_can_acquire(l: &SqlKeyedLockProvider, key: &str) -> bool {
    match l.try_acquire(key, Duration::ZERO, FIVE_MIN).await.unwrap() {
        Some(lease) => {
            lease.release().await;
            true
        }
        None => false,
    }
}

async fn other_try_timed(l: &SqlKeyedLockProvider, key: &str, wait: Duration) -> (bool, u128) {
    let started = Instant::now();
    let lease = l.try_acquire(key, wait, FIVE_MIN).await.unwrap();
    let ms = started.elapsed().as_millis();
    let got = lease.is_some();
    if let Some(lease) = lease {
        lease.release().await;
    }
    (got, ms)
}

/// The user locks the database shows, by Java's queries; printed as Java prints a list.
async fn held_names(cluster: &Cluster) -> String {
    let s = cluster.shard(GLOBAL);
    let sql = match cluster.dialect {
        Dialect::Postgres => {
            "SELECT ((classid::bigint << 32) | objid::bigint)::text FROM pg_locks \
             WHERE locktype = 'advisory' AND granted ORDER BY 1"
        }
        Dialect::MySql => {
            "SELECT OBJECT_NAME FROM performance_schema.metadata_locks \
             WHERE OBJECT_TYPE = 'USER LEVEL LOCK' ORDER BY 1"
        }
        Dialect::MariaDb => {
            "SELECT TABLE_SCHEMA FROM information_schema.METADATA_LOCK_INFO \
             WHERE LOCK_TYPE = 'User lock' ORDER BY 1"
        }
        Dialect::Sqlite => unreachable!("Java has no SQLite lock"),
    };
    format!("[{}]", s.server.texts(&s.database, sql).await.join(", "))
}

/// Ends every session holding a user lock, as Java's `killHolders` does.
async fn kill_holders(cluster: &Cluster) {
    let s = cluster.shard(GLOBAL);
    if cluster.dialect == Dialect::Postgres {
        s.server
            .texts(
                &s.database,
                "SELECT pg_terminate_backend(pid)::text FROM pg_locks \
                 WHERE locktype = 'advisory' AND pid <> pg_backend_pid()",
            )
            .await;
        return;
    }
    let names = held_names(cluster).await;
    for name in names
        .trim_matches(['[', ']'])
        .split(", ")
        .filter(|n| !n.is_empty())
    {
        let id = s
            .server
            .numbers(
                &s.database,
                &format!("SELECT CAST(IS_USED_LOCK('{name}') AS SIGNED)"),
            )
            .await[0];
        s.server.run_sql(&s.database, &format!("KILL {id}")).await;
    }
}

/// `lock_timeout` as the next borrower of the pool's one connection sees it.
async fn lock_timeout(pool: &ConnectionProvider) -> String {
    pool.db()
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(
            "current_setting('lock_timeout')",
        )))
        .await
        .unwrap()
}

/// Java's lines against this run's, as `events_twins` compares them: a difference fails unless
/// `known-differences.txt` lists it with Rust's value; a listed one that is gone fails too.
fn compare(db: &str, rust: &[String]) {
    let dir = format!("{}/tests/fixtures/locks-twins", env!("CARGO_MANIFEST_DIR"));
    let java_text = std::fs::read_to_string(format!("{dir}/java.{db}.out")).unwrap();
    let known_text = std::fs::read_to_string(format!("{dir}/known-differences.txt")).unwrap();
    let parse = |lines: &mut dyn Iterator<Item = &str>| {
        let mut map = BTreeMap::new();
        for line in lines {
            let line = line.strip_prefix("PROBE ").unwrap_or(line);
            let (key, value) = line.split_once(": ").expect("a `key: value` line");
            map.insert(key.to_owned(), value.to_owned());
        }
        map
    };
    let java = parse(&mut java_text.lines().filter(|l| l.starts_with("PROBE ")));
    let rust = parse(&mut rust.iter().map(String::as_str));
    let mut known: BTreeMap<String, String> = BTreeMap::new();
    for line in known_text.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 4, "key, databases, Rust's value, why: {line}");
        if fields[1] == "all" || fields[1].split(',').any(|d| d == db) {
            assert!(
                known
                    .insert(fields[0].to_owned(), fields[2].to_owned())
                    .is_none(),
                "{} listed twice",
                fields[0]
            );
        }
    }
    let mut problems = Vec::new();
    let keys: BTreeSet<&String> = java.keys().chain(rust.keys()).collect();
    for key in keys {
        let java_value = java.get(key).map_or("missing", String::as_str);
        let rust_value = rust.get(key).map_or("missing", String::as_str);
        match known.remove(key) {
            None if rust_value == java_value => {}
            None => problems.push(format!(
                "{key}\n    java: {java_value}\n    rust: {rust_value}"
            )),
            Some(_) if rust_value == java_value => {
                problems.push(format!("{key}: listed, but Rust now prints Java's value"));
            }
            Some(listed) if listed == rust_value => {}
            Some(listed) => problems.push(format!(
                "{key}\n    java:   {java_value}\n    rust:   {rust_value}\n    listed: {listed}"
            )),
        }
    }
    for key in known.keys() {
        problems.push(format!(
            "{key}: listed for {db}, but neither side prints it"
        ));
    }
    assert!(
        problems.is_empty(),
        "{db}: {} difference(s) from Java:\n{}",
        problems.len(),
        problems.join("\n")
    );
    println!("[{db}] all of Java's lock lines match, but the listed differences");
}
