//! `RedisKeyedLockProvider`: keyed locks across instances, through Redis - Java's
//! `ekbatan-keyed-lock-redis`. Behind the `redis` feature.
//!
//! The lock is Redisson's, as Java's provider (a Redisson `RLock`) and Python's write it, so a
//! service in any of the three ports can hold a lock while the others wait for it. A held lock is
//! a hash at `<namespace>:<key>` with one field, its owner (`<provider id>:<n>`), counting 1, and
//! an expiry of `max_hold`: the expiry frees the key if the holder never lets go. A release runs
//! Redisson's unlock: it deletes the hash only while the owner's field is in it, so a lease whose
//! time ran out never deletes the next holder's, and publishes `0` on
//! `redisson_lock__channel:{<namespace>:<key>}`, where the waiters of all three ports listen.

use std::fmt;
use std::future::Future;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};
use std::time::Duration;

use ::redis::aio::{ConnectionManager, ConnectionManagerConfig, PubSubStream};
use ::redis::{Client, FromRedisValue, RedisError, Script};
use futures_util::StreamExt;
use futures_util::future::BoxFuture;
use tokio::sync::OnceCell;
use tokio::time::Instant;
use tracing::{debug, error, warn};

use super::aio::Held;
use super::check_arguments;
use crate::Error;
use crate::aio::{AsyncKeyedLockProvider, AsyncLease};

/// Redisson's lock script (`RedissonLock.tryLockInnerAsync` in Redisson 4.8.0, Java's), but for
/// one branch: takes `KEYS[1]` for the owner `ARGV[2]` for `ARGV[1]` milliseconds and answers
/// nil, or else answers the key's time left in milliseconds (-1: it has no expiry). Where Redisson
/// counts an owner already holding the key up again (a re-entry), this renews the expiry and
/// answers nil without counting: Rust's leases never re-enter, so the owner is only there already
/// when a try was sent twice and both ran, and a count of 2 would outlive the release. What it
/// stores is Redisson's either way.
const LOCK: &str = concat!(
    "if (redis.call('exists', KEYS[1]) == 0) then ",
    "redis.call('hincrby', KEYS[1], ARGV[2], 1); ",
    "redis.call('pexpire', KEYS[1], ARGV[1]); ",
    "return nil; ",
    "end; ",
    "if (redis.call('hexists', KEYS[1], ARGV[2]) == 1) then ",
    "redis.call('pexpire', KEYS[1], ARGV[1]); ",
    "return nil; ",
    "end; ",
    "return redis.call('pttl', KEYS[1]);",
);

