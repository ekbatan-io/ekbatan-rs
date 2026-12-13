//! `JobRegistry`: Java's `JobRegistry`, one db-scheduler `Scheduler` running a set of jobs, each
//! a recurring task. `ManualJobRegistry` is the same on a manual scheduler, for tests (as
//! ekbatan-py's).

use std::fmt;
use std::panic::AssertUnwindSafe;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use db_scheduler::jdbc::{DataSource, JdbcCustomization};
use db_scheduler::repository::ScheduledExecutionsFilter;
use db_scheduler::stats::{OpenTelemetryStatsRegistry, StatsRegistry};
use db_scheduler::task::helper::{RecurringTask, Tasks};
use db_scheduler::task::{ExecutionComplete, TaskResult};
use db_scheduler::testhelper::TestHelper;
use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use tracing::{error, info};

use super::{
    DEFAULT_POLLING_INTERVAL, EKBATAN_HEARTBEAT_INTERVAL, ExecutionContext, IntoSchedule,
    JobsConfig, ManualScheduler, Schedule, Scheduler, SchedulerBuilder, SettableClock,
};
use crate::aio::AsyncDistributedJob;
use crate::{ConnectionProvider, Dialect, Error};

/// A job, whatever its type.
trait AnyJob: Send + Sync {
    fn name(&self) -> String;

    fn schedule(&self) -> Result<Arc<dyn Schedule>, Error>;

    fn execute<'a>(&'a self, ctx: &'a ExecutionContext) -> BoxFuture<'a, Result<(), Error>>;
}

struct Erased<J>(J);

impl<J: AsyncDistributedJob> AnyJob for Erased<J> {
    fn name(&self) -> String {
        self.0.name()
    }

    fn schedule(&self) -> Result<Arc<dyn Schedule>, Error> {
        self.0.schedule().map(IntoSchedule::into_schedule)
    }

    fn execute<'a>(&'a self, ctx: &'a ExecutionContext) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(self.0.execute(ctx))
    }
}

/// A job as it was given, with its type's name for the errors that cannot name the job itself.
struct Job {
    type_name: &'static str,
    job: Arc<dyn AnyJob>,
}

/// The cluster's jobs on this instance: Java's `JobRegistry`. `start()` writes each job's row
/// if it has none, checks they are all there, and starts polling; `stop()` stops polling and
/// waits for running jobs.
///
/// Its pool is best a dedicated one: the scheduler polls all the time, and a job that holds the
/// last connection starves the heartbeat and gets its own run declared dead.
pub struct JobRegistry {
    scheduler: Scheduler,
    job_names: Vec<String>,
    /// The jobs that must have a row once started: all but those whose schedule is disabled,
    /// for which db-scheduler deliberately writes none.
    names_requiring_registration: Vec<String>,
}

impl JobRegistry {
    pub fn builder() -> JobRegistryBuilder {
        JobRegistryBuilder {
            connection_provider: None,
            jobs: Vec::new(),
            poll_interval: DEFAULT_POLLING_INTERVAL,
            heartbeat_interval: EKBATAN_HEARTBEAT_INTERVAL,
            shutdown_max_wait: None,
            customizer: None,
        }
    }

    pub fn job_names(&self) -> Vec<&str> {
        self.job_names.iter().map(String::as_str).collect()
    }

    /// The scheduler underneath, for what this registry does not offer (its client, its
    /// listeners, pausing).
    pub fn scheduler(&self) -> &Scheduler {
        &self.scheduler
    }

    /// Starts polling and running the jobs: writes each job's row if it has none, then checks
    /// that every job whose schedule is not disabled has one.
    ///
    /// The check is there because nothing else would say so: db-scheduler writes the rows while
    /// it starts, and logs a failure and carries on. A missing table, a database that is down or
    /// a pool that cannot write would leave the jobs never running while everything else looks
    /// healthy. As in Java, the scheduler is left running when the check fails.
    pub async fn start(&self) -> Result<(), Error> {
        log_start(&self.job_names);
        self.scheduler.start().await;
        verify_every_job_registered(&self.scheduler, &self.names_requiring_registration).await
    }

