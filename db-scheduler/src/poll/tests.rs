//! The poll strategies: their database cases (run by [`crate::db_tests`] on each database) and
//! the tests that need none.
//!
//! Java's DueExecutionsBatchTest; ekbatan-py's test_executor.py (the polling configuration and
//! the batch); then the port's own cases, which run each strategy against a real table: Java
//! tests the strategies only through the scheduler (layers 10 and 12).

use std::sync::atomic::AtomicUsize;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::TimeDelta;

use super::*;
use crate::client::SchedulerClient;
use crate::db_tests::{Case, Ctx, cases, now};
use crate::event::SchedulerListeners;
use crate::event::tests::RecordingListener;
use crate::executor::Executor;
use crate::heartbeat::HeartbeatConfig;
use crate::jdbc::JdbcTaskRepository;
use crate::logging::{ConfigurableLogger, LogLevel};
use crate::repository::TaskRepository;
use crate::resolver::TaskResolver;
use crate::serializer::JsonSerializer;
use crate::state::SettableSchedulerState;
use crate::task::helper::Tasks;
use crate::task::schedule::FixedDelay;
use crate::task::{
    AnyTask, ScheduledTaskInstance, TaskData, TaskInstance, TaskInstanceId, TaskResult,
};
use crate::test_support::Logs;
use crate::{Instant, SettableClock};

pub(crate) fn cases() -> Vec<(&'static str, Case)> {
    cases![
        fetch_candidates_runs_what_is_due_and_leaves_the_rest,
        fetch_candidates_skips_what_another_scheduler_picked_first,
        a_newer_fetch_leaves_the_queued_executions_of_the_older_one_behind,
        fetch_candidates_asks_for_the_next_fetch_when_few_are_left,
        fetch_candidates_asks_for_nothing_more_when_it_got_less_than_it_asked_for,
        a_stopping_scheduler_skips_what_it_fetched,
        lock_and_fetch_runs_what_is_due,
        lock_and_fetch_claims_only_the_room_left,
        lock_and_fetch_says_nothing_when_nothing_is_due,
        lock_and_fetch_asks_for_more_when_the_database_had_more,
        a_failing_statement_is_returned_from_the_poll,
        a_recurring_task_run_by_a_poll_moves_to_its_next_time,
        a_failed_run_is_retried_later,
        the_data_reaches_the_task_from_the_table,
        an_execution_of_an_unknown_task_is_not_run,
    ]
}

const TASK: &str = "a-task";

/// What the tasks of a case did, and the gate the gated ones wait at.
#[derive(Clone)]
struct Runs {
    ran: Arc<Mutex<Vec<String>>>,
    started: Arc<tokio::sync::Semaphore>,
    gate: Arc<tokio::sync::Semaphore>,
}

impl Default for Runs {
    fn default() -> Self {
        Runs {
            ran: Arc::default(),
            started: Arc::new(tokio::sync::Semaphore::new(0)),
            gate: Arc::new(tokio::sync::Semaphore::new(0)),
        }
    }
}

impl Runs {
    fn ran(&self) -> Vec<String> {
        let mut ran = self.ran.lock().unwrap().clone();
        ran.sort();
        ran
    }

    /// A one-time task that writes down each instance it runs.
    fn task(&self, name: &str) -> AnyTask {
        let ran = self.ran.clone();
        AnyTask::of(Tasks::one_time(name).execute(move |instance, _| {
            ran.lock().unwrap().push(instance.id().to_owned());
            async { TaskResult::Ok(()) }
        }))
    }

    /// A one-time task that says it started, then waits at the gate, then writes down the
    /// instance.
    fn gated_task(&self, name: &str) -> AnyTask {
        let runs = self.clone();
        AnyTask::of(Tasks::one_time(name).execute(move |instance, _| {
            let runs = runs.clone();
            async move {
                runs.started.add_permits(1);
                runs.gate.acquire().await.unwrap().forget();
                runs.ran.lock().unwrap().push(instance.id().to_owned());
                TaskResult::Ok(())
            }
        }))
    }

    /// Waits until `count` gated runs have started.
    async fn wait_for_starts(&self, count: u32) {
        let started =
            tokio::time::timeout(Duration::from_secs(10), self.started.acquire_many(count));
        started.await.expect("the runs started").unwrap().forget();
    }
}

/// A poll's world over the case's table.
struct Fixture {
    dependencies: Arc<ExecutionDependencies>,
    repository: Arc<JdbcTaskRepository>,
    listener: Arc<RecordingListener>,
    state: Arc<SettableSchedulerState>,
    triggered: Arc<AtomicUsize>,
    threads: usize,
}

