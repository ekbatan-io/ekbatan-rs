//! The scheduler: Java's `Scheduler`, with its loops (`RunUntilShutdown`, `RunAndLogErrors`) and
//! `ImmediateCheckForDueExecutions`. [`SchedulerBuilder`] makes one.
//!
//! Three loops run once it has started, each a tokio task:
//!
//! - **due**: polls for due executions, picks them and hands them to the executor, then waits
//!   the polling interval (or less, when woken);
//! - **detect dead**: every two heartbeat intervals, removes the rows of tasks unknown for long
//!   enough, and hands each execution whose scheduler stopped heartbeating to its task's
//!   dead-execution handler;
//! - **heartbeat**: every heartbeat interval, says "still running" for each execution running
//!   here.

mod builder;
#[cfg(test)]
pub(crate) mod tests;

use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError, RwLock};
use std::time::Duration;

use chrono::TimeDelta;
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use tokio::sync::watch;
use tokio::task::JoinHandle;

pub use self::builder::SchedulerBuilder;
use crate::client::SchedulerClient;
use crate::clock::Clock;
use crate::error::Error;
use crate::event::{
    CandidateEventType, ExecutionInterceptor, SchedulerEventType, SchedulerListener,
    SchedulerListeners,
};
use crate::executor::{CurrentlyExecuting, ExecutionDependencies, Executor, Panicked, describe};
use crate::heartbeat::HeartbeatConfig;
use crate::java_fmt;
use crate::logging::{ConfigurableLogger, LogLevel};
use crate::poll::{
    FetchCandidates, LockAndFetchCandidates, PollStrategy, PollingStrategyConfig,
    PollingStrategyType, Trigger,
};
use crate::repository::TaskRepository;
use crate::resolver::TaskResolver;
use crate::serializer::Serializer;
use crate::state::{SchedulerState, SettableSchedulerState};
use crate::task::helper::OnStartup;
use crate::task::{Execution, ExecutionComplete, ExecutionOperations, HasTaskName, TaskInstanceId};
use crate::waiter::Waiter;
use crate::{Instant, jdbc::DataSource, task::AnyTask};

/// Java's `Scheduler.TRIGGER_NEXT_BATCH_WHEN_AVAILABLE_THREADS_RATIO`: nothing in Java reads it
/// but its test (the poll strategies take the polling configuration's lower limit).
pub const TRIGGER_NEXT_BATCH_WHEN_AVAILABLE_THREADS_RATIO: f64 = 0.5;

/// Runs the executions due in the table: polls for them, picks them, runs their tasks, keeps
/// their rows alive with heartbeats while they run, and hands those of a scheduler that died to
/// their tasks' dead-execution handlers. Java's `Scheduler`; made by
/// [`Scheduler::create`].
///
/// [`start`](Self::start) it, and [`stop`](Self::stop) it before the process ends: a stop lets
/// running executions finish (up to the builder's `shutdown_max_wait`). It schedules work
/// through its [`client`](Self::client), as Java's scheduler is itself a client.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use chrono::Utc;
/// # use db_scheduler::jdbc::PooledDataSource;
/// # use db_scheduler::scheduler::Scheduler;
/// # use db_scheduler::task::schedule::FixedDelay;
/// # use db_scheduler::task::{AnyTask, helper::Tasks};
/// # async fn example() -> Result<(), db_scheduler::Error> {
/// let send_receipt = Tasks::one_time_with_data::<String>("send-receipt")
///     .execute(|_instance, _context| async { Ok(()) });
/// let cleanup = Tasks::recurring("cleanup", FixedDelay::of_hours(1)?)
///     .execute(|_instance, _context| async { Ok(()) });
/// let receipt = send_receipt.instance_with_data("order-17", "someone@example.com".to_owned());
/// // a pool of its own, with room past the ten threads for the heartbeat and the polls
/// let data_source = Arc::new(PooledDataSource::connect("postgres://localhost/app", 13).await?);
/// let scheduler = Scheduler::create(data_source, vec![AnyTask::of(send_receipt)])
///     .start_task(cleanup)
///     .threads(10)
///     .build()
///     .await?;
/// scheduler.start().await;
/// scheduler
///     .client()
///     .schedule_if_not_exists(&receipt, Utc::now())
///     .await?;
/// // ... and before the process ends:
/// scheduler.stop().await;
/// # Ok(())
/// # }
/// ```
pub struct Scheduler {
    inner: Arc<Inner>,
}

