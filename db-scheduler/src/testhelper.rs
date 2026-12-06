//! Running a scheduler by hand, for tests: Java's `testhelper` package (its `SettableClock` is
//! [`crate::clock::SettableClock`]).
//!
//! A [`ManualScheduler`] has no loops. Nothing runs until the test asks
//! ([`run_any_due_executions`](ManualScheduler::run_any_due_executions),
//! [`run_dead_execution_detection`](ManualScheduler::run_dead_execution_detection)), and time
//! moves only when the test moves it ([`tick`](ManualScheduler::tick),
//! [`set_time`](ManualScheduler::set_time)). The due executions run there and then, one after
//! another, so the line after the call sees what they did: an hour's retry backoff is checked in
//! a moment, and a dead execution is made without killing anything.
//!
//! ```no_run
//! # use std::sync::Arc;
//! # use std::time::Duration;
//! # use db_scheduler::Clock;
//! # use db_scheduler::jdbc::PooledDataSource;
//! # use db_scheduler::task::{AnyTask, helper::Tasks};
//! # use db_scheduler::testhelper::TestHelper;
//! # async fn example() -> Result<(), db_scheduler::Error> {
//! let send_receipt = Tasks::one_time_with_data::<String>("send-receipt")
//!     .execute(|_instance, _context| async { Ok(()) });
//! let receipt = send_receipt.instance_with_data("order-17", "someone@example.com".to_owned());
//! let data_source = Arc::new(PooledDataSource::connect("postgres://localhost/test", 2).await?);
//! let tasks = vec![AnyTask::of(send_receipt)];
//! let scheduler = TestHelper::create_manual_scheduler(data_source, tasks)
//!     .start()
//!     .await?;
//! let in_an_hour = scheduler.clock().now() + chrono::TimeDelta::hours(1);
//! scheduler
//!     .client()
//!     .schedule_if_not_exists(&receipt, in_an_hour)
//!     .await?;
//! scheduler.run_any_due_executions().await?; // not due yet: nothing runs
//! scheduler.tick(Duration::from_secs(60 * 60));
//! scheduler.run_any_due_executions().await?; // runs it, and returns when it has run
//! # Ok(())
//! # }
//! ```

use std::fmt;
use std::ops::Deref;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Instant;
use crate::clock::{Clock, SettableClock};
use crate::error::Error;
use crate::event::{ExecutionInterceptor, SchedulerListener};
use crate::jdbc::{DataSource, JdbcCustomization};
use crate::poll::PollingStrategyConfig;
use crate::scheduler::{Scheduler, SchedulerBuilder};
use crate::serializer::Serializer;
use crate::stats::StatsRegistry;
use crate::task::helper::OnStartup;
use crate::task::{AnyTask, Task};

#[cfg(test)]
pub(crate) mod tests;

/// Where a manual scheduler is made: Java's `TestHelper`.
pub struct TestHelper;

impl TestHelper {
    /// A builder for a manual scheduler of `known_tasks` over the table in `data_source`: Java's
    /// `TestHelper.createManualScheduler(dataSource, knownTasks...)`.
    pub fn create_manual_scheduler(
        data_source: Arc<dyn DataSource>,
        known_tasks: Vec<AnyTask>,
    ) -> ManualSchedulerBuilder {
        ManualSchedulerBuilder::new(data_source, known_tasks)
    }
}

/// Builds a [`ManualScheduler`]: Java's `TestHelper.ManualSchedulerBuilder`. It takes the
/// settings of a [`SchedulerBuilder`] that matter to a scheduler without loops, and the clock.
/// The rest is fixed, as in Java: `manual` is written as the picker of what it runs, a failed run
/// is logged at DEBUG with its chain, a stop waits for nothing, and the missed-heartbeats limit is
/// the default.
pub struct ManualSchedulerBuilder {
    builder: SchedulerBuilder,
    clock: Arc<SettableClock>,
}

impl ManualSchedulerBuilder {
    /// Java's `new ManualSchedulerBuilder(dataSource, knownTasks)`. The clock starts at
    /// 2024-01-01 12:00 UTC unless another is given (Java's builder has none until given).
    pub fn new(data_source: Arc<dyn DataSource>, known_tasks: Vec<AnyTask>) -> Self {
        ManualSchedulerBuilder {
            builder: Scheduler::create(data_source, known_tasks),
            clock: Arc::new(SettableClock::new()),
        }
    }

    /// The clock the scheduler runs on: keep a clone to read it, or move it through
    /// [`ManualScheduler::tick`]. Java's `clock(SettableClock)`. Only a settable clock will do, as
    /// a real one would make each test a race:
    ///
    /// ```compile_fail,E0308
    /// # use std::sync::Arc;
    /// # use db_scheduler::SystemClock;
    /// # use db_scheduler::testhelper::ManualSchedulerBuilder;
    /// # fn refused(builder: ManualSchedulerBuilder) -> ManualSchedulerBuilder {
    /// builder.clock(Arc::new(SystemClock))
    /// # }
    /// ```
    pub fn clock(mut self, clock: Arc<SettableClock>) -> Self {
        self.clock = clock;
        self
    }