impl Fixture {
    /// Over the case's table, which the harness has made.
    async fn new(ctx: &Ctx, tasks: Vec<AnyTask>, threads: usize) -> Self {
        let listener = Arc::new(RecordingListener::default());
        let listeners = SchedulerListeners::new(vec![listener.clone()]);
        let clock = Arc::new(SettableClock::at(now()));
        let resolver =
            Arc::new(TaskResolver::new(listeners.clone(), clock.clone(), tasks).unwrap());
        let repository = Arc::new(ctx.repository(resolver.clone(), false).await);
        let state = Arc::new(SettableSchedulerState::new());
        let dependencies = Arc::new(ExecutionDependencies {
            executor: Executor::new(threads, clock.clone()).unwrap(),
            task_repository: repository.clone(),
            scheduler_client: SchedulerClient::new(
                repository.clone(),
                Arc::new(JsonSerializer),
                listeners.clone(),
                clock.clone(),
            ),
            scheduler_listeners: Arc::new(listeners),
            execution_interceptors: Vec::new(),
            task_resolver: resolver,
            scheduler_state: state.clone(),
            failure_logger: ConfigurableLogger::create(LogLevel::Warn, true),
            clock,
            heartbeat_config: HeartbeatConfig::new(
                Duration::from_secs(300),
                6,
                Duration::from_secs(1800),
            ),
            serializer: Arc::new(JsonSerializer),
        });
        Fixture {
            dependencies,
            repository,
            listener,
            state,
            triggered: Arc::new(AtomicUsize::new(0)),
            threads,
        }
    }

    fn trigger(&self) -> Trigger {
        let triggered = self.triggered.clone();
        Arc::new(move || {
            triggered.fetch_add(1, Ordering::SeqCst);
        })
    }

    fn fetch(&self) -> FetchCandidates {
        FetchCandidates::new(
            self.dependencies.clone(),
            self.threads,
            &PollingStrategyConfig::DEFAULT_FETCH,
            self.trigger(),
        )
    }

    fn lock_and_fetch(&self) -> LockAndFetchCandidates {
        LockAndFetchCandidates::new(
            self.dependencies.clone(),
            self.threads,
            &PollingStrategyConfig::DEFAULT_SELECT_FOR_UPDATE,
            self.trigger(),
        )
    }

    async fn add(&self, task: &str, id: &str, time: Instant, data: TaskData) {
        let instance = ScheduledTaskInstance::new(TaskInstance::new(task, id, data), time);
        assert!(
            self.repository
                .create_if_not_exists(instance)
                .await
                .unwrap()
        );
    }

    /// Waits for everything handed to the executor to finish.
    async fn settle(&self) {
        let executor = &self.dependencies.executor;
        assert!(executor.await_termination(Duration::from_secs(10)).await);
    }

    async fn row(&self, task: &str, id: &str) -> Option<Execution> {
        self.repository.get_execution(task, id).await.unwrap()
    }

    fn triggered(&self) -> usize {
        self.triggered.load(Ordering::SeqCst)
    }
}

fn seconds(amount: i64) -> Instant {
    now() + TimeDelta::seconds(amount)
}

// ---------------------------------------------------------------------------- fetch candidates

async fn fetch_candidates_runs_what_is_due_and_leaves_the_rest(ctx: Ctx) {
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 2).await;
    fx.add(TASK, "late", seconds(-1), None).await;
    fx.add(TASK, "now", now(), None).await;
    fx.add(TASK, "later", seconds(3600), None).await;
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    assert_eq!(runs.ran(), ["late", "now"]);
    // a one-time task's row goes once it has run
    assert!(fx.row(TASK, "late").await.is_none());
    assert!(fx.row(TASK, "now").await.is_none());
    assert!(fx.row(TASK, "later").await.is_some());
    assert_eq!(fx.listener.count(SchedulerEventType::RanExecuteDue), 1);
    assert_eq!(fx.listener.candidate_count(CandidateEventType::Executed), 2);
    assert_eq!(
        fx.listener
            .candidate_count(CandidateEventType::AlreadyPicked),
        0
    );
}