/// Redisson's unlock script (`RedissonLock.unlockInnerAsync`), verbatim. Counts the owner
/// `ARGV[3]` down; at zero it deletes `KEYS[1]`, publishes `ARGV[1]` with the command `ARGV[4]` on
/// the channel `KEYS[2]`, and answers 1; still counted, it renews the expiry to `ARGV[2]`
/// milliseconds and answers 0; nil when the owner no longer holds the key. The latch `KEYS[3]`
/// keeps the answer for `ARGV[5]` milliseconds, so the same unlock sent again answers the same
/// instead of counting down twice.
const UNLOCK: &str = concat!(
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

pub(super) static LOCK_SCRIPT: LazyLock<Script> = LazyLock::new(|| Script::new(LOCK));
pub(super) static UNLOCK_SCRIPT: LazyLock<Script> = LazyLock::new(|| Script::new(UNLOCK));

/// What a release publishes: Redisson's `LockPubSub.UNLOCK_MESSAGE`, which wakes its waiters.
const UNLOCK_MESSAGE: &str = "0";

/// How long an unlock's latch keeps its answer: Python's 13.5 seconds (Redisson's at its former
/// defaults), longer than both tries of an unlock can take. It is deleted once answered.
const LATCH_MILLIS: &str = "13500";

/// How long a waiter waits for a release before trying again when the key has no expiry to wait
/// out (a key set by something other than the three ports' providers): Python's 5 seconds.
const IDLE_WAIT: Duration = Duration::from_secs(5);

/// The longest expiry given to Redis, which refuses one past the end of its clock: a longer
/// `max_hold` (`Duration::MAX`) is held this long, about 146 million years.
const LONGEST_HOLD_MILLIS: u64 = i64::MAX as u64 / 2;

/// How long a command may take: Redisson's (Java's client's) 3 seconds rather than redis's own
/// 500 ms, so a Redis busy for a moment (forking for a snapshot) doesn't fail a lock.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(3);

/// How often a lost connection is tried again before a lock call fails: 3, so a lock call fails in
/// about a second while Redis is down, where redis's own 6, with growing pauses, kept every lock
/// call waiting about 10 seconds. (Redisson 4.8.0, Java's client, sends a command up to 4 times:
/// another mechanism, resending a command rather than reconnecting, so its number is not copied.)
const RECONNECTS: usize = 3;

/// Across instances, through Redis: Java's `RedisKeyedLockProvider`, holding the same lock as
/// Java's and Python's (Redisson's), so the three ports share it. A held lease is a hash with an
/// expiry of `max_hold`: nothing is kept open for it, and a holder that dies frees the key when
/// the expiry comes. A waiter keeps one connection of its own to Redis while it waits.
///
/// For one Redis server, or a primary with replicas: not Redlock (several primaries), and not
/// Redis Cluster or Sentinel. A failover that loses the key loses the lock, as with Java's.
pub struct RedisKeyedLockProvider {
    redis: Arc<Redis>,
    namespace: String,
    /// The first half of every owner field: Redisson's client id, one UUID per provider.
    id: String,
    /// The second half: Redisson's thread id, here a number drawn once per acquire, never reused.
    owners: AtomicU64,
}

/// The client and its shared connection, kept by each lease to release it.
struct Redis {
    client: Client,
    config: ConnectionManagerConfig,
    connection: OnceCell<ConnectionManager>,
}

impl RedisKeyedLockProvider {
    /// Java's default namespace: keys are stored as `ekbatan-lock:<key>`.
    pub const DEFAULT_NAMESPACE: &'static str = "ekbatan-lock";

    /// On `client` (`ekbatan::redis::Client::open("redis://...")?`; `rediss://` for TLS), in the
    /// namespace `ekbatan-lock`. Nothing connects until the first lock.
    pub fn new(client: Client) -> Self {
        let config = ConnectionManagerConfig::new()
            .set_response_timeout(Some(RESPONSE_TIMEOUT))
            .set_number_of_retries(RECONNECTS);
        RedisKeyedLockProvider {
            redis: Arc::new(Redis {
                client,
                config,
                connection: OnceCell::new(),
            }),
            namespace: Self::DEFAULT_NAMESPACE.to_owned(),
            id: uuid::Uuid::new_v4().to_string(),
            owners: AtomicU64::new(1),
        }
    }

    /// Keys are stored as `<namespace>:<key>`, so apps sharing a Redis keep their locks apart. A
    /// blank namespace is refused, as Java refuses it. Services of the three ports share a lock
    /// when they use the same namespace.
    pub fn namespace(mut self, namespace: &str) -> Result<Self, Error> {
        if namespace.trim().is_empty() {
            return Err(Error::Invalid("a lock namespace can't be blank".to_owned()));
        }
        self.namespace = namespace.to_owned();
        Ok(self)
    }

    /// The shared connection's timeouts and reconnection (redis's own settings). By default,
    /// redis's, but a 3-second response timeout, as Redisson's, and 3 reconnection attempts. Its
    /// connection and response timeouts together also bound how long a waiter takes to open its
    /// own connection.
    pub fn connection_config(mut self, config: ConnectionManagerConfig) -> Self {
        self.redis = Arc::new(Redis {
            client: self.redis.client.clone(),
            config,
            connection: OnceCell::new(),
        });
        self
    }

    async fn lock(
        &self,
        key: &str,
        max_wait: Option<Duration>,
        max_hold: Duration,
    ) -> Result<Option<AsyncLease>, Error> {
        check_arguments(key, max_hold)?;
        let failed = |source: Box<dyn std::error::Error + Send + Sync>| Error::Lock {
            key: key.to_owned(),
            source,
        };
        // A wait too long to count (`Duration::MAX`) has no limit, like `acquire`'s.
        let deadline = max_wait.and_then(|wait| Instant::now().checked_add(wait));
        let owner = format!(
            "{}:{}",
            self.id,
            self.owners.fetch_add(1, Ordering::Relaxed)
        );
        let mut attempt = Attempt {
            redis: self.redis.clone(),
            key: key.to_owned(),
            stored: format!("{}:{key}", self.namespace),
            owner,
            millis: hold_millis(max_hold).to_string(),
            unanswered: false,
        };
        let mut releases: Option<PubSubStream> = None;
        loop {
            let left = match attempt.try_lock().await {
                Ok(None) => return Ok(Some(attempt.into_lease(max_hold))),
                Ok(Some(left)) => left,
                Err(e) => return Err(failed(Box::new(e))),
            };
            let remaining =
                deadline.map(|deadline| deadline.saturating_duration_since(Instant::now()));
            if remaining == Some(Duration::ZERO) {
                return Ok(None);
            }
            let Some(notices) = releases.as_mut() else {
                // Subscribed only now, and tried once more straight after, so a release between
                // the first try and the subscription isn't missed.
                releases = Some(
                    self.redis
                        .subscribe(&lock_channel(&attempt.stored))
                        .await
                        .map_err(|e| failed(Box::new(e)))?,
                );
                continue;
            };
            // Until a release is announced, or the holder's time runs out, or the wait does.
            let mut wait = match left {
                -1 => IDLE_WAIT,
                left => Duration::from_millis(u64::try_from(left).unwrap_or(0)),
            };
            if let Some(remaining) = remaining {
                wait = wait.min(remaining);
            }
            if let Ok(None) = tokio::time::timeout(wait, notices.next()).await {
                return Err(failed(
                    "the connection waiting for the lock's release closed".into(),
                ));
            }
        }
    }
}

impl fmt::Debug for RedisKeyedLockProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Not the client: its connection details hold the password.
        f.debug_struct("RedisKeyedLockProvider")
            .field("namespace", &self.namespace)
            .finish_non_exhaustive()
    }
}

