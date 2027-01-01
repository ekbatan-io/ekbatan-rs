//! `AsyncKeyedLockProvider` and `AsyncLease`: keyed locks waited on with `.await`.
//! `blocking::KeyedLockProvider` and `blocking::Lease` are their blocking twins; the providers serve both.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::sync::OwnedMutexGuard;
use tracing::warn;

#[cfg(feature = "redis")]
use super::redis::RedisHold;
use super::sql::SqlHold;
use crate::Error;

/// A keyed lock, waited on with `.await`: the async twin of `KeyedLockProvider`.
pub trait AsyncKeyedLockProvider: Send + Sync {
    /// Waits until the key is free, then holds it until the lease is released, dropped, or
    /// `max_hold` passes.
    fn acquire<'a>(
        &'a self,
        key: &'a str,
        max_hold: Duration,
    ) -> BoxFuture<'a, Result<AsyncLease, Error>>;

    /// Waits up to `max_wait` (zero: don't wait). `None` if the key stayed held. Contention is
    /// never an error; a failing backend is.
    fn try_acquire<'a>(
        &'a self,
        key: &'a str,
        max_wait: Duration,
        max_hold: Duration,
    ) -> BoxFuture<'a, Result<Option<AsyncLease>, Error>>;
}

/// What a lease releases.
pub(crate) enum Held {
    InProcess(OwnedMutexGuard<()>),
    /// Boxed: a pooled connection is large, and the in-process variant is a pointer.
    Sql(Box<SqlHold>),
    #[cfg(feature = "redis")]
    Redis(Box<RedisHold>),
}

impl Held {
    /// Whether dropping it frees the lock: a mutex guard does, and so does a lock connection,
    /// which closes. A Redis lock is a key with an expiry, and a SQLite lock a row with one:
    /// before that, only a release frees it.
    fn freed_by_drop(&self) -> bool {
        match self {
            Held::InProcess(_) => true,
            // Not on SQLite, whose lock is a row.
            Held::Sql(hold) => hold.freed_by_drop(),
            #[cfg(feature = "redis")]
            Held::Redis(_) => false,
        }
    }
}

/// Why a lease lets go.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Why {
    /// `release()`, or a drop.
    Released,
    /// The watchdog: `max_hold` passed.
    MaxHold,
}

struct LeaseState {
    key: String,
    held: tokio::sync::Mutex<Option<Held>>,
    watchdog: Mutex<Option<tokio::task::JoinHandle<()>>>,
    freed_by_drop: bool,
}

/// A held lock, the async twin of `Lease`. `release().await` frees it; dropping it frees it in
/// the background.
pub struct AsyncLease {
    state: Arc<LeaseState>,
}

impl AsyncLease {
    pub(crate) fn new(key: &str, held: Held, max_hold: Duration) -> AsyncLease {
        let state = Arc::new(LeaseState {
            key: key.to_owned(),
            freed_by_drop: held.freed_by_drop(),
            held: tokio::sync::Mutex::new(Some(held)),
            watchdog: Mutex::new(None),
        });
        let watched = Arc::downgrade(&state);
        let watchdog = tokio::spawn(async move {
            tokio::time::sleep(max_hold).await;
            if let Some(state) = watched.upgrade()
                && release(&state, Why::MaxHold).await
            {
                warn!(
                    "Lock '{}' force-released: held longer than its max hold",
                    state.key
                );
            }
        });
        *state.watchdog.lock().unwrap_or_else(|p| p.into_inner()) = Some(watchdog);
        AsyncLease { state }
    }

    pub fn key(&self) -> &str {
        &self.state.key
    }

    /// Whether this lease still holds the lock: false once `max_hold` passed. (`release()` takes
    /// the lease, so there is no asking after it.)
    pub async fn is_held(&self) -> bool {
        self.state.held.lock().await.is_some()
    }

    /// Releases the lock. It takes the lease, so a lease is released once: a second release
    /// doesn't compile, and can't free a hold taken since. Releasing a lease whose `max_hold`
    /// passed does nothing.
    ///
    /// ```
    /// async fn done(lease: ekbatan::aio::AsyncLease) {
    ///     lease.release().await;
    /// }
    /// ```
    ///
    /// ```compile_fail
    /// async fn done(lease: ekbatan::aio::AsyncLease) {
    ///     lease.release().await;
    ///     lease.release().await; // use of moved value
    /// }
    /// ```
    pub async fn release(self) {
        release(&self.state, Why::Released).await;
    }
}

impl Drop for AsyncLease {
    fn drop(&mut self) {
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let state = self.state.clone();
            runtime.spawn(async move {
                release(&state, Why::Released).await;
            });
        } else if !self.state.freed_by_drop {
            // No runtime here (a plain thread), and only a release frees this lock before its
            // expiry: it runs on ekbatan's own runtime.
            let state = self.state.clone();
            crate::blocking::runtime().spawn(async move {
                release(&state, Why::Released).await;
            });
        } else if let Some(watchdog) = self
            .state
            .watchdog
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
        {
            // No runtime here (a plain thread), so nothing can run the release. The lock goes
            // with the lease all the same: its connection is closed, not pooled (see
            // `LockConnection`), and the database frees the lock with the session.
            watchdog.abort();
        }
    }
}

/// Frees the lock if still held. True if this call freed it.
async fn release(
    state: &LeaseState,
    #[cfg_attr(not(feature = "redis"), allow(unused_variables))] why: Why,
) -> bool {
    let Some(held) = state.held.lock().await.take() else {
        return false;
    };
    if let Some(watchdog) = state
        .watchdog
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .take()
        && tokio::task::try_id() != Some(watchdog.id())
    {
        watchdog.abort();
    }
    match held {
        Held::InProcess(guard) => drop(guard),
        Held::Sql(hold) => hold.release(&state.key).await,
        // At `max_hold` the key's expiry, which is `max_hold`, has freed it already: an unlock
        // now could only meet the next holder's key. Java and Python send nothing then either.
        #[cfg(feature = "redis")]
        Held::Redis(hold) => {
            if why == Why::Released {
                hold.release(&state.key).await;
            }
        }
    }
    true
}
