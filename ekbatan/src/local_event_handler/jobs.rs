//! Java's `EventFanoutJob`, `EventHandlingJob` and `Backoff`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use futures_util::FutureExt as _;
use futures_util::future::join_all;
use opentelemetry::KeyValue;
use tracing::{Instrument as _, error, warn};
use uuid::Uuid;

use super::handler::{AnyEventHandler, EventHandlerRegistry};
use super::notification::{EventNotification, EventNotificationRepository, EventNotificationState};
use crate::action::EventEntityRepository;
use crate::aio::AsyncDatabaseRegistry;
use crate::aio::AsyncDistributedJob;
use crate::distributed_jobs::{ExecutionContext, FixedDelay, IntoSchedule, java_duration};
use crate::error::panic_message;
use crate::telemetry::{FutureExt as _, local_event_handler_meter};
use crate::{Clock, Error, Instant, ShardIdentifier, SystemClock};

const BASE: Duration = Duration::from_secs(30);

/// How finely an idle wait is cut, so a stopping scheduler is noticed within this long. Java's
/// wait ends when the scheduler interrupts the thread; ekbatan-py cuts its wait the same way.
const SLEEP_SLICE: Duration = Duration::from_millis(100);

/// Java's `shouldStop(ctx)`: the scheduler is stopping.
fn should_stop(ctx: &ExecutionContext) -> bool {
    ctx.scheduler_state().is_shutting_down()
}

/// Waits `delay`, or until the scheduler starts stopping, whichever comes first.
async fn idle(ctx: &ExecutionContext, delay: Duration) {
    let until = tokio::time::Instant::now() + delay;
    while !should_stop(ctx) {
        let now = tokio::time::Instant::now();
        if now >= until {
            return;
        }
        tokio::time::sleep((until - now).min(SLEEP_SLICE)).await;
    }
}

/// Java's `Backoff.delay`: 30s doubled per attempt (attempts >= 1), capped at `cap`.
pub fn backoff_delay(attempts: u32, cap: Duration) -> Duration {
    let exponent = attempts.saturating_sub(1).min(30);
    BASE.saturating_mul(1u32 << exponent).min(cap)
}

fn plus(at: Instant, d: Duration) -> Instant {
    at + chrono::Duration::from_std(d).unwrap_or(chrono::Duration::MAX)
}

/// Copies new events into one notification per subscribed handler: Java's `EventFanoutJob`.
pub struct EventFanoutJob {
    name: String,
    poll_delay: Duration,
    batch_size: u64,
    database_registry: AsyncDatabaseRegistry,
    event_handler_registry: EventHandlerRegistry,
    clock: Arc<dyn Clock>,
}

impl EventFanoutJob {
    pub const DEFAULT_NAME: &'static str = "ekbatan-event-fanout";

    /// `database_registry`: the async registry, or the blocking one (they share the pools).
    pub fn new(
        database_registry: impl Into<AsyncDatabaseRegistry>,
        event_handler_registry: EventHandlerRegistry,
    ) -> Self {
        EventFanoutJob {
            name: Self::DEFAULT_NAME.to_owned(),
            poll_delay: Duration::from_secs(1),
            batch_size: 200,
            database_registry: database_registry.into(),
            event_handler_registry,
            clock: Arc::new(SystemClock),
        }
    }

    pub fn name(mut self, name: &str) -> Self {
        self.name = name.to_owned();
        self
    }

    pub fn poll_delay(mut self, delay: Duration) -> Self {
        self.poll_delay = delay.max(Duration::from_millis(1));
        self
    }