async fn fetch_candidates_skips_what_another_scheduler_picked_first(ctx: Ctx) {
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.gated_task(TASK)], 1).await;
    fx.add(TASK, "first", seconds(-2), None).await;
    fx.add(TASK, "second", seconds(-1), None).await;
    fx.fetch().run().await.unwrap();
    // "first" holds the only thread; meanwhile another scheduler picks "second"
    runs.wait_for_starts(1).await;
    let second = fx.row(TASK, "second").await.unwrap();
    let other = fx.repository.pick(&second, now()).await.unwrap();
    assert!(other.is_some());
    runs.gate.add_permits(2);
    fx.settle().await;
    assert_eq!(runs.ran(), ["first"]);
    assert_eq!(
        fx.listener
            .candidate_count(CandidateEventType::AlreadyPicked),
        1
    );
    assert_eq!(fx.listener.candidate_count(CandidateEventType::Executed), 1);
    assert!(fx.row(TASK, "second").await.unwrap().is_picked());
}

async fn a_newer_fetch_leaves_the_queued_executions_of_the_older_one_behind(ctx: Ctx) {
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.gated_task(TASK)], 1).await;
    fx.add(TASK, "a", seconds(-3), None).await;
    fx.add(TASK, "b", seconds(-2), None).await;
    fx.add(TASK, "c", seconds(-1), None).await;
    let fetch = fx.fetch();
    fetch.run().await.unwrap();
    // "a" runs; "b" and "c" wait for the thread. A second fetch reads them again.
    runs.wait_for_starts(1).await;
    fetch.run().await.unwrap();
    runs.gate.add_permits(3);
    fx.settle().await;
    assert_eq!(runs.ran(), ["a", "b", "c"]);
    // the first fetch's "b" and "c" went stale; the second fetch's ran
    assert_eq!(fx.listener.candidate_count(CandidateEventType::Stale), 2);
    assert_eq!(fx.listener.candidate_count(CandidateEventType::Executed), 3);
    assert_eq!(
        fx.listener
            .candidate_count(CandidateEventType::AlreadyPicked),
        0
    );
    assert_eq!(fx.listener.count(SchedulerEventType::RanExecuteDue), 2);
}

async fn fetch_candidates_asks_for_the_next_fetch_when_few_are_left(ctx: Ctx) {
    // one thread: a fetch reads three (DEFAULT_FETCH's 3.0), and asks again with none left
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 1).await;
    for id in ["1", "2", "3", "4", "5"] {
        fx.add(TASK, id, seconds(-1), None).await;
    }
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    assert_eq!(runs.ran().len(), 3);
    assert_eq!(fx.triggered(), 1);
}

async fn fetch_candidates_asks_for_nothing_more_when_it_got_less_than_it_asked_for(ctx: Ctx) {
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 1).await;
    fx.add(TASK, "1", seconds(-1), None).await;
    fx.add(TASK, "2", seconds(-1), None).await;
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    assert_eq!(runs.ran(), ["1", "2"]);
    assert_eq!(fx.triggered(), 0);
}

async fn a_stopping_scheduler_skips_what_it_fetched(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 2).await;
    fx.add(TASK, "due", seconds(-1), None).await;
    fx.state.set_is_shutting_down();
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    assert!(runs.ran().is_empty());
    assert!(!fx.row(TASK, "due").await.unwrap().is_picked());
    assert_eq!(fx.listener.candidate_count(CandidateEventType::Executed), 0);
    assert!(
        logs.text()
            .contains("Scheduler has been shutdown. Skipping fetched due execution: a-task_due")
    );
}

// ---------------------------------------------------------------------- lock and fetch candidates

async fn lock_and_fetch_runs_what_is_due(ctx: Ctx) {
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 2).await;
    fx.add(TASK, "late", seconds(-1), None).await;
    fx.add(TASK, "now", now(), None).await;
    fx.add(TASK, "later", seconds(3600), None).await;
    let polled = fx.lock_and_fetch().run().await;
    if !ctx.supports_lock_and_fetch() {
        // MariaDB cannot claim as it reads
        assert!(
            matches!(polled, Err(Error::UnsupportedOperation(_))),
            "{polled:?}"
        );
        return;
    }
    polled.unwrap();
    fx.settle().await;
    assert_eq!(runs.ran(), ["late", "now"]);
    assert!(fx.row(TASK, "later").await.is_some());
    assert!(fx.row(TASK, "now").await.is_none());
    assert_eq!(fx.listener.count(SchedulerEventType::RanExecuteDue), 1);
    assert_eq!(fx.listener.candidate_count(CandidateEventType::Executed), 2);
}

