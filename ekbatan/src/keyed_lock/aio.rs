//! `AsyncKeyedLockProvider` and `AsyncLease`: keyed locks waited on with `.await`.
//! `blocking::KeyedLockProvider` and `blocking::Lease` are their blocking twins; the providers serve both.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures_util::future::BoxFuture;
use tokio::sync::OwnedMutexGuard;
use tracing::warn;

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
}

struct LeaseState {
    key: String,
    held: tokio::sync::Mutex<Option<Held>>,
    watchdog: Mutex<Option<tokio::task::JoinHandle<()>>>,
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
            held: tokio::sync::Mutex::new(Some(held)),
            watchdog: Mutex::new(None),
        });
        let watched = Arc::downgrade(&state);
        let watchdog = tokio::spawn(async move {
            tokio::time::sleep(max_hold).await;
            if let Some(state) = watched.upgrade()
                && release(&state).await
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

    /// Whether this lease still holds the lock: false after `release()` or once `max_hold`
    /// passed.
    pub async fn is_held(&self) -> bool {
        self.state.held.lock().await.is_some()
    }

    /// Releases the lock. Releasing twice is harmless.
    pub async fn release(self) {
        release(&self.state).await;
    }
}

impl Drop for AsyncLease {
    fn drop(&mut self) {
        if let Ok(runtime) = tokio::runtime::Handle::try_current() {
            let state = self.state.clone();
            runtime.spawn(async move {
                release(&state).await;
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
async fn release(state: &LeaseState) -> bool {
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
    }
    true
}
