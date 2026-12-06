//! Java's `SchedulerBuilder`.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{Parts, Registered, Scheduler};
use crate::clock::{Clock, SettableClock, SystemClock};
use crate::error::Error;
use crate::event::{ExecutionInterceptor, SchedulerListener, SchedulerListeners};
use crate::java_fmt;
use crate::jdbc::{DataSource, JdbcCustomization, JdbcTaskRepository};
use crate::logging::LogLevel;
use crate::poll::{PollingStrategyConfig, PollingStrategyType};
use crate::resolver::TaskResolver;
use crate::scheduler_name::{Fixed, Hostname, SchedulerName};
use crate::serializer::{JsonSerializer, Serializer};
use crate::stats::{DefaultStatsRegistry, StatsRegistry, StatsRegistryAdapter};
use crate::task::helper::OnStartup;
use crate::task::{AnyTask, Task};

/// Makes a [`Scheduler`]: Java's `SchedulerBuilder`, from [`Scheduler::create`]. Every setting
/// has Java's default; [`build`](Self::build) checks them.
pub struct SchedulerBuilder {
    data_source: Arc<dyn DataSource>,
    known_tasks: Vec<AnyTask>,
    start_tasks: Vec<Arc<dyn OnStartup>>,
    clock: Arc<dyn Clock>,
    scheduler_name: Option<Arc<dyn SchedulerName>>,
    executor_threads: usize,
    polling_interval: Duration,
    heartbeat_interval: Duration,
    missed_heartbeats_limit: u32,
    serializer: Arc<dyn Serializer>,
    table_name: String,
    enable_immediate_execution: bool,
    delete_unresolved_after: Duration,
    jdbc_customization: Option<JdbcCustomization>,
    shutdown_max_wait: Duration,
    polling_strategy_config: Result<PollingStrategyConfig, Error>,
    log_level: LogLevel,
    log_stack_trace: bool,
    enable_priority: bool,
    scheduler_listeners: Vec<Arc<dyn SchedulerListener>>,
    execution_interceptors: Vec<Arc<dyn ExecutionInterceptor>>,
    stats_registry: Arc<dyn StatsRegistry>,
}

impl SchedulerBuilder {
    pub const UPPER_LIMIT_FRACTION_OF_THREADS_FOR_FETCH: f64 = 3.0;
    pub const DEFAULT_POLLING_INTERVAL: Duration = Duration::from_secs(10);
    pub const DEFAULT_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(5 * 60);
    pub const DEFAULT_MISSED_HEARTBEATS_LIMIT: u32 = 6;
    pub const DEFAULT_DELETION_OF_UNRESOLVED_TASKS_DURATION: Duration =
        Duration::from_secs(14 * 24 * 60 * 60);
    pub const SHUTDOWN_MAX_WAIT: Duration = Duration::from_secs(30 * 60);
    pub const DEFAULT_POLLING_STRATEGY: PollingStrategyConfig =
        PollingStrategyConfig::DEFAULT_FETCH;
    pub const DEFAULT_FAILURE_LOG_LEVEL: LogLevel = LogLevel::Warn;
    pub const LOG_STACK_TRACE_ON_FAILURE: bool = true;
    pub const DEFAULT_THREADS: usize = 10;
    /// The scheduler's own loops (poll, heartbeat, dead-execution check), each needing a
    /// connection when it runs, on top of the executions' (ekbatan-py's `LOOP_THREADS`).
    pub const LOOP_TASKS: usize = 3;

    pub(crate) fn new(data_source: Arc<dyn DataSource>, known_tasks: Vec<AnyTask>) -> Self {
        SchedulerBuilder {
            data_source,
            known_tasks,
            start_tasks: Vec::new(),
            clock: Arc::new(SystemClock),
            scheduler_name: None,
            executor_threads: Self::DEFAULT_THREADS,
            polling_interval: Self::DEFAULT_POLLING_INTERVAL,
            heartbeat_interval: Self::DEFAULT_HEARTBEAT_INTERVAL,
            missed_heartbeats_limit: Self::DEFAULT_MISSED_HEARTBEATS_LIMIT,
            serializer: Arc::new(JsonSerializer),
            table_name: JdbcTaskRepository::DEFAULT_TABLE_NAME.to_owned(),
            enable_immediate_execution: false,
            delete_unresolved_after: Self::DEFAULT_DELETION_OF_UNRESOLVED_TASKS_DURATION,
            jdbc_customization: None,
            shutdown_max_wait: Self::SHUTDOWN_MAX_WAIT,
            polling_strategy_config: Ok(Self::DEFAULT_POLLING_STRATEGY),
            log_level: Self::DEFAULT_FAILURE_LOG_LEVEL,
            log_stack_trace: Self::LOG_STACK_TRACE_ON_FAILURE,
            enable_priority: false,
            scheduler_listeners: Vec::new(),
            execution_interceptors: Vec::new(),
            stats_registry: Arc::new(DefaultStatsRegistry),
        }
    }

