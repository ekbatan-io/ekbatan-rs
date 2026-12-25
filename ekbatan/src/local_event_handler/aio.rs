//! `AsyncEventHandler`: an event handler whose `handle` is awaited. `blocking::EventHandler` is its
//! blocking twin; every `EventHandler` is also an `AsyncEventHandler`.

use std::future::Future;
use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::local_event_handler::EventEnvelope;
use crate::{AnyModelEvent, Error};

/// A blocking handler's plain `handle`, as `AsyncEventHandler::blocking_handle` gives it.
pub(crate) type BlockingHandle<H> =
    fn(&H, EventEnvelope<<H as AsyncEventHandler>::Event>) -> Result<(), Error>;

/// Reacts to one event type, with an awaited `handle`: the async twin of `EventHandler` (Java's
/// `EventHandler<E>`).
pub trait AsyncEventHandler: Send + Sync + 'static {
    /// The event type this handler subscribes to.
    type Event: AnyModelEvent + DeserializeOwned + Send;

    /// Stable across deploys: stored on each notification row.
    fn name(&self) -> String;

    /// Former names whose queued rows still route here (lookup only): for renaming a handler.
    fn aliases(&self) -> Vec<String> {
        Vec::new()
    }

    /// The longest one call to `handle` may run before the event handling job stops waiting for
    /// it and records a failure. `None` (the default) takes the job's `handler_timeout`, 1 minute
    /// unless set. Asked once, when the handler is registered; zero is refused there. Turned off
    /// with every other limit by the job's `handler_timeout_enabled(false)`.
    fn timeout(&self) -> Option<Duration> {
        None
    }

    /// One delivery. An `Err` is a failure: retried later, until the retention window ends.
    fn handle(
        &self,
        envelope: EventEnvelope<Self::Event>,
    ) -> impl Future<Output = Result<(), Error>> + Send;

    /// Not for you to write: a blocking `EventHandler` gives its plain `handle` here, so the
    /// event handling job can run it on a thread of its own where the runtime has no worker to
    /// spare for `block_in_place` (a current-thread runtime).
    #[doc(hidden)]
    fn blocking_handle() -> Option<BlockingHandle<Self>> {
        None
    }
}
