//! Distributed jobs on real databases: PostgreSQL 17, MySQL 8.4, the newest MySQL, MariaDB 11.8
//! and SQLite. The coordination itself (claiming a row, heartbeats, reviving a dead run, counting
//! failures) is db-scheduler's, tested in its own crate on the same databases. These check
//! ekbatan's layer on top, on each of them: Java's `JobRegistryIntegrationTest`, ekbatan-py's
//! integration `test_jobs`, and the earlier Rust scenarios.
//!
//! Each database runs every scenario in turn, each from an empty `scheduled_tasks`. Those that
//! need real time run real schedulers, briefly; the others use `build_manual`, where nothing
//! runs until the test says and time moves only when the test moves it.

mod common;

use std::future::Future;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Datelike, TimeDelta};
use diesel::prelude::*;
use ekbatan::action::{ActionRegistry, EventEntityRepository};
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncDistributedJob, AsyncRepository,
};
use ekbatan::db_scheduler::Clock as SchedulerClock;
use ekbatan::db_scheduler::stats::OpenTelemetryStatsRegistry;
use ekbatan::distributed_jobs::{
    DisabledSchedule, ExecutionContext, FixedDelay, IntoSchedule, JobRegistry, JobRegistryBuilder,
    ManualJobRegistry, Schedule, SettableClock,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, ConnectionProvider, DbInstant, Dialect, Error, Instant, Persistable, ShardedId,
    SystemClock,
};
use opentelemetry::KeyValue;
use opentelemetry::metrics::MeterProvider as _;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{
    WalletCreateAction, WalletDepositMoneyAction, wallet_create_action, wallet_deposit_money_action,
};
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{CURRENT_MYSQL_TAG, Cluster, GLOBAL, MYSQL_TAG, start, start_current_mysql};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(start(Dialect::Postgres).await, "PostgreSQL 17".to_owned()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(start(Dialect::MySql).await, format!("MySQL {MYSQL_TAG}")).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_current_mysql() {
    run(
        start_current_mysql().await,
        format!("MySQL {CURRENT_MYSQL_TAG}"),
    )
    .await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(start(Dialect::MariaDb).await, "MariaDB 11.8".to_owned()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(start(Dialect::Sqlite).await, "SQLite".to_owned()).await;
}

async fn run(cluster: Cluster, label: String) {
    let registry = cluster.registry().await;
    let env = Env {
        cluster,
        registry,
        label,
    };
    // Java's JobRegistryIntegrationTest, and the earlier Rust scenarios, on real schedulers
    one_instance_runs_its_job_on_schedule(&env).await;
    two_instances_run_each_slot_once(&env).await;
    the_customizer_runs_last_and_its_override_wins(&env).await;
    a_clock_given_through_the_customizer_runs_the_scheduler_past_2038(&env).await;
    a_dead_run_is_revived_and_run_once(&env).await;
    a_run_taken_over_by_another_instance_is_not_recorded(&env).await;
    stop_waits_for_a_running_job(&env).await;
    a_long_job_sees_the_stop_and_ends_early(&env).await;
    a_disabled_job_writes_no_row_and_start_does_not_mind(&env).await;
    the_scheduler_can_report_each_jobs_runs_as_metrics(&env).await;
    start_fails_when_it_cannot_check_the_rows(&env).await;
    start_fails_when_a_job_got_no_row(&env).await;
    // ekbatan-py's integration test_jobs, on manual schedulers
    a_job_works_as_any_caller_does_and_recurs(&env).await;
    one_row_per_job_however_many_instances_register_it(&env).await;
    a_failing_job_is_rescheduled_rather_than_dropped(&env).await;
    the_job_is_told_its_own_heartbeat_standing(&env).await;
    two_instances_and_one_due_slot_make_one_run(&env).await;
    and_the_next_slot_can_go_to_the_other_instance(&env).await;
    switching_a_job_off_removes_its_row(&env).await;
}

struct Env {
    cluster: Cluster,
    registry: AsyncDatabaseRegistry,
    label: String,
}

impl Env {
    /// A pool of its own for each registry, as an app gives its jobs one.
    fn pool(&self) -> ConnectionProvider {
        ConnectionProvider::from_config(&self.cluster.config(GLOBAL)).unwrap()
    }

    async fn clean(&self) {
        self.cluster
            .run_sql(GLOBAL, "DELETE FROM scheduled_tasks")
            .await;
    }

    fn say(&self, what: &str) {
        println!("[{}] {what}", self.label);
    }

    async fn row(&self, name: &str) -> Option<TaskRow> {
        use scheduled_tasks::*;
        let row: Option<TaskColumns> = self
            .pool()
            .db()
            .get_optional(table.filter(task_name.eq(name.to_owned())).select((
                execution_time,
                picked,
                picked_by,
                consecutive_failures,
                last_success,
                last_failure,
            )))
            .await
            .unwrap();
        row.map(|(at, is_picked, by, failures, success, failure)| TaskRow {
            execution_time: at.0,
            picked: is_picked,
            picked_by: by,
            consecutive_failures: failures,
            last_success: success.map(|at| at.0),
            last_failure: failure.map(|at| at.0),
        })
    }

    /// The task names in the table, sorted.
    async fn names(&self) -> Vec<String> {
        use scheduled_tasks::*;
        let mut names: Vec<String> = self
            .pool()
            .db()
            .load(table.select(task_name))
            .await
            .unwrap();
        names.sort();
        names
    }

    /// The executor an app runs its actions through, with the wallet actions.
    fn executor(&self) -> (Arc<AsyncActionExecutor>, Arc<WalletRepository>) {
        let wallets = Arc::new(WalletRepository::new(self.registry.clone()));
        let executor = AsyncActionExecutor::builder()
            .namespace("io.example.wallet")
            .database_registry(self.registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(WalletCreateAction {
                        clock: Arc::new(SystemClock),
                    })
                    .with_action(WalletDepositMoneyAction {
                        wallet_repository: wallets.clone(),
                    })
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets.clone())
                    .build(),
            )
            .build()
            .unwrap();
        (Arc::new(executor), wallets)
    }
}

/// A registry that polls, heartbeats and gives up on a silent run quickly, so a scenario takes
/// a second rather than minutes: a run is dead after 6 x 200 ms without a heartbeat
/// (db-scheduler's limit of 6 missed heartbeats).
fn fast(env: &Env) -> JobRegistryBuilder {
    JobRegistry::builder()
        .connection_provider(env.pool())
        .poll_interval(Duration::from_millis(100))
        .heartbeat_interval(Duration::from_millis(200))
        .shutdown_max_wait(Duration::from_secs(5))
}

/// The settings of Java's `JobRegistryIntegrationTest`.
fn java_like(env: &Env) -> JobRegistryBuilder {
    JobRegistry::builder()
        .connection_provider(env.pool())
        .poll_interval(Duration::from_millis(50))
        .heartbeat_interval(Duration::from_secs(1))
        .shutdown_max_wait(Duration::from_secs(2))
}

/// ekbatan-py's `a_registry`: what `build_manual` is given, so a test says when things run.
fn manual(env: &Env) -> JobRegistryBuilder {
    JobRegistry::builder().connection_provider(env.pool())
}

async fn build_manual(
    builder: JobRegistryBuilder,
    clock: &Arc<SettableClock>,
) -> ManualJobRegistry {
    builder.build_manual(clock.clone()).await.unwrap()
}

fn every_millis(millis: u64) -> FixedDelay {
    FixedDelay::of_millis(millis).unwrap()
}

fn every_seconds(seconds: u64) -> FixedDelay {
    FixedDelay::of_seconds(seconds).unwrap()
}

/// Waits, up to ten seconds, for what the scenario expects to have happened.
async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting until {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

/// Java's `CountingJob`: counts its runs and does nothing else.
struct Counting {
    name: String,
    schedule: Arc<dyn Schedule>,
    runs: Arc<AtomicU32>,
}

fn counting(name: &str, schedule: impl IntoSchedule, runs: &Arc<AtomicU32>) -> Counting {
    Counting {
        name: name.to_owned(),
        schedule: schedule.into_schedule(),
        runs: runs.clone(),
    }
}

impl AsyncDistributedJob for Counting {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(self.schedule.clone())
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A job whose body the scenario gives.
struct Named<F> {
    name: &'static str,
    schedule: Arc<dyn Schedule>,
    body: F,
}

fn named<F, Fut>(name: &'static str, schedule: impl IntoSchedule, body: F) -> Named<F>
where
    F: Fn(ExecutionContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), Error>> + Send,
{
    Named {
        name,
        schedule: schedule.into_schedule(),
        body,
    }
}

impl<F, Fut> AsyncDistributedJob for Named<F>
where
    F: Fn(ExecutionContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = Result<(), Error>> + Send,
{
    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(self.schedule.clone())
    }

    async fn execute(&self, ctx: &ExecutionContext) -> Result<(), Error> {
        (self.body)(ctx.clone()).await
    }
}

type Runs = Arc<Mutex<Vec<(&'static str, Instant)>>>;

/// Records each run: which instance ran which slot.
struct Tick {
    instance: &'static str,
    runs: Runs,
}

impl AsyncDistributedJob for Tick {
    fn name(&self) -> String {
        "tick".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of_seconds(1)?)
    }

    async fn execute(&self, ctx: &ExecutionContext) -> Result<(), Error> {
        self.runs
            .lock()
            .unwrap()
            .push((self.instance, ctx.execution().execution_time()));
        Ok(())
    }
}

/// ekbatan-py's `WalletStipendJob`: once a day, a deposit through the same action an HTTP
/// request would run.
struct WalletStipend {
    executor: Arc<AsyncActionExecutor>,
    wallet_id: ShardedId<Wallet>,
    runs: Arc<AtomicU32>,
}

impl AsyncDistributedJob for WalletStipend {
    fn name(&self) -> String {
        "wallet-stipend".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of_hours(24)?)
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        self.executor
            .execute::<WalletDepositMoneyAction>(
                None,
                wallet_deposit_money_action::Params {
                    wallet_id: self.wallet_id,
                    amount: Decimal::ONE,
                    recipient: None,
                },
            )
            .await?;
        Ok(())
    }
}

diesel::table! {
    use diesel::sql_types::*;
    use ekbatan::DbInstantSql;

    scheduled_tasks (task_name, task_instance) {
        task_name -> Text,
        task_instance -> Text,
        execution_time -> DbInstantSql,
        picked -> Bool,
        picked_by -> Nullable<Text>,
        consecutive_failures -> Nullable<Integer>,
        last_success -> Nullable<DbInstantSql>,
        last_failure -> Nullable<DbInstantSql>,
    }
}

/// `TaskRow`'s columns as they come from the database.
type TaskColumns = (
    DbInstant,
    bool,
    Option<String>,
    Option<i32>,
    Option<DbInstant>,
    Option<DbInstant>,
);

#[derive(Debug)]
struct TaskRow {
    execution_time: Instant,
    picked: bool,
    picked_by: Option<String>,
    consecutive_failures: Option<i32>,
    last_success: Option<Instant>,
    last_failure: Option<Instant>,
}

/// Java's `singleInstance_runsRegisteredJobOnSchedule` and
/// `start_succeeds_whenTheJobsRegisterNormally`.
async fn one_instance_runs_its_job_on_schedule(env: &Env) {
    env.clean().await;
    let runs = Arc::new(AtomicU32::new(0));
    let jobs = java_like(env)
        .with_job(counting("single", every_millis(200), &runs))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    jobs.stop().await;
    // About ten, if each 200 ms slot is polled within 50 ms; at least five allows for slow
    // starts.
    let runs = runs.load(Ordering::SeqCst);
    assert!(runs >= 5, "{runs} runs");
    let row = env.row("single").await.unwrap();
    assert!(
        !row.picked && row.last_success.is_some() && row.consecutive_failures == Some(0),
        "{row:?}"
    );
    env.say(&format!(
        "one instance, 2s of a 200ms job: {runs} runs; row released by stop()"
    ));
}

/// The earlier Rust scenario, a stronger form of Java's `multipleInstances_runJobOncePerSlot`:
/// each run's slot is checked, not only their number.
async fn two_instances_run_each_slot_once(env: &Env) {
    env.clean().await;
    let runs: Runs = Arc::default();
    let a = fast(env)
        .with_job(Tick {
            instance: "a",
            runs: runs.clone(),
        })
        .build()
        .await
        .unwrap();
    let b = fast(env)
        .with_job(Tick {
            instance: "b",
            runs: runs.clone(),
        })
        .build()
        .await
        .unwrap();
    a.start().await.unwrap();
    b.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(8_200)).await;
    a.stop().await;
    b.stop().await;
    let runs = runs.lock().unwrap().clone();
    let mut slots: Vec<Instant> = runs.iter().map(|(_, slot)| *slot).collect();
    slots.sort();
    slots.dedup();
    assert_eq!(slots.len(), runs.len(), "a slot ran twice: {runs:?}");
    assert!(
        (7..=9).contains(&runs.len()),
        "{} runs: {runs:?}",
        runs.len()
    );
    assert_eq!(env.names().await, ["tick"], "one row for both");
    let by_a = runs.iter().filter(|(i, _)| *i == "a").count();
    env.say(&format!(
        "two instances, 8s of a 1s job: {} runs, no slot twice (a: {by_a}, b: {})",
        runs.len(),
        runs.len() - by_a
    ));
}

/// Java's `customizeScheduler_runsLastAndCanOverrideEkbatanDefaults`: a 10-second poll would
/// run the job once in two seconds; the customizer's 50 ms runs it many times.
async fn the_customizer_runs_last_and_its_override_wins(env: &Env) {
    env.clean().await;
    let runs = Arc::new(AtomicU32::new(0));
    let called = Arc::new(AtomicBool::new(false));
    let seen = called.clone();
    let jobs = java_like(env)
        .poll_interval(Duration::from_secs(10))
        .with_job(counting("customized", every_millis(200), &runs))
        .customize_scheduler(move |builder| {
            seen.store(true, Ordering::SeqCst);
            builder.polling_interval(Duration::from_millis(50))
        })
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    jobs.stop().await;
    assert!(called.load(Ordering::SeqCst), "the customizer ran");
    let runs = runs.load(Ordering::SeqCst);
    assert!(runs >= 5, "{runs} runs: the 10s poll was not overridden");
    env.say(&format!(
        "customizer: its 50ms poll beat the registry's 10s ({runs} runs in 2s)"
    ));
}

/// Now, but in the year 2500: past 2038, where a MySQL `TIMESTAMP` column ends.
#[derive(Debug)]
struct InTheYear2500;

impl SchedulerClock for InTheYear2500 {
    fn now(&self) -> Instant {
        let now = SystemClock.instant();
        now.with_year(2500)
            .unwrap_or(now + TimeDelta::days(475 * 365))
    }
}

/// A clock given through the customizer is the scheduler's for everything: the first slot is
/// written by it, and polled by it (by the system clock, a slot that far away would never be
/// due). It is in the year 2500, so the table must hold times past 2038 (`DATETIME(6)` on MySQL
/// and MariaDB; a `TIMESTAMP` column refuses the row).
async fn a_clock_given_through_the_customizer_runs_the_scheduler_past_2038(env: &Env) {
    env.clean().await;
    let slots: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let sink = slots.clone();
    let jobs = fast(env)
        .customize_scheduler(|builder| builder.clock(Arc::new(InTheYear2500)))
        .with_job(named(
            "later",
            every_seconds(3600),
            move |ctx: ExecutionContext| {
                let sink = sink.clone();
                async move {
                    sink.lock().unwrap().push(ctx.execution().execution_time());
                    Ok(())
                }
            },
        ))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the job ran", || !slots.lock().unwrap().is_empty()).await;
    jobs.stop().await;
    let slots = slots.lock().unwrap().clone();
    assert_eq!(slots.len(), 1, "{slots:?}");
    assert_eq!(slots[0].year(), 2500, "{slots:?}");
    let row = env.row("later").await.unwrap();
    assert!(
        row.execution_time > slots[0] + TimeDelta::minutes(59),
        "the next slot an hour after, by the same clock: {row:?}"
    );
    env.say("clock: the first slot was written, run and rescheduled by the given clock, in 2500");
}

/// The earlier Rust scenario: a row picked by an instance that died long ago is revived by a
/// live one, and run once.
async fn a_dead_run_is_revived_and_run_once(env: &Env) {
    env.clean().await;
    env.cluster
        .run_sql(
            GLOBAL,
            "INSERT INTO scheduled_tasks (task_name, task_instance, execution_time, picked, \
             picked_by, last_heartbeat, consecutive_failures, version) VALUES ('revived', \
             'recurring', '2020-01-01 00:00:00', true, 'ghost', '2020-01-01 00:00:00', 0, 5)",
        )
        .await;
    let runs = Arc::new(AtomicU32::new(0));
    let jobs = fast(env)
        .with_job(counting("revived", every_seconds(60), &runs))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the dead run was revived and run", || {
        runs.load(Ordering::SeqCst) > 0
    })
    .await;
    // Long enough for a second, wrong, run to show.
    tokio::time::sleep(Duration::from_millis(600)).await;
    jobs.stop().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let row = env.row("revived").await.unwrap();
    assert!(
        !row.picked && row.picked_by.is_none() && row.last_success.is_some(),
        "{row:?}"
    );
    env.say("dead run (a ghost instance, no heartbeat since 2020): revived and run once");
}