    /// A task that schedules itself when the scheduler starts (a recurring task, or a custom one
    /// made to), and is known to the scheduler: Java's `startTasks`.
    pub fn start_task<T, K>(mut self, task: K) -> Self
    where
        K: Task<T> + OnStartup + 'static,
        T: Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        let task = Arc::new(task);
        self.known_tasks.push(AnyTask::of(task.clone()));
        self.start_tasks.push(task);
        self
    }

    /// How long the polling loop waits between polls, unless woken (10 seconds unless set).
    pub fn polling_interval(mut self, polling_interval: Duration) -> Self {
        self.polling_interval = polling_interval;
        self
    }

    /// How often a running execution's row is told it is still running (5 minutes unless set).
    pub fn heartbeat_interval(mut self, heartbeat_interval: Duration) -> Self {
        self.heartbeat_interval = heartbeat_interval;
        self
    }

    /// How many heartbeats an execution may miss before another scheduler takes it as dead (6
    /// unless set; at least 4, checked by [`build`](Self::build)).
    pub fn missed_heartbeats_limit(mut self, missed_heartbeats_limit: u32) -> Self {
        self.missed_heartbeats_limit = missed_heartbeats_limit;
        self
    }

    /// How many executions run at once (10 unless set).
    pub fn threads(mut self, threads: usize) -> Self {
        self.executor_threads = threads;
        self
    }

    pub fn add_scheduler_listener(mut self, listener: Arc<dyn SchedulerListener>) -> Self {
        self.scheduler_listeners.push(listener);
        self
    }

    /// Wraps each run of a task, outermost first in the order added.
    pub fn add_execution_interceptor(mut self, interceptor: Arc<dyn ExecutionInterceptor>) -> Self {
        self.execution_interceptors.push(interceptor);
        self
    }

    /// Counts what the scheduler does: Java's `statsRegistry`. Unless set, a
    /// [`DefaultStatsRegistry`], which counts nothing.
    pub fn stats_registry(mut self, stats_registry: Arc<dyn StatsRegistry>) -> Self {
        self.stats_registry = stats_registry;
        self
    }

    /// The name written into the rows this scheduler picks (the hostname unless set).
    pub fn scheduler_name(mut self, scheduler_name: impl SchedulerName + 'static) -> Self {
        self.scheduler_name = Some(Arc::new(scheduler_name));
        self
    }

    /// How task data is written and read (JSON unless set).
    pub fn serializer(mut self, serializer: impl Serializer + 'static) -> Self {
        self.serializer = Arc::new(serializer);
        self
    }

    pub fn table_name(mut self, table_name: impl Into<String>) -> Self {
        self.table_name = table_name.into();
        self
    }

    /// Wakes the polling loop when an execution is scheduled to run now, rather than waiting
    /// for the next poll.
    pub fn enable_immediate_execution(mut self) -> Self {
        self.enable_immediate_execution = true;
        self
    }

    /// How long the rows of a task no scheduler knows are kept before they are removed (14
    /// days unless set).
    pub fn delete_unresolved_after(mut self, delete_after: Duration) -> Self {
        self.delete_unresolved_after = delete_after;
        self
    }

    /// The database's statements (asked of the database when the scheduler is built, unless
    /// set).
    pub fn jdbc_customization(mut self, jdbc_customization: JdbcCustomization) -> Self {
        self.jdbc_customization = Some(jdbc_customization);
        self
    }

    /// How long a stop waits for running executions before cancelling them (30 minutes unless
    /// set); it then waits as long again.
    pub fn shutdown_max_wait(mut self, shutdown_max_wait: Duration) -> Self {
        self.shutdown_max_wait = shutdown_max_wait;
        self
    }

    /// Polls by reading due executions, then picking each one (the default): fetches when the
    /// executions in hand fall to `lower_limit_fraction_of_threads` of the threads, up to
    /// `executions_per_batch_fraction_of_threads` of them. Checked by [`build`](Self::build).
    pub fn poll_using_fetch(
        mut self,
        lower_limit_fraction_of_threads: f64,
        executions_per_batch_fraction_of_threads: f64,
    ) -> Self {
        self.polling_strategy_config = PollingStrategyConfig::new(
            PollingStrategyType::Fetch,
            lower_limit_fraction_of_threads,
            executions_per_batch_fraction_of_threads,
        );
        self
    }

    /// Polls by picking due executions as they are read (`SELECT ... FOR UPDATE SKIP LOCKED`;
    /// not on MariaDB). Checked by [`build`](Self::build).
    pub fn poll_using_lock_and_fetch(
        mut self,
        lower_limit_fraction_of_threads: f64,
        upper_limit_fraction_of_threads: f64,
    ) -> Self {
        self.polling_strategy_config = PollingStrategyConfig::new(
            PollingStrategyType::LockAndFetch,
            lower_limit_fraction_of_threads,
            upper_limit_fraction_of_threads,
        );
        self
    }

    /// How a failed run is logged (WARN with the cause's chain unless set).
    pub fn failure_logging(mut self, log_level: LogLevel, log_stack_trace: bool) -> Self {
        self.log_level = log_level;
        self.log_stack_trace = log_stack_trace;
        self
    }

    /// Fetches due executions in priority order, highest first.
    pub fn enable_priority(mut self) -> Self {
        self.enable_priority = true;
        self
    }

    pub fn clock(mut self, clock: Arc<dyn Clock>) -> Self {
        self.clock = clock;
        self
    }

    /// The scheduler. Refuses a missed-heartbeats limit under 4, a polling or heartbeat
    /// interval of zero, zero threads, a polling configuration whose limits do not fit, two
    /// tasks with one name, a table name that is not an identifier, and lock-and-fetch on a
    /// database without it; asks the database which it is when no customization was given.
    /// Warns when the data source lends no more connections than there are threads.
    pub async fn build(self) -> Result<Scheduler, Error> {
        self.assemble(false).await
    }

    /// The scheduler a [`ManualSchedulerBuilder`](crate::testhelper::ManualSchedulerBuilder)
    /// builds: Java's `ManualSchedulerBuilder.build()`. It runs on `clock` and writes `manual` as
    /// the picker of what it runs; its executor holds the work for the
    /// [`ManualScheduler`](crate::testhelper::ManualScheduler) to run; it waits for nothing when
    /// stopped and logs a failed run at DEBUG (with its chain, the default), as Java's does. It
    /// writes neither the configuration line nor the pool warning (Java's writes neither). The
    /// missed-heartbeats limit and immediate execution stay the defaults, which the manual builder
    /// has no way to change (Java's sets them to the same).
    pub(crate) async fn build_manual(
        mut self,
        clock: Arc<SettableClock>,
    ) -> Result<Scheduler, Error> {
        self.clock = clock;
        self.scheduler_name = Some(Arc::new(Fixed::new("manual")));
        self.shutdown_max_wait = Duration::ZERO;
        self.log_level = LogLevel::Debug;
        self.assemble(true).await
    }

    /// Java's `pollingStrategy(config)`, for the manual builder.
    pub(crate) fn polling_strategy(mut self, config: PollingStrategyConfig) -> Self {
        self.polling_strategy_config = Ok(config);
        self
    }

    async fn assemble(self, manual: bool) -> Result<Scheduler, Error> {
        if self.missed_heartbeats_limit < 4 {
            return Err(Error::illegal_argument(
                "Heartbeat-limit must be at least 4",
            ));
        }
        // Java takes zero (its heartbeat loop then fails to start); here it would make a loop
        // that never waits, a query after query (ekbatan-py refuses them too).
        must_be_positive("polling_interval", self.polling_interval)?;
        must_be_positive("heartbeat_interval", self.heartbeat_interval)?;
        if self.executor_threads == 0 {
            return Err(Error::illegal_argument(
                "threads must be greater than zero, was: 0",
            ));
        }
        let polling_strategy_config = self.polling_strategy_config?;
        if !manual {
            warn_if_the_connection_pool_is_too_small(&*self.data_source, self.executor_threads);
        }
        let scheduler_name = self
            .scheduler_name
            .unwrap_or_else(|| Arc::new(Hostname::new()));
        // Java's builder, the resolver and the scheduler share one list of listeners: those given
        // here, then the registry's adapter (Java appends it as it builds), then those registered
        // on the built scheduler. The resolver hears them all, as the scheduler does.
        let mut scheduler_listeners = self.scheduler_listeners;
        scheduler_listeners.push(Arc::new(StatsRegistryAdapter::new(self.stats_registry)));
        let registered = Arc::new(Registered::default());
        let mut resolver_listeners = scheduler_listeners.clone();
        resolver_listeners.push(registered.clone());
        let task_resolver = Arc::new(TaskResolver::new(
            SchedulerListeners::new(resolver_listeners),
            self.clock.clone(),
            self.known_tasks,
        )?);
        let mut repository = JdbcTaskRepository::builder(
            self.data_source,
            task_resolver.clone(),
            scheduler_name.name(),
        )
        .table_name(&self.table_name)
        .order_by_priority(self.enable_priority)
        .clock(self.clock.clone());
        if let Some(jdbc_customization) = self.jdbc_customization {
            repository = repository.customization(jdbc_customization);
        }
        let repository = repository.build().await?;
        if !manual {
            tracing::info!(
                "Creating scheduler with configuration: threads={}, pollInterval={}s, \
                 heartbeat={}s, enable-immediate-execution={}, enable-priority={}, table-name={}, \
                 name={}",
                self.executor_threads,
                self.polling_interval.as_secs(),
                self.heartbeat_interval.as_secs(),
                self.enable_immediate_execution,
                self.enable_priority,
                self.table_name,
                scheduler_name.name()
            );
        }
        Scheduler::new(Parts {
            clock: self.clock,
            task_repository: Arc::new(repository),
            task_resolver,
            threadpool_size: self.executor_threads,
            polling_interval: self.polling_interval,
            heartbeat_interval: self.heartbeat_interval,
            missed_heartbeats_limit: self.missed_heartbeats_limit,
            scheduler_listeners,
            registered,
            execution_interceptors: self.execution_interceptors,
            polling_strategy_config,
            delete_unresolved_after: self.delete_unresolved_after,
            shutdown_max_wait: self.shutdown_max_wait,
            log_level: self.log_level,
            log_stack_trace: self.log_stack_trace,
            on_startup: self.start_tasks,
            serializer: self.serializer,
            enable_immediate_execution: self.enable_immediate_execution,
            direct_execution: manual,
        })
    }
}