struct Inner {
    clock: Arc<dyn Clock>,
    task_repository: Arc<dyn TaskRepository>,
    task_resolver: Arc<TaskResolver>,
    threadpool_size: usize,
    executor: Arc<Executor>,
    execute_due_strategy: Arc<dyn PollStrategy>,
    execute_due_waiter: Arc<Waiter>,
    delete_unresolved_after: Duration,
    shutdown_max_wait: Duration,
    on_startup: Vec<Arc<dyn OnStartup>>,
    heartbeat_interval: Duration,
    missed_heartbeats_limit: u32,
    scheduler_listeners: Arc<SchedulerListeners>,
    /// The listeners registered once built: the last of `scheduler_listeners`.
    registered: Arc<Registered>,
    scheduler_state: Arc<SettableSchedulerState>,
    client: SchedulerClient,
    serializer: Arc<dyn Serializer>,
    running: Mutex<Running>,
    stopped: watch::Sender<bool>,
    /// Claimed by the first `start()` and the first `stop()`, so a second call, even one made
    /// at the same moment, does nothing more.
    start_called: AtomicBool,
    stop_called: AtomicBool,
}

/// The loops' tasks, once started.
#[derive(Default)]
struct Running {
    due: Option<JoinHandle<()>>,
    housekeeping: Vec<JoinHandle<()>>,
}

/// What [`SchedulerBuilder::build`] hands the scheduler: Java's constructor's arguments, less
/// the thread pools.
pub(crate) struct Parts {
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) task_repository: Arc<dyn TaskRepository>,
    pub(crate) task_resolver: Arc<TaskResolver>,
    pub(crate) threadpool_size: usize,
    pub(crate) polling_interval: Duration,
    pub(crate) heartbeat_interval: Duration,
    pub(crate) missed_heartbeats_limit: u32,
    pub(crate) scheduler_listeners: Vec<Arc<dyn SchedulerListener>>,
    /// The listeners registered once built, which the resolver hears too.
    pub(crate) registered: Arc<Registered>,
    pub(crate) execution_interceptors: Vec<Arc<dyn ExecutionInterceptor>>,
    pub(crate) polling_strategy_config: PollingStrategyConfig,
    pub(crate) delete_unresolved_after: Duration,
    pub(crate) shutdown_max_wait: Duration,
    pub(crate) log_level: LogLevel,
    pub(crate) log_stack_trace: bool,
    pub(crate) on_startup: Vec<Arc<dyn OnStartup>>,
    pub(crate) serializer: Arc<dyn Serializer>,
    pub(crate) enable_immediate_execution: bool,
    /// The executor holds the work for the caller to run (the manual scheduler's).
    pub(crate) direct_execution: bool,
}

impl Scheduler {
    /// A builder for a scheduler of `known_tasks` over the table in `data_source`: Java's
    /// `Scheduler.create(dataSource, knownTasks)`.
    pub fn create(data_source: Arc<dyn DataSource>, known_tasks: Vec<AnyTask>) -> SchedulerBuilder {
        SchedulerBuilder::new(data_source, known_tasks)
    }