/// The earlier Rust scenario: another instance takes the row mid-run. This instance's
/// heartbeats then fail, its job can see it, and its result is not recorded over the other's.
async fn a_run_taken_over_by_another_instance_is_not_recorded(env: &Env) {
    env.clean().await;
    let started = Arc::new(AtomicBool::new(false));
    let fraction: Arc<Mutex<Option<f64>>> = Arc::default();
    let (begun, seen) = (started.clone(), fraction.clone());
    let jobs = fast(env)
        .with_job(named(
            "slow",
            every_seconds(60),
            move |ctx: ExecutionContext| {
                let (begun, seen) = (begun.clone(), seen.clone());
                async move {
                    begun.store(true, Ordering::SeqCst);
                    tokio::time::sleep(Duration::from_millis(1_500)).await;
                    *seen.lock().unwrap() =
                        Some(ctx.currently_executing().heartbeat_state().fraction_dead());
                    Ok(())
                }
            },
        ))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the slow job started", || started.load(Ordering::SeqCst)).await;
    // Another instance takes the row (its version moves on) and stays alive (a heartbeat far
    // ahead, so nobody revives the row from under it).
    env.cluster
        .run_sql(
            GLOBAL,
            "UPDATE scheduled_tasks SET version = version + 100, picked_by = 'other', \
             last_heartbeat = '2037-01-01 00:00:00' WHERE task_name = 'slow'",
        )
        .await;
    wait_until("the slow job finished", || {
        fraction.lock().unwrap().is_some()
    })
    .await;
    jobs.stop().await;
    let row = env.row("slow").await.unwrap();
    assert!(
        row.picked && row.picked_by.as_deref() == Some("other") && row.last_success.is_none(),
        "{row:?}"
    );
    let fraction = fraction.lock().unwrap().unwrap();
    assert!(fraction > 0.5, "fraction_dead {fraction}");
    env.say(&format!(
        "taken over mid-run: the result was not recorded; fraction_dead rose to {fraction:.2}"
    ));
}