fn must_be_positive(name: &str, value: Duration) -> Result<(), Error> {
    if value.is_zero() {
        return Err(Error::illegal_argument(format!(
            "{name} must be greater than zero, was: {}",
            java_fmt::duration(value)
        )));
    }
    Ok(())
}

/// A pool with no room past the executions is a correctness problem, not a slow one: when every
/// connection is held by a running task, the heartbeat cannot write, and another scheduler takes
/// the execution as dead and runs it a second time. ekbatan-py measured it: three tasks each
/// holding a connection, a pool of three lost every execution, a pool of four none.
pub(crate) fn warn_if_the_connection_pool_is_too_small(
    data_source: &dyn DataSource,
    executor_threads: usize,
) {
    let Some(capacity) = data_source.max_connections() else {
        return; // no fixed limit to compare against
    };
    if capacity as usize > executor_threads {
        return;
    }
    tracing::warn!(
        "The connection pool holds at most {capacity} connection(s) but the scheduler runs \
         {executor_threads} execution(s) at once. If tasks hold connections, the heartbeat \
         cannot write and running executions will be declared dead and run a second time by \
         another instance. Give the pool at least {} connections, reduce threads(), or give the \
         scheduler a pool of its own so tasks cannot compete with its heartbeat.",
        executor_threads + SchedulerBuilder::LOOP_TASKS
    );
}

impl fmt::Debug for SchedulerBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchedulerBuilder")
            .field("known_tasks", &self.known_tasks)
            .field("start_tasks", &self.start_tasks.len())
            .field("threads", &self.executor_threads)
            .field(
                "polling_interval",
                &java_fmt::duration(self.polling_interval),
            )
            .field(
                "heartbeat_interval",
                &java_fmt::duration(self.heartbeat_interval),
            )
            .field("missed_heartbeats_limit", &self.missed_heartbeats_limit)
            .field("table_name", &self.table_name)
            .field(
                "enable_immediate_execution",
                &self.enable_immediate_execution,
            )
            .field("enable_priority", &self.enable_priority)
            .field("jdbc_customization", &self.jdbc_customization)
            .field(
                "shutdown_max_wait",
                &java_fmt::duration(self.shutdown_max_wait),
            )
            .finish_non_exhaustive()
    }
}