    /// Stops polling, then waits for running jobs: up to `shutdown_max_wait` for them to end, then
    /// cancels those still running and waits as long again (db-scheduler's two phases; it logs
    /// "Will wait up to 2x"). A job cancelled there leaves its row picked with a frozen
    /// heartbeat, and another instance revives it later, as after a crash.
    pub async fn stop(&self) {
        info!("Stopping JobRegistry");
        self.scheduler.stop().await;
        info!("JobRegistry stopped");
    }
}

impl fmt::Debug for JobRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("JobRegistry")
            .field("jobs", &self.job_names)
            .finish_non_exhaustive()
    }
}

/// A registry whose scheduler runs nothing until asked, on a clock the test moves: what
/// [`JobRegistryBuilder::build_manual`] gives. Java has none (its tests use db-scheduler's
/// `TestHelper` directly); ekbatan-py's `ManualJobRegistry` is this.
///
/// ```no_run
/// # use std::sync::Arc;
/// # use std::time::Duration;
/// # use ekbatan::distributed_jobs::{JobRegistryBuilder, SettableClock};
/// # async fn test(builder: JobRegistryBuilder) -> Result<(), ekbatan::Error> {
/// let clock = Arc::new(SettableClock::new());
/// let registry = builder.build_manual(clock.clone()).await?;
/// registry.start().await?;
/// registry.scheduler().run_any_due_executions().await?; // has run, in this task
/// registry.scheduler().tick(Duration::from_secs(24 * 3600)); // a day of waiting
/// registry.scheduler().run_any_due_executions().await?;
/// # Ok(()) }
/// ```
pub struct ManualJobRegistry {
    scheduler: ManualScheduler,
    job_names: Vec<String>,
    names_requiring_registration: Vec<String>,
}

impl ManualJobRegistry {
    pub fn job_names(&self) -> Vec<&str> {
        self.job_names.iter().map(String::as_str).collect()
    }

    /// The manual scheduler: `run_any_due_executions`, `tick`, `set_time`, and every method of
    /// the scheduler.
    pub fn scheduler(&self) -> &ManualScheduler {
        &self.scheduler
    }

    /// As [`JobRegistry::start`]: writes each job's row, runs nothing, and checks the rows.
    pub async fn start(&self) -> Result<(), Error> {
        log_start(&self.job_names);
        self.scheduler.start().await;
        verify_every_job_registered(&self.scheduler, &self.names_requiring_registration).await
    }

    pub async fn stop(&self) {
        info!("Stopping JobRegistry");
        self.scheduler.stop().await;
        info!("JobRegistry stopped");
    }
}

impl fmt::Debug for ManualJobRegistry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ManualJobRegistry")
            .field("jobs", &self.job_names)
            .field("scheduler", &self.scheduler)
            .finish()
    }
}

fn log_start(job_names: &[String]) {
    info!(
        "Starting JobRegistry with {} job(s): {}",
        job_names.len(),
        java_list(job_names)
    );
}

/// A list as Java's `List.toString()` writes it: `[a, b]`.
fn java_list(names: &[String]) -> String {
    format!("[{}]", names.join(", "))
}

/// Java's `verifyEveryJobRegistered`. All executions are looked at, the picked ones too: a job
/// that started running between `start()` and this check is registered.
async fn verify_every_job_registered(scheduler: &Scheduler, names: &[String]) -> Result<(), Error> {
    let all = ScheduledExecutionsFilter::all();
    let mut missing = Vec::new();
    for name in names {
        let executions = scheduler
            .client()
            .get_scheduled_executions_for_task_with_filter(name, &all)
            .await
            .map_err(|e| {
                Error::Unexpected(format!(
                    "JobRegistry.start() could not verify that its jobs were registered. The \
                     scheduler is running but may have no work: {} ({e})",
                    java_list(names)
                ))
            })?;
        if executions.is_empty() {
            missing.push(name.clone());
        }
    }
    if missing.is_empty() {
        return Ok(());
    }
    Err(Error::Unexpected(format!(
        "JobRegistry.start() completed but {} of {} job(s) were not registered: {}. db-scheduler \
         logs the cause at ERROR during startup - usually a missing scheduled_tasks table, or a \
         database the jobs pool cannot write to. Those jobs would never run.",
        missing.len(),
        names.len(),
        java_list(&missing)
    )))
}

/// Changes the scheduler's builder: what [`JobRegistryBuilder::customize_scheduler`] takes.
type Customizer = Box<dyn FnOnce(SchedulerBuilder) -> SchedulerBuilder + Send>;