    pub(crate) fn new(parts: Parts) -> Result<Scheduler, Error> {
        let clock = parts.clock;
        let scheduler_state = Arc::new(SettableSchedulerState::new());
        let execute_due_waiter = Arc::new(Waiter::new(parts.polling_interval, clock.clone()));
        let mut listeners = parts.scheduler_listeners;
        let registered = parts.registered;
        if parts.enable_immediate_execution {
            // Java registers it once the scheduler is made; it needs only the state and the
            // waiter, so it is in the list from the start.
            listeners.push(Arc::new(ImmediateCheckForDueExecutions {
                scheduler_state: scheduler_state.clone(),
                execute_due_waiter: execute_due_waiter.clone(),
                clock: clock.clone(),
            }));
        }
        listeners.push(registered.clone()); // last, as Java appends what is registered
        let scheduler_listeners = Arc::new(SchedulerListeners::new(listeners));
        let heartbeat_config = HeartbeatConfig::new(
            parts.heartbeat_interval,
            parts.missed_heartbeats_limit,
            parts.heartbeat_interval * parts.missed_heartbeats_limit,
        );
        let executor = if parts.direct_execution {
            Executor::direct(parts.threadpool_size, clock.clone())?
        } else {
            Executor::new(parts.threadpool_size, clock.clone())?
        };
        let client = SchedulerClient::new(
            parts.task_repository.clone(),
            parts.serializer.clone(),
            (*scheduler_listeners).clone(),
            clock.clone(),
        );
        let dependencies = Arc::new(ExecutionDependencies {
            executor: executor.clone(),
            task_repository: parts.task_repository.clone(),
            scheduler_client: client.clone(),
            scheduler_listeners: scheduler_listeners.clone(),
            execution_interceptors: parts.execution_interceptors,
            task_resolver: parts.task_resolver.clone(),
            scheduler_state: scheduler_state.clone(),
            failure_logger: ConfigurableLogger::create(parts.log_level, parts.log_stack_trace),
            clock: clock.clone(),
            heartbeat_config,
            serializer: parts.serializer.clone(),
        });
        let waiter = execute_due_waiter.clone();
        let trigger: Trigger = Arc::new(move || waiter.wake_or_skip_next_wait());
        let config = &parts.polling_strategy_config;
        let execute_due_strategy: Arc<dyn PollStrategy> = match config.polling_type() {
            PollingStrategyType::LockAndFetch => {
                parts.task_repository.verify_supports_lock_and_fetch()?;
                Arc::new(LockAndFetchCandidates::new(
                    dependencies,
                    parts.threadpool_size,
                    config,
                    trigger,
                ))
            }
            PollingStrategyType::Fetch => Arc::new(FetchCandidates::new(
                dependencies,
                parts.threadpool_size,
                config,
                trigger,
            )),
        };
        tracing::info!("Using polling-strategy: {}", config.describe());
        Ok(Scheduler {
            inner: Arc::new(Inner {
                clock,
                task_repository: parts.task_repository,
                task_resolver: parts.task_resolver,
                threadpool_size: parts.threadpool_size,
                executor,
                execute_due_strategy,
                execute_due_waiter,
                delete_unresolved_after: parts.delete_unresolved_after,
                shutdown_max_wait: parts.shutdown_max_wait,
                on_startup: parts.on_startup,
                heartbeat_interval: parts.heartbeat_interval,
                missed_heartbeats_limit: parts.missed_heartbeats_limit,
                scheduler_listeners,
                registered,
                scheduler_state,
                client,
                serializer: parts.serializer,
                running: Mutex::default(),
                stopped: watch::Sender::new(false),
                start_called: AtomicBool::new(false),
                stop_called: AtomicBool::new(false),
            }),
        })
    }

    /// Adds a listener to the scheduler: it hears what every part of it does from now on, after
    /// the listeners given to the builder. Java's `registerSchedulerListener`; as there, meant for
    /// before [`start`](Self::start).
    pub fn register_scheduler_listener(&self, listener: Arc<dyn SchedulerListener>) {
        self.inner.registered.add(listener);
    }

    /// Runs the start tasks' scheduling (each recurring task puts its first execution in the
    /// table), then starts the three loops. Must be called on a tokio runtime. A second call,
    /// or one after [`stop`](Self::stop), only logs a warning (Java starts its loops again).
    pub async fn start(&self) {
        let inner = &self.inner;
        if inner.executor.is_direct() {
            // its executor would hold the work its loops hand over, and nothing would run it
            tracing::warn!(
                "A manual scheduler starts no loops. Use ManualScheduler::start. Ignored."
            );
            return;
        }
        if inner.stop_called.load(Ordering::SeqCst)
            || inner.start_called.swap(true, Ordering::SeqCst)
        {
            tracing::warn!("Multiple calls to 'start()', or one after 'stop()'. Ignored.");
            return;
        }
        tracing::info!("Starting scheduler.");
        self.execute_on_startup().await;
        self.spawn_loops();
        inner.scheduler_state.set_started();
    }