    pub fn batch_size(mut self, size: u64) -> Self {
        self.batch_size = size.max(1);
        self
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// One pass over every shard, at the same time. True if any event was fanned out.
    pub async fn drain_one_round(&self) -> Result<bool, Error> {
        let shards: Vec<ShardIdentifier> = self.database_registry.shards();
        let counts = join_all(shards.into_iter().map(|s| self.drain_batch(s))).await;
        let mut any = false;
        for count in counts {
            any |= count? > 0;
        }
        Ok(any)
    }

    async fn drain_batch(&self, shard: ShardIdentifier) -> Result<usize, Error> {
        let handled = self.event_handler_registry.handled_event_types();
        if handled.is_empty() {
            return Ok(0);
        }
        // The events are read from the shard's replica (its primary when it has none), as
        // Java's fan-out reads them; a replica behind the primary may show an event that was
        // fanned out already, whose notifications the INSERT then skips. Read before the
        // transaction begins, so one connection at a time is enough.
        let events = EventEntityRepository::find_undelivered(
            &mut self.database_registry.secondary(shard)?,
            &handled,
            self.batch_size,
        )
        .await?;
        if events.is_empty() {
            return Ok(0);
        }
        let manager = self.database_registry.transaction_manager(shard)?;
        let mut tx = manager.begin().await?;
        let result = async {
            let now = self.clock.instant();
            let mut notifications = Vec::new();
            for event in &events {
                let event_type = event.event_type.clone().unwrap_or_default();
                for handler_name in self.event_handler_registry.subscribers_for(&event_type) {
                    notifications.push(EventNotification {
                        id: Uuid::new_v4(),
                        event_id: event.id,
                        handler_name: handler_name.clone(),
                        namespace: event.namespace.clone(),
                        action_id: event.action_id,
                        action_name: event.action_name.clone(),
                        action_params: event.action_params.clone(),
                        started_date: event.started_date,
                        completion_date: event.completion_date,
                        model_id: event.model_id.clone(),
                        model_type: event.model_type.clone(),
                        event_type: event_type.clone(),
                        payload: event.payload.clone(),
                        event_date: event.event_date,
                        state: EventNotificationState::Pending,
                        attempts: 0,
                        next_retry_at: event.event_date,
                        created_date: now,
                        updated_date: now,
                    });
                }
            }
            EventNotificationRepository::add_all_no_result(&mut tx.db(), &notifications).await?;
            let ids: Vec<Uuid> = events.iter().map(|e| e.id).collect();
            EventEntityRepository::mark_delivered(&mut tx.db(), &ids).await?;
            Ok::<(usize, usize), Error>((events.len(), notifications.len()))
        }
        .await;
        match result {
            Ok((events, notifications)) => {
                tx.commit().await?;
                if events > 0 {
                    let meter = local_event_handler_meter();
                    meter
                        .u64_counter("ekbatan.events.fanned_out")
                        .with_description(
                            "Source events transitioned from undelivered to delivered by the \
                             fan-out job",
                        )
                        .with_unit("{event}")
                        .build()
                        .add(events as u64, &[]);
                    meter
                        .u64_counter("ekbatan.events.notifications_created")
                        .with_description(
                            "Notification rows materialized by the fan-out job (one per event x \
                             subscribed handler)",
                        )
                        .with_unit("{notification}")
                        .build()
                        .add(notifications as u64, &[]);
                }
                Ok(events)
            }
            Err(e) => {
                let _ = tx.rollback().await;
                Err(e)
            }
        }
    }
}

impl AsyncDistributedJob for EventFanoutJob {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of(self.poll_delay)?)
    }

    /// Loops until the registry stops, as Java's: drains, and waits only when there was nothing.
    async fn execute(&self, ctx: &ExecutionContext) -> Result<(), Error> {
        while !should_stop(ctx) {
            match self.drain_one_round().await {
                Ok(true) => {}
                Ok(false) => idle(ctx, self.poll_delay).await,
                Err(e) => {
                    error!("Event fan-out failed: {e}");
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

/// Runs the handlers on due notifications: Java's `EventHandlingJob`.
pub struct EventHandlingJob {
    name: String,
    poll_delay: Duration,
    batch_size: u64,
    max_backoff_cap: Duration,
    retention_window: Duration,
    database_registry: AsyncDatabaseRegistry,
    event_handler_registry: EventHandlerRegistry,
    clock: Arc<dyn Clock>,
}

impl EventHandlingJob {
    pub const DEFAULT_NAME: &'static str = "ekbatan-event-handling";

    /// `database_registry`: the async registry, or the blocking one (they share the pools).
    pub fn new(
        database_registry: impl Into<AsyncDatabaseRegistry>,
        event_handler_registry: EventHandlerRegistry,
    ) -> Self {
        EventHandlingJob {
            name: Self::DEFAULT_NAME.to_owned(),
            poll_delay: Duration::from_secs(1),
            batch_size: 100,
            max_backoff_cap: Duration::from_secs(5 * 60),
            retention_window: Duration::from_secs(7 * 24 * 3600),
            database_registry: database_registry.into(),
            event_handler_registry,
            clock: Arc::new(SystemClock),
        }
    }

    pub fn name(mut self, name: &str) -> Self {
        self.name = name.to_owned();
        self
    }

    pub fn poll_delay(mut self, delay: Duration) -> Self {
        self.poll_delay = delay.max(Duration::from_millis(1));
        self
    }

    pub fn batch_size(mut self, size: u64) -> Self {
        self.batch_size = size.max(1);
        self
    }

    pub fn max_backoff_cap(mut self, cap: Duration) -> Self {
        self.max_backoff_cap = cap.max(Duration::from_millis(1));
        self
    }

    pub fn retention_window(mut self, window: Duration) -> Self {
        self.retention_window = window.max(Duration::from_millis(1));
        self
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// One pass over every shard. True if any notification was taken.
    pub async fn drain_one_round(&self) -> Result<bool, Error> {
        let shards: Vec<ShardIdentifier> = self.database_registry.shards();
        let counts = join_all(shards.into_iter().map(|s| self.drain_batch(s))).await;
        let mut any = false;
        for count in counts {
            any |= count? > 0;
        }
        Ok(any)
    }

    async fn drain_batch(&self, shard: ShardIdentifier) -> Result<usize, Error> {
        let now = self.clock.instant();
        let notifications = {
            let mut db = self.database_registry.primary(shard)?;
            EventNotificationRepository::find_due(&mut db, self.batch_size, now).await?
        };
        if notifications.is_empty() {
            return Ok(0);
        }
        let (preflight_expired, to_invoke): (Vec<_>, Vec<_>) = notifications
            .iter()
            .partition(|n| now > plus(n.event_date, self.retention_window));
        // Each delivery runs in a task of its own, as each of Java's runs on a virtual thread of
        // its own: a blocking handler holds up its own delivery, not its batch.
        let tasks: Vec<_> = to_invoke
            .iter()
            .map(|n| {
                let handler = self.event_handler_registry.handler_for(&n.handler_name);
                let n = (*n).clone();
                tokio::spawn(
                    async move { invoke(handler, &n).await }
                        .instrument(tracing::Span::current())
                        .with_current_context(),
                )
            })
            .collect();
        let mut succeeded = Vec::new();
        let mut failed = Vec::new();
        for (n, task) in to_invoke.iter().zip(tasks) {
            // A task that ended without an answer (its runtime shut down) is a failed delivery,
            // as Java records a fork that died.
            let ok = task.await.unwrap_or_else(|died| {
                error!(
                    "Handler '{}' died while processing event {} (attempts={}); recording FAILED: \
                     {died}",
                    n.handler_name, n.event_id, n.attempts
                );
                false
            });
            if ok {
                succeeded.push(*n);
            } else {
                failed.push(*n);
            }
        }
        let after = self.clock.instant();
        let mut failed_expired = Vec::new();
        let mut retry_by_attempts: BTreeMap<i32, Vec<&EventNotification>> = BTreeMap::new();
        for n in failed {
            let deadline = plus(n.event_date, self.retention_window);
            let next = plus(
                after,
                backoff_delay((n.attempts + 1) as u32, self.max_backoff_cap),
            );
            if next > deadline {
                failed_expired.push(n);
            } else {
                retry_by_attempts.entry(n.attempts).or_default().push(n);
            }
        }
        let ids = |rows: &[&EventNotification]| rows.iter().map(|n| n.id).collect::<Vec<_>>();
        let mut db = self.database_registry.primary(shard)?;
        EventNotificationRepository::mark_expired_all_preflight(
            &mut db,
            &ids(&preflight_expired),
            after,
        )
        .await?;
        EventNotificationRepository::mark_succeeded_all(&mut db, &ids(&succeeded), after).await?;
        EventNotificationRepository::mark_expired_all_post_failure(
            &mut db,
            &ids(&failed_expired),
            after,
        )
        .await?;
        for (attempts, rows) in &retry_by_attempts {
            let next = plus(
                after,
                backoff_delay((*attempts + 1) as u32, self.max_backoff_cap),
            );
            EventNotificationRepository::mark_failed_bucket(&mut db, &ids(rows), next, after)
                .await?;
        }
        let meter = local_event_handler_meter();
        let handled = meter
            .u64_counter("ekbatan.events.handled")
            .with_description(
                "Notification rows processed by the event-handling job, tagged by outcome",
            )
            .with_unit("{notification}")
            .build();
        let record = |rows: &[&EventNotification], outcome: &'static str| {
            let mut by_handler: BTreeMap<&str, u64> = BTreeMap::new();
            for n in rows {
                *by_handler.entry(&n.handler_name).or_default() += 1;
            }
            for (handler, count) in by_handler {
                handled.add(
                    count,
                    &[
                        KeyValue::new("outcome", outcome),
                        KeyValue::new("handler", handler.to_owned()),
                    ],
                );
            }
        };
        record(&preflight_expired, "expired_preflight");
        record(&succeeded, "succeeded");
        record(&failed_expired, "expired_postfailure");
        for rows in retry_by_attempts.values() {
            record(rows, "failed_retry");
        }
        let lag = meter
            .f64_histogram("ekbatan.events.delivery.lag")
            .with_description("Age of the source event when its handler succeeded")
            .with_unit("s")
            .build();
        for n in &succeeded {
            let age = (after - n.event_date).to_std().unwrap_or_default();
            lag.record(
                age.as_secs_f64(),
                &[KeyValue::new("handler", n.handler_name.clone())],
            );
        }
        self.log_discarded(
            &failed_expired,
            "exhausted the retention window after repeated handler failures",
        );
        self.log_discarded(
            &preflight_expired,
            "was already past the retention window when it was claimed",
        );
        Ok(notifications.len())
    }

    fn log_discarded(&self, rows: &[&EventNotification], reason: &str) {
        let mut by_handler: BTreeMap<&str, Vec<&&EventNotification>> = BTreeMap::new();
        for n in rows {
            by_handler.entry(&n.handler_name).or_default().push(n);
        }
        for (handler, discarded) in by_handler {
            error!(
                "DISCARDED {} event notification(s) for handler '{handler}' - each {reason} \
                 ({}). These events will never be delivered. Example event: {} (attempts={}).",
                discarded.len(),
                java_duration(self.retention_window),
                discarded[0].event_id,
                discarded[0].attempts
            );
        }
    }
}

/// Runs one notification's handler, timing it (`ekbatan.events.handler.duration`, by handler
/// and `succeeded` / `failed`; wall-clock time, not the injected clock). True on success.
async fn invoke(handler: Option<Arc<dyn AnyEventHandler>>, n: &EventNotification) -> bool {
    let started = std::time::Instant::now();
    let ok = invoke_handler(handler, n).await;
    local_event_handler_meter()
        .f64_histogram("ekbatan.events.handler.duration")
        .with_description("Wall-clock duration of a single event-handler invocation")
        .with_unit("s")
        .build()
        .record(
            started.elapsed().as_secs_f64(),
            &[
                KeyValue::new("handler", n.handler_name.clone()),
                KeyValue::new("outcome", if ok { "succeeded" } else { "failed" }),
            ],
        );
    ok
}

/// Java's lines: a failure at WARN; a panic, Rust's `Error` (a bug, not a failure the handler
/// reports), at ERROR; a row whose handler is gone is a failure of that handler.
async fn invoke_handler(handler: Option<Arc<dyn AnyEventHandler>>, n: &EventNotification) -> bool {
    let failed = |message: &dyn std::fmt::Display| {
        warn!(
            "Handler '{}' failed while processing event {} (attempts={}): {message}",
            n.handler_name, n.event_id, n.attempts
        );
        false
    };
    let Some(handler) = handler else {
        return failed(&format!(
            "No handler registered with name: {} (event {})",
            n.handler_name, n.event_id
        ));
    };
    // A panicking handler is a failed delivery, retried with backoff, as an `Err` is.
    match std::panic::AssertUnwindSafe(handler.handle(n))
        .catch_unwind()
        .await
    {
        Ok(Ok(())) => true,
        Ok(Err(e)) => failed(&e),
        Err(panic) => {
            error!(
                "Handler '{}' panicked while processing event {} (attempts={}): {}",
                n.handler_name,
                n.event_id,
                n.attempts,
                panic_message(&*panic)
            );
            false
        }
    }
}

impl AsyncDistributedJob for EventHandlingJob {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of(self.poll_delay)?)
    }

    async fn execute(&self, ctx: &ExecutionContext) -> Result<(), Error> {
        while !should_stop(ctx) {
            match self.drain_one_round().await {
                Ok(true) => {}
                Ok(false) => idle(ctx, self.poll_delay).await,
                Err(e) => {
                    error!("Event handling failed: {e}");
                    return Err(e);
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn backoff_doubles_from_30s_up_to_the_cap() {
        let cap = Duration::from_secs(300);
        let delays: Vec<u64> = (1..=6).map(|a| backoff_delay(a, cap).as_secs()).collect();
        assert_eq!(delays, [30, 60, 120, 240, 300, 300]);
        assert_eq!(backoff_delay(100, cap), cap);
    }
}
