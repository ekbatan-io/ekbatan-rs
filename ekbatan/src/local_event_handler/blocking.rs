//! `EventHandler`: an event handler whose `handle` is a plain `fn`. `aio::AsyncEventHandler` is
//! the async twin; every `EventHandler` is also an `AsyncEventHandler`.

use std::time::Duration;

use serde::de::DeserializeOwned;

use crate::aio::AsyncEventHandler;
use crate::local_event_handler::EventEnvelope;
use crate::local_event_handler::aio::BlockingHandle;
use crate::{AnyModelEvent, Error};

/// Reacts to one event type: Java's `EventHandler<E>`. It is also an `AsyncEventHandler` (its
/// async twin), so it goes in the same
/// `EventHandlerRegistry` with `with_handler(...)`.
pub trait EventHandler: Send + Sync + 'static {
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
    /// unless set. Asked once, when the handler is registered; zero is refused there. A blocking
    /// call can't be stopped: past its limit it runs on, and whatever it does then is ignored.
    fn timeout(&self) -> Option<Duration> {
        None
    }

    /// One delivery. An `Err` is a failure: retried later, until the retention window ends.
    fn handle(&self, envelope: EventEnvelope<Self::Event>) -> Result<(), Error>;
}

impl<H: EventHandler> AsyncEventHandler for H {
    type Event = H::Event;

    fn name(&self) -> String {
        EventHandler::name(self)
    }

    fn aliases(&self) -> Vec<String> {
        EventHandler::aliases(self)
    }

    fn timeout(&self) -> Option<Duration> {
        EventHandler::timeout(self)
    }

    /// On a multi-thread runtime the handler blocks its worker, which tokio replaces meanwhile
    /// (`block_in_place`); the event handling job runs each delivery in a task of its own, so the
    /// handlers of one batch run side by side. A current-thread runtime has no worker to spare:
    /// the job runs the handler on a thread of its own there (`spawn_blocking`, through
    /// `blocking_handle`); called directly, it runs in place.
    async fn handle(&self, envelope: EventEnvelope<H::Event>) -> Result<(), Error> {
        match tokio::runtime::Handle::try_current().map(|h| h.runtime_flavor()) {
            Ok(tokio::runtime::RuntimeFlavor::MultiThread) => {
                tokio::task::block_in_place(|| EventHandler::handle(self, envelope))
            }
            _ => EventHandler::handle(self, envelope),
        }
    }

    fn blocking_handle() -> Option<BlockingHandle<Self>> {
        Some(<H as EventHandler>::handle)
    }
}