    /// The three loops, each a tokio task. A stop that came during `start()` ends them at once.
    fn spawn_loops(&self) {
        let inner = &self.inner;
        let mut running = lock(&inner.running);
        let due = RunUntilShutdown {
            to_run: inner.execute_due_strategy.clone(),
            wait_between_runs: inner.execute_due_waiter.clone(),
            scheduler_state: inner.scheduler_state.clone(),
            scheduler_listeners: inner.scheduler_listeners.clone(),
        };
        running.due = Some(tokio::spawn(async move { due.run().await }));
        let detect_dead = self.inner.clone();
        running.housekeeping.push(tokio::spawn(every_until_stopped(
            inner.heartbeat_interval * 2,
            inner.stopped.subscribe(),
            move || {
                let inner = detect_dead.clone();
                async move {
                    run_and_log_errors(inner.detect_dead_executions(), &inner.scheduler_listeners)
                        .await
                }
                .boxed()
            },
        )));
        let heartbeats = self.inner.clone();
        running.housekeeping.push(tokio::spawn(every_until_stopped(
            inner.heartbeat_interval,
            inner.stopped.subscribe(),
            move || {
                let inner = heartbeats.clone();
                async move {
                    let updated = inner.update_heartbeats().map(Ok);
                    run_and_log_errors(updated, &inner.scheduler_listeners).await
                }
                .boxed()
            },
        )));
    }

    /// Runs the start tasks' `on_startup`, each on its own: one that fails is logged and the
    /// others still run. Java's `executeOnStartup`.
    pub(crate) async fn execute_on_startup(&self) {
        let inner = &self.inner;
        // As Java's: a client of its own, which tells no listener.
        let on_startup_client = SchedulerClient::new(
            inner.task_repository.clone(),
            inner.serializer.clone(),
            SchedulerListeners::noop(),
            inner.clock.clone(),
        );
        for task in &inner.on_startup {
            let outcome = AssertUnwindSafe(task.on_startup(&on_startup_client, &*inner.clock))
                .catch_unwind()
                .await;
            let failure = match outcome {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => describe(&error),
                Err(panic) => describe(&Panicked::from_payload(panic)),
            };
            tracing::error!(
                "Unexpected error while executing OnStartup tasks. Continuing. ({failure})"
            );
            inner
                .scheduler_listeners
                .on_scheduler_event(SchedulerEventType::UnexpectedError);
        }
    }

    /// Stops: the polling loop first, then the executions (each gets up to `shutdown_max_wait`
    /// to finish, then is cancelled), then the heartbeats, so a running execution keeps its row
    /// alive to the end. A second call only logs a warning. Java's `stop()`.
    pub async fn stop(&self) {
        self.stop_waiting(Duration::from_secs(1), Duration::from_secs(5))
            .await;
    }

    /// [`stop`](Self::stop), with the waits for the loops given: each loop gets
    /// `wait_before_cancel` to end, then is cancelled and gets `wait_after_cancel`.
    pub(crate) async fn stop_waiting(
        &self,
        wait_before_cancel: Duration,
        wait_after_cancel: Duration,
    ) {
        let inner = &self.inner;
        if inner.stop_called.swap(true, Ordering::SeqCst) {
            tracing::warn!("Multiple calls to 'stop()'. Scheduler is already stopping.");
            return;
        }
        inner.scheduler_state.set_is_shutting_down();
        tracing::info!("Shutting down Scheduler.");
        let (due, housekeeping) = {
            let mut running = lock(&inner.running);
            (
                running.due.take(),
                std::mem::take(&mut running.housekeeping),
            )
        };
        if let Some(due) = due {
            // Java interrupts a sleeping loop at once, and gives a polling one a second first.
            // Here a wake-up ends the sleep just as fast, and a poll that has begun is let
            // finish (its picks handed to the executor) unless it takes longer than the second.
            inner.execute_due_waiter.wake_or_skip_next_wait();
            if !stop_task(due, wait_before_cancel, wait_after_cancel).await {
                tracing::warn!("Failed to shutdown due-executor properly.");
            }
        }
        inner.executor.stop(inner.shutdown_max_wait).await;
        // The heartbeats last.
        inner.stopped.send_replace(true);
        let mut stopped = true;
        for task in housekeeping {
            stopped &= stop_task(task, wait_before_cancel, wait_after_cancel).await;
        }
        if !stopped {
            tracing::warn!("Failed to shutdown housekeeper-executor properly.");
        }
    }