impl AsyncKeyedLockProvider for RedisKeyedLockProvider {
    fn acquire<'a>(
        &'a self,
        key: &'a str,
        max_hold: Duration,
    ) -> BoxFuture<'a, Result<AsyncLease, Error>> {
        Box::pin(async move {
            Ok(self
                .lock(key, None, max_hold)
                .await?
                .expect("an unbounded wait ends acquired"))
        })
    }

    fn try_acquire<'a>(
        &'a self,
        key: &'a str,
        max_wait: Duration,
        max_hold: Duration,
    ) -> BoxFuture<'a, Result<Option<AsyncLease>, Error>> {
        Box::pin(self.lock(key, Some(max_wait), max_hold))
    }
}

impl Redis {
    async fn connection(&self) -> Result<ConnectionManager, RedisError> {
        self.connection
            .get_or_try_init(|| {
                ConnectionManager::new_with_config(self.client.clone(), self.config.clone())
            })
            .await
            .cloned()
    }

    /// Runs one of the scripts; once more after a dropped connection (the connection manager
    /// reconnects) or a timeout. Both are safe to send twice: a lock try finding its own owner
    /// counts as taken, and an unlock's latch answers the same again.
    async fn script<T: FromRedisValue>(
        &self,
        script: &Script,
        keys: &[&str],
        args: &[&str],
    ) -> Result<T, RedisError> {
        let mut connection = self.connection().await?;
        let mut invocation = script.prepare_invoke();
        for key in keys {
            invocation.key(*key);
        }
        for arg in args {
            invocation.arg(*arg);
        }
        match invocation.invoke_async(&mut connection).await {
            Err(e) if e.is_unrecoverable_error() || e.is_timeout() => {
                invocation.invoke_async(&mut connection).await
            }
            answer => answer,
        }
    }