/// The earlier Rust scenario: `stop()` waits for a running job to end, and the row is released.
async fn stop_waits_for_a_running_job(env: &Env) {
    env.clean().await;
    let started = Arc::new(AtomicBool::new(false));
    let finished = Arc::new(AtomicU32::new(0));
    let (begun, done) = (started.clone(), finished.clone());
    let jobs = fast(env)
        .with_job(named("waited-for", every_seconds(60), move |_| {
            let (begun, done) = (begun.clone(), done.clone());
            async move {
                begun.store(true, Ordering::SeqCst);
                tokio::time::sleep(Duration::from_millis(600)).await;
                done.fetch_add(1, Ordering::SeqCst);
                Ok(())
            }
        }))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the job started", || started.load(Ordering::SeqCst)).await;
    jobs.stop().await;
    assert_eq!(finished.load(Ordering::SeqCst), 1);
    let row = env.row("waited-for").await.unwrap();
    assert!(!row.picked && row.last_success.is_some(), "{row:?}");
    env.say("stop(): waited for the running job; row released");
}

/// What the event jobs rely on: a job that runs until told sees the stop at once, so `stop()`
/// does not wait out `shutdown_max_wait`.
async fn a_long_job_sees_the_stop_and_ends_early(env: &Env) {
    env.clean().await;
    let started = Arc::new(AtomicBool::new(false));
    let begun = started.clone();
    let jobs = fast(env)
        .with_job(named(
            "until-stopped",
            every_seconds(60),
            move |ctx: ExecutionContext| {
                let begun = begun.clone();
                async move {
                    begun.store(true, Ordering::SeqCst);
                    while !ctx.scheduler_state().is_shutting_down() {
                        tokio::time::sleep(Duration::from_millis(20)).await;
                    }
                    Ok(())
                }
            },
        ))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the job started", || started.load(Ordering::SeqCst)).await;
    let stopping = std::time::Instant::now();
    jobs.stop().await;
    let took = stopping.elapsed();
    assert!(
        took < Duration::from_secs(2),
        "stop() took {took:?}: the job did not see it"
    );
    let row = env.row("until-stopped").await.unwrap();
    assert!(!row.picked && row.last_success.is_some(), "{row:?}");
    env.say(&format!(
        "a job running until stopped saw the stop; stop() took {}ms",
        took.as_millis()
    ));
}

