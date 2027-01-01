//! Java's `EventFanoutJob`, `EventHandlingJob` and `Backoff`.

use std::collections::BTreeMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};
use std::time::Duration;

use futures_util::FutureExt as _;
use futures_util::future::join_all;
use opentelemetry::KeyValue;
use tokio::sync::oneshot;
use tokio::task::{JoinError, JoinHandle};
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

/// How long one handler call may run, unless set: Java's and Python's minute.
const DEFAULT_HANDLER_TIMEOUT: Duration = Duration::from_secs(60);

/// Java's words for a zero limit, with Rust's names.
const ZERO_HANDLER_TIMEOUT: &str = "handler_timeout must be more than zero (left out, it is 1 \
                                    minute); to turn the limit off, set handler_timeout_enabled \
                                    to false";

/// Java's refusal of a zero setting ("batchSize must be positive"), in the setting's Rust name.
fn positive(zero: bool, setting: &str) -> Result<(), Error> {
    if zero {
        return Err(Error::Invalid(format!("{setting} must be positive")));
    }
    Ok(())
}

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

    /// How long the job waits after a round that found nothing: 1 second if not set. Zero is
    /// refused when the job is scheduled or run, as Java refuses it.
    pub fn poll_delay(mut self, delay: Duration) -> Self {
        self.poll_delay = delay;
        self
    }

    /// The most rows one round takes from a shard. Zero is refused when the job is scheduled
    /// or run, as Java refuses it.
    pub fn batch_size(mut self, size: u64) -> Self {
        self.batch_size = size;
        self
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// Java's checks, in Java's order, made when the job is scheduled and when a round runs.
    fn check(&self) -> Result<(), Error> {
        positive(self.poll_delay.is_zero(), "poll_delay")?;
        positive(self.batch_size == 0, "batch_size")
    }

    /// One pass over every shard, at the same time. True if any event was fanned out.
    pub async fn drain_one_round(&self) -> Result<bool, Error> {
        self.check()?;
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
        self.check()?;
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
    pub(super) handler_timeout: Duration,
    handler_timeout_enabled: bool,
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
            handler_timeout: DEFAULT_HANDLER_TIMEOUT,
            handler_timeout_enabled: true,
            database_registry: database_registry.into(),
            event_handler_registry,
            clock: Arc::new(SystemClock),
        }
    }

    pub fn name(mut self, name: &str) -> Self {
        self.name = name.to_owned();
        self
    }

    /// How long the job waits after a round that found nothing: 1 second if not set. Zero is
    /// refused when the job is scheduled or run, as Java refuses it.
    pub fn poll_delay(mut self, delay: Duration) -> Self {
        self.poll_delay = delay;
        self
    }

    /// The most rows one round takes from a shard. Zero is refused when the job is scheduled
    /// or run, as Java refuses it.
    pub fn batch_size(mut self, size: u64) -> Self {
        self.batch_size = size;
        self
    }

    /// The longest wait between a handler's retries: 5 minutes if not set. Zero is refused
    /// when the job is scheduled or run, as Java refuses it.
    pub fn max_backoff_cap(mut self, cap: Duration) -> Self {
        self.max_backoff_cap = cap;
        self
    }

    /// How long after its event a notification is still tried: 7 days if not set. Zero is
    /// refused when the job is scheduled or run, as Java refuses it.
    pub fn retention_window(mut self, window: Duration) -> Self {
        self.retention_window = window;
        self
    }

    /// The longest one handler call may run, unless the handler's own `timeout()` says otherwise:
    /// 1 minute if not set. Past it the job stops waiting, records the call as failed (retried
    /// with backoff, as an `Err` is), and moves on. Zero is refused, as Java refuses it.
    pub fn handler_timeout(mut self, limit: Duration) -> Result<Self, Error> {
        if limit.is_zero() {
            return Err(Error::Invalid(ZERO_HANDLER_TIMEOUT.to_owned()));
        }
        self.handler_timeout = limit;
        Ok(self)
    }

    /// Whether handler calls have a time limit at all: on unless set. Off, the job waits for
    /// every call however long it takes, the handlers' own `timeout()` included.
    pub fn handler_timeout_enabled(mut self, enabled: bool) -> Self {
        self.handler_timeout_enabled = enabled;
        self
    }

    /// Java's checks, in Java's order, made when the job is scheduled and when a round runs.
    /// The config reads no zero either; this catches one given to a builder method, or written
    /// into a `LocalEventHandlerConfig` by hand.
    fn check(&self) -> Result<(), Error> {
        positive(self.poll_delay.is_zero(), "poll_delay")?;
        positive(self.batch_size == 0, "batch_size")?;
        positive(self.max_backoff_cap.is_zero(), "max_backoff_cap")?;
        positive(self.retention_window.is_zero(), "retention_window")?;
        if self.handler_timeout.is_zero() {
            return Err(Error::Invalid(ZERO_HANDLER_TIMEOUT.to_owned()));
        }
        Ok(())
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// One pass over every shard. True if any notification was taken.
    pub async fn drain_one_round(&self) -> Result<bool, Error> {
        self.check()?;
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
        let calls: Vec<Call> = to_invoke.iter().map(|n| self.start(n)).collect();
        let mut succeeded = Vec::new();
        let mut failed = Vec::new();
        for (n, call) in to_invoke.iter().zip(calls) {
            if call.outcome(n).await {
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

    /// Starts one delivery in a task of its own, with the limit it runs under: none when limits
    /// are off, else the handler's own `timeout()`, else the job's `handler_timeout`.
    fn start(&self, n: &EventNotification) -> Call {
        let handler = self.event_handler_registry.handler_for(&n.handler_name);
        let limit = self.handler_timeout_enabled.then(|| {
            handler
                .as_ref()
                .and_then(|h| h.timeout())
                .unwrap_or(self.handler_timeout)
        });
        let claim = Arc::new(AtomicU8::new(RUNNING));
        let (started_tx, started) = oneshot::channel();
        let (n, task_claim) = (n.clone(), claim.clone());
        let task = tokio::spawn(
            async move {
                let _ = started_tx.send(tokio::time::Instant::now());
                invoke(handler, &n, &task_claim).await
            }
            .instrument(tracing::Span::current())
            .with_current_context(),
        );
        Call {
            task,
            started,
            claim,
            limit,
        }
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

/// A delivery's claim: still running; ended, its task reporting how; or given up on by the job,
/// which then reports it, and the task says nothing more when it ends.
const RUNNING: u8 = 0;
const ENDED: u8 = 1;
const GIVEN_UP: u8 = 2;

/// One delivery under way.
struct Call {
    task: JoinHandle<bool>,
    /// When the handler started: a limit counts from there, not from when the task was queued.
    started: oneshot::Receiver<tokio::time::Instant>,
    claim: Arc<AtomicU8>,
    limit: Option<Duration>,
}

impl Call {
    /// Waits for the delivery, as long as its limit allows. True on success.
    async fn outcome(mut self, n: &EventNotification) -> bool {
        let Some(limit) = self.limit else {
            return joined(self.task.await, n);
        };
        let Ok(started) = self.started.await else {
            // The task ended before it started: its runtime is shutting down.
            return joined(self.task.await, n);
        };
        match tokio::time::timeout_at(started + limit, &mut self.task).await {
            Ok(result) => joined(result, n),
            Err(_) => {
                if self
                    .claim
                    .compare_exchange(RUNNING, GIVEN_UP, Ordering::SeqCst, Ordering::SeqCst)
                    .is_err()
                {
                    // It ended just as the limit ran out: its own outcome stands.
                    return joined(self.task.await, n);
                }
                // An async handler stops at its next `.await`. A blocking one can't be stopped:
                // it runs on, holding its thread, and whatever it does after this is ignored.
                // Nothing waits for it, this batch's writes included.
                self.task.abort();
                warn!(
                    "Handler '{}' timed out after {} while processing event {} (attempts={})",
                    n.handler_name,
                    java_duration(limit),
                    n.event_id,
                    n.attempts
                );
                record_duration(n, started.elapsed(), "timed_out");
                false
            }
        }
    }
}

/// A task that ended without an answer (its runtime shut down) is a failed delivery, as Java
/// records a fork that died.
fn joined(result: Result<bool, JoinError>, n: &EventNotification) -> bool {
    result.unwrap_or_else(|died| {
        error!(
            "Handler '{}' died while processing event {} (attempts={}); recording FAILED: \
             {died}",
            n.handler_name, n.event_id, n.attempts
        );
        false
    })
}

/// `ekbatan.events.handler.duration`: one handler call, by handler and `succeeded` / `failed` /
/// `timed_out`; wall-clock time, not the injected clock.
fn record_duration(n: &EventNotification, took: Duration, outcome: &'static str) {
    local_event_handler_meter()
        .f64_histogram("ekbatan.events.handler.duration")
        .with_description("Wall-clock duration of a single event-handler invocation")
        .with_unit("s")
        .build()
        .record(
            took.as_secs_f64(),
            &[
                KeyValue::new("handler", n.handler_name.clone()),
                KeyValue::new("outcome", outcome),
            ],
        );
}

/// How a handler call ended.
enum Ended {
    Ok,
    Failed(String),
    Panicked(String),
}

/// Runs one notification's handler and reports how it went, unless the job gave up on it
/// first. True on success.
async fn invoke(
    handler: Option<Arc<dyn AnyEventHandler>>,
    n: &EventNotification,
    claim: &AtomicU8,
) -> bool {
    let started = std::time::Instant::now();
    let ended = invoke_handler(handler, n).await;
    if claim
        .compare_exchange(RUNNING, ENDED, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        // Past its limit: the job has logged and recorded it already.
        return false;
    }
    // Java's lines: a failure at WARN; a panic, Rust's `Error` (a bug, not a failure the handler
    // reports), at ERROR.
    let ok = match ended {
        Ended::Ok => true,
        Ended::Failed(message) => {
            warn!(
                "Handler '{}' failed while processing event {} (attempts={}): {message}",
                n.handler_name, n.event_id, n.attempts
            );
            false
        }
        Ended::Panicked(message) => {
            error!(
                "Handler '{}' panicked while processing event {} (attempts={}): {message}",
                n.handler_name, n.event_id, n.attempts
            );
            false
        }
    };
    record_duration(
        n,
        started.elapsed(),
        if ok { "succeeded" } else { "failed" },
    );
    ok
}

/// Calls the handler. A row whose handler is gone is a failure of that handler; a panicking
/// handler is a failed delivery, retried with backoff, as an `Err` is.
async fn invoke_handler(handler: Option<Arc<dyn AnyEventHandler>>, n: &EventNotification) -> Ended {
    let Some(handler) = handler else {
        return Ended::Failed(format!(
            "No handler registered with name: {} (event {})",
            n.handler_name, n.event_id
        ));
    };
    match std::panic::AssertUnwindSafe(handler.handle(n))
        .catch_unwind()
        .await
    {
        Ok(Ok(())) => Ended::Ok,
        Ok(Err(e)) => Ended::Failed(e.to_string()),
        Err(panic) => Ended::Panicked(panic_message(&*panic)),
    }
}

impl AsyncDistributedJob for EventHandlingJob {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        self.check()?;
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