    /// A connection of the waiter's own, subscribed to the key's release announcements.
    async fn subscribe(&self, channel: &str) -> Result<PubSubStream, RedisError> {
        let subscribing = async {
            let mut pubsub = self.client.get_async_pubsub().await?;
            pubsub.subscribe(channel).await?;
            Ok(pubsub.into_on_message())
        };
        let limit = self
            .config
            .connection_timeout()
            .zip(self.config.response_timeout())
            .map(|(connect, respond)| connect + respond);
        match limit {
            Some(limit) => tokio::time::timeout(limit, subscribing)
                .await
                .unwrap_or_else(|_| {
                    Err(std::io::Error::new(
                        std::io::ErrorKind::TimedOut,
                        "listening for the lock's release timed out",
                    )
                    .into())
                }),
            None => subscribing.await,
        }
    }
}

/// One acquire's owner, from its first try to its lease. Dropped while a try is unanswered (the
/// acquire cancelled, or the try's answer lost), it sends the release for its owner in the
/// background: the try may have taken the key, which must not stay held until its expiry.
struct Attempt {
    redis: Arc<Redis>,
    key: String,
    stored: String,
    owner: String,
    millis: String,
    unanswered: bool,
}

impl Attempt {
    /// `None` if taken; else the holder's time left in milliseconds.
    async fn try_lock(&mut self) -> Result<Option<i64>, RedisError> {
        // Armed while the command is on its way, should the acquire be dropped meanwhile.
        self.unanswered = true;
        let answer = self
            .redis
            .script(&LOCK_SCRIPT, &[&self.stored], &[&self.millis, &self.owner])
            .await;
        // Failed, it may still have run only if its answer was lost, not its request (a refused
        // connection, a wrong password and an error reply ran nothing): then it gives the key back.
        self.unanswered = matches!(&answer, Err(e) if may_have_run(e));
        answer
    }

    fn hold(&mut self) -> RedisHold {
        RedisHold {
            redis: self.redis.clone(),
            stored: std::mem::take(&mut self.stored),
            owner: std::mem::take(&mut self.owner),
            millis: std::mem::take(&mut self.millis),
        }
    }

    fn into_lease(mut self, max_hold: Duration) -> AsyncLease {
        let held = Held::Redis(Box::new(self.hold()));
        AsyncLease::new(&self.key, held, max_hold)
    }
}

impl Drop for Attempt {
    fn drop(&mut self) {
        if self.unanswered {
            let hold = self.hold();
            let key = std::mem::take(&mut self.key);
            in_the_background(async move { hold.give_back(&key).await });
        }
    }
}

/// What a held Redis lock keeps: the key, the owner that unlocks it, and its hold in milliseconds
/// (Redisson's unlock renews the expiry to it when the owner is still counted).
pub(crate) struct RedisHold {
    redis: Arc<Redis>,
    stored: String,
    owner: String,
    millis: String,
}

impl RedisHold {
    /// Unlocks, if the key is still this lease's. Never fails: a failure is logged, and the key's
    /// expiry frees it.
    pub(crate) async fn release(self, key: &str) {
        match self.unlock().await {
            Ok(Some(1)) => {}
            // Java's level: its time in Redis ran out just before; nothing is wrong.
            Ok(None) => debug!("Lock '{key}' was no longer held by this lease when released"),
            Ok(Some(_)) => error!(
                "Lock '{key}' could not be released (Redis still counts it held); it stays held \
                 in Redis until its max_hold runs out"
            ),
            Err(e) => error!(
                "Lock '{key}' could not be released ({e}); it stays held in Redis until its \
                 max_hold runs out"
            ),
        }
    }