/// Java's `start_succeeds_whenAJobsScheduleIsDisabled`, and ekbatan-py's
/// `test_a_disabled_schedule_registers_no_row_and_never_runs` and
/// `test_and_start_does_not_mistake_that_for_a_failure`: a disabled schedule is how a job is
/// switched off for an environment, without deleting the code.
async fn a_disabled_job_writes_no_row_and_start_does_not_mind(env: &Env) {
    env.clean().await;
    let dormant_runs = Arc::new(AtomicU32::new(0));
    let live_runs = Arc::new(AtomicU32::new(0));
    let jobs = fast(env)
        .with_job(counting("dormant", DisabledSchedule, &dormant_runs))
        .with_job(counting("live", every_seconds(3600), &live_runs))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the live job ran", || live_runs.load(Ordering::SeqCst) > 0).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    jobs.stop().await;
    assert_eq!(dormant_runs.load(Ordering::SeqCst), 0);
    assert_eq!(env.names().await, ["live"]);
    env.say("disabled job: no row, never ran, and start() did not count it missing");
}

/// An app's own stats registry, set through the customizer, replaces the jobs' metrics under
/// ekbatan's scope (`job_metrics.rs`): here the app's meter counts each job's finished runs by
/// name and result.
async fn the_scheduler_can_report_each_jobs_runs_as_metrics(env: &Env) {
    env.clean().await;
    let exporter = InMemoryMetricExporter::default();
    let provider = SdkMeterProvider::builder()
        .with_reader(PeriodicReader::builder(exporter.clone()).build())
        .build();
    let stats = Arc::new(OpenTelemetryStatsRegistry::new(
        &provider.meter("jobs"),
        &[],
    ));
    let runs = Arc::new(AtomicU32::new(0));
    let jobs = fast(env)
        .with_job(counting("metered", every_seconds(3600), &runs))
        .customize_scheduler(move |builder| builder.stats_registry(stats))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    wait_until("the job ran", || runs.load(Ordering::SeqCst) == 1).await;
    jobs.stop().await;
    provider.force_flush().unwrap();
    let mut completions: Vec<(Vec<KeyValue>, u64)> = Vec::new();
    for resource in exporter.get_finished_metrics().unwrap() {
        for scope in resource.scope_metrics() {
            for metric in scope
                .metrics()
                .filter(|m| m.name() == "dbscheduler_task_completions")
            {
                if let AggregatedMetrics::U64(MetricData::Sum(sum)) = metric.data() {
                    for point in sum.data_points() {
                        completions.push((point.attributes().cloned().collect(), point.value()));
                    }
                }
            }
        }
    }
    let attribute = |point: &[KeyValue], key: &str| {
        point
            .iter()
            .find(|kv| kv.key.as_str() == key)
            .map(|kv| kv.value.as_str().into_owned())
    };
    let ok: Vec<u64> = completions
        .iter()
        .filter(|(point, _)| {
            attribute(point, "task").as_deref() == Some("metered")
                && attribute(point, "result").as_deref() == Some("ok")
        })
        .map(|(_, count)| *count)
        .collect();
    assert_eq!(ok, [1], "{completions:?}");
    env.say("metrics: the stats registry counted the job's run (task=metered, result=ok)");
}