async fn lock_and_fetch_claims_only_the_room_left(ctx: Ctx) {
    if !ctx.supports_lock_and_fetch() {
        return;
    }
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.gated_task(TASK)], 2).await;
    for id in ["1", "2", "3", "4"] {
        fx.add(TASK, id, seconds(-1), None).await;
    }
    // one of the two threads is taken
    let gate = runs.gate.clone();
    fx.dependencies
        .executor
        .add_to_queue(async move { gate.acquire().await.unwrap().forget() }, || {})
        .unwrap();
    let lock_and_fetch = fx.lock_and_fetch();
    lock_and_fetch.run().await.unwrap();
    let picked = |rows: &[Execution]| rows.iter().filter(|row| row.is_picked()).count();
    let mut rows = Vec::new();
    for id in ["1", "2", "3", "4"] {
        rows.push(fx.row(TASK, id).await.unwrap());
    }
    assert_eq!(picked(&rows), 1);
    // no room left: it claims nothing
    lock_and_fetch.run().await.unwrap();
    let mut rows = Vec::new();
    for id in ["1", "2", "3", "4"] {
        rows.push(fx.row(TASK, id).await.unwrap());
    }
    assert_eq!(picked(&rows), 1);
    assert_eq!(fx.listener.count(SchedulerEventType::RanExecuteDue), 1);
    runs.gate.add_permits(10);
    fx.settle().await;
    assert_eq!(runs.ran().len(), 1);
}

async fn lock_and_fetch_says_nothing_when_nothing_is_due(ctx: Ctx) {
    if !ctx.supports_lock_and_fetch() {
        return;
    }
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 2).await;
    fx.add(TASK, "later", seconds(3600), None).await;
    fx.lock_and_fetch().run().await.unwrap();
    fx.settle().await;
    // unlike a fetch, a claim that found nothing raises no event
    assert_eq!(fx.listener.count(SchedulerEventType::RanExecuteDue), 0);
    assert_eq!(fx.triggered(), 0);
}

async fn lock_and_fetch_asks_for_more_when_the_database_had_more(ctx: Ctx) {
    if !ctx.supports_lock_and_fetch() {
        return;
    }
    // one thread: it claims one, which was all it asked for, so it asks again when done
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 1).await;
    for id in ["1", "2", "3"] {
        fx.add(TASK, id, seconds(-1), None).await;
    }
    fx.lock_and_fetch().run().await.unwrap();
    fx.settle().await;
    assert_eq!(runs.ran().len(), 1);
    assert_eq!(fx.triggered(), 1);

    // two threads and one due row: got less than asked, asks nothing more
    ctx.sql(&format!("DELETE FROM {}", ctx.table)).await;
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task("another")], 2).await;
    fx.add("another", "only", seconds(-1), None).await;
    fx.lock_and_fetch().run().await.unwrap();
    fx.settle().await;
    assert_eq!(runs.ran(), ["only"]);
    assert_eq!(fx.triggered(), 0);
}

// --------------------------------------------------------------------------------------- both

async fn a_failing_statement_is_returned_from_the_poll(ctx: Ctx) {
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 1).await;
    ctx.sql(&format!("DROP TABLE {}", ctx.table)).await;
    let fetched = fx.fetch().run().await;
    assert!(
        matches!(fetched, Err(Error::Database { .. })),
        "{fetched:?}"
    );
    if ctx.supports_lock_and_fetch() {
        let claimed = fx.lock_and_fetch().run().await;
        assert!(
            matches!(claimed, Err(Error::Database { .. })),
            "{claimed:?}"
        );
    }
    assert_eq!(fx.listener.count(SchedulerEventType::RanExecuteDue), 0);
}

async fn a_recurring_task_run_by_a_poll_moves_to_its_next_time(ctx: Ctx) {
    let ran = Arc::new(AtomicUsize::new(0));
    let counted = ran.clone();
    let recurring =
        Tasks::recurring("hourly", FixedDelay::of_hours(1).unwrap()).execute(move |_, _| {
            counted.fetch_add(1, Ordering::SeqCst);
            async { TaskResult::Ok(()) }
        });
    let fx = Fixture::new(&ctx, vec![AnyTask::of(recurring)], 1).await;
    fx.add("hourly", "recurring", seconds(-1), None).await;
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    let row = fx.row("hourly", "recurring").await.unwrap();
    // a fixed delay counts from when the run was done: the clock's now
    assert_eq!(row.execution_time, now() + TimeDelta::hours(1));
    assert!(!row.is_picked());
    assert_eq!(row.last_success, Some(now()));
    assert_eq!(row.consecutive_failures, 0);
}

