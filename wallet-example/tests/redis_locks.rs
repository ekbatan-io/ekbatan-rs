//! The Redis keyed lock provider on real servers, Redis and Valkey: two "instances" (two
//! providers on one server). Java's `RedisKeyedLockProviderIntegrationTest` cases, Python's
//! extras, and what only Rust has: drops with and without a runtime, cancelled acquires.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ekbatan::Error;
use ekbatan::aio::AsyncKeyedLockProvider;
use ekbatan::keyed_lock::RedisKeyedLockProvider;
use ekbatan::redis::aio::{ConnectionManagerConfig, MultiplexedConnection};
use ekbatan::redis::{self, AsyncCommands};
use futures_util::StreamExt;
use testcontainers_modules::testcontainers::core::{ExecCommand, IntoContainerPort, WaitFor};
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use testcontainers_modules::testcontainers::{ContainerAsync, GenericImage, ImageExt};

const LONG: Duration = Duration::from_secs(60);

#[tokio::test(flavor = "multi_thread")]
async fn on_redis() {
    run("redis", "8.12-alpine").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_valkey() {
    run("valkey/valkey", "9.2-alpine").await;
}

async fn run(name: &str, tag: &str) {
    logs();
    let (container, url) = server(name, tag, &[]).await;
    let client = || redis::Client::open(url.as_str()).unwrap();
    let a = Arc::new(RedisKeyedLockProvider::new(client()));
    let b = Arc::new(RedisKeyedLockProvider::new(client()));
    let mut raw = client().get_multiplexed_async_connection().await.unwrap();
    let say = |what: &str| println!("[{name}] {what}");

    // Held by A: B can't have it, but can have another key. In Redis, a string at Java's key
    // name: Redisson's hash, as Java and Python hold it - one owner, counted once - expiring at
    // max_hold; deleted on release, and the release's latch with it.
    let held = a.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        b.try_acquire("wallet:1", Duration::ZERO, LONG)
            .await
            .unwrap()
            .is_none()
    );
    assert!(takes(&b, "wallet:2", Duration::ZERO).await);
    let kind: String = redis::cmd("TYPE")
        .arg("ekbatan-lock:wallet:1")
        .query_async(&mut raw)
        .await
        .unwrap();
    assert_eq!(kind, "hash");
    let owners: HashMap<String, i64> = raw.hgetall("ekbatan-lock:wallet:1").await.unwrap();
    let [(owner, count)]: [(String, i64); 1] = owners
        .into_iter()
        .collect::<Vec<_>>()
        .try_into()
        .expect("one owner");
    let (id, n) = owner.rsplit_once(':').expect("<provider id>:<n>");
    assert!(id.len() == 36 && n.parse::<u64>().is_ok(), "{owner}");
    assert_eq!(count, 1);
    let left: i64 = raw.pttl("ekbatan-lock:wallet:1").await.unwrap();
    assert!((50_000..=60_000).contains(&left), "{left} ms left");
    held.release().await;
    assert!(
        !raw.exists::<_, bool>("ekbatan-lock:wallet:1")
            .await
            .unwrap()
    );
    let latches = Instant::now();
    while !redis::cmd("KEYS")
        .arg("redisson_unlock_latch:*")
        .query_async::<Vec<String>>(&mut raw)
        .await
        .unwrap()
        .is_empty()
    {
        assert!(
            latches.elapsed() < Duration::from_secs(2),
            "the latch was left behind"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    say("held by one instance: not by the other, other keys free; Redisson's hash, one owner");

    // A waiter is woken by the release, not by the holder's expiry.
    let held = a
        .acquire("wallet:3", Duration::from_secs(30))
        .await
        .unwrap();
    let waiter = {
        let b = b.clone();
        tokio::spawn(async move {
            let lease = b
                .try_acquire("wallet:3", Duration::from_secs(10), LONG)
                .await
                .unwrap();
            let got = Instant::now();
            lease.expect("handed over").release().await;
            got
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    let released = Instant::now();
    held.release().await;
    let handed_over = waiter.await.unwrap().duration_since(released);
    assert!(handed_over < Duration::from_millis(200), "{handed_over:?}");
    say(&format!(
        "a waiter is woken by the release ({handed_over:?}), not by the 30 s expiry"
    ));

    // A bounded wait gives up on time.
    let held = a
        .acquire("wallet:4", Duration::from_secs(30))
        .await
        .unwrap();
    let started = Instant::now();
    assert!(
        b.try_acquire("wallet:4", Duration::from_secs(1), LONG)
            .await
            .unwrap()
            .is_none()
    );
    let waited = started.elapsed();
    assert!(
        waited >= Duration::from_millis(950) && waited < Duration::from_millis(1500),
        "{waited:?}"
    );
    held.release().await;
    say(&format!("a 1 s wait gives up on time ({waited:?})"));

    // Never released: the expiry frees it, the lease says so, and nothing is sent to Redis at
    // max_hold. A release afterwards is harmless.
    let forgotten = a
        .acquire("wallet:5", Duration::from_millis(300))
        .await
        .unwrap();
    let scripts = scripts_run(&mut raw).await;
    tokio::time::sleep(Duration::from_millis(800)).await;
    assert!(!forgotten.is_held().await);
    assert_eq!(
        scripts_run(&mut raw).await,
        scripts,
        "a script ran at max_hold"
    );
    let next = b
        .try_acquire("wallet:5", Duration::ZERO, LONG)
        .await
        .unwrap()
        .expect("freed by its expiry");
    forgotten.release().await;
    assert!(
        raw.exists::<_, bool>("ekbatan-lock:wallet:5")
            .await
            .unwrap()
    );
    next.release().await;
    say("never released: the expiry frees it; nothing sent at max_hold; a late release harmless");

    // A release deletes only its own owner's lock: the next holder's key stays.
    let first = a.acquire("wallet:6", LONG).await.unwrap();
    let _: i64 = raw.del("ekbatan-lock:wallet:6").await.unwrap();
    let second = b
        .try_acquire("wallet:6", Duration::ZERO, LONG)
        .await
        .unwrap()
        .expect("free once its key is gone");
    first.release().await;
    let still: bool = raw.exists("ekbatan-lock:wallet:6").await.unwrap();
    assert!(still, "the first lease deleted the second holder's key");
    assert!(
        logged_about("wallet:6")
            .iter()
            .any(|l| l.starts_with("DEBUG") && l.contains("no longer held")),
        "{:?}",
        logged_about("wallet:6")
    );
    second.release().await;
    say("a release deletes only its own owner's lock: the next holder's key stays");

    // 20 tasks on 2 instances, one key: never two inside at once.
    let inside = Arc::new(AtomicU32::new(0));
    let most = Arc::new(AtomicU32::new(0));
    let mut tasks = Vec::new();
    for n in 0..20 {
        let locks = if n % 2 == 0 { a.clone() } else { b.clone() };
        let (inside, most) = (inside.clone(), most.clone());
        tasks.push(tokio::spawn(async move {
            let lease = locks.acquire("wallet:7", LONG).await.unwrap();
            let now = inside.fetch_add(1, Ordering::SeqCst) + 1;
            most.fetch_max(now, Ordering::SeqCst);
            tokio::time::sleep(Duration::from_millis(5)).await;
            inside.fetch_sub(1, Ordering::SeqCst);
            lease.release().await;
        }));
    }
    for task in tasks {
        task.await.unwrap();
    }
    assert_eq!(most.load(Ordering::SeqCst), 1);
    say("20 tasks on 2 instances, one key: never two inside at once");

    // Dropped leases free the key long before their 60 s: on a runtime, on a plain thread with
    // no runtime, and the blocking API's lease on a plain thread.
    drop(a.acquire("wallet:8", LONG).await.unwrap());
    assert!(takes(&b, "wallet:8", Duration::from_secs(3)).await);
    let lease = a.acquire("wallet:9", LONG).await.unwrap();
    std::thread::spawn(move || drop(lease)).join().unwrap();
    assert!(takes(&b, "wallet:9", Duration::from_secs(3)).await);
    let blocking = a.clone();
    std::thread::spawn(move || {
        use ekbatan::blocking::KeyedLockProvider;
        let lease = KeyedLockProvider::acquire(&*blocking, "wallet:10", LONG).unwrap();
        assert!(lease.is_held());
        let again = KeyedLockProvider::try_acquire(&*blocking, "wallet:10", Duration::ZERO, LONG);
        assert!(again.unwrap().is_none());
        drop(lease);
        let freed = KeyedLockProvider::try_acquire(&*blocking, "wallet:10", Duration::ZERO, LONG);
        assert!(freed.unwrap().is_some());
    })
    .join()
    .unwrap();
    say("dropped leases free the key: on a runtime, with no runtime, the blocking lease too");

    // An acquire cancelled while its command waits inside Redis (paused for 150 ms) takes the key
    // once Redis runs it; the acquire gives it back, so it isn't held for its 60 s. And a waiter
    // cancelled mid-wait leaves nothing behind.
    for round in 0..3 {
        let _: () = redis::cmd("CLIENT")
            .arg("PAUSE")
            .arg(150)
            .query_async(&mut raw)
            .await
            .unwrap();
        let tried =
            tokio::time::timeout(Duration::from_millis(30), a.acquire("wallet:11", LONG)).await;
        assert!(
            tried.is_err(),
            "round {round}: the acquire wasn't cancelled"
        );
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert!(
            takes(&b, "wallet:11", Duration::from_secs(2)).await,
            "round {round}: a cancelled acquire left the key held"
        );
    }
    let held = a.acquire("wallet:11", LONG).await.unwrap();
    let given_up =
        tokio::time::timeout(Duration::from_millis(200), b.acquire("wallet:11", LONG)).await;
    assert!(given_up.is_err());
    held.release().await;
    assert!(takes(&b, "wallet:11", Duration::from_secs(2)).await);
    say("an acquire cancelled while its command waited in Redis gave the key back; a waiter too");

    // An acquire whose answers time out while Redis is paused (300 ms each, a 2 s pause) fails,
    // but Redis runs its command once the pause ends, and that takes the key: it gives it back.
    let slow = RedisKeyedLockProvider::new(client()).connection_config(
        ConnectionManagerConfig::new().set_response_timeout(Some(Duration::from_millis(300))),
    );
    assert!(
        takes(&slow, "timeout:1", Duration::ZERO).await,
        "connected, its script loaded"
    );
    let _: () = redis::cmd("CLIENT")
        .arg("PAUSE")
        .arg(2000)
        .query_async(&mut raw)
        .await
        .unwrap();
    let paused = Instant::now();
    let failed = slow
        .acquire("timeout:1", LONG)
        .await
        .err()
        .expect("its answers time out");
    let Error::Lock { source, .. } = &failed else {
        panic!("{failed:?}")
    };
    let cause = source
        .downcast_ref::<redis::RedisError>()
        .expect("a redis error");
    assert!(cause.is_timeout(), "{cause:?}");
    tokio::time::sleep(Duration::from_millis(2000).saturating_sub(paused.elapsed())).await;
    assert!(
        takes(&b, "timeout:1", Duration::from_secs(3)).await,
        "an acquire whose answer timed out left the key held"
    );
    say("an acquire whose answers timed out gave back the key Redis then took for it");

    // A try sent twice, both run: its first answer times out (1 s), Redis is paused 1.5 s, and the
    // second, sent on the same connection, is answered. Redisson's own script would count the
    // owner twice, and the release would leave it held; it is counted once.
    let patient = RedisKeyedLockProvider::new(client()).connection_config(
        ConnectionManagerConfig::new().set_response_timeout(Some(Duration::from_millis(1000))),
    );
    assert!(
        takes(&patient, "twice:1", Duration::ZERO).await,
        "connected, its script loaded"
    );
    let _: () = redis::cmd("CLIENT")
        .arg("PAUSE")
        .arg(1500)
        .query_async(&mut raw)
        .await
        .unwrap();
    let twice = patient.acquire("twice:1", LONG).await.unwrap();
    let counts: HashMap<String, i64> = raw.hgetall("ekbatan-lock:twice:1").await.unwrap();
    assert_eq!(counts.values().collect::<Vec<_>>(), [&1], "counted once");
    twice.release().await;
    assert!(
        takes(&b, "twice:1", Duration::ZERO).await,
        "a double count left the key held"
    );
    assert!(
        logged_about("twice:1").is_empty(),
        "{:?}",
        logged_about("twice:1")
    );
    say("a try sent twice, both run, counts its owner once; the release frees the key");

    // Duration::MAX: no limit on the wait, and a hold Redis is given as its longest expiry.
    let lease = b
        .try_acquire("wallet:12", Duration::MAX, Duration::MAX)
        .await
        .unwrap()
        .expect("no limit");
    let left: i64 = raw.pttl("ekbatan-lock:wallet:12").await.unwrap();
    assert!(left > 4_000_000_000_000_000_000, "{left} ms left");
    lease.release().await;
    // A hold under a millisecond is one millisecond: it expires, and blocks nobody.
    let tiny = a
        .acquire("wallet:13", Duration::from_micros(10))
        .await
        .unwrap();
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(takes(&b, "wallet:13", Duration::ZERO).await);
    drop(tiny);
    say("Duration::MAX waits without limit and holds for good; a sub-millisecond hold expires");

    // Another namespace: keys of their own.
    let named = RedisKeyedLockProvider::new(client())
        .namespace("my-app-locks")
        .unwrap();
    let lease = named.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        raw.exists::<_, bool>("my-app-locks:wallet:1")
            .await
            .unwrap()
    );
    assert!(takes(&a, "wallet:1", Duration::ZERO).await);
    lease.release().await;
    say("another namespace: my-app-locks:<key>, apart from ekbatan-lock:<key>");

    // A provider whose connection was made on a runtime that has ended still works: a lease
    // dropped afterwards with no runtime is released through a new connection.
    let url_for_thread = url.clone();
    std::thread::spawn(move || {
        let locks = RedisKeyedLockProvider::new(redis::Client::open(url_for_thread).unwrap());
        let first = tokio::runtime::Runtime::new().unwrap();
        let lease = first.block_on(locks.acquire("wallet:14", LONG)).unwrap();
        drop(first);
        drop(lease);
        let second = tokio::runtime::Runtime::new().unwrap();
        let again = second.block_on(locks.try_acquire("wallet:14", Duration::from_secs(3), LONG));
        let again = again.unwrap().expect("released after its runtime ended");
        second.block_on(again.release());
    })
    .join()
    .unwrap();
    say("a runtime that ended: its lease, dropped later, is still released");

    // The server stops: a release logs an ERROR and returns; an acquire is Error::Lock. Both in
    // bounded time.
    let held = a.acquire("wallet:15", LONG).await.unwrap();
    container.stop().await.unwrap();
    let started = Instant::now();
    held.release().await;
    let took = started.elapsed();
    assert!(took < Duration::from_secs(10), "{took:?}");
    assert!(
        logged_about("wallet:15")
            .iter()
            .any(|l| l.starts_with("ERROR") && l.contains("could not be released")),
        "{:?}",
        logged_about("wallet:15")
    );
    let started = Instant::now();
    match b.try_acquire("wallet:16", Duration::ZERO, LONG).await {
        Err(Error::Lock { key, source }) => {
            assert_eq!(key, "wallet:16");
            assert!(
                source.downcast_ref::<redis::RedisError>().is_some(),
                "{source:?}"
            );
        }
        other => panic!("{:?}", other.map(|lease| lease.is_some())),
    }
    let failed = started.elapsed();
    assert!(failed < Duration::from_secs(10), "{failed:?}");
    // Refused, it sent nothing, so it gives nothing back (that would only fail, with a WARN).
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        logged_about("wallet:16").is_empty(),
        "{:?}",
        logged_about("wallet:16")
    );
    say(&format!(
        "server stopped: the release logs an ERROR ({took:?}); an acquire is Error::Lock ({failed:?})"
    ));
}

/// Clients made from URLs holding the password - the right one, and a wrong one Redis refuses -
/// with every log line at every level captured: no password in the logs, the provider's Debug,
/// or the error and its causes (Python's test of the same).
#[tokio::test(flavor = "multi_thread")]
async fn no_password_is_ever_printed() {
    const RIGHT: &str = "Lock-Pass-right-7f3a";
    const WRONG: &str = "Lock-Pass-wrong-91c2";
    logs();
    let (_container, url) = server("redis", "8.12-alpine", &["--requirepass", RIGHT]).await;
    let host = url.trim_start_matches("redis://");
    let with = |password: &str| {
        RedisKeyedLockProvider::new(
            redis::Client::open(format!("redis://:{password}@{host}")).unwrap(),
        )
    };
    let (right, other, wrong) = (with(RIGHT), with(RIGHT), with(WRONG));

    // The right password, through a holder and a waiter (which opens a connection of its own).
    let lease = right.acquire("secret", LONG).await.unwrap();
    assert!(
        other
            .try_acquire("secret", Duration::from_millis(300), LONG)
            .await
            .unwrap()
            .is_none()
    );
    lease.release().await;
    let mut written = vec![format!("{right:?}"), format!("{wrong:?}")];

    let refused = wrong
        .try_acquire("secret", Duration::ZERO, LONG)
        .await
        .err()
        .expect("the wrong password is refused");
    written.push(refused.to_string());
    written.push(format!("{refused:?}"));
    let mut cause = std::error::Error::source(&refused);
    while let Some(error) = cause {
        written.push(error.to_string());
        written.push(format!("{error:?}"));
        cause = error.source();
    }
    let auth = match &refused {
        Error::Lock { source, .. } => source.downcast_ref::<redis::RedisError>().map(|e| e.kind()),
        _ => None,
    };
    assert_eq!(
        auth,
        Some(redis::ErrorKind::AuthenticationFailed),
        "{refused}"
    );

    // Refused at the door, its command never ran: nothing is given back.
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert!(
        !logged_about("'secret'")
            .iter()
            .any(|l| l.contains("given up part way")),
        "{:?}",
        logged_about("'secret'")
    );

    let everything = format!(
        "{}\n{}",
        written.join("\n"),
        logs().lock().unwrap().join("\n")
    );
    assert!(
        !everything.contains(RIGHT),
        "the right password was printed"
    );
    assert!(
        !everything.contains(WRONG),
        "the wrong password was printed"
    );
    println!("a password in the URL: refused one is {refused}; neither printed anywhere");
}

/// A lock shared with Java's and Python's providers. Both send Redisson's scripts (copied below
/// from Redisson 4.8.0's `RedissonLock`, the version Java pins) and wait on Redisson's channel
/// for its unlock message. Whichever port holds the key, the others wait, and a release on one
/// side wakes a waiter on the other.
#[tokio::test(flavor = "multi_thread")]
async fn shared_with_java_and_python() {
    logs();
    assert_eq!(
        redis::Script::new(REDISSON_LOCK).get_hash(),
        "149c5a8bf18676fd99e9e6e24923bd64d9b62f94"
    );
    assert_eq!(
        redis::Script::new(REDISSON_UNLOCK).get_hash(),
        "6866459238a13a701d42f4971f12d9f3a50e2442"
    );
    let (_container, url) = server("redis", "8.12-alpine", &[]).await;
    let client = || redis::Client::open(url.as_str()).unwrap();
    let rust = Arc::new(RedisKeyedLockProvider::new(client()));
    let mut java = OtherPort {
        raw: client().get_multiplexed_async_connection().await.unwrap(),
        owner: "0b9f2c34-6a1d-4e07-9c55-3d8e1f2a7b60:57".to_owned(),
    };

    // Java holds it: Rust can't have it, and a Rust waiter is woken by Java's release, long
    // before the 60 s expiry.
    assert_eq!(java.lock("ekbatan-lock:shared:1").await, None);
    let refused = rust.try_acquire("shared:1", Duration::ZERO, LONG).await;
    assert!(refused.unwrap().is_none(), "Rust took Java's lock");
    let waiting = Arc::clone(&rust);
    let waiter = tokio::spawn(async move {
        let lease = waiting
            .try_acquire("shared:1", Duration::from_secs(10), LONG)
            .await;
        (lease.unwrap().is_some(), Instant::now())
    });
    tokio::time::sleep(Duration::from_millis(300)).await;
    let released = Instant::now();
    assert_eq!(java.unlock("ekbatan-lock:shared:1").await, Some(1));
    let (took, at) = waiter.await.unwrap();
    let woken = at.duration_since(released);
    assert!(
        took && woken < Duration::from_millis(500),
        "{took} {woken:?}"
    );

    // Rust holds it: Java's script finds it taken, with the time Rust's lease has left. Java's
    // waiter, on Redisson's channel, gets Redisson's unlock message from Rust's release, and
    // takes the key.
    let lease = rust.acquire("shared:2", LONG).await.unwrap();
    let left = java.lock("ekbatan-lock:shared:2").await;
    assert!(
        left.is_some_and(|left| (50_000..=60_000).contains(&left)),
        "{left:?}"
    );
    let mut announced = listen(&url, "redisson_lock__channel:{ekbatan-lock:shared:2}").await;
    lease.release().await;
    let message = tokio::time::timeout(Duration::from_secs(2), announced.next()).await;
    let message = message.expect("announced").expect("a message");
    assert_eq!(
        message.get_payload::<String>().unwrap(),
        "0",
        "Redisson's unlock message"
    );
    assert_eq!(
        java.lock("ekbatan-lock:shared:2").await,
        None,
        "Java takes it"
    );
    assert_eq!(java.unlock("ekbatan-lock:shared:2").await, Some(1));

    // A key with `{` in it: Redisson adds no braces of its own to the channel's name, and nor
    // does Rust.
    let lease = rust.acquire("{tenant-7}:shared:3", LONG).await.unwrap();
    let mut announced = listen(
        &url,
        "redisson_lock__channel:ekbatan-lock:{tenant-7}:shared:3",
    )
    .await;
    lease.release().await;
    let message = tokio::time::timeout(Duration::from_secs(2), announced.next()).await;
    assert!(
        message.is_ok_and(|m| m.is_some()),
        "announced on Redisson's channel for the key"
    );
    println!("shared with Java and Python: each waits for the other, and is woken by its release");
}

/// Redisson 4.8.0's `RedissonLock.tryLockInnerAsync` script, as Java's provider sends it and
/// Python's copy does.
const REDISSON_LOCK: &str = concat!(
    "if ((redis.call('exists', KEYS[1]) == 0) ",
    "or (redis.call('hexists', KEYS[1], ARGV[2]) == 1)) then ",
    "redis.call('hincrby', KEYS[1], ARGV[2], 1); ",
    "redis.call('pexpire', KEYS[1], ARGV[1]); ",
    "return nil; ",
    "end; ",
    "return redis.call('pttl', KEYS[1]);",
);

/// Redisson 4.8.0's `RedissonLock.unlockInnerAsync` script.
const REDISSON_UNLOCK: &str = concat!(
    "local val = redis.call('get', KEYS[3]); ",
    "if val ~= false then ",
    "return tonumber(val);",
    "end; ",
    "if (redis.call('hexists', KEYS[1], ARGV[3]) == 0) then ",
    "return nil;",
    "end; ",
    "local counter = redis.call('hincrby', KEYS[1], ARGV[3], -1); ",
    "if (counter > 0) then ",
    "redis.call('pexpire', KEYS[1], ARGV[2]); ",
    "redis.call('set', KEYS[3], 0, 'px', ARGV[5]); ",
    "return 0; ",
    "else ",
    "redis.call('del', KEYS[1]); ",
    "redis.call(ARGV[4], KEYS[2], ARGV[1]); ",
    "redis.call('set', KEYS[3], 1, 'px', ARGV[5]); ",
    "return 1; ",
    "end; ",
);

/// A Java or Python service's side of a lock: Redisson's scripts, with its own owner, a 60 s hold.
struct OtherPort {
    raw: MultiplexedConnection,
    owner: String,
}

impl OtherPort {
    /// nil when taken, else the holder's time left in milliseconds.
    async fn lock(&mut self, stored: &str) -> Option<i64> {
        redis::Script::new(REDISSON_LOCK)
            .key(stored)
            .arg(60_000)
            .arg(&self.owner)
            .invoke_async(&mut self.raw)
            .await
            .unwrap()
    }

    /// 1 when deleted, as Redisson's `unlockAsync(threadId)` runs it (for a key without `{`).
    async fn unlock(&mut self, stored: &str) -> Option<i64> {
        redis::Script::new(REDISSON_UNLOCK)
            .key(stored)
            .key(format!("redisson_lock__channel:{{{stored}}}"))
            .key(format!(
                "redisson_unlock_latch:{{{stored}}}:4f6c1d0e9a2b47c3b8e5a1f2d3c4b5a6"
            ))
            .arg(0)
            .arg(60_000)
            .arg(&self.owner)
            .arg("publish")
            .arg(13_500)
            .invoke_async(&mut self.raw)
            .await
            .unwrap()
    }
}

/// A subscription to `channel`, as a Redisson waiter listens.
async fn listen(url: &str, channel: &str) -> redis::aio::PubSubStream {
    let mut pubsub = redis::Client::open(url)
        .unwrap()
        .get_async_pubsub()
        .await
        .unwrap();
    pubsub.subscribe(channel).await.unwrap();
    pubsub.into_on_message()
}

/// A Redis ACL user with only what the docs list: the keys and channels Redisson's lock uses
/// under the namespace (both name shapes: a key with `{` in it gets no braces added), and the
/// commands the provider sends, its scripts' own included. Another namespace is out of reach.
#[tokio::test(flavor = "multi_thread")]
async fn with_only_the_permissions_the_docs_list() {
    logs();
    let (_container, url) = server("redis", "8.12-alpine", &[]).await;
    let client = redis::Client::open(url.as_str()).unwrap();
    let mut admin = client.get_multiplexed_async_connection().await.unwrap();
    let rules = "on >locks-pass \
                 ~ekbatan-lock:* ~redisson_unlock_latch:{ekbatan-lock:* \
                 ~redisson_unlock_latch:ekbatan-lock:* ~redisson_lock__channel:{ekbatan-lock:* \
                 ~redisson_lock__channel:ekbatan-lock:* \
                 &redisson_lock__channel:{ekbatan-lock:* &redisson_lock__channel:ekbatan-lock:* \
                 +evalsha +script|load +subscribe \
                 +exists +hexists +hincrby +pexpire +pttl +get +set +del +publish";
    let _: () = redis::cmd("ACL")
        .arg("SETUSER")
        .arg("locks")
        .arg(rules.split_whitespace().collect::<Vec<_>>())
        .query_async(&mut admin)
        .await
        .unwrap();
    let host = url.trim_start_matches("redis://");
    let user = || {
        let url = format!("redis://locks:locks-pass@{host}");
        RedisKeyedLockProvider::new(redis::Client::open(url).unwrap())
    };
    let (a, b) = (Arc::new(user()), Arc::new(user()));
    for key in ["acl:1", "{tenant-7}:acl:1"] {
        let lease = a.acquire(key, LONG).await.unwrap();
        let waiting = Arc::clone(&b);
        let waiter = tokio::spawn(async move {
            waiting
                .try_acquire(key, Duration::from_secs(5), LONG)
                .await
                .map(|lease| lease.is_some())
        });
        tokio::time::sleep(Duration::from_millis(200)).await;
        lease.release().await;
        assert!(
            waiter.await.unwrap().unwrap(),
            "{key}: the waiter was handed the key; {:?}",
            logged_about(key)
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
        assert!(logged_about(key).is_empty(), "{:?}", logged_about(key));
    }
    let elsewhere = user().namespace("other").unwrap();
    let refused = elsewhere
        .try_acquire("wallet:1", Duration::ZERO, LONG)
        .await;
    assert!(
        matches!(refused, Err(Error::Lock { .. })),
        "{:?}",
        refused.map(|l| l.is_some())
    );
    println!("an ACL user with the documented permissions: holds, waits, releases; no other keys");
}

/// `rediss://`: locks and waiters over TLS, with the server's certificate authority given to the
/// client; without it, the certificate is refused. On Valkey, whose image has `openssl` to make
/// a certificate at start-up.
#[tokio::test(flavor = "multi_thread")]
async fn over_tls() {
    logs();
    let container = GenericImage::new("valkey/valkey", "9.2-alpine")
        .with_exposed_port(6379.tcp())
        .with_wait_for(WaitFor::message_on_stdout(
            "Ready to accept connections tls",
        ))
        .with_entrypoint("sh")
        .with_cmd([
            "-c",
            "cd /tmp \
             && openssl req -x509 -newkey rsa:2048 -nodes -days 2 -keyout ca.key -out ca.pem \
                -subj /CN=test-authority \
             && openssl req -newkey rsa:2048 -nodes -keyout key.pem -out server.csr \
                -subj /CN=localhost \
             && echo subjectAltName=IP:127.0.0.1,DNS:localhost > server.ext \
             && openssl x509 -req -in server.csr -CA ca.pem -CAkey ca.key -CAcreateserial \
                -days 2 -extfile server.ext -out cert.pem \
             && exec valkey-server --port 0 --tls-port 6379 --tls-cert-file cert.pem \
                --tls-key-file key.pem --tls-ca-cert-file ca.pem --tls-auth-clients no",
        ])
        .start()
        .await
        .expect("Valkey starts with TLS");
    let port = container.get_host_port_ipv4(6379).await.unwrap();
    let mut cat = container
        .exec(ExecCommand::new(["cat", "/tmp/ca.pem"]))
        .await
        .unwrap();
    let authority = cat.stdout_to_vec().await.unwrap();
    let url = format!("rediss://127.0.0.1:{port}/");
    let trusting = || {
        let certificates = redis::TlsCertificates {
            client_tls: None,
            root_cert: Some(authority.clone()),
        };
        RedisKeyedLockProvider::new(
            redis::Client::build_with_tls(url.as_str(), certificates).unwrap(),
        )
    };
    let (a, b) = (trusting(), trusting());
    let lease = a.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        b.try_acquire("wallet:1", Duration::from_millis(300), LONG)
            .await
            .unwrap()
            .is_none()
    );
    lease.release().await;
    assert!(takes(&b, "wallet:1", Duration::ZERO).await);

    // Mozilla's authorities only: the self-made certificate is refused.
    let strict = RedisKeyedLockProvider::new(redis::Client::open(url.as_str()).unwrap());
    match strict.try_acquire("wallet:1", Duration::ZERO, LONG).await {
        Err(Error::Lock { source, .. }) => {
            let text = source.to_string();
            assert!(text.to_lowercase().contains("certificate"), "{text}");
        }
        other => panic!("{:?}", other.map(|lease| lease.is_some())),
    }
    println!("rediss://: locks and waiters over TLS; a certificate nobody vouches for is refused");
}

/// A Redis or Valkey server; `args` are given to the server. Its `redis://` URL.
async fn server(name: &str, tag: &str, args: &[&str]) -> (ContainerAsync<GenericImage>, String) {
    let image = GenericImage::new(name, tag)
        .with_exposed_port(6379.tcp())
        .with_wait_for(WaitFor::message_on_stdout("Ready to accept connections"));
    let server = if name.contains("valkey") {
        "valkey-server"
    } else {
        "redis-server"
    };
    let command: Vec<&str> = std::iter::once(server)
        .chain(args.iter().copied())
        .collect();
    let container = image
        .with_cmd(command)
        .start()
        .await
        .expect("the server starts");
    let port = container.get_host_port_ipv4(6379).await.unwrap();
    (container, format!("redis://127.0.0.1:{port}/"))
}

/// Whether `locks` gets `key` within `within` (letting it go again).
async fn takes(locks: &RedisKeyedLockProvider, key: &str, within: Duration) -> bool {
    match locks.try_acquire(key, within, LONG).await.unwrap() {
        Some(lease) => {
            lease.release().await;
            true
        }
        None => false,
    }
}

/// How many scripts the server has run (`INFO commandstats`).
async fn scripts_run(raw: &mut MultiplexedConnection) -> u64 {
    let info: String = redis::cmd("INFO")
        .arg("commandstats")
        .query_async(raw)
        .await
        .unwrap();
    info.lines()
        .filter(|line| line.starts_with("cmdstat_evalsha:") || line.starts_with("cmdstat_eval:"))
        .filter_map(|line| {
            line.split("calls=")
                .nth(1)?
                .split(',')
                .next()?
                .parse::<u64>()
                .ok()
        })
        .sum()
}

// ------------------------------------------------------------------ the log lines

static LOGS: OnceLock<Arc<Mutex<Vec<String>>>> = OnceLock::new();

/// Every log line of this test binary, every level, every field: "LEVEL target: name=value ...".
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
        struct Fields(Vec<String>);
        impl tracing::field::Visit for Fields {
            fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
                self.0.push(if field.name() == "message" {
                    format!("{value:?}")
                } else {
                    format!("{}={value:?}", field.name())
                });
            }
        }
        let mut fields = Fields(Vec::new());
        event.record(&mut fields);
        let line = format!(
            "{} {}: {}",
            event.metadata().level(),
            event.metadata().target(),
            fields.0.join(" ")
        );
        self.0.lock().unwrap().push(line);
    }
    fn enter(&self, _: &tracing::span::Id) {}
    fn exit(&self, _: &tracing::span::Id) {}
}