/// Java's `start_failsLoudly_whenTheSchedulerCouldNotRegisterItsJobs`, and ekbatan-py's
/// `test_and_says_so_when_it_cannot_even_check`. db-scheduler logs a failed registration and
/// carries on, so without the check the app would start, look healthy, and never run the job.
/// The table is hidden after the registry is built: writing the row fails, and so does the
/// check, which says it could not check rather than that a job is missing.
async fn start_fails_when_it_cannot_check_the_rows(env: &Env) {
    env.clean().await;
    let runs = Arc::new(AtomicU32::new(0));
    let jobs = fast(env)
        .with_job(counting("unregistered-1", every_millis(200), &runs))
        .build()
        .await
        .unwrap();
    env.cluster
        .run_sql(
            GLOBAL,
            "ALTER TABLE scheduled_tasks RENAME TO scheduled_tasks_hidden",
        )
        .await;
    let refused = jobs.start().await.unwrap_err();
    env.cluster
        .run_sql(
            GLOBAL,
            "ALTER TABLE scheduled_tasks_hidden RENAME TO scheduled_tasks",
        )
        .await;
    jobs.stop().await;
    let Error::Unexpected(message) = &refused else {
        panic!("{refused:?}");
    };
    assert!(
        message.starts_with(
            "JobRegistry.start() could not verify that its jobs were registered. The scheduler \
             is running but may have no work: [unregistered-1] ("
        ),
        "{message}"
    );
    assert!(message.contains("scheduled_tasks"), "{message}");
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    env.say("table gone: start() failed, saying it could not check, and named the job");
}