/// Java's `JobRegistry.Builder`.
pub struct JobRegistryBuilder {
    connection_provider: Option<ConnectionProvider>,
    jobs: Vec<Job>,
    poll_interval: Duration,
    heartbeat_interval: Duration,
    shutdown_max_wait: Option<Duration>,
    customizer: Option<Customizer>,
}

/// What both builds start from: the jobs, checked, as recurring tasks.
struct Prepared {
    connection_provider: ConnectionProvider,
    job_names: Vec<String>,
    names_requiring_registration: Vec<String>,
    tasks: Vec<RecurringTask<()>>,
}

impl JobRegistryBuilder {
    /// The pool the scheduler polls through. Required; best a dedicated one (Java's
    /// `jobsConfig`), since it polls all the time. The caller keeps it: the registry never
    /// closes it.
    pub fn connection_provider(mut self, connection_provider: ConnectionProvider) -> Self {
        self.connection_provider = Some(connection_provider);
        self
    }

    /// Adds a job. Its `name()` and `schedule()` are asked once, when the registry is built.
    pub fn with_job<J: AsyncDistributedJob>(mut self, job: J) -> Self {
        self.jobs.push(Job {
            type_name: std::any::type_name::<J>(),
            job: Arc::new(Erased(job)),
        });
        self
    }

    /// Adds several jobs of one type. Names must be unique within the registry.
    pub fn with_jobs<J: AsyncDistributedJob>(mut self, jobs: impl IntoIterator<Item = J>) -> Self {
        for job in jobs {
            self = self.with_job(job);
        }
        self
    }

    /// How often the scheduler looks for due jobs (db-scheduler's 10 seconds unless set). A job
    /// runs when it is due and a poll finds it.
    pub fn poll_interval(mut self, interval: Duration) -> Self {
        self.poll_interval = interval;
        self
    }

    /// How often a running job's row gets its heartbeat (10 seconds unless set): Java's
    /// `EKBATAN_HEARTBEAT_INTERVAL`, not db-scheduler's 5 minutes. A run is dead after
    /// `heartbeat_interval x` db-scheduler's missed-heartbeats limit (6, or what
    /// [`customize_scheduler`](Self::customize_scheduler) sets), 60 seconds by default where
    /// db-scheduler's own defaults give 30 minutes.
    ///
    /// The short window is on purpose: the event fan-out and handling jobs are distributed jobs,
    /// and a recurring job is one row, so a crashed instance stops that job everywhere until its
    /// row is revived. Lengthen it if your jobs run long and a repeat costs more than a delay.
    ///
    /// The heartbeat is written by the scheduler, not by the job, so a long `execute` is not at
    /// risk by itself.
    pub fn heartbeat_interval(mut self, interval: Duration) -> Self {
        self.heartbeat_interval = interval;
        self
    }

    /// How long `stop()` waits for running jobs (db-scheduler's 30 minutes unless set). It applies
    /// to each of db-scheduler's two shutdown phases, so `stop()` can take twice as long.
    pub fn shutdown_max_wait(mut self, wait: Duration) -> Self {
        self.shutdown_max_wait = Some(wait);
        self
    }

    /// Applies the `ekbatan.jobs` settings that are set.
    pub fn jobs_config(mut self, config: &JobsConfig) -> Self {
        if let Some(interval) = config.polling_interval {
            self.poll_interval = interval;
        }
        if let Some(interval) = config.heartbeat_interval {
            self.heartbeat_interval = interval;
        }
        if let Some(wait) = config.shutdown_max_wait {
            self.shutdown_max_wait = Some(wait);
        }
        self
    }

    /// For db-scheduler settings this builder does not have (`missed_heartbeats_limit`, `clock`,
    /// `delete_unresolved_after`, the polling strategy, listeners, ...): Java's
    /// `customizeScheduler`. A stats registry set here replaces the jobs' metrics, which are
    /// otherwise reported under ekbatan's scope. Applied
    /// last, so what it sets wins over the framework's choices. Changing `threads` defeats the
    /// one-thread-per-job sizing. Not applied by [`build_manual`](Self::build_manual), whose
    /// builder is another type.
    pub fn customize_scheduler(
        mut self,
        customizer: impl FnOnce(SchedulerBuilder) -> SchedulerBuilder + Send + 'static,
    ) -> Self {
        self.customizer = Some(Box::new(customizer));
        self
    }