    /// A task that schedules itself when the scheduler starts, and is known to it: Java's
    /// `startTasks`.
    pub fn start_task<T, K>(mut self, task: K) -> Self
    where
        K: Task<T> + OnStartup + 'static,
        T: Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        self.builder = self.builder.start_task(task);
        self
    }

    /// Java's `statsRegistry`.
    pub fn stats_registry(mut self, stats_registry: Arc<dyn StatsRegistry>) -> Self {
        self.builder = self.builder.stats_registry(stats_registry);
        self
    }

    /// Java's `addSchedulerListener`. The listener hears the scheduler, as with
    /// [`SchedulerBuilder::add_scheduler_listener`] (Java's manual scheduler tells only its stats
    /// registry, and the listener hears only the resolver).
    pub fn add_scheduler_listener(mut self, listener: Arc<dyn SchedulerListener>) -> Self {
        self.builder = self.builder.add_scheduler_listener(listener);
        self
    }

    pub fn add_execution_interceptor(mut self, interceptor: Arc<dyn ExecutionInterceptor>) -> Self {
        self.builder = self.builder.add_execution_interceptor(interceptor);
        self
    }

    /// How a poll fetches: Java's `pollingStrategy`. Fetch, then pick, unless set.
    pub fn polling_strategy(mut self, polling_strategy_config: PollingStrategyConfig) -> Self {
        self.builder = self.builder.polling_strategy(polling_strategy_config);
        self
    }

    pub fn table_name(mut self, table_name: impl Into<String>) -> Self {
        self.builder = self.builder.table_name(table_name);
        self
    }

    pub fn jdbc_customization(mut self, jdbc_customization: JdbcCustomization) -> Self {
        self.builder = self.builder.jdbc_customization(jdbc_customization);
        self
    }

    pub fn serializer(mut self, serializer: impl Serializer + 'static) -> Self {
        self.builder = self.builder.serializer(serializer);
        self
    }

    pub fn enable_priority(mut self) -> Self {
        self.builder = self.builder.enable_priority();
        self
    }

    pub fn delete_unresolved_after(mut self, delete_after: Duration) -> Self {
        self.builder = self.builder.delete_unresolved_after(delete_after);
        self
    }

    /// With the missed-heartbeats limit, how long without a heartbeat makes an execution dead.
    pub fn heartbeat_interval(mut self, heartbeat_interval: Duration) -> Self {
        self.builder = self.builder.heartbeat_interval(heartbeat_interval);
        self
    }

    /// What a poll fetches by: up to three times as many executions (10 threads unless set).
    pub fn threads(mut self, threads: usize) -> Self {
        self.builder = self.builder.threads(threads);
        self
    }

    /// The manual scheduler, its start tasks not run yet: Java's `build()`. Refuses what
    /// [`SchedulerBuilder::build`] refuses.
    pub async fn build(self) -> Result<ManualScheduler, Error> {
        let scheduler = self.builder.build_manual(self.clock.clone()).await?;
        Ok(ManualScheduler {
            scheduler,
            clock: self.clock,
        })
    }

    /// The manual scheduler, started: Java's `start()`.
    pub async fn start(self) -> Result<ManualScheduler, Error> {
        let scheduler = self.build().await?;
        scheduler.start().await;
        Ok(scheduler)
    }
}

/// A scheduler run by hand: Java's `ManualScheduler`. It is a [`Scheduler`], with all of its
/// methods (Java's extends it), but no loops: its due executions run when
/// [`run_any_due_executions`](Self::run_any_due_executions) is called, there and one after
/// another, and its clock moves only when told. Its own [`start`](Self::start) takes the place
/// of the scheduler's, which refuses to start its loops for it. Made by
/// [`TestHelper::create_manual_scheduler`].
pub struct ManualScheduler {
    scheduler: Scheduler,
    clock: Arc<SettableClock>,
}

impl ManualScheduler {
    /// Java's `getClock`.
    pub fn clock(&self) -> &Arc<SettableClock> {
        &self.clock
    }

    /// Moves the clock forward: an hour's backoff is one call, not an hour. Java's `tick`.
    pub fn tick(&self, move_clock_forward: Duration) {
        self.clock.tick(move_clock_forward);
    }

    /// Java's `setTime`.
    pub fn set_time(&self, new_time: Instant) {
        self.clock.set(new_time);
    }

    /// One poll, with every execution it fetched run here, one after another, before this
    /// returns: Java's `runAnyDueExecutions`, whose executor runs each on the calling thread. A
    /// poll fetches at most three times the threads (10 unless set); more due than that take
    /// another call. Fails as the poll does when the database does.
    pub async fn run_any_due_executions(&self) -> Result<(), Error> {
        self.scheduler.execute_due().await
    }

    /// One run of the dead-execution check: each execution whose heartbeat is older than the
    /// limit goes to its task's dead-execution handler, and an unknown task's rows past their
    /// grace period are deleted. Java's `runDeadExecutionDetection`.
    pub async fn run_dead_execution_detection(&self) -> Result<(), Error> {
        self.scheduler.detect_dead_executions().await
    }

    /// Runs the start tasks (a recurring task puts its first execution in the table) and marks
    /// the scheduler started; no loop starts. Java's `start()`, which does not mark it started
    /// (ekbatan-py's does). Each call runs the start tasks again, as in Java.
    pub async fn start(&self) {
        tracing::info!("Starting manual scheduler. Executing on-startup tasks.");
        self.scheduler.execute_on_startup().await;
        self.scheduler.set_started();
    }
}

impl Deref for ManualScheduler {
    type Target = Scheduler;

    fn deref(&self) -> &Scheduler {
        &self.scheduler
    }
}

impl fmt::Debug for ManualScheduler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManualScheduler")
            .field("now", &self.clock.now())
            .finish_non_exhaustive()
    }
}