/// ekbatan-py's `test_it_refuses_to_report_success_when_a_job_has_no_row`, which uses a stand-in
/// because the write must fail while the read works. A database user that may only read the
/// table does exactly that, for real. SQLite has no users: a trigger refuses the write there.
async fn start_fails_when_a_job_got_no_row(env: &Env) {
    env.clean().await;
    if env.cluster.dialect == Dialect::Sqlite {
        env.cluster
            .run_sql(
                GLOBAL,
                "CREATE TRIGGER only_read BEFORE INSERT ON scheduled_tasks BEGIN \
                 SELECT RAISE(ABORT, 'this pool may only read'); END",
            )
            .await;
        let config = env.cluster.config(GLOBAL);
        refused_without_a_row(env, config).await;
        env.cluster.run_sql(GLOBAL, "DROP TRIGGER only_read").await;
        return;
    }
    let database = env.cluster.shard(GLOBAL).database.clone();
    let grants = match env.cluster.dialect {
        Dialect::Sqlite => unreachable!(),
        Dialect::Postgres => vec![
            "CREATE ROLE jobs_reader LOGIN PASSWORD 'reader-password'".to_owned(),
            "GRANT SELECT ON scheduled_tasks TO jobs_reader".to_owned(),
        ],
        Dialect::MySql | Dialect::MariaDb => vec![
            "CREATE USER 'jobs_reader'@'%' IDENTIFIED BY 'reader-password'".to_owned(),
            format!("GRANT SELECT ON `{database}`.scheduled_tasks TO 'jobs_reader'@'%'"),
        ],
    };
    for grant in &grants {
        env.cluster.run_sql(GLOBAL, grant).await;
    }
    let mut config = env.cluster.config(GLOBAL);
    config.username = Some("jobs_reader".to_owned());
    config.password = Some("reader-password".to_owned());
    refused_without_a_row(env, config).await;
}

