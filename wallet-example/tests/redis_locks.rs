//! The Redis keyed lock provider on real servers, Redis and Valkey: two "instances" (two
//! providers on one server). Java's `RedisKeyedLockProviderIntegrationTest` cases, Python's
//! extras, and what only Rust has: drops with and without a runtime, cancelled acquires.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use ekbatan::Error;
use ekbatan::aio::AsyncKeyedLockProvider;
use ekbatan::keyed_lock::RedisKeyedLockProvider;
use ekbatan::redis::aio::{ConnectionManagerConfig, MultiplexedConnection};
use ekbatan::redis::{self, AsyncCommands};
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
    // name holding the lease's token, expiring at max_hold; deleted on release.
    let held = a.acquire("wallet:1", LONG).await.unwrap();
    assert!(
        b.try_acquire("wallet:1", Duration::ZERO, LONG)
            .await
            .unwrap()
            .is_none()
    );
    assert!(takes(&b, "wallet:2", Duration::ZERO).await);
    let token: Option<String> = raw.get("ekbatan-lock:wallet:1").await.unwrap();
    assert_eq!(token.map(|t| t.len()), Some(36), "a UUID");
    let left: i64 = raw.pttl("ekbatan-lock:wallet:1").await.unwrap();
    assert!((50_000..=60_000).contains(&left), "{left} ms left");
    held.release().await;
    assert!(
        !raw.exists::<_, bool>("ekbatan-lock:wallet:1")
            .await
            .unwrap()
    );
    say("held by one instance: not by the other, other keys free; ekbatan-lock:<key> with a token");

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

    // A release deletes only its own token: the next holder's key stays.
    let first = a.acquire("wallet:6", LONG).await.unwrap();
    let _: i64 = raw.del("ekbatan-lock:wallet:6").await.unwrap();
    let second = b
        .try_acquire("wallet:6", Duration::ZERO, LONG)
        .await
        .unwrap()
        .expect("free once its key is gone");
    first.release().await;
    let still: Option<String> = raw.get("ekbatan-lock:wallet:6").await.unwrap();
    assert!(
        still.is_some(),
        "the first lease deleted the second holder's key"
    );
    assert!(
        logged_about("wallet:6")
            .iter()
            .any(|l| l.starts_with("DEBUG") && l.contains("no longer held")),
        "{:?}",
        logged_about("wallet:6")
    );
    second.release().await;
    say("a release deletes only its own token: the next holder's key stays");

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
        takes(&slow, "wallet:12", Duration::ZERO).await,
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
        .acquire("wallet:12", LONG)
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
        takes(&b, "wallet:12", Duration::from_secs(3)).await,
        "an acquire whose answer timed out left the key held"
    );
    say("an acquire whose answers timed out gave back the key Redis then took for it");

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

/// A Redis ACL user with only what the docs list: the keys and channels under the namespace, and
/// the commands the provider sends, its scripts' own included. Another namespace is out of reach.
#[tokio::test(flavor = "multi_thread")]
async fn with_only_the_permissions_the_docs_list() {
    logs();
    let (_container, url) = server("redis", "8.12-alpine", &[]).await;
    let client = redis::Client::open(url.as_str()).unwrap();
    let mut admin = client.get_multiplexed_async_connection().await.unwrap();
    let rules = "on >locks-pass ~ekbatan-lock:* &ekbatan-lock:* \
                 +evalsha +script|load +subscribe +set +get +del +pttl +publish";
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
    let (a, b) = (user(), user());
    let lease = a.acquire("wallet:1", LONG).await.unwrap();
    let waiter = tokio::spawn(async move {
        b.try_acquire("wallet:1", Duration::from_secs(5), LONG)
            .await
            .map(|lease| lease.is_some())
    });
    tokio::time::sleep(Duration::from_millis(200)).await;
    lease.release().await;
    assert!(
        waiter.await.unwrap().unwrap(),
        "the waiter was handed the key"
    );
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