    /// Stops running executions until [`resume`](Self::resume)d: the polling loop skips its
    /// polls. What already runs goes on.
    pub fn pause(&self) {
        self.inner.scheduler_state.set_paused(true);
    }

    pub fn resume(&self) {
        self.inner.scheduler_state.set_paused(false);
    }

    pub fn scheduler_state(&self) -> &dyn SchedulerState {
        &*self.inner.scheduler_state
    }

    /// The scheduler as a client: schedules, reschedules, cancels and lists executions, telling
    /// the scheduler's listeners (Java's scheduler is itself a client).
    pub fn client(&self) -> &SchedulerClient {
        &self.inner.client
    }

    /// The executions that have failed for at least `failing_at_least_for`.
    pub async fn get_failing_executions(
        &self,
        failing_at_least_for: Duration,
    ) -> Result<Vec<Execution>, Error> {
        self.inner
            .task_repository
            .get_executions_failing_longer_than(failing_at_least_for)
            .await
    }

    /// Wakes the polling loop now, or makes it skip its next wait if it is polling.
    pub fn trigger_check_for_due_executions(&self) {
        self.inner.execute_due_waiter.wake_or_skip_next_wait();
    }

    pub fn currently_executing(&self) -> Vec<Arc<CurrentlyExecuting>> {
        self.inner.executor.currently_executing()
    }

    /// The executions running here whose last heartbeat is late or failed.
    pub fn currently_executing_with_stale_heartbeat(&self) -> Vec<Arc<CurrentlyExecuting>> {
        self.currently_executing()
            .into_iter()
            .filter(|running| running.heartbeat_state().has_stale_heartbeat())
            .collect()
    }

    /// One run of the dead-execution loop. Java's `detectDeadExecutions`.
    pub(crate) async fn detect_dead_executions(&self) -> Result<(), Error> {
        self.inner.detect_dead_executions().await
    }

    /// One run of the heartbeat loop. Java's `updateHeartbeats`.
    #[cfg(test)]
    pub(crate) async fn update_heartbeats(&self) {
        self.inner.update_heartbeats().await;
    }

    /// One poll, as the polling loop runs it. Java's `executeDue`.
    pub(crate) async fn execute_due(&self) -> Result<(), Error> {
        self.inner.execute_due_strategy.run().await
    }

    /// Marks the scheduler started, without its loops (the manual scheduler's start).
    pub(crate) fn set_started(&self) {
        self.inner.scheduler_state.set_started();
    }

    /// How long without a heartbeat makes an execution dead: the heartbeat interval times the
    /// missed-heartbeats limit.
    pub fn max_age_before_considered_dead(&self) -> Duration {
        self.inner.max_age_before_considered_dead()
    }
}

impl Inner {
    fn max_age_before_considered_dead(&self) -> Duration {
        self.heartbeat_interval * self.missed_heartbeats_limit
    }

    async fn detect_dead_executions(&self) -> Result<(), Error> {
        tracing::debug!("Deleting executions with unresolved tasks.");
        for task_name in self
            .task_resolver
            .unresolved_task_names(self.delete_unresolved_after)
        {
            tracing::warn!(
                "Deleting all executions for task with name '{task_name}'. They have been \
                 unresolved for more than {}",
                java_fmt::duration(self.delete_unresolved_after)
            );
            let removed = self.task_repository.remove_executions(&task_name).await?;
            tracing::info!("Removed {removed} executions");
            self.task_resolver.clear_unresolved(&task_name);
        }

        tracing::debug!("Checking for dead executions.");
        let now = self.clock.now();
        let old_age_limit = now
            .checked_sub_signed(
                TimeDelta::from_std(self.max_age_before_considered_dead())
                    .unwrap_or(TimeDelta::MAX),
            )
            .unwrap_or(Instant::MIN_UTC);
        let old_executions = self
            .task_repository
            .get_dead_executions(old_age_limit)
            .await?;
        if old_executions.is_empty() {
            tracing::trace!("No dead executions found.");
        }
        for execution in old_executions {
            tracing::info!(
                "Found dead execution. Delegating handling to task. Execution: {execution}"
            );
            let handled = AssertUnwindSafe(self.handle_dead_execution(execution.clone(), now))
                .catch_unwind()
                .await;
            let failure = match handled {
                Ok(Ok(())) => continue,
                Ok(Err(error)) => describe(&*error),
                Err(panic) => describe(&Panicked::from_payload(panic)),
            };
            tracing::error!(
                "Failed while handling dead execution {execution}. Will be tried again later. \
                 ({failure})"
            );
            self.scheduler_listeners
                .on_scheduler_event(SchedulerEventType::UnexpectedError);
        }
        self.scheduler_listeners
            .on_scheduler_event(SchedulerEventType::RanDetectDead);
        Ok(())
    }