async fn a_failed_run_is_retried_later(ctx: Ctx) {
    let failing = Tasks::one_time(TASK).execute(|_, _| async { TaskResult::Err("boom".into()) });
    let fx = Fixture::new(&ctx, vec![AnyTask::of(failing)], 1).await;
    fx.add(TASK, "fails", seconds(-1), None).await;
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    let row = fx.row(TASK, "fails").await.unwrap();
    assert_eq!(row.execution_time, now() + TimeDelta::minutes(5));
    assert!(!row.is_picked());
    assert_eq!(row.consecutive_failures, 1);
    assert_eq!(row.last_failure, Some(now()));
}

async fn the_data_reaches_the_task_from_the_table(ctx: Ctx) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let saw = seen.clone();
    let texts = Tasks::one_time_with_data::<String>("texts").execute(move |instance, _| {
        saw.lock().unwrap().push(instance.data().clone());
        async { TaskResult::Ok(()) }
    });
    let fx = Fixture::new(&ctx, vec![AnyTask::of(texts)], 1).await;
    fx.add(
        "texts",
        "hello",
        seconds(-1),
        Some(b"\"hello, world\"".to_vec()),
    )
    .await;
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    assert_eq!(*seen.lock().unwrap(), ["hello, world"]);
}

async fn an_execution_of_an_unknown_task_is_not_run(ctx: Ctx) {
    let runs = Runs::default();
    let fx = Fixture::new(&ctx, vec![runs.task(TASK)], 1).await;
    fx.add("unknown", "stray", seconds(-1), None).await;
    fx.fetch().run().await.unwrap();
    fx.settle().await;
    assert!(runs.ran().is_empty());
    assert!(!fx.row("unknown", "stray").await.unwrap().is_picked());
    assert_eq!(fx.listener.count(SchedulerEventType::UnresolvedTask), 1);
    assert_eq!(fx.listener.candidate_count(CandidateEventType::Executed), 0);
}

// ------------------------------------------------------------------------ no database needed

#[test]
fn the_fetch_default_asks_for_more_than_the_pool() {
    let config = PollingStrategyConfig::DEFAULT_FETCH;
    assert_eq!(config.polling_type(), PollingStrategyType::Fetch);
    assert_eq!((config.lower_limit(10), config.upper_limit(10)), (5, 30));
}

#[test]
fn the_lock_and_fetch_default_asks_for_exactly_the_pool() {
    let config = PollingStrategyConfig::DEFAULT_SELECT_FOR_UPDATE;
    assert_eq!(config.polling_type(), PollingStrategyType::LockAndFetch);
    assert_eq!((config.lower_limit(10), config.upper_limit(10)), (5, 10));
}

#[test]
fn the_limits_must_be_the_right_way_round() {
    for (lower, upper) in [(2.0, 1.5), (2.0, 2.0)] {
        let refused = PollingStrategyConfig::new(PollingStrategyType::Fetch, lower, upper);
        assert_eq!(
            refused.unwrap_err().to_string(),
            "lowerLimitFractionOfThreads should be lower than upperLimitFractionOfThreads"
        );
    }
}

#[test]
fn the_upper_limit_must_be_at_least_the_pool() {
    let refused = PollingStrategyConfig::new(PollingStrategyType::LockAndFetch, 0.2, 0.9);
    assert_eq!(
        refused.unwrap_err().to_string(),
        "upperLimit should be equals to number of threads or higher, i.e. fraction higher than 1"
    );
    let accepted = PollingStrategyConfig::new(PollingStrategyType::LockAndFetch, 0.2, 1.0);
    assert_eq!(accepted.unwrap().upper_limit_fraction_of_threads(), 1.0);
}

#[test]
fn describe() {
    assert_eq!(
        PollingStrategyConfig::DEFAULT_FETCH.describe(),
        "type=FETCH, lowerLimit=0.5, upperLimit=3.0"
    );
    let config = PollingStrategyConfig::new(PollingStrategyType::LockAndFetch, 0.25, 2.0).unwrap();
    assert_eq!(
        config.describe(),
        "type=LOCK_AND_FETCH, lowerLimit=0.25, upperLimit=2.0"
    );
    assert_eq!(config.lower_limit_fraction_of_threads(), 0.25);
}

#[test]
fn the_limits_are_whole_numbers_rounded_down() {
    let config = PollingStrategyConfig::new(PollingStrategyType::Fetch, 0.5, 1.5).unwrap();
    assert_eq!((config.lower_limit(3), config.upper_limit(3)), (1, 4));
    assert_eq!((config.lower_limit(1), config.upper_limit(1)), (0, 1));
}