    /// The registry, or why it can't be built: no pool, no jobs, a blank or repeated name, a
    /// schedule that can't be had, an interval of zero, or what db-scheduler's own builder
    /// refuses.
    pub async fn build(self) -> Result<JobRegistry, Error> {
        let Prepared {
            connection_provider,
            job_names,
            names_requiring_registration,
            tasks,
        } = self.prepare()?;
        if connection_provider.dialect() == Dialect::Sqlite {
            return Err(Error::Invalid(
                "distributed jobs don't run on SQLite yet".to_owned(),
            ));
        }
        let customization = customization_for(connection_provider.dialect());
        let data_source: Arc<dyn DataSource> = Arc::new(connection_provider);
        let mut builder = Scheduler::create(data_source, Vec::new());
        for task in tasks {
            builder = builder.start_task(task);
        }
        builder = builder
            .threads(job_names.len())
            .heartbeat_interval(self.heartbeat_interval)
            .polling_interval(self.poll_interval)
            .jdbc_customization(customization)
            .stats_registry(Arc::new(JobMetrics::default()));
        if let Some(wait) = self.shutdown_max_wait {
            builder = builder.shutdown_max_wait(wait);
        }
        if let Some(customizer) = self.customizer {
            builder = customizer(builder);
        }
        Ok(JobRegistry {
            scheduler: builder.build().await?,
            job_names,
            names_requiring_registration,
        })
    }

    /// A registry on a manual scheduler, **for tests**: nothing runs until
    /// `registry.scheduler().run_any_due_executions()`, which runs what is due in the calling task
    /// and returns when it has run, and time moves only when the test moves `clock`. The jobs,
    /// the pool, the heartbeat interval and the checks are those of [`build`](Self::build); the
    /// polling interval, the shutdown wait and the customizer are not used (a manual scheduler has
    /// no loops, and its builder is another type). ekbatan-py's `build_manual`; Java's tests use
    /// db-scheduler's `TestHelper` directly.
    pub async fn build_manual(self, clock: Arc<SettableClock>) -> Result<ManualJobRegistry, Error> {
        let Prepared {
            connection_provider,
            job_names,
            names_requiring_registration,
            tasks,
        } = self.prepare()?;
        if connection_provider.dialect() == Dialect::Sqlite {
            return Err(Error::Invalid(
                "distributed jobs don't run on SQLite yet".to_owned(),
            ));
        }
        let customization = customization_for(connection_provider.dialect());
        let data_source: Arc<dyn DataSource> = Arc::new(connection_provider);
        let mut builder = TestHelper::create_manual_scheduler(data_source, Vec::new()).clock(clock);
        for task in tasks {
            builder = builder.start_task(task);
        }
        let builder = builder
            .threads(job_names.len())
            .heartbeat_interval(self.heartbeat_interval)
            .jdbc_customization(customization);
        Ok(ManualJobRegistry {
            scheduler: builder.build().await?,
            job_names,
            names_requiring_registration,
        })
    }

    /// Checks the settings and the jobs, and makes each job a recurring task. Each job's name
    /// and schedule are asked exactly once, here, and that name is used for everything after:
    /// the uniqueness check, the row, the check in `start()` and every log line. `name()` is an
    /// ordinary method, and nothing makes it answer the same twice.
    fn prepare(&self) -> Result<Prepared, Error> {
        let connection_provider = self
            .connection_provider
            .clone()
            .ok_or_else(|| Error::Config("connectionProvider is required".to_owned()))?;
        if self.jobs.is_empty() {
            return Err(Error::Config(
                "at least one DistributedJob must be registered".to_owned(),
            ));
        }
        let mut job_names = Vec::with_capacity(self.jobs.len());
        for job in &self.jobs {
            let name = job.job.name();
            if name.trim().is_empty() {
                // The name is what would say which job, and it is the broken thing: the type
                // says it instead.
                return Err(Error::Config(format!(
                    "DistributedJob {} returned a blank name(); the name is the row's primary \
                     key in scheduled_tasks",
                    job.type_name
                )));
            }
            job_names.push(name);
        }
        let mut sorted = job_names.clone();
        sorted.sort();
        if sorted.windows(2).any(|pair| pair[0] == pair[1]) {
            return Err(Error::Config(format!(
                "DistributedJob names must be unique within a JobRegistry; got: {}",
                java_list(&job_names)
            )));
        }
        let mut names_requiring_registration = Vec::new();
        let mut tasks = Vec::with_capacity(self.jobs.len());
        for (job, name) in self.jobs.iter().zip(&job_names) {
            let schedule = job.job.schedule().map_err(|e| {
                Error::Config(format!(
                    "DistributedJob '{name}' could not give its schedule(): {e}"
                ))
            })?;
            if !schedule.is_disabled() {
                names_requiring_registration.push(name.clone());
            }
            tasks.push(recurring_task(name.clone(), schedule, job.job.clone()));
        }
        // Checked here as well as in `JobsConfig`, since a registry wired by hand never passes
        // through the config.
        if self.poll_interval.is_zero() {
            return Err(Error::Config(
                "pollInterval must be positive: zero polls in a tight loop".to_owned(),
            ));
        }
        if self.heartbeat_interval.is_zero() {
            return Err(Error::Config(
                "heartbeatInterval must be positive: db-scheduler derives its dead-execution \
                 window from it"
                    .to_owned(),
            ));
        }
        Ok(Prepared {
            connection_provider,
            job_names,
            names_requiring_registration,
            tasks,
        })
    }
}