    async fn handle_dead_execution(
        &self,
        execution: Execution,
        now: Instant,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let Some(task) = self.task_resolver.resolve(&execution) else {
            tracing::error!(
                "Failed to find implementation for task with name '{}' for detected dead \
                 execution. Either delete the execution from the databaser, or add an \
                 implementation for it.",
                execution.task_instance.task_name()
            );
            return Ok(());
        };
        self.scheduler_listeners
            .on_scheduler_event(SchedulerEventType::DeadExecution);
        self.scheduler_listeners.on_execution_dead(&execution);
        let complete = ExecutionComplete::failure(execution.clone(), now, now, None);
        let listeners: Arc<dyn SchedulerListener> = self.scheduler_listeners.clone();
        let operations = ExecutionOperations::new(
            self.task_repository.clone(),
            listeners,
            execution,
            self.clock.clone(),
            self.serializer.clone(),
        );
        task.dead_execution(&complete, operations).await?;
        Ok(())
    }

    async fn update_heartbeats(&self) {
        let currently_processing = self.executor.currently_executing();
        if currently_processing.is_empty() {
            tracing::trace!("No executions to update heartbeats for. Skipping.");
            return;
        }
        tracing::debug!(
            "Updating heartbeats for {} executions being processed.",
            currently_processing.len()
        );
        let now = self.clock.now();
        for currently_executing in &currently_processing {
            self.update_heartbeat_for_execution(now, currently_executing)
                .await;
        }
        self.scheduler_listeners
            .on_scheduler_event(SchedulerEventType::RanUpdateHeartbeats);
    }

    async fn update_heartbeat_for_execution(
        &self,
        now: Instant,
        currently_executing: &CurrentlyExecuting,
    ) {
        // A race: the execution may have finished and its row moved on, so this one fails.
        // That may happen once, not twice.
        let execution = currently_executing.execution();
        tracing::trace!("Updating heartbeat for execution: {execution}");
        let updated = AssertUnwindSafe(
            self.task_repository
                .update_heartbeat_with_retry(execution, now, 3),
        )
        .catch_unwind()
        .await;
        let successful_heartbeat = match updated {
            Ok(successful) => successful,
            Err(panic) => {
                // just in case, so one execution cannot stop the others' heartbeats
                tracing::error!(
                    "Unexpected failure while updating heartbeat for execution {execution}. \
                     ({})",
                    describe(&Panicked::from_payload(panic))
                );
                self.scheduler_listeners
                    .on_scheduler_event(SchedulerEventType::FailedHeartbeat);
                self.scheduler_listeners
                    .on_scheduler_event(SchedulerEventType::UnexpectedError);
                self.scheduler_listeners
                    .on_execution_failed_heartbeat(currently_executing);
                return;
            }
        };
        currently_executing.heartbeat(successful_heartbeat, now);
        if !successful_heartbeat {
            self.scheduler_listeners
                .on_scheduler_event(SchedulerEventType::FailedHeartbeat);
            self.scheduler_listeners
                .on_execution_failed_heartbeat(currently_executing);
        }
        let heartbeat_state = currently_executing.heartbeat_state();
        if heartbeat_state.failed_heartbeats() > 1 {
            tracing::warn!(
                "Execution has more than 1 failed heartbeats. Should not happen. Risk of being \
                 considered dead. See heartbeat-state. Heartbeat-state={}, Execution={execution}",
                heartbeat_state.describe()
            );
            self.scheduler_listeners
                .on_scheduler_event(SchedulerEventType::FailedMultipleHeartbeats);
        }
    }
}

