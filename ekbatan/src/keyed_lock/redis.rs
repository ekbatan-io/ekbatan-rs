//! `RedisKeyedLockProvider`: keyed locks across instances, through Redis - Java's
//! `ekbatan-keyed-lock-redis`. Behind the `redis` feature.
//!
//! A held lock is a Redis string at `<namespace>:<key>`, holding its lease's own random token,
//! set only if absent and with an expiry of `max_hold`: the expiry frees the key if the holder
//! never lets go. A release deletes the key only while it still holds the token, so a lease whose
//! time ran out never deletes the next holder's, and announces it on the channel of the same
//! name, where waiters listen. Java's provider is a Redisson lock (a hash, for re-entry); Rust's
//! leases don't re-enter, so the key is a plain string.

use std::fmt;
use std::future::Future;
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

/// Takes `KEYS[1]` for the token `ARGV[1]` for `ARGV[2]` milliseconds and answers nil; or, while
/// another token holds it, answers its time left in milliseconds (-1: it has no expiry). A key
/// already holding this token counts as taken: a try is sent again after a dropped connection, and
/// the first may have gone through.
const LOCK: &str = "
if redis.call('set', KEYS[1], ARGV[1], 'NX', 'PX', ARGV[2])
    or redis.call('get', KEYS[1]) == ARGV[1] then
  return nil
end
return redis.call('pttl', KEYS[1])
";

/// Deletes `KEYS[1]` if it still holds the token `ARGV[1]`, announces it on the channel `ARGV[2]`
/// and answers 1; answers 0 when the key is gone or holds another token (its time ran out first).
const UNLOCK: &str = "
if redis.call('get', KEYS[1]) == ARGV[1] then
  redis.call('del', KEYS[1])
  redis.call('publish', ARGV[2], 'released')
  return 1
end
return 0
";

static LOCK_SCRIPT: LazyLock<Script> = LazyLock::new(|| Script::new(LOCK));
static UNLOCK_SCRIPT: LazyLock<Script> = LazyLock::new(|| Script::new(UNLOCK));

/// How long a waiter waits for a release before trying again when the key has no expiry to wait
/// out (a key set by something other than this provider): Python's 5 seconds.
const IDLE_WAIT: Duration = Duration::from_secs(5);

/// The longest expiry given to Redis, which refuses one past the end of its clock: a longer
/// `max_hold` (`Duration::MAX`) is held this long, about 146 million years.
const LONGEST_HOLD_MILLIS: u64 = i64::MAX as u64 / 2;

/// How long a command may take: Redisson's (Java's client's) 3 seconds rather than redis's own
/// 500 ms, so a Redis busy for a moment (forking for a snapshot) doesn't fail a lock.
const RESPONSE_TIMEOUT: Duration = Duration::from_secs(3);

/// How often a lost connection is tried again before a lock call fails: Redisson's 3, not redis's
/// own 6, whose growing pauses kept every lock call waiting about 10 seconds while Redis was down.
const RECONNECTS: usize = 3;

/// Across instances, through Redis: Java's `RedisKeyedLockProvider`. A held lease is a key with
/// an expiry of `max_hold`: nothing is kept open for it, and a holder that dies frees the key when
/// the expiry comes. A waiter keeps one connection of its own to Redis while it waits.
///
/// For one Redis server, or a primary with replicas: not Redlock (several primaries), and not
/// Redis Cluster or Sentinel. A failover that loses the key loses the lock, as with Java's.
pub struct RedisKeyedLockProvider {
    redis: Arc<Redis>,
    namespace: String,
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
        }
    }

    /// Keys are stored as `<namespace>:<key>`, so apps sharing a Redis keep their locks apart. A
    /// blank namespace is refused, as Java refuses it.
    pub fn namespace(mut self, namespace: &str) -> Result<Self, Error> {
        if namespace.trim().is_empty() {
            return Err(Error::Invalid("a lock namespace can't be blank".to_owned()));
        }
        self.namespace = namespace.to_owned();
        Ok(self)
    }

    /// The shared connection's timeouts and reconnection (redis's own settings). By default,
    /// redis's, but Redisson's 3-second response timeout and 3 reconnection attempts. Its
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
        let millis = hold_millis(max_hold).to_string();
        let mut attempt = Attempt {
            redis: self.redis.clone(),
            key: key.to_owned(),
            stored: format!("{}:{key}", self.namespace),
            token: uuid::Uuid::new_v4().to_string(),
            unanswered: false,
        };
        let mut releases: Option<PubSubStream> = None;
        loop {
            let left = match attempt.try_lock(&millis).await {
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
                        .subscribe(&attempt.stored)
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
    /// reconnects) or a timeout. Each script is safe to repeat for its token.
    async fn script<T: FromRedisValue>(
        &self,
        script: &Script,
        key: &str,
        args: [&str; 2],
    ) -> Result<T, RedisError> {
        let mut connection = self.connection().await?;
        let mut invocation = script.key(key);
        for arg in args {
            invocation.arg(arg);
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

/// One acquire's token, from its first try to its lease. Dropped while a try is unanswered (the
/// acquire cancelled, or the try's answer lost), it sends the release for its token in the
/// background: the try may have taken the key, which must not stay held until its expiry.
struct Attempt {
    redis: Arc<Redis>,
    key: String,
    stored: String,
    token: String,
    unanswered: bool,
}

impl Attempt {
    /// `None` if taken; else the holder's time left in milliseconds.
    async fn try_lock(&mut self, millis: &str) -> Result<Option<i64>, RedisError> {
        // Armed while the command is on its way, should the acquire be dropped meanwhile.
        self.unanswered = true;
        let answer = self
            .redis
            .script(&LOCK_SCRIPT, &self.stored, [&self.token, millis])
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
            token: std::mem::take(&mut self.token),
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

/// What a held Redis lock keeps: the key and the token that unlocks it.
pub(crate) struct RedisHold {
    redis: Arc<Redis>,
    stored: String,
    token: String,
}

impl RedisHold {
    /// Unlocks, if the key still holds this lease's token. Never fails: a failure is logged, and
    /// the key's expiry frees it.
    pub(crate) async fn release(self, key: &str) {
        match self.unlock().await {
            Ok(1) => {}
            // Java's level: its time in Redis ran out just before; nothing is wrong.
            Ok(_) => debug!("Lock '{key}' was no longer held by this lease when released"),
            Err(e) => error!(
                "Lock '{key}' could not be released ({e}); it stays held in Redis until its \
                 max_hold runs out"
            ),
        }
    }

    /// Unlocks after an acquire given up part way, which may or may not have taken the key.
    async fn give_back(self, key: &str) {
        match self.unlock().await {
            Ok(1) => debug!("Lock '{key}': an acquire given up part way had taken it; given back"),
            Ok(_) => {}
            Err(e) => warn!(
                "Lock '{key}': an acquire given up part way may have taken it, and giving it \
                 back failed ({e}); if it did, the key stays held until its max_hold runs out"
            ),
        }
    }

    async fn unlock(&self) -> Result<i64, RedisError> {
        self.redis
            .script(&UNLOCK_SCRIPT, &self.stored, [&self.token, &self.stored])
            .await
    }
}

/// Whether a command that failed may still have run on the server: its answer was lost (a
/// timeout, a connection dropped while it waited), not its request.
fn may_have_run(e: &RedisError) -> bool {
    (e.is_timeout() || e.is_connection_dropped()) && !e.is_connection_refusal()
}

/// `max_hold` as Redis's expiry: whole milliseconds, at least 1 (Redis refuses 0, and a shorter
/// hold would round down to it), at most `LONGEST_HOLD_MILLIS`.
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