    /// Unlocks after an acquire given up part way, which may or may not have taken the key.
    async fn give_back(self, key: &str) {
        match self.unlock().await {
            Ok(Some(1)) => {
                debug!("Lock '{key}': an acquire given up part way had taken it; given back")
            }
            Ok(None) => {}
            Ok(Some(_)) => warn!(
                "Lock '{key}': an acquire given up part way had taken it, and Redis still counts \
                 it held; the key stays held until its max_hold runs out"
            ),
            Err(e) => warn!(
                "Lock '{key}': an acquire given up part way may have taken it, and giving it \
                 back failed ({e}); if it did, the key stays held until its max_hold runs out"
            ),
        }
    }

    /// Redisson's unlock: 1 when it deleted the key, nil when this lease's owner no longer held
    /// it (its time ran out first).
    async fn unlock(&self) -> Result<Option<i64>, RedisError> {
        // A latch of its own for each unlock: Redisson's name, with a random id.
        let latch = format!(
            "{}:{}",
            prefix_name("redisson_unlock_latch", &self.stored),
            uuid::Uuid::new_v4().simple()
        );
        let channel = lock_channel(&self.stored);
        let answer = self
            .redis
            .script(
                &UNLOCK_SCRIPT,
                &[&self.stored, &channel, &latch],
                &[
                    UNLOCK_MESSAGE,
                    &self.millis,
                    &self.owner,
                    "publish",
                    LATCH_MILLIS,
                ],
            )
            .await?;
        // Answered, the latch is no longer needed: deleted without waiting, as Redisson does. If
        // that fails, it expires on its own.
        let redis = self.redis.clone();
        in_the_background(async move {
            if let Ok(mut connection) = redis.connection().await {
                let _: Result<(), RedisError> = ::redis::cmd("DEL")
                    .arg(&latch)
                    .query_async(&mut connection)
                    .await;
            }
        });
        Ok(answer)
    }
}

/// Where a release is announced: Redisson's channel for the stored key.
fn lock_channel(stored: &str) -> String {
    prefix_name("redisson_lock__channel", stored)
}

/// Redisson's `RedissonObject.prefixName`: the name in `{}` (a hash tag, keeping it on the key's
/// slot in a cluster), unless it has one already.
fn prefix_name(prefix: &str, name: &str) -> String {
    if name.contains('{') {
        format!("{prefix}:{name}")
    } else {
        format!("{prefix}:{{{name}}}")
    }
}

/// Whether a command that failed may still have run on the server: its answer was lost (a
/// timeout, a connection dropped while it waited), not its request.
fn may_have_run(e: &RedisError) -> bool {
    (e.is_timeout() || e.is_connection_dropped()) && !e.is_connection_refusal()
}

/// `max_hold` as Redis's expiry: whole milliseconds, at least 1 (`PEXPIRE 0` deletes the key at
/// once, and a shorter hold would round down to it), at most `LONGEST_HOLD_MILLIS`. Java and
/// Python round the same way.
pub(crate) fn hold_millis(max_hold: Duration) -> u64 {
    u64::try_from(max_hold.as_millis())
        .unwrap_or(u64::MAX)
        .clamp(1, LONGEST_HOLD_MILLIS)
}

/// Runs `work` in the background: on the current runtime, or on ekbatan's own where there is
/// none (a drop on a plain thread).
fn in_the_background(work: impl Future<Output = ()> + Send + 'static) {
    match tokio::runtime::Handle::try_current() {
        Ok(runtime) => drop(runtime.spawn(work)),
        Err(_) => drop(crate::blocking::runtime().spawn(work)),
    }
}