impl Drop for Scheduler {
    /// A scheduler dropped while running stops its loops, without waiting: nothing would be
    /// left to stop them. Executions already running finish on their own.
    fn drop(&mut self) {
        let inner = &self.inner;
        if inner.start_called.load(Ordering::SeqCst)
            && !inner.stop_called.swap(true, Ordering::SeqCst)
        {
            tracing::warn!(
                "Scheduler dropped without 'stop()'. Stopping its loops without waiting for \
                 running executions."
            );
            inner.scheduler_state.set_is_shutting_down();
            inner.execute_due_waiter.wake_or_skip_next_wait();
            inner.stopped.send_replace(true);
        }
    }
}

impl fmt::Debug for Scheduler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let state = &self.inner.scheduler_state;
        write!(
            f,
            "Scheduler(threads={}, started={}, paused={}, shutting_down={})",
            self.inner.threadpool_size,
            state.is_started(),
            state.is_paused(),
            state.is_shutting_down()
        )
    }
}

/// What a loop waits on between runs: the scheduler's [`Waiter`], or a test's stand-in.
pub(crate) trait WaitBetweenRuns: Send + Sync {
    fn wait_between_runs(&self) -> BoxFuture<'_, ()>;
}

impl WaitBetweenRuns for Waiter {
    fn wait_between_runs(&self) -> BoxFuture<'_, ()> {
        Box::pin(self.do_wait())
    }
}

/// Runs the poll again and again until the scheduler is stopping, skipping it while paused and
/// waiting between runs; a poll that fails or panics is logged and the loop goes on. Java's
/// `RunUntilShutdown`.
pub(crate) struct RunUntilShutdown {
    pub(crate) to_run: Arc<dyn PollStrategy>,
    pub(crate) wait_between_runs: Arc<dyn WaitBetweenRuns>,
    pub(crate) scheduler_state: Arc<dyn SchedulerState>,
    pub(crate) scheduler_listeners: Arc<SchedulerListeners>,
}

impl RunUntilShutdown {
    pub(crate) async fn run(&self) {
        while !self.scheduler_state.is_shutting_down() {
            if !self.scheduler_state.is_paused() {
                let ran = AssertUnwindSafe(self.to_run.run()).catch_unwind().await;
                let failure = match ran {
                    Ok(Ok(())) => None,
                    Ok(Err(error)) => Some(describe(&error)),
                    Err(panic) => Some(describe(&Panicked::from_payload(panic))),
                };
                if let Some(failure) = failure {
                    tracing::error!("Unhandled exception. Will keep running. ({failure})");
                    self.scheduler_listeners
                        .on_scheduler_event(SchedulerEventType::UnexpectedError);
                }
            }
            // Asked again before waiting (ekbatan-py): a stop that came during the poll ends the
            // loop now, whether or not its wake-up reached the waiter.
            if self.scheduler_state.is_shutting_down() {
                return;
            }
            self.wait_between_runs.wait_between_runs().await;
        }
    }
}

/// Runs one housekeeping pass; one that fails or panics is logged, and the loop goes on. Java's
/// `RunAndLogErrors`.
pub(crate) async fn run_and_log_errors<F>(to_run: F, scheduler_listeners: &SchedulerListeners)
where
    F: Future<Output = Result<(), Error>>,
{
    let failure = match AssertUnwindSafe(to_run).catch_unwind().await {
        Ok(Ok(())) => return,
        Ok(Err(error)) => describe(&error),
        Err(panic) => describe(&Panicked::from_payload(panic)),
    };
    tracing::error!("Unhandled exception. Will keep running. ({failure})");
    scheduler_listeners.on_scheduler_event(SchedulerEventType::UnexpectedError);
}

/// Runs `to_run` now and then every `interval` after the run before ended, until `stopped` says
/// so (or its sender is gone): Java's `scheduleWithFixedDelay` on the housekeeper. A stop ends
/// the wait at once.
async fn every_until_stopped<F>(interval: Duration, mut stopped: watch::Receiver<bool>, to_run: F)
where
    F: Fn() -> BoxFuture<'static, ()>,
{
    loop {
        if *stopped.borrow() {
            return;
        }
        to_run().await;
        let stop = stopped.wait_for(|stopped| *stopped);
        if tokio::time::timeout(interval, stop).await.is_ok() {
            return;
        }
    }
}