/// Java's `Scheduler.TRIGGER_NEXT_BATCH_WHEN_AVAILABLE_THREADS_RATIO`, which only its test uses.
const TRIGGER_NEXT_BATCH_WHEN_AVAILABLE_THREADS_RATIO: f64 = 0.5;

fn new_batch(threads: usize, added: usize, likely_more_due_in_db: bool) -> DueExecutionsBatch {
    DueExecutionsBatch::new(10, added, likely_more_due_in_db, move |left| {
        left as f64 <= threads as f64 * TRIGGER_NEXT_BATCH_WHEN_AVAILABLE_THREADS_RATIO
    })
}

fn stale_batch(threads: usize, added: usize, likely_more_due_in_db: bool) -> DueExecutionsBatch {
    let batch = new_batch(threads, added, likely_more_due_in_db);
    batch.mark_batch_as_stale();
    batch
}

/// How many times the batch asked for more, after `handled` executions finished.
fn triggers_after(handled: usize, batch: &DueExecutionsBatch) -> usize {
    let triggered = AtomicUsize::new(0);
    for _ in 0..handled {
        batch.one_execution_done(|| {
            triggered.fetch_add(1, Ordering::SeqCst);
        });
    }
    triggered.load(Ordering::SeqCst)
}

#[test]
fn test_trigger_check_for_more_due() {
    // Java's DueExecutionsBatchTest.test_trigger_check_for_more_due: ten threads, twenty fetched
    assert_eq!(triggers_after(0, &new_batch(10, 20, true)), 0);
    assert_eq!(triggers_after(10, &new_batch(10, 20, true)), 0);
    assert_eq!(triggers_after(14, &new_batch(10, 20, true)), 0);
    assert_eq!(triggers_after(15, &new_batch(10, 20, true)), 1);
    assert_eq!(triggers_after(20, &new_batch(10, 20, true)), 1);
    // the fetch did not return as many as it asked for
    assert_eq!(triggers_after(20, &new_batch(10, 20, false)), 0);
    // stale: the scheduler has already fetched again
    assert_eq!(triggers_after(20, &stale_batch(10, 20, true)), 0);
}

#[test]
fn it_asks_for_more_once_few_enough_are_left_and_only_once() {
    let batch = new_batch(4, 6, true);
    assert_eq!(triggers_after(3, &batch), 0);
    assert_eq!(triggers_after(1, &batch), 1);
    assert_eq!(triggers_after(2, &batch), 0);
}

#[test]
fn a_batch_goes_stale_halfway_and_asks_for_nothing() {
    let batch = new_batch(4, 6, true);
    assert_eq!(triggers_after(3, &batch), 0);
    batch.mark_batch_as_stale();
    assert_eq!(triggers_after(3, &batch), 0);
}

#[test]
fn generations_are_comparable() {
    let batch = DueExecutionsBatch::new(7, 1, true, |_| true);
    assert!(batch.is_older_generation_than(8));
    assert!(!batch.is_older_generation_than(7));
    assert!(!batch.is_older_generation_than(6));
    assert_eq!(batch.generation_number(), 7);
    assert_eq!(
        format!("{batch:?}"),
        "DueExecutionsBatch(generation=7, left=1, stale=false)"
    );
}

#[test]
fn the_countdown_is_safe_from_several_threads() {
    // 1000 executions finish on 8 threads; the last 500 each find few enough left, but only one
    // asks. The ask is slow, so a second thread that checked before the first had finished
    // asking would ask too.
    let batch = Arc::new(DueExecutionsBatch::new(1, 1000, true, |left| left <= 500));
    let triggered = Arc::new(AtomicUsize::new(0));
    let threads: Vec<_> = (0..8)
        .map(|_| {
            let (batch, triggered) = (batch.clone(), triggered.clone());
            std::thread::spawn(move || {
                for _ in 0..125 {
                    batch.one_execution_done(|| {
                        triggered.fetch_add(1, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(20));
                    });
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    assert_eq!(triggered.load(Ordering::SeqCst), 1);
    assert_eq!(
        format!("{batch:?}"),
        "DueExecutionsBatch(generation=1, left=0, stale=false)"
    );
}

#[test]
fn the_polling_types_show_as_java_s_constants() {
    assert_eq!(
        PollingStrategyType::LockAndFetch.to_string(),
        "LOCK_AND_FETCH"
    );
    assert_eq!(PollingStrategyType::Fetch.to_string(), "FETCH");
}