/// `start()` with a pool that can read `scheduled_tasks` but not write it.
async fn refused_without_a_row(env: &Env, config: ekbatan::DataSourceConfig) {
    let reader = ConnectionProvider::from_config(&config).unwrap();
    let runs = Arc::new(AtomicU32::new(0));
    let jobs = JobRegistry::builder()
        .connection_provider(reader)
        .with_job(counting("wallet-stipend", every_seconds(60), &runs))
        .with_job(counting("dormant", DisabledSchedule, &runs))
        .build()
        .await
        .unwrap();
    let refused = jobs.start().await.unwrap_err();
    jobs.stop().await;
    let Error::Unexpected(message) = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!(
        message,
        "JobRegistry.start() completed but 1 of 1 job(s) were not registered: [wallet-stipend]. \
         db-scheduler logs the cause at ERROR during startup - usually a missing scheduled_tasks \
         table, or a database the jobs pool cannot write to. Those jobs would never run."
    );
    assert!(env.names().await.is_empty());
    // The manual registry checks the same way.
    let manual_jobs = JobRegistry::builder()
        .connection_provider(ConnectionProvider::from_config(&config).unwrap())
        .with_job(counting("wallet-stipend", every_seconds(60), &runs))
        .build_manual(Arc::new(SettableClock::new()))
        .await
        .unwrap();
    let manual_refused = manual_jobs.start().await;
    manual_jobs.stop().await;
    let Err(Error::Unexpected(manual_message)) = manual_refused else {
        panic!("the manual registry's start() did not fail: {manual_refused:?}");
    };
    assert_eq!(&manual_message, message);
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    env.say("a pool that may only read: start() failed, naming the job that got no row");
}

/// ekbatan-py's `test_a_job_runs_and_reschedules`, `test_a_slot_that_is_not_due_yet_does_not_run`
/// and `test_work_done_by_a_job_is_audited_like_any_other`: a job is a caller like any other,
/// so its work leaves the same event row an HTTP request's would.
async fn a_job_works_as_any_caller_does_and_recurs(env: &Env) {
    // The event log doesn't run on SQLite yet: this action's events have nowhere to go.
    if env.cluster.dialect == Dialect::Sqlite {
        return;
    }
    env.clean().await;
    let (executor, wallets) = env.executor();
    let wallet = executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ZERO,
            },
        )
        .await
        .unwrap();
    let runs = Arc::new(AtomicU32::new(0));
    let clock = Arc::new(SettableClock::new());
    let jobs = build_manual(
        manual(env).with_job(WalletStipend {
            executor: executor.clone(),
            wallet_id: *wallet.id(),
            runs: runs.clone(),
        }),
        &clock,
    )
    .await;
    jobs.start().await.unwrap();
    jobs.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let stored = wallets.get_by_id(wallet.id()).await.unwrap();
    assert_eq!(*stored.balance(), Decimal::ONE);
    let mut db = env.registry.primary(GLOBAL).unwrap();
    let events = EventEntityRepository::find_all(&mut db).await.unwrap();
    let deposits: Vec<_> = events
        .iter()
        .filter(|e| e.event_type.as_deref() == Some("WalletMoneyDepositedEvent"))
        .collect();
    assert_eq!(deposits.len(), 1);
    assert_eq!(deposits[0].action_name, "WalletDepositMoneyAction");
    assert_eq!(deposits[0].namespace, "io.example.wallet");

    jobs.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(
        runs.load(Ordering::SeqCst),
        1,
        "the next slot is a day away"
    );
    jobs.scheduler().tick(Duration::from_secs(24 * 3600));
    jobs.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2, "a recurring job recurs");
    let stored = wallets.get_by_id(wallet.id()).await.unwrap();
    assert_eq!(*stored.balance(), Decimal::TWO);
    env.say(
        "a job deposited through the executor (its event row as any caller's), and again a day \
         later",
    );
}

/// ekbatan-py's `test_one_row_per_job_however_many_instances_register_it`: a rolling deploy
/// starts every instance at once, each registering the same jobs. The one row is what stops
/// them all running the job.
async fn one_row_per_job_however_many_instances_register_it(env: &Env) {
    env.clean().await;
    let runs = Arc::new(AtomicU32::new(0));
    let clock = Arc::new(SettableClock::new());
    for _ in 0..4 {
        let jobs = build_manual(
            manual(env).with_job(counting("everywhere", every_seconds(60), &runs)),
            &clock,
        )
        .await;
        jobs.start().await.unwrap();
    }
    assert_eq!(env.names().await, ["everywhere"]);
    env.say("four instances registered the same job: one row");
}