/// Java's `ExecutorUtils.shutdownAndAwaitTermination` for one loop: waits up to `before` for it
/// to end; then cancels it and waits up to `after`. True if it ended.
async fn stop_task(mut task: JoinHandle<()>, before: Duration, after: Duration) -> bool {
    if tokio::time::timeout(before, &mut task).await.is_ok() {
        return true;
    }
    tracing::info!("Interrupting executor service threads for shutdown.");
    task.abort();
    tokio::time::timeout(after, &mut task).await.is_ok()
}

/// Wakes the polling loop when an execution is scheduled to run now, so it need not wait out
/// the polling interval. Added by [`SchedulerBuilder::enable_immediate_execution`]. Java's
/// `ImmediateCheckForDueExecutions`.
struct ImmediateCheckForDueExecutions {
    scheduler_state: Arc<SettableSchedulerState>,
    execute_due_waiter: Arc<Waiter>,
    clock: Arc<dyn Clock>,
}

impl SchedulerListener for ImmediateCheckForDueExecutions {
    fn on_execution_scheduled(
        &self,
        task_instance_id: &dyn TaskInstanceId,
        execution_time: Instant,
    ) {
        if !self.scheduler_state.is_started() || self.scheduler_state.is_shutting_down() {
            tracing::debug!(
                "Will not act on scheduling event for execution (task: '{}', id: '{}') as \
                 scheduler is starting or shutting down.",
                task_instance_id.task_name(),
                task_instance_id.id()
            );
            return;
        }
        // whole milliseconds, as Java compares them
        if execution_time.timestamp_millis() <= self.clock.now().timestamp_millis() {
            tracing::debug!(
                "Task-instance scheduled to run directly, triggering check for due executions \
                 (unless it is already running). Task: {}, instance: {}",
                task_instance_id.task_name(),
                task_instance_id.id()
            );
            self.execute_due_waiter.wake_or_skip_next_wait();
        }
    }
}

/// The listeners added to a built scheduler: the last listener in its list, passing each
/// callback on to them, in the order they were added. Every part of the scheduler holds the same
/// list, and the resolver one with this at its end too, so they all hear them; Java's
/// `registerSchedulerListener` appends to its one shared list.
#[derive(Default)]
pub(crate) struct Registered(RwLock<Arc<SchedulerListeners>>);

impl Registered {
    fn add(&self, listener: Arc<dyn SchedulerListener>) {
        let mut listeners = self.0.write().unwrap_or_else(PoisonError::into_inner);
        let mut more = (**listeners).clone();
        more.add(listener);
        *listeners = Arc::new(more);
    }

    /// The listeners as they are now, out of the lock: a listener may register another.
    fn listeners(&self) -> Arc<SchedulerListeners> {
        self.0
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

impl SchedulerListener for Registered {
    fn on_execution_scheduled(
        &self,
        task_instance_id: &dyn TaskInstanceId,
        execution_time: Instant,
    ) {
        self.listeners()
            .on_execution_scheduled(task_instance_id, execution_time);
    }

    fn on_execution_start(&self, currently_executing: &CurrentlyExecuting) {
        self.listeners().on_execution_start(currently_executing);
    }

    fn on_execution_complete(&self, execution_complete: &ExecutionComplete) {
        self.listeners().on_execution_complete(execution_complete);
    }

    fn on_execution_dead(&self, execution: &Execution) {
        self.listeners().on_execution_dead(execution);
    }

    fn on_execution_failed_heartbeat(&self, currently_executing: &CurrentlyExecuting) {
        self.listeners()
            .on_execution_failed_heartbeat(currently_executing);
    }

    fn on_scheduler_event(&self, event_type: SchedulerEventType) {
        self.listeners().on_scheduler_event(event_type);
    }

    fn on_candidate_event(&self, event_type: CandidateEventType) {
        self.listeners().on_candidate_event(event_type);
    }
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
