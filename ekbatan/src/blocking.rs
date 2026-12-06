//! The blocking API: everything an app that is not async uses, under plain names (Rust's
//! `reqwest::blocking`; Python's sync API). Each lives with its topic (`action`, `repository`,
//! `persistence`, ...) next to its async twin in `ekbatan::aio`; this module gathers them.
//!
//! The async code is the engine and this API waits on it, so every rule has one copy: an
//! `Action`, `DistributedJob` or `EventHandler` is also an `AsyncAction`, `AsyncDistributedJob`
//! or `AsyncEventHandler` (blanket impls), so it registers in the same registries and runs in the
//! same executor and jobs.
//!
//! Underneath is one tokio runtime of its own (`runtime()`), made the first time it is needed; a
//! pool made outside any runtime lives on it. Calls with no blocking twin (migrations, starting
//! and stopping a `JobRegistry`) are run with `block_on`. This API is for code that is not
//! itself async: called from an async function it blocks that function's thread, and on a
//! single-threaded runtime it panics with a message naming the fix. Build the pools a blocking
//! app uses outside any runtime (in a plain `main`), or in one that lives as long as the app: a
//! pool's housekeeping runs on the runtime it was built in.

pub use crate::action::blocking::{Action, ActionExecutor, ActionExecutorBuilder};
pub use crate::distributed_jobs::blocking::DistributedJob;
pub use crate::keyed_lock::blocking::{KeyedLockProvider, Lease};
pub use crate::local_event_handler::blocking::EventHandler;
pub use crate::persistence::blocking::{Db, Dbs, Transaction};
pub use crate::repository::blocking::Repository;

use std::future::Future;
use std::sync::OnceLock;

static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();

/// The sync API's own tokio runtime (multi-threaded), made on first use.
pub fn runtime() -> &'static tokio::runtime::Runtime {
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .thread_name("ekbatan-blocking")
            .enable_all()
            .build()
            .expect("the sync API's tokio runtime could not start")
    })
}

/// Runs an async ekbatan call to the end and returns its result, from code that is not async:
/// `ekbatan::blocking::block_on(migrator.migrate())`.
///
/// # Panics
///
/// On a single-threaded tokio runtime (`#[tokio::test]` with no arguments,
/// `#[tokio::main(flavor = "current_thread")]`): waiting there would stall every task.
pub fn block_on<F: Future>(future: F) -> F::Output {
    // Inside a sync action, job or handler we are already on one of the runtime's threads:
    // `block_in_place` steps out of it first, so waiting here doesn't stall other work. On a
    // single-threaded runtime's own thread it refuses before running anything (from a
    // `spawn_blocking` thread it doesn't): that refusal gets a message naming the fix.
    let started = std::cell::Cell::new(false);
    let waited = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        tokio::task::block_in_place(|| {
            started.set(true);
            runtime().block_on(future)
        })
    }));
    match waited {
        Ok(output) => output,
        Err(_) if !started.get() => panic!("{CURRENT_THREAD}"),
        Err(payload) => std::panic::resume_unwind(payload),
    }
}

const CURRENT_THREAD: &str = "ekbatan's blocking API was called on a single-threaded tokio \
    runtime, where waiting would stall every task: use ekbatan::aio there, run on a \
    multi-threaded runtime (#[tokio::test(flavor = \"multi_thread\")]), or call it from \
    tokio::task::spawn_blocking";

/// Runs `make` inside the sync API's runtime when no runtime is current, so what it starts (a
/// pool's background work) has a runtime to live on.
pub(crate) fn in_some_runtime<T>(make: impl FnOnce() -> T) -> T {
    if tokio::runtime::Handle::try_current().is_ok() {
        make()
    } else {
        let _inside = runtime().enter();
        make()
    }
}

#[cfg(test)]
mod tests {
    use super::block_on;

    #[test]
    #[should_panic(
        expected = "ekbatan's blocking API was called on a single-threaded tokio runtime"
    )]
    fn a_single_threaded_runtime_is_refused_with_a_message_naming_the_fix() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        runtime.block_on(async { block_on(async {}) });
    }

    #[test]
    fn spawn_blocking_on_a_single_threaded_runtime_works() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .unwrap();
        let v = runtime.block_on(async {
            tokio::task::spawn_blocking(|| block_on(async { 3 }))
                .await
                .unwrap()
        });
        assert_eq!(v, 3);
    }

    #[test]
    fn a_multi_threaded_runtime_and_plain_code_both_work() {
        assert_eq!(block_on(async { 1 }), 1);
        let runtime = tokio::runtime::Runtime::new().unwrap();
        assert_eq!(runtime.block_on(async { block_on(async { 2 }) }), 2);
    }
}