/// ekbatan-py's `test_a_failing_job_is_rescheduled_rather_than_dropped`, and the earlier Rust
/// scenario, here counted exactly.
async fn a_failing_job_is_rescheduled_rather_than_dropped(env: &Env) {
    env.clean().await;
    let runs = Arc::new(AtomicU32::new(0));
    let counted = runs.clone();
    let clock = Arc::new(SettableClock::new());
    let jobs = build_manual(
        manual(env).with_job(named("always-fails", every_seconds(300), move |_| {
            let counted = counted.clone();
            async move {
                counted.fetch_add(1, Ordering::SeqCst);
                Err(Error::Unexpected("nope".to_owned()))
            }
        })),
        &clock,
    )
    .await;
    jobs.start().await.unwrap();
    jobs.scheduler().run_any_due_executions().await.unwrap();
    jobs.scheduler().tick(Duration::from_secs(360));
    jobs.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 2, "a failure reschedules");
    let row = env.row("always-fails").await.unwrap();
    assert_eq!(row.consecutive_failures, Some(2), "{row:?}");
    assert!(
        row.last_failure.is_some() && row.last_success.is_none() && !row.picked,
        "{row:?}"
    );
    env.say("a failing job: rescheduled by its schedule, failures counted, row released");
}

/// ekbatan-py's `test_the_job_is_told_its_own_heartbeat_standing`: what lets a job whose work
/// cannot be repeated stop before a takeover rather than race it.
async fn the_job_is_told_its_own_heartbeat_standing(env: &Env) {
    env.clean().await;
    let seen: Arc<Mutex<Vec<f64>>> = Arc::default();
    let sink = seen.clone();
    let clock = Arc::new(SettableClock::new());
    let jobs = build_manual(
        manual(env).with_job(named(
            "reads-its-health",
            every_seconds(300),
            move |ctx: ExecutionContext| {
                let sink = sink.clone();
                async move {
                    sink.lock()
                        .unwrap()
                        .push(ctx.currently_executing().heartbeat_state().fraction_dead());
                    Ok(())
                }
            },
        )),
        &clock,
    )
    .await;
    jobs.start().await.unwrap();
    jobs.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(
        *seen.lock().unwrap(),
        [0.0],
        "just picked, so nowhere near dead"
    );
    env.say("a job reads its own heartbeat standing: 0.0 when just picked");
}

/// ekbatan-py's `test_two_instances_and_one_due_slot_produce_one_execution`: whichever instance
/// polls first takes the row, and the other finds nothing due. Asserted, not sampled.
async fn two_instances_and_one_due_slot_make_one_run(env: &Env) {
    env.clean().await;
    let (first, second) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let clock = Arc::new(SettableClock::new());
    let a = build_manual(
        manual(env).with_job(counting("one-slot", every_seconds(60), &first)),
        &clock,
    )
    .await;
    let b = build_manual(
        manual(env).with_job(counting("one-slot", every_seconds(60), &second)),
        &clock,
    )
    .await;
    a.start().await.unwrap();
    b.start().await.unwrap();
    a.scheduler().run_any_due_executions().await.unwrap();
    b.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(
        (first.load(Ordering::SeqCst), second.load(Ordering::SeqCst)),
        (1, 0),
        "the slot belongs to exactly one instance"
    );
    env.say("two instances, one due slot: one run");
}

/// ekbatan-py's `test_and_the_slot_after_it_is_claimable_by_the_other`: the claim is released.
/// A lock that stayed with the first instance would pass the test above and leave the second
/// idle for good.
async fn and_the_next_slot_can_go_to_the_other_instance(env: &Env) {
    env.clean().await;
    let (first, second) = (Arc::new(AtomicU32::new(0)), Arc::new(AtomicU32::new(0)));
    let clock = Arc::new(SettableClock::new());
    let a = build_manual(
        manual(env).with_job(counting("next-slot", every_seconds(1), &first)),
        &clock,
    )
    .await;
    let b = build_manual(
        manual(env).with_job(counting("next-slot", every_seconds(1), &second)),
        &clock,
    )
    .await;
    a.start().await.unwrap();
    b.start().await.unwrap();
    a.scheduler().run_any_due_executions().await.unwrap();
    clock.tick(Duration::from_secs(5));
    b.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(
        (first.load(Ordering::SeqCst), second.load(Ordering::SeqCst)),
        (1, 1)
    );
    env.say("the next slot went to the other instance");
}

/// db-scheduler's rule, which ekbatan relies on for switching a job off: a job whose schedule
/// becomes disabled has its row removed when the scheduler starts, so it stops everywhere.
async fn switching_a_job_off_removes_its_row(env: &Env) {
    env.clean().await;
    let runs = Arc::new(AtomicU32::new(0));
    let clock = Arc::new(SettableClock::new());
    let on = build_manual(
        manual(env).with_job(counting("switch", every_seconds(60), &runs)),
        &clock,
    )
    .await;
    on.start().await.unwrap();
    assert_eq!(env.names().await, ["switch"]);
    let off = build_manual(
        manual(env).with_job(counting("switch", DisabledSchedule, &runs)),
        &clock,
    )
    .await;
    off.start().await.unwrap();
    assert!(env.names().await.is_empty());
    off.scheduler().run_any_due_executions().await.unwrap();
    on.scheduler().run_any_due_executions().await.unwrap();
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    env.say("a job switched off: its row was removed at start, and it ran nowhere");
}