/// The SQL flavour for the pool's database, known from its config without opening a connection:
/// Java's `jdbcCustomizationFor(url)`. Left to itself, db-scheduler asks the database when it is
/// built, and ekbatan's pools let an app start before its database is reachable.
fn customization_for(dialect: Dialect) -> JdbcCustomization {
    match dialect {
        Dialect::Postgres => JdbcCustomization::POSTGRESQL,
        // A URL cannot say the server's version; MySQL 8 or later is what ekbatan supports.
        Dialect::MySql => JdbcCustomization::MySql8,
        Dialect::MariaDb => JdbcCustomization::MariaDb,
        Dialect::Sqlite => unreachable!("the registry refuses SQLite before"),
    }
}

/// A job as a recurring task whose run logs, under ekbatan's own target, that it started and how
/// it ended. A failure is given back unchanged, and a panic carried on, so db-scheduler treats
/// either as the failure it is.
fn recurring_task(
    name: String,
    schedule: Arc<dyn Schedule>,
    job: Arc<dyn AnyJob>,
) -> RecurringTask<()> {
    Tasks::recurring(name.clone(), schedule).execute(move |_, ctx| {
        let job = job.clone();
        let name = name.clone();
        async move { run(&*job, &name, ctx).await }
    })
}

async fn run(job: &dyn AnyJob, name: &str, ctx: ExecutionContext) -> TaskResult {
    info!("Job '{name}' execution started");
    match AssertUnwindSafe(job.execute(&ctx)).catch_unwind().await {
        Ok(Ok(())) => {
            info!("Job '{name}' execution finished");
            Ok(())
        }
        Ok(Err(e)) => {
            error!("Job '{name}' execution failed: {e}");
            Err(Box::new(e))
        }
        Err(panic) => {
            error!(
                "Job '{name}' execution failed: it panicked: {}",
                panic_message(&*panic)
            );
            std::panic::resume_unwind(panic)
        }
    }
}

fn panic_message(panic: &(dyn std::any::Any + Send)) -> &str {
    panic
        .downcast_ref::<&str>()
        .copied()
        .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
        .unwrap_or("a panic with no message")
}

/// The jobs' metrics, on unless the customizer sets another stats registry: db-scheduler's
/// OpenTelemetry stats registry (each job's finished runs: `dbscheduler_task_completions` by
/// `result`, `dbscheduler_task_duration`, the last run's duration and time; the job's name is the
/// `task` attribute) on ekbatan's meter, scope `io.ekbatan.distributedjobs`. Made when the first
/// run finishes, not when the registry is built, so a meter provider the app installs after
/// building is still the one reported to. Until the app installs one, OpenTelemetry's API records
/// nothing, as with the rest of ekbatan's telemetry.
#[derive(Default)]
struct JobMetrics(OnceLock<OpenTelemetryStatsRegistry>);

impl StatsRegistry for JobMetrics {
    fn register_single_completed_execution(&self, complete_event: &ExecutionComplete) {
        self.0
            .get_or_init(|| {
                OpenTelemetryStatsRegistry::new(&crate::telemetry::distributed_jobs_meter(), &[])
            })
            .register_single_completed_execution(complete_event);
    }
}

#[cfg(test)]
mod tests;
