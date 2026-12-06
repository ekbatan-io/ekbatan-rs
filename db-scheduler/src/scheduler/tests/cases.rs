//! The scheduler's database cases, run by [`crate::db_tests`] on each database: a real table,
//! real tasks, real waits.
//!
//! ekbatan-py's test_scheduler.py and test_shutdown_exit.py; the Java tests that run a real
//! scheduler: two of SchedulerTest, the functional DeadExecutionTest, DetectStaleHeartbeatTest,
//! ExecutorPoolTest, ImmediateExecutionTest and PriorityExecutionTest, NoAutocommitTest, two of
//! CompatibilityTest and the cluster tests, and SchedulerClientTest's task that schedules
//! another (those that drive a manual scheduler come with it, in layer 12); then the port's own.

use std::collections::HashMap;
use std::fmt;

use serde_json::{Value, json};

use super::*;
use crate::db_tests::{Case, Ctx, cases, now};
use crate::jdbc::PooledDataSource;
use crate::stats::{CandidateStatsEvent, OpenTelemetryStatsRegistry};
use crate::task::handler::{
    CancelDeadExecution, OnCompleteRemove, OnCompleteReplace, OnCompleteReschedule, handler_fn,
    max_retries,
};
use crate::task::helper::PlainScheduleAndData;
use crate::task::schedule::Schedule;
use crate::task::{CompletionHandler, ExecutionResult, ScheduledTaskInstance, TaskInstance};
use crate::test_support::MetricReadings;

pub(crate) fn cases() -> Vec<(&'static str, Case)> {
    cases![
        a_scheduled_task_runs,
        its_row_is_gone_afterwards,
        the_data_reaches_the_task,
        a_failing_task_is_rescheduled_rather_than_lost,
        a_recurring_task_schedules_itself_at_startup,
        many_tasks_all_run,
        work_scheduled_for_now_does_not_wait_out_the_poll,
        without_immediate_execution_work_waits_for_the_poll_unless_triggered,
        an_abandoned_execution_is_revived,
        a_task_can_refuse_to_be_revived,
        unresolvable_rows_are_deleted_after_the_grace_period,
        but_not_before_the_grace_period_is_over,
        a_running_execution_is_kept_alive,
        currently_executing_is_visible,
        scheduler_should_track_duration,
        a_paused_scheduler_runs_nothing,
        each_execution_runs_exactly_once,
        lock_and_fetch_runs_work_where_the_database_supports_it,
        lock_and_fetch_is_refused_where_the_database_cannot,
        stopping_twice_is_harmless,
        stopping_ends_the_housekeeping_loops,
        starting_twice_is_harmless,
        the_state_reads_back,
        a_scheduler_is_also_a_client,
        a_listener_registered_on_a_built_scheduler_hears_it_run,
        a_hanging_task_does_not_block_stop_for_ever,
        a_blocking_task_left_running_is_named,
        stopping_mid_poll_does_not_wait_out_the_poll_interval,
        heartbeats_go_on_while_stop_waits_for_running_executions,
        a_valid_configuration_still_polls_at_its_interval,
        a_task_name_over_the_column_width_is_never_silently_truncated,
        unicode_survives_a_round_trip,
        task_data_that_cannot_be_read_fails_alone,
        a_long_running_execution_is_not_taken_over_while_it_lives,
        but_one_that_stopped_heartbeating_is,
        the_crate_s_own_pool_tells_the_builder_its_size,
        a_recurring_task_carries_state_to_its_next_run,
        a_task_whose_schedule_lives_in_its_own_row,
        a_task_gives_up_after_its_retry_limit,
        a_task_can_hand_off_to_another,
        sharing_an_exhausted_pool_loses_the_heartbeat,
        a_pool_of_its_own_prevents_it_entirely,
        synchronised_clocks_never_take_live_work,
        skew_beyond_the_dead_threshold_does,
        a_hanging_execution_does_not_keep_the_runtime_alive,
        should_unpick_unresolved_tasks_during_rolling_update,
        a_run_whose_completion_does_nothing_is_found_dead_and_revived,
        a_heartbeat_that_fails_leaves_the_execution_stale,
        test_execute_until_none_left_happy,
        test_execute_until_none_left_low_polling_limit,
        test_execute_until_none_left_high_volume,
        test_immediate_execution,
        test_immediate_execution_by_completion_handler,
        test_when_priority_is_enabled,
        test_when_priority_is_disabled,
        onstartup_should_always_commit,
        test_compatibility_fetch_and_lock_on_execute,
        test_compatibility_lock_and_fetch,
        test_concurrency_optimistic_locking,
        test_concurrency_select_for_update,
        test_concurrency_select_for_update_generic,
        test_concurrency_recurring,
        a_running_task_can_schedule_other_executions,
        start_tasks_that_fail_are_logged_and_the_rest_still_run,
        start_tasks_schedule_without_telling_the_listeners,
        a_dead_execution_handler_that_fails_is_tried_again_later,
        each_failed_heartbeat_is_reported_and_two_are_warned_of,
        failing_executions_can_be_listed,
        dropping_a_running_scheduler_stops_its_loops,
        the_scheduler_logs_its_steps,
        a_stats_registry_hears_what_the_scheduler_does,
        the_open_telemetry_registry_reports_each_task_s_runs,
    ]
}

const TASK: &str = "a-task";

// ------------------------------------------------------------------------------ the helpers

/// Writes down what the scheduler says: its events, each finished run whole, the dead
/// executions (Java's `TestableListener`).
#[derive(Default)]
struct Watch {
    events: Mutex<Vec<SchedulerEventType>>,
    completed: Mutex<Vec<ExecutionComplete>>,
    dead: Mutex<Vec<String>>,
}

impl Watch {
    fn count(&self, event_type: SchedulerEventType) -> usize {
        let events = self.events.lock().unwrap();
        events.iter().filter(|event| **event == event_type).count()
    }

    fn completed(&self) -> Vec<ExecutionComplete> {
        self.completed.lock().unwrap().clone()
    }

    fn dead(&self) -> Vec<String> {
        self.dead.lock().unwrap().clone()
    }

    /// Java's `assertNoFailures`: no run failed, nothing unexpected went wrong.
    fn assert_no_failures(&self) {
        let failed: Vec<String> = self
            .completed()
            .iter()
            .filter(|complete| complete.result() == ExecutionResult::Failed)
            .map(|complete| complete.execution().to_string())
            .collect();
        assert!(failed.is_empty(), "runs failed: {failed:?}");
        assert_eq!(self.count(SchedulerEventType::UnexpectedError), 0);
    }
}

impl SchedulerListener for Watch {
    fn on_execution_complete(&self, execution_complete: &ExecutionComplete) {
        self.completed
            .lock()
            .unwrap()
            .push(execution_complete.clone());
    }

    fn on_execution_dead(&self, execution: &Execution) {
        let instance = execution.task_instance.task_and_instance();
        self.dead.lock().unwrap().push(instance);
    }

    fn on_scheduler_event(&self, event_type: SchedulerEventType) {
        self.events.lock().unwrap().push(event_type);
    }
}

/// Counts the events the cluster cases check: Java's `TestTasks.SimpleStatsRegistry`.
#[derive(Default)]
struct SimpleStatsRegistry {
    unexpected_errors: AtomicUsize,
    failed_heartbeats: AtomicUsize,
    failed_multiple_heartbeats: AtomicUsize,
    dead_executions: AtomicUsize,
}

impl SimpleStatsRegistry {
    fn unexpected_errors(&self) -> usize {
        self.unexpected_errors.load(Ordering::SeqCst)
    }

    fn dead_executions(&self) -> usize {
        self.dead_executions.load(Ordering::SeqCst)
    }

    fn failed_multiple_heartbeats(&self) -> usize {
        self.failed_multiple_heartbeats.load(Ordering::SeqCst)
    }
}

impl StatsRegistry for SimpleStatsRegistry {
    fn register_scheduler_event(&self, event: SchedulerStatsEvent) {
        let counter = match event {
            SchedulerStatsEvent::UnexpectedError => &self.unexpected_errors,
            SchedulerStatsEvent::FailedHeartbeat => &self.failed_heartbeats,
            SchedulerStatsEvent::FailedMultipleHeartbeats => &self.failed_multiple_heartbeats,
            SchedulerStatsEvent::DeadExecution => &self.dead_executions,
            _ => return,
        };
        counter.fetch_add(1, Ordering::SeqCst);
    }
}

/// Writes down everything a stats registry is told (ekbatan-py's `CountingRegistry`).
#[derive(Default)]
struct CountingStats {
    events: Mutex<Vec<String>>,
    completions: Mutex<Vec<ExecutionComplete>>,
}

impl CountingStats {
    fn count(&self, what: &str) -> usize {
        let events = self.events.lock().unwrap();
        events.iter().filter(|event| *event == what).count()
    }

    fn completions(&self) -> Vec<ExecutionComplete> {
        self.completions.lock().unwrap().clone()
    }

    fn write(&self, what: String) {
        self.events.lock().unwrap().push(what);
    }
}

impl StatsRegistry for CountingStats {
    fn register_scheduler_event(&self, event: SchedulerStatsEvent) {
        self.write(format!("scheduler {event}"));
    }

    fn register_candidate_event(&self, event: CandidateStatsEvent) {
        self.write(format!("candidate {event}"));
    }

    fn register_execution_event(&self, event: ExecutionStatsEvent) {
        self.write(format!("execution {event}"));
    }

    fn register_single_completed_execution(&self, complete_event: &ExecutionComplete) {
        let completions = &self.completions;
        completions.lock().unwrap().push(complete_event.clone());
    }
}

/// Checks `condition` every 10 ms until it holds; fails after [`PATIENCE`].
async fn wait_until<F, Fut>(what: &str, condition: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    wait_until_within(what, PATIENCE, condition).await;
}

/// [`wait_until`], with a patience of its own.
async fn wait_until_within<F, Fut>(what: &str, patience: Duration, condition: F)
where
    F: Fn() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = std::time::Instant::now() + patience;
    while !condition().await {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} never happened within {patience:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A scheduler of `tasks` over the case's table: ekbatan-py's `builder` fixture. It polls fast,
/// as these cases are about what happens across a poll, runs two at once, says it is alive every
/// second, is named "test-scheduler", stops within 5 seconds, and logs a failed run at DEBUG
/// without its chain. It asks the database which it is, as a user's would.
fn builder(ctx: &Ctx, tasks: Vec<AnyTask>) -> SchedulerBuilder {
    Scheduler::create(ctx.data_source.clone(), tasks)
        .table_name(&ctx.table)
        .threads(2)
        .polling_interval(Duration::from_millis(50))
        .heartbeat_interval(Duration::from_secs(1))
        .scheduler_name(Fixed::new("test-scheduler"))
        .shutdown_max_wait(Duration::from_secs(5))
        .failure_logging(LogLevel::Debug, false)
}

/// A one-time task that gives `ran` each time it runs.
fn signalling(name: &str, ran: &Signal) -> AnyTask {
    let ran = ran.clone();
    AnyTask::of(Tasks::one_time(name).execute(move |_, _| {
        ran.give();
        async { TaskResult::Ok(()) }
    }))
}

/// A one-time task that writes down each instance it runs, then gives `ran`.
fn recording(name: &str, ran: &Signal, ids: &Arc<Mutex<Vec<String>>>) -> AnyTask {
    let (ran, ids) = (ran.clone(), ids.clone());
    AnyTask::of(Tasks::one_time(name).execute(move |instance, _| {
        ids.lock().unwrap().push(instance.id().to_owned());
        ran.give();
        async { TaskResult::Ok(()) }
    }))
}

/// A one-time task that gives `started`, then waits for `release` (up to [`PATIENCE`]).
fn gated(name: &str, started: &Signal, release: &Signal) -> AnyTask {
    let (started, release) = (started.clone(), release.clone());
    AnyTask::of(Tasks::one_time(name).execute(move |_, _| {
        started.give();
        let release = release.clone();
        async move {
            release.within(PATIENCE).await;
            TaskResult::Ok(())
        }
    }))
}

fn instance(id: &str) -> TaskInstance<()> {
    TaskInstance::new(TASK, id, ())
}

async fn schedule_now(scheduler: &Scheduler, id: &str) {
    let client = scheduler.client();
    let added = client
        .schedule_if_not_exists(&instance(id), Utc::now())
        .await;
    assert!(added.unwrap());
}

async fn row(scheduler: &Scheduler, task: &str, id: &str) -> Option<Execution> {
    let repository = scheduler.client().task_repository();
    repository.get_execution(task, id).await.unwrap()
}

/// Puts an execution of [`TASK`] in the table as one a scheduler picked an hour ago and then
/// died: picked, its last heartbeat an hour old.
async fn abandon(scheduler: &Scheduler, id: &str) {
    schedule_now(scheduler, id).await;
    let repository = scheduler.client().task_repository();
    let due = repository.get_due(Utc::now(), 10).await.unwrap();
    let execution = due
        .into_iter()
        .find(|due| due.task_instance.id() == id)
        .expect("it is due");
    let an_hour_ago = Utc::now() - TimeDelta::hours(1);
    let picked = repository.pick(&execution, an_hour_ago).await.unwrap();
    assert!(picked.is_some(), "picked by the scheduler that then died");
}

/// Java's `TestSchedules.now()`: the next run is now.
#[derive(Debug)]
struct Now;

impl fmt::Display for Now {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("now")
    }
}

impl Schedule for Now {
    fn next_execution_time(&self, _: &ExecutionComplete) -> Result<Instant, Error> {
        Ok(Utc::now())
    }

    fn is_deterministic(&self) -> bool {
        false
    }
}

/// NoAutocommitTest's `FutureSchedule`: first a minute from now, then a minute after each run.
#[derive(Debug)]
struct InAMinute;

impl fmt::Display for InAMinute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("in a minute")
    }
}

impl Schedule for InAMinute {
    fn next_execution_time(&self, _: &ExecutionComplete) -> Result<Instant, Error> {
        Ok(Utc::now() + TimeDelta::seconds(60))
    }

    fn initial_execution_time(&self, now: Instant) -> Result<Instant, Error> {
        Ok(now + TimeDelta::minutes(1))
    }

    fn is_deterministic(&self) -> bool {
        false
    }
}

// --------------------------------------------------------------------- running work

async fn a_scheduled_task_runs(ctx: Ctx) {
    let ran = Signal::new();
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(ran.wait_for(1).await, "the task should have run");
    scheduler.stop().await;
}

async fn its_row_is_gone_afterwards(ctx: Ctx) {
    // A one-time task is done when it is done, and the row is what would run it again.
    let ran = Signal::new();
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(ran.wait_for(1).await);
    wait_until("the row being removed", || async {
        row(&scheduler, TASK, "an-id").await.is_none()
    })
    .await;
    scheduler.stop().await;
}

async fn the_data_reaches_the_task(ctx: Ctx) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let done = Signal::new();
    let task = {
        let (seen, done) = (seen.clone(), done.clone());
        Tasks::one_time_with_data::<Value>(TASK).execute(move |instance, _| {
            seen.lock().unwrap().push(instance.data().clone());
            done.give();
            async { TaskResult::Ok(()) }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let data = json!({"customer": 42});
    let instance = TaskInstance::new(TASK, "an-id", data.clone());
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&instance, Utc::now())
        .await
        .unwrap();
    assert!(done.wait_for(1).await);
    scheduler.stop().await;
    assert_eq!(*seen.lock().unwrap(), [data]);
}

async fn a_failing_task_is_rescheduled_rather_than_lost(ctx: Ctx) {
    // a one-time task's failure handler retries in five minutes unless told otherwise (Java's)
    let attempted = Signal::new();
    let task = {
        let attempted = attempted.clone();
        Tasks::one_time(TASK).execute(move |_, _| {
            attempted.give();
            async { TaskResult::Err("boom".into()) }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .build()
        .await
        .unwrap();
    let before = Utc::now();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(attempted.wait_for(1).await);
    wait_until("the row being rescheduled rather than removed", || async {
        row(&scheduler, TASK, "an-id")
            .await
            .is_some_and(|row| !row.picked)
    })
    .await;
    scheduler.stop().await;
    let found = row(&scheduler, TASK, "an-id").await.unwrap();
    assert_eq!(found.consecutive_failures, 1);
    assert!(
        found.execution_time > before + TimeDelta::minutes(4),
        "{}",
        found.execution_time
    );
}

async fn a_recurring_task_schedules_itself_at_startup(ctx: Ctx) {
    // which is what makes it safe to deploy the same code to twenty machines
    let ran = Signal::new();
    let task = {
        let ran = ran.clone();
        Tasks::recurring(TASK, FixedDelay::of_hours(1).unwrap()).execute(move |_, _| {
            ran.give();
            async { TaskResult::Ok(()) }
        })
    };
    let scheduler = builder(&ctx, Vec::new())
        .start_task(task)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    assert!(ran.wait_for(1).await);
    wait_until("the recurring row being rescheduled", || async {
        row(&scheduler, TASK, "recurring")
            .await
            .is_some_and(|row| !row.picked)
    })
    .await;
    scheduler.stop().await;
    let found = scheduler.client().get_scheduled_executions().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].task_instance().id(), "recurring");
}

async fn many_tasks_all_run(ctx: Ctx) {
    let done = Signal::new();
    let scheduler = builder(&ctx, vec![signalling(TASK, &done)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let instances: Vec<_> = (0..20).map(|n| instance(&n.to_string())).collect();
    let client = scheduler.client();
    client.schedule_batch(&instances, Utc::now()).await.unwrap();
    assert!(done.wait_for(20).await, "every one of them should have run");
    scheduler.stop().await;
}

async fn work_scheduled_for_now_does_not_wait_out_the_poll(ctx: Ctx) {
    // "at once" against "up to ten seconds", for a request that schedules work and expects it
    // to start
    let ran = Signal::new();
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .polling_interval(Duration::from_secs(30))
        .enable_immediate_execution()
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(
        ran.wait_for(1).await,
        "should not have waited 30s for the next poll"
    );
    scheduler.stop().await;
}

async fn without_immediate_execution_work_waits_for_the_poll_unless_triggered(ctx: Ctx) {
    let ran = Signal::new();
    let watch = Arc::new(Watch::default());
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .polling_interval(Duration::from_secs(30))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    wait_until("the first poll", || async {
        watch.count(SchedulerEventType::RanExecuteDue) >= 1
    })
    .await;
    schedule_now(&scheduler, "an-id").await;
    assert!(
        !ran.within(Duration::from_millis(500)).await,
        "it ran before the next poll"
    );
    scheduler.trigger_check_for_due_executions();
    assert!(ran.wait_for(1).await, "the trigger did not bring the poll");
    scheduler.stop().await;
}

// -------------------------------------------------------------------- dead executions

async fn an_abandoned_execution_is_revived(ctx: Ctx) {
    // The scheduler that picked it died: nothing would ever finish that row, and without this it
    // would stay picked for ever.
    let ran = Signal::new();
    let watch = Arc::new(Watch::default());
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .heartbeat_interval(Duration::from_millis(100))
        .missed_heartbeats_limit(4)
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    abandon(&scheduler, "an-id").await;
    scheduler.start().await;
    assert!(
        ran.wait_for(1).await,
        "another instance should have taken it over"
    );
    scheduler.stop().await;
    assert_eq!(watch.dead(), ["a-task_an-id"], "and reported it as dead");
    assert_eq!(watch.count(SchedulerEventType::DeadExecution), 1);
}

async fn a_task_can_refuse_to_be_revived(ctx: Ctx) {
    // For work that must not run twice, a payment say, CancelDeadExecution drops the row.
    let ran = Signal::new();
    let task = {
        let ran = ran.clone();
        Tasks::one_time(TASK)
            .on_dead_execution(CancelDeadExecution)
            .execute(move |_, _| {
                ran.give();
                async { TaskResult::Ok(()) }
            })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .heartbeat_interval(Duration::from_millis(100))
        .missed_heartbeats_limit(4)
        .build()
        .await
        .unwrap();
    abandon(&scheduler, "an-id").await;
    scheduler.start().await;
    wait_until("the row being cancelled rather than run again", || async {
        row(&scheduler, TASK, "an-id").await.is_none()
    })
    .await;
    scheduler.stop().await;
    assert!(!ran.within(Duration::ZERO).await, "it ran");
}

/// Puts a row of a task the scheduler does not know in the table, scheduled for now, and lets a
/// poll find it: from the row's time on, its name counts as unresolved (Java's).
async fn an_unknown_task_s_row(scheduler: &Scheduler) {
    let client = scheduler.client();
    let gone = TaskInstance::new("gone-task", "an-id", ());
    client
        .schedule_if_not_exists(&gone, Utc::now())
        .await
        .unwrap();
    let repository = client.task_repository();
    repository.get_due(Utc::now(), 10).await.unwrap(); // notices the unknown name
}

async fn unresolvable_rows_are_deleted_after_the_grace_period(ctx: Ctx) {
    // Fourteen days unless told otherwise: a name unknown during a deploy comes back, one unknown
    // for a fortnight is code that is gone, and its rows will never run.
    let (logs, _guard) = Logs::capture();
    let scheduler = builder(&ctx, vec![signalling(TASK, &Signal::new())])
        .delete_unresolved_after(Duration::ZERO)
        .build()
        .await
        .unwrap();
    an_unknown_task_s_row(&scheduler).await;
    let repository = scheduler.client().task_repository();
    tokio::time::sleep(Duration::from_millis(5)).await; // unknown for more than zero
    scheduler.detect_dead_executions().await.unwrap();
    assert!(
        repository
            .get_execution("gone-task", "an-id")
            .await
            .unwrap()
            .is_none()
    );
    scheduler.detect_dead_executions().await.unwrap(); // and forgotten
    let text = logs.text();
    let deleting = "Deleting all executions for task with name 'gone-task'. They have been \
                    unresolved for more than PT0S";
    assert_eq!(text.matches(deleting).count(), 1, "{text}");
    assert!(text.contains("Removed 1 executions"), "{text}");
}

async fn but_not_before_the_grace_period_is_over(ctx: Ctx) {
    // counted from the row's time, as Java counts it
    let (logs, _guard) = Logs::capture();
    let scheduler = builder(&ctx, vec![signalling(TASK, &Signal::new())])
        .delete_unresolved_after(Duration::from_secs(3600))
        .build()
        .await
        .unwrap();
    an_unknown_task_s_row(&scheduler).await;
    scheduler.detect_dead_executions().await.unwrap();
    let repository = scheduler.client().task_repository();
    let row = repository
        .get_execution("gone-task", "an-id")
        .await
        .unwrap();
    assert!(row.is_some(), "deleted within its grace period");
    assert!(
        !logs.text().contains("Deleting all executions"),
        "{}",
        logs.text()
    );
}

// ------------------------------------------------------------------------- heartbeats

async fn a_running_execution_is_kept_alive(ctx: Ctx) {
    // Otherwise a task that runs longer than the dead threshold would be taken over while it
    // still works, and run twice.
    let (started, release) = (Signal::new(), Signal::new());
    let scheduler = builder(&ctx, vec![gated(TASK, &started, &release)])
        .heartbeat_interval(Duration::from_millis(100))
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(started.wait_for(1).await);
    let first = row(&scheduler, TASK, "an-id").await.unwrap();
    let first = first.last_heartbeat.unwrap();
    wait_until("the heartbeat moving", || async {
        let beat = row(&scheduler, TASK, "an-id").await;
        beat.and_then(|row| row.last_heartbeat)
            .is_some_and(|beat| beat > first)
    })
    .await;
    release.give();
    scheduler.stop().await;
}

async fn currently_executing_is_visible(ctx: Ctx) {
    let (started, release) = (Signal::new(), Signal::new());
    let scheduler = builder(&ctx, vec![gated(TASK, &started, &release)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(started.wait_for(1).await);
    let running = scheduler.currently_executing();
    assert_eq!(running.len(), 1);
    assert_eq!(running[0].task_instance().id(), "an-id");
    assert!(running[0].duration() < PATIENCE);
    assert!(
        scheduler
            .currently_executing_with_stale_heartbeat()
            .is_empty()
    );
    release.give();
    scheduler.stop().await;
}

async fn scheduler_should_track_duration(ctx: Ctx) {
    // Java's SchedulerTest: scheduled before the start, two threads, a poll every 100 ms
    let (started, release) = (Signal::new(), Signal::new());
    let scheduler = Scheduler::create(
        ctx.data_source.clone(),
        vec![gated("OneTime", &started, &release)],
    )
    .table_name(&ctx.table)
    .threads(2)
    .polling_interval(Duration::from_millis(100))
    .scheduler_name(Fixed::new("test"))
    .build()
    .await
    .unwrap();
    let one = TaskInstance::new("OneTime", "1", ());
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&one, Utc::now())
        .await
        .unwrap();
    scheduler.start().await;
    assert!(started.wait_for(1).await);
    assert_eq!(scheduler.currently_executing().len(), 1);
    release.give();
    scheduler.stop().await;
}

// ---------------------------------------------------------------- pause, two schedulers

async fn a_paused_scheduler_runs_nothing(ctx: Ctx) {
    let ran = Signal::new();
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    scheduler.pause();
    schedule_now(&scheduler, "an-id").await;
    assert!(
        !ran.within(Duration::from_millis(500)).await,
        "nothing should run while paused"
    );
    scheduler.resume();
    assert!(ran.wait_for(1).await, "and it should run once resumed");
    scheduler.stop().await;
}

async fn each_execution_runs_exactly_once(ctx: Ctx) {
    // The point of the whole library: two instances over one table, and no row runs twice.
    let ids = Arc::new(Mutex::new(Vec::new()));
    let done = Signal::new();
    let a_scheduler = |name: &'static str| {
        Scheduler::create(ctx.data_source.clone(), vec![recording(TASK, &done, &ids)])
            .table_name(&ctx.table)
            .threads(4)
            .polling_interval(Duration::from_millis(20))
            .heartbeat_interval(Duration::from_secs(5))
            .scheduler_name(Fixed::new(name))
            .shutdown_max_wait(Duration::from_secs(5))
            .build()
    };
    let one = a_scheduler("one").await.unwrap();
    let two = a_scheduler("two").await.unwrap();
    let instances: Vec<_> = (0..30).map(|n| instance(&n.to_string())).collect();
    let client = one.client();
    client.schedule_batch(&instances, Utc::now()).await.unwrap();
    one.start().await;
    two.start().await;
    assert!(done.wait_for(30).await, "every row should have run");
    // a duplicate's chance to show up before asserting there is none
    tokio::time::sleep(Duration::from_millis(500)).await;
    one.stop().await;
    two.stop().await;
    let mut ran = ids.lock().unwrap().clone();
    ran.sort();
    let mut expected: Vec<String> = (0..30).map(|n| n.to_string()).collect();
    expected.sort();
    assert_eq!(ran, expected, "an execution ran twice, or not at all");
}

async fn lock_and_fetch_runs_work_where_the_database_supports_it(ctx: Ctx) {
    if !ctx.supports_lock_and_fetch() {
        return;
    }
    let ran = Signal::new();
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .poll_using_lock_and_fetch(0.5, 1.0)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(ran.wait_for(1).await);
    scheduler.stop().await;
}

async fn lock_and_fetch_is_refused_where_the_database_cannot(ctx: Ctx) {
    // refused, not emulated: an emulation would be a claim that does not hold
    if ctx.supports_lock_and_fetch() {
        return;
    }
    let builder =
        builder(&ctx, vec![signalling(TASK, &Signal::new())]).poll_using_lock_and_fetch(0.5, 1.0);
    let error = builder.build().await.unwrap_err();
    let message = error.to_string().to_lowercase();
    assert!(
        message.contains("lock-and-fetch") || message.contains("skip locked"),
        "{error}"
    );
}

// ----------------------------------------------------------------------------- lifecycle

async fn stopping_twice_is_harmless(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let scheduler = builder(&ctx, Vec::new()).build().await.unwrap();
    scheduler.start().await;
    scheduler.stop().await;
    scheduler.stop().await;
    assert!(
        logs.text()
            .contains("Multiple calls to 'stop()'. Scheduler is already stopping.")
    );
}

async fn stopping_ends_the_housekeeping_loops(ctx: Ctx) {
    // the dead-execution check says when it ran, every 2 heartbeats: 200 ms here
    let watch = Arc::new(Watch::default());
    let scheduler = builder(&ctx, Vec::new())
        .heartbeat_interval(Duration::from_millis(100))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    wait_until("two dead-execution checks", || async {
        watch.count(SchedulerEventType::RanDetectDead) >= 2
    })
    .await;
    scheduler.stop().await;
    let checks = watch.count(SchedulerEventType::RanDetectDead);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        watch.count(SchedulerEventType::RanDetectDead),
        checks,
        "it checks on after the stop"
    );
}

async fn starting_twice_is_harmless(ctx: Ctx) {
    // Java would start its loops a second time
    let (logs, _guard) = Logs::capture();
    let watch = Arc::new(Watch::default());
    let scheduler = builder(&ctx, Vec::new())
        .polling_interval(Duration::from_secs(30))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    scheduler.start().await;
    wait_until("the first poll", || async {
        watch.count(SchedulerEventType::RanExecuteDue) >= 1
    })
    .await;
    tokio::time::sleep(Duration::from_millis(200)).await;
    assert_eq!(
        watch.count(SchedulerEventType::RanExecuteDue),
        1,
        "two loops"
    );
    scheduler.stop().await;
    assert!(
        logs.text()
            .contains("Multiple calls to 'start()', or one after 'stop()'. Ignored.")
    );
}

async fn the_state_reads_back(ctx: Ctx) {
    let scheduler = builder(&ctx, Vec::new()).build().await.unwrap();
    let state = scheduler.scheduler_state();
    assert!(!state.is_started());
    scheduler.start().await;
    assert!(scheduler.scheduler_state().is_started());
    assert!(!scheduler.scheduler_state().is_shutting_down());
    scheduler.pause();
    assert!(scheduler.scheduler_state().is_paused());
    scheduler.resume();
    assert!(!scheduler.scheduler_state().is_paused());
    scheduler.stop().await;
    assert!(scheduler.scheduler_state().is_shutting_down());
}

async fn a_scheduler_is_also_a_client(ctx: Ctx) {
    // so a worker can schedule follow-up work without a second object, and the scheduler's
    // listeners hear of what it schedules
    let listener = Arc::new(RecordingListener::default());
    let scheduler = builder(&ctx, vec![signalling(TASK, &Signal::new())])
        .add_scheduler_listener(listener.clone())
        .build()
        .await
        .unwrap();
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&instance("an-id"), now())
        .await
        .unwrap();
    let found = client.get_scheduled_execution(&instance("an-id")).await;
    assert!(found.unwrap().is_some());
    assert_eq!(
        *listener.scheduled.lock().unwrap(),
        [(TASK.to_owned(), "an-id".to_owned(), now())]
    );
}

async fn a_listener_registered_on_a_built_scheduler_hears_it_run(ctx: Ctx) {
    // Java's registerSchedulerListener: the client, the poll and the executor all hear it
    let ran = Signal::new();
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .build()
        .await
        .unwrap();
    let watch = Arc::new(Watch::default());
    let recording = Arc::new(RecordingListener::default());
    scheduler.register_scheduler_listener(watch.clone());
    scheduler.register_scheduler_listener(recording.clone());
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(ran.wait_for(1).await);
    wait_until("the run's completion", || async {
        !watch.completed().is_empty()
    })
    .await;
    scheduler.stop().await;
    assert_eq!(
        recording.scheduled.lock().unwrap().len(),
        1,
        "the client's scheduling"
    );
    assert!(
        watch.count(SchedulerEventType::RanExecuteDue) >= 1,
        "the poll"
    );
    assert_eq!(
        watch.completed()[0].result(),
        ExecutionResult::Ok,
        "the executor"
    );
}

// --------------------------------------------------------------- stopping is bounded

async fn a_hanging_task_does_not_block_stop_for_ever(ctx: Ctx) {
    // Rust cancels a hanging async body at its `.await`, as Java interrupts its thread
    let (logs, _guard) = Logs::capture();
    let started = Signal::new();
    let task = {
        let started = started.clone();
        Tasks::one_time(TASK).execute(move |_, _| {
            started.give();
            async {
                std::future::pending::<()>().await;
                TaskResult::Ok(())
            }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .threads(1)
        .shutdown_max_wait(Duration::from_secs(1))
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(started.wait_for(1).await);
    let stopped = tokio::time::timeout(PATIENCE, scheduler.stop()).await;
    assert!(stopped.is_ok(), "stop() ignored its own shutdown_max_wait");
    let text = logs.text();
    assert!(
        text.contains("Interrupting executor service threads for shutdown."),
        "{text}"
    );
    assert!(text.contains("Scheduler stopped."), "{text}");
    // no run finished the row: it stays picked, for the dead-execution check to revive
    assert!(row(&scheduler, TASK, "an-id").await.unwrap().picked);
}

async fn a_blocking_task_left_running_is_named(ctx: Ctx) {
    // ekbatan-py's test_and_names_what_did_not_finish: a blocking body cannot be cancelled, so
    // the stop leaves it running and says which execution it belongs to
    let (logs, _guard) = Logs::capture();
    let started = Signal::new();
    let (release, released) = std::sync::mpsc::channel::<()>();
    let released = Arc::new(Mutex::new(released));
    let task = {
        let started = started.clone();
        Tasks::one_time(TASK).execute_blocking(move |_, _| {
            started.give();
            let _ = released.lock().unwrap().recv_timeout(PATIENCE);
            Ok(())
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .threads(1)
        .shutdown_max_wait(Duration::from_secs(1))
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(started.wait_for(1).await);
    let stopped = tokio::time::timeout(PATIENCE, scheduler.stop()).await;
    drop(release); // lets the blocking thread end
    assert!(stopped.is_ok(), "stop() ignored its own shutdown_max_wait");
    let text = logs.text();
    assert!(
        text.contains("Execution cancelled, but it left its blocking task body running"),
        "{text}"
    );
    assert!(text.contains("task=a-task, id=an-id"), "{text}");
}

async fn stopping_mid_poll_does_not_wait_out_the_poll_interval(ctx: Ctx) {
    // A wake-up that comes while the loop works rather than sleeps has nobody to wake; without
    // the skip it is lost, and the loop sleeps the whole interval.
    let running = Signal::new();
    let task = {
        let running = running.clone();
        Tasks::one_time(TASK).execute(move |_, _| {
            running.give();
            async {
                tokio::time::sleep(Duration::from_millis(300)).await;
                TaskResult::Ok(())
            }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .polling_interval(Duration::from_secs(30))
        .enable_immediate_execution()
        .shutdown_max_wait(Duration::from_secs(5))
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(running.wait_for(1).await);
    let began = std::time::Instant::now();
    scheduler.stop().await;
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "stop() waited out the 30s poll interval"
    );
}

async fn heartbeats_go_on_while_stop_waits_for_running_executions(ctx: Ctx) {
    // Java stops the heartbeats last: a row whose execution the stop waits for stays alive
    let started = Signal::new();
    let task = {
        let started = started.clone();
        Tasks::one_time(TASK).execute(move |_, _| {
            started.give();
            async {
                tokio::time::sleep(Duration::from_millis(1500)).await;
                TaskResult::Ok(())
            }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .heartbeat_interval(Duration::from_millis(100))
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "an-id").await;
    assert!(started.wait_for(1).await);
    let first = row(&scheduler, TASK, "an-id").await.unwrap();
    let first = first.last_heartbeat.unwrap();
    let later = async {
        tokio::time::sleep(Duration::from_millis(600)).await;
        let found = row(&scheduler, TASK, "an-id").await;
        found.and_then(|row| row.last_heartbeat)
    };
    let ((), later) = tokio::join!(scheduler.stop(), later);
    assert!(
        later.is_some_and(|later| later > first),
        "the heartbeats stopped before the execution did"
    );
}

async fn a_valid_configuration_still_polls_at_its_interval(ctx: Ctx) {
    // the checks must not have broken the polling
    let ran = Signal::new();
    let watch = Arc::new(Watch::default());
    let scheduler = builder(&ctx, vec![signalling(TASK, &ran)])
        .polling_interval(Duration::from_millis(50))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    wait_until("the first poll", || async {
        watch.count(SchedulerEventType::RanExecuteDue) >= 1
    })
    .await;
    schedule_now(&scheduler, "an-id").await; // only a later poll brings it
    assert!(ran.within(Duration::from_secs(2)).await);
    scheduler.stop().await;
}

// ------------------------------------------------------------------------ data integrity

async fn a_task_name_over_the_column_width_is_never_silently_truncated(ctx: Ctx) {
    // Refused or kept whole, never cut short: a cut name would let two tasks share a key.
    let too_long = "n".repeat(101);
    let scheduler = builder(&ctx, vec![signalling(&too_long, &Signal::new())])
        .build()
        .await
        .unwrap();
    let client = scheduler.client();
    let instance = TaskInstance::new(too_long.as_str(), "an-id", ());
    if client
        .schedule_if_not_exists(&instance, now())
        .await
        .is_ok()
    {
        let repository = client.task_repository();
        let found = repository.get_execution(&too_long, "an-id").await.unwrap();
        let found = found.expect("written but not readable back");
        assert_eq!(
            found.task_instance.task_name(),
            too_long,
            "the name was cut"
        );
    } // else refused outright, which is the safe answer
}

async fn unicode_survives_a_round_trip(ctx: Ctx) {
    let name = "unicode-\u{4efb}\u{52a1}-\u{0437}\u{0430}\u{0434}\u{0430}\u{0447}\u{0430}";
    let data = json!({"\u{e9}": "\u{fc}\u{f1}\u{ee}"});
    let task =
        Tasks::one_time_with_data::<Value>(name).execute(|_, _| async { TaskResult::Ok(()) });
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .build()
        .await
        .unwrap();
    let client = scheduler.client();
    let written = TaskInstance::new(name, "an-id", data.clone());
    client
        .schedule_if_not_exists(&written, now())
        .await
        .unwrap();
    let found = client.get_scheduled_execution(&written).await.unwrap();
    let found = found.expect("written");
    assert_eq!(found.task_instance().task_name(), name);
    assert_eq!(found.data::<Value>().unwrap(), data);
}

async fn task_data_that_cannot_be_read_fails_alone(ctx: Ctx) {
    // ekbatan-py's test_task_data_that_cannot_be_deserialized_does_not_break_the_poll. The poll
    // reads bytes, not data, so the row reaches the executor; its run fails reading the data and
    // is retried later, and the other runs.
    let ran = Arc::new(Mutex::new(Vec::new()));
    let done = Signal::new();
    let task = {
        let (ran, done) = (ran.clone(), done.clone());
        Tasks::one_time_with_data::<Value>(TASK).execute(move |instance, _| {
            ran.lock().unwrap().push(instance.id().to_owned());
            done.give();
            async { TaskResult::Ok(()) }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .build()
        .await
        .unwrap();
    let client = scheduler.client();
    let healthy = TaskInstance::new(TASK, "healthy", json!({"ok": true}));
    client
        .schedule_if_not_exists(&healthy, Utc::now())
        .await
        .unwrap();
    let corrupt = TaskInstance::new(TASK, "corrupt", Some(b"\xff\xfe not json".to_vec()));
    let corrupt = ScheduledTaskInstance::new(corrupt, Utc::now());
    let repository = client.task_repository();
    assert!(repository.create_if_not_exists(corrupt).await.unwrap());
    scheduler.start().await;
    assert!(done.wait_for(1).await);
    wait_until(
        "the corrupt row failing, and waiting to be tried again",
        || async {
            row(&scheduler, TASK, "corrupt")
                .await
                .is_some_and(|row| row.consecutive_failures == 1 && !row.picked)
        },
    )
    .await;
    scheduler.stop().await;
    assert_eq!(*ran.lock().unwrap(), ["healthy"]);
}

// --------------------------------------------------- a live execution is never stolen

async fn a_long_running_execution_is_not_taken_over_while_it_lives(ctx: Ctx) {
    // The worst this library could do is run one job twice at once, and only the heartbeat
    // stands between the two. A task runs five times the dead threshold (300 ms x 4) while a
    // second scheduler hunts for dead executions the whole time.
    let runs = Arc::new(Mutex::new(Vec::new()));
    let (started, release) = (Signal::new(), Signal::new());
    let task_runs = Duration::from_secs(6);
    let a_scheduler = |name: &'static str| {
        let task = {
            let (runs, started, release) = (runs.clone(), started.clone(), release.clone());
            Tasks::one_time("slow").execute(move |instance, _| {
                runs.lock().unwrap().push(instance.id().to_owned());
                started.give();
                let release = release.clone();
                async move {
                    release.within(task_runs).await;
                    TaskResult::Ok(())
                }
            })
        };
        Scheduler::create(ctx.data_source.clone(), vec![AnyTask::of(task)])
            .table_name(&ctx.table)
            .threads(2)
            .polling_interval(Duration::from_millis(30))
            .heartbeat_interval(Duration::from_millis(300))
            .missed_heartbeats_limit(4)
            .scheduler_name(Fixed::new(name))
            .shutdown_max_wait(Duration::from_secs(3))
            .build()
    };
    let one = a_scheduler("one").await.unwrap();
    let two = a_scheduler("two").await.unwrap();
    let slow = TaskInstance::new("slow", "the-one", ());
    let client = one.client();
    client
        .schedule_if_not_exists(&slow, Utc::now())
        .await
        .unwrap();
    one.start().await;
    two.start().await;
    assert!(started.wait_for(1).await, "it never started");
    tokio::time::sleep(task_runs).await; // long past the dead threshold, both hunting
    release.give();
    tokio::time::sleep(Duration::from_millis(500)).await;
    one.stop().await;
    two.stop().await;
    assert_eq!(
        *runs.lock().unwrap(),
        ["the-one"],
        "a live execution was taken over and run again"
    );
}

async fn but_one_that_stopped_heartbeating_is(ctx: Ctx) {
    // the other half of the guarantee, or the heartbeat would only be a way to recover nothing
    let ran = Signal::new();
    let scheduler = Scheduler::create(ctx.data_source.clone(), vec![signalling(TASK, &ran)])
        .table_name(&ctx.table)
        .threads(1)
        .polling_interval(Duration::from_millis(30))
        .heartbeat_interval(Duration::from_millis(100))
        .missed_heartbeats_limit(4)
        .scheduler_name(Fixed::new("survivor"))
        .shutdown_max_wait(Duration::from_secs(3))
        .build()
        .await
        .unwrap();
    abandon(&scheduler, "abandoned").await;
    scheduler.start().await;
    assert!(
        ran.wait_for(1).await,
        "an abandoned execution was never revived"
    );
    scheduler.stop().await;
}

// ---------------------------------------------------------------- the connection pool

async fn the_crate_s_own_pool_tells_the_builder_its_size(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let pool = Arc::new(PooledDataSource::connect(&ctx.url, 3).await.unwrap());
    assert_eq!(pool.max_connections(), Some(3));
    Scheduler::create(pool, Vec::new())
        .table_name(&ctx.table)
        .threads(3)
        .build()
        .await
        .unwrap();
    let text = logs.text();
    assert!(text.contains("heartbeat cannot write"), "{text}");
    assert!(text.contains("at least 6 connections"), "{text}");
}

/// ekbatan-py's TestGivingTheSchedulerItsOwnConnections: three tasks each hold one of the
/// application's three connections, on a worker scheduler that shares that pool or has one of
/// its own, while a hunter with its own pool looks for dead executions. Returns how many
/// executions ran more than once, and the runs, for a failure's message.
async fn takeovers(ctx: &Ctx, share: bool) -> (usize, String) {
    const WORKERS: u32 = 3;
    let takeover_limit = Duration::from_secs(20);
    let runs: Arc<Mutex<HashMap<String, usize>>> = Arc::default();
    let started = Signal::new();
    let (release, released) = watch::channel(false);
    let app_pool = Arc::new(PooledDataSource::connect(&ctx.url, WORKERS).await.unwrap());
    let worker_pool: Arc<dyn DataSource> = if share {
        app_pool.clone()
    } else {
        Arc::new(
            PooledDataSource::connect(&ctx.url, WORKERS + 3)
                .await
                .unwrap(),
        )
    };
    let hunter_pool = Arc::new(PooledDataSource::connect(&ctx.url, 10).await.unwrap());
    let hog = || {
        let (runs, started, released) = (runs.clone(), started.clone(), released.clone());
        let app_pool = app_pool.clone();
        AnyTask::of(Tasks::one_time("hog").execute(move |instance, _| {
            *runs
                .lock()
                .unwrap()
                .entry(instance.id().to_owned())
                .or_default() += 1;
            let (app_pool, started, mut released) =
                (app_pool.clone(), started.clone(), released.clone());
            async move {
                // a task doing work of its own, holding a connection
                let _held = app_pool.connection().await;
                started.give();
                let release = released.wait_for(|released| *released);
                let _ = tokio::time::timeout(takeover_limit + PATIENCE, release).await;
                TaskResult::Ok(())
            }
        }))
    };
    let a_scheduler = |data_source: Arc<dyn DataSource>, name: &'static str| {
        Scheduler::create(data_source, vec![hog()])
            .table_name(&ctx.table)
            .threads(WORKERS as usize)
            .polling_interval(Duration::from_millis(50))
            .heartbeat_interval(Duration::from_millis(200))
            .missed_heartbeats_limit(4)
            .scheduler_name(Fixed::new(name))
            .shutdown_max_wait(Duration::from_secs(3))
            .build()
    };
    let worker = a_scheduler(worker_pool, "worker").await.unwrap();
    let hunter = a_scheduler(hunter_pool.clone(), "hunter").await.unwrap();
    let hogs: Vec<_> = (0..WORKERS)
        .map(|n| TaskInstance::new("hog", n.to_string(), ()))
        .collect();
    let client = hunter.client(); // the app's pool may be drained by now
    client.schedule_batch(&hogs, Utc::now()).await.unwrap();
    worker.start().await;
    assert!(
        started.wait_for(WORKERS).await,
        "the workers never all started"
    );
    // Only now: started beside the worker, the hunter could pick one itself, and an execution
    // the hunter runs heartbeats through the hunter's own pool, never dead.
    hunter.start().await;
    // Far past the 800 ms dead threshold. Sharing, this ends once every execution has been
    // taken over; on its own pool nothing is, and the whole 3 seconds is the proof.
    let deadline = std::time::Instant::now()
        + if share {
            takeover_limit
        } else {
            Duration::from_secs(3)
        };
    let taken_over = |runs: &HashMap<String, usize>| runs.values().filter(|n| **n > 1).count();
    while std::time::Instant::now() < deadline {
        if share && taken_over(&runs.lock().unwrap()) == WORKERS as usize {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    release.send_replace(true);
    tokio::time::sleep(Duration::from_millis(500)).await;
    worker.stop().await;
    hunter.stop().await;
    let runs = runs.lock().unwrap();
    (taken_over(&runs), format!("runs: {runs:?}"))
}

async fn sharing_an_exhausted_pool_loses_the_heartbeat(ctx: Ctx) {
    // Stated as a test so the hazard cannot quietly stop being true: the heartbeat needs a
    // connection to say an execution is alive, and without one another instance takes it over.
    let (taken_over, state) = takeovers(&ctx, true).await;
    assert_eq!(taken_over, 3, "{state}");
}

async fn a_pool_of_its_own_prevents_it_entirely(ctx: Ctx) {
    let (taken_over, state) = takeovers(&ctx, false).await;
    assert_eq!(taken_over, 0, "{state}");
}

/// A clock running `skew` ahead of the system's.
#[derive(Debug)]
struct SkewedClock(TimeDelta);

impl Clock for SkewedClock {
    fn now(&self) -> Instant {
        Utc::now() + self.0
    }
}

/// ekbatan-py's TestClockSkewBetweenInstances: a dead-execution check compares a heartbeat
/// written with another instance's clock against its own, so the clocks must agree within the
/// dead threshold (200 ms x 4 here). How many times one execution ran, with the hunter's clock
/// `skew` ahead.
async fn runs_with_the_hunter_skewed_by(ctx: &Ctx, skew: TimeDelta) -> usize {
    let runs = Arc::new(Mutex::new(Vec::new()));
    let (started, release) = (Signal::new(), Signal::new());
    let a_scheduler = |name: &'static str, clock: Arc<dyn Clock>| {
        let task = {
            let (runs, started, release) = (runs.clone(), started.clone(), release.clone());
            Tasks::one_time("t").execute(move |instance, _| {
                runs.lock().unwrap().push(instance.id().to_owned());
                started.give();
                let release = release.clone();
                async move {
                    release.within(PATIENCE).await;
                    TaskResult::Ok(())
                }
            })
        };
        let url = ctx.url.clone();
        let table = ctx.table.clone();
        async move {
            let pool = Arc::new(PooledDataSource::connect(&url, 8).await.unwrap());
            Scheduler::create(pool, vec![AnyTask::of(task)])
                .table_name(table)
                .threads(2)
                .polling_interval(Duration::from_millis(50))
                .heartbeat_interval(Duration::from_millis(200))
                .missed_heartbeats_limit(4)
                .clock(clock)
                .scheduler_name(Fixed::new(name))
                .shutdown_max_wait(Duration::from_secs(3))
                .build()
                .await
                .unwrap()
        }
    };
    let worker = a_scheduler("worker", Arc::new(crate::clock::SystemClock)).await;
    let hunter = a_scheduler("hunter", Arc::new(SkewedClock(skew))).await;
    let the_one = TaskInstance::new("t", "the-one", ());
    let client = worker.client();
    client
        .schedule_if_not_exists(&the_one, Utc::now())
        .await
        .unwrap();
    worker.start().await;
    assert!(started.wait_for(1).await, "it never started");
    // Only once the worker runs it: had the hunter picked it, its heartbeats would carry the
    // skewed clock, and nothing would be taken over either way.
    hunter.start().await;
    tokio::time::sleep(Duration::from_secs(3)).await;
    release.give();
    release.give();
    tokio::time::sleep(Duration::from_millis(500)).await;
    worker.stop().await;
    hunter.stop().await;
    runs.lock().unwrap().len()
}

async fn synchronised_clocks_never_take_live_work(ctx: Ctx) {
    assert_eq!(
        runs_with_the_hunter_skewed_by(&ctx, TimeDelta::zero()).await,
        1
    );
}

async fn skew_beyond_the_dead_threshold_does(ctx: Ctx) {
    // Not a defect but a limit to know: keep the dead threshold well above the worst clock skew
    // across the instances. The default, thirty minutes, already is.
    let skew = TimeDelta::milliseconds(200 * 4 * 3);
    assert_eq!(runs_with_the_hunter_skewed_by(&ctx, skew).await, 2);
}

async fn a_hanging_execution_does_not_keep_the_runtime_alive(ctx: Ctx) {
    // ekbatan-py's test_shutdown_exit.py: a process must be able to end with a task still
    // hanging. Here a runtime of its own, holding the scheduler, must drop at once after the
    // stop: the hanging task was cancelled, nothing is left to wait for.
    let (url, table) = (ctx.url.clone(), ctx.table.clone());
    let thread = std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        runtime.block_on(async move {
            let pool = Arc::new(PooledDataSource::connect(&url, 4).await.unwrap());
            let started = Signal::new();
            let task = {
                let started = started.clone();
                Tasks::one_time("hangs").execute(move |_, _| {
                    started.give();
                    async {
                        std::future::pending::<()>().await; // ignores the shutdown entirely
                        TaskResult::Ok(())
                    }
                })
            };
            let scheduler = Scheduler::create(pool, vec![AnyTask::of(task)])
                .table_name(table)
                .threads(1)
                .polling_interval(Duration::from_millis(50))
                .shutdown_max_wait(Duration::from_secs(1))
                .build()
                .await
                .unwrap();
            scheduler.start().await;
            let hangs = TaskInstance::new("hangs", "an-id", ());
            let client = scheduler.client();
            client
                .schedule_if_not_exists(&hangs, Utc::now())
                .await
                .unwrap();
            assert!(started.wait_for(1).await, "the task never started");
            scheduler.stop().await;
        });
        let dropping = std::time::Instant::now();
        drop(runtime);
        dropping.elapsed()
    });
    let joined = tokio::task::spawn_blocking(move || thread.join());
    let took = tokio::time::timeout(PATIENCE * 3, joined)
        .await
        .expect("the runtime did not end: a stuck task is keeping it alive")
        .unwrap()
        .expect("the scheduler's runtime failed");
    assert!(
        took < Duration::from_secs(1),
        "dropping the runtime took {took:?}"
    );
}

// --------------------------------------------------------------------- features, end to end

async fn a_recurring_task_carries_state_to_its_next_run(ctx: Ctx) {
    // a stateful run returns the next run's data, which must survive the table to work at all
    let seen = Arc::new(Mutex::new(Vec::new()));
    let progressed = Signal::new();
    let task = {
        let (seen, progressed) = (seen.clone(), progressed.clone());
        Tasks::recurring_with_data::<Value>("counter", FixedDelay::of_millis(50).unwrap())
            .execute_stateful(move |instance, _| {
                seen.lock().unwrap().push(instance.data().clone());
                progressed.give();
                let n = instance.data()["n"].as_i64().unwrap_or(0);
                async move { TaskResult::Ok(json!({"n": n + 1})) }
            })
    };
    let scheduler = builder(&ctx, Vec::new())
        .start_task(task)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    assert!(progressed.wait_for(3).await);
    scheduler.stop().await;
    let seen = seen.lock().unwrap();
    assert_eq!(
        seen[..3],
        [json!(null), json!({"n": 1}), json!({"n": 2})],
        "the state did not carry: {seen:?}"
    );
}

async fn a_task_whose_schedule_lives_in_its_own_row(ctx: Ctx) {
    // the schedule is in the task data, so changing when a task runs is an UPDATE, not a
    // deploy; the schedule itself must survive the table
    type Data = PlainScheduleAndData<FixedDelay>;
    let ran = Signal::new();
    let task = {
        let ran = ran.clone();
        Tasks::recurring_with_persistent_schedule::<Data>("persistent").execute(move |_, _| {
            ran.give();
            async { TaskResult::Ok(()) }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let data = PlainScheduleAndData::new(FixedDelay::of_millis(50).unwrap());
    let the_one = TaskInstance::new("persistent", "the-one", data);
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&the_one, Utc::now())
        .await
        .unwrap();
    assert!(ran.wait_for(1).await, "it never ran");
    assert!(ran.wait_for(1).await, "it did not schedule itself again");
    scheduler.stop().await;
    let found = scheduler.client().get_scheduled_executions().await.unwrap();
    assert_eq!(found.len(), 1);
    found[0]
        .data::<Data>()
        .expect("the schedule did not survive the round trip");
}

async fn a_task_gives_up_after_its_retry_limit(ctx: Ctx) {
    let attempts = Signal::new();
    let task = {
        let attempts = attempts.clone();
        Tasks::one_time("give-up")
            .on_failure(
                max_retries(2)
                    .retry_every(Duration::from_millis(50))
                    .then_remove(),
            )
            .execute(move |_, _| {
                attempts.give();
                async { TaskResult::Err("boom".into()) }
            })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let give_up = TaskInstance::new("give-up", "an-id", ());
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&give_up, Utc::now())
        .await
        .unwrap();
    assert!(attempts.wait_for(3).await, "the first and two retries");
    wait_until("the row being removed after the retry limit", || async {
        row(&scheduler, "give-up", "an-id").await.is_none()
    })
    .await;
    assert!(
        !attempts.within(Duration::from_millis(300)).await,
        "a fourth attempt"
    );
    scheduler.stop().await;
}

async fn a_task_can_hand_off_to_another(ctx: Ctx) {
    // OnCompleteReplace: one row becomes the next step in one statement, so a crash between
    // the two cannot lose the work
    let second_ran = Signal::new();
    let seen = Arc::new(Mutex::new(Vec::new()));
    let second = {
        let (second_ran, seen) = (second_ran.clone(), seen.clone());
        Tasks::one_time_with_data::<Value>("step-two").execute(move |instance, _| {
            seen.lock()
                .unwrap()
                .push((instance.id().to_owned(), instance.data().clone()));
            second_ran.give();
            async { TaskResult::Ok(()) }
        })
    };
    let first = Tasks::custom::<()>("step-one").execute(|instance, _| {
        let from = instance.id().to_owned();
        async move {
            let next: Box<dyn CompletionHandler<()>> = Box::new(
                OnCompleteReplace::<(), Value>::with_data("step-two", json!({"from": from})),
            );
            TaskResult::Ok(next)
        }
    });
    let scheduler = builder(&ctx, vec![AnyTask::of(first), AnyTask::of(second)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let step_one = TaskInstance::new("step-one", "an-id", ());
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&step_one, Utc::now())
        .await
        .unwrap();
    assert!(second_ran.wait_for(1).await, "the second step never ran");
    scheduler.stop().await;
    assert_eq!(
        *seen.lock().unwrap(),
        [("an-id".to_owned(), json!({"from": "an-id"}))]
    );
}

// --------------------------------------------------------------------- Java's functional tests

async fn should_unpick_unresolved_tasks_during_rolling_update(ctx: Ctx) {
    // Java's SchedulerTest, with both ways of polling (lock-and-fetch where the database has it)
    for lock_and_fetch in [true, false] {
        if lock_and_fetch && !ctx.supports_lock_and_fetch() {
            continue;
        }
        ctx.sql(&format!("DELETE FROM {}", ctx.table)).await;
        let builder = Scheduler::create(
            ctx.data_source.clone(),
            vec![signalling("KnownTask", &Signal::new())],
        )
        .table_name(&ctx.table)
        .threads(5)
        .polling_interval(Duration::from_millis(100))
        .scheduler_name(Fixed::new("rolling-update-test"));
        let builder = if lock_and_fetch {
            builder.poll_using_lock_and_fetch(1.0, 3.0)
        } else {
            builder.poll_using_fetch(0.5, 3.0)
        };
        let scheduler = builder.build().await.unwrap();
        execute_known_and_unknown_tasks(&scheduler).await; // the first picking
        execute_known_and_unknown_tasks(&scheduler).await; // the second
        scheduler.stop().await;
    }
}

async fn execute_known_and_unknown_tasks(scheduler: &Scheduler) {
    let unresolved = [
        TaskInstance::new("UnresolvedTask1", "unresolved-1", ()),
        TaskInstance::new("UnresolvedTask1", "unresolved-2", ()),
        TaskInstance::new("UnresolvedTask2", "unresolved-3", ()),
    ];
    let now = Utc::now();
    let client = scheduler.client();
    let known = TaskInstance::new("KnownTask", "known-1", ());
    client.schedule_if_not_exists(&known, now).await.unwrap();
    for instance in &unresolved {
        client.schedule_if_not_exists(instance, now).await.unwrap();
    }
    scheduler.execute_due().await.unwrap();
    for instance in &unresolved {
        let found = client.get_scheduled_execution(instance).await.unwrap();
        let found = found.expect("still in the table");
        assert!(!found.is_picked(), "{} was left picked", instance.id());
    }
}

async fn a_run_whose_completion_does_nothing_is_found_dead_and_revived(ctx: Ctx) {
    // Java's DeadExecutionTest: the completion leaves the row as it is, picked; with the
    // heartbeats stopped it is dead after 600 ms (100 ms x 6), and reviving it runs it again
    let task = Tasks::custom::<()>("custom-a").execute(|_, _| async {
        let leave_it: Box<dyn CompletionHandler<()>> =
            Box::new(handler_fn::<(), _>(|_, _| Box::pin(async { Ok(()) })));
        TaskResult::Ok(leave_it)
    });
    let watch = Arc::new(Watch::default());
    let scheduler = Scheduler::create(ctx.data_source.clone(), vec![AnyTask::of(task)])
        .table_name(&ctx.table)
        .polling_interval(Duration::from_millis(100))
        .heartbeat_interval(Duration::from_millis(100))
        .scheduler_name(Fixed::new("test"))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    let one = TaskInstance::new("custom-a", "1", ());
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&one, Utc::now())
        .await
        .unwrap();
    scheduler.start().await;
    wait_until("two runs", || async { watch.completed().len() >= 2 }).await;
    assert_eq!(watch.count(SchedulerEventType::DeadExecution), 1);
    scheduler.stop().await;
}

async fn a_heartbeat_that_fails_leaves_the_execution_stale(ctx: Ctx) {
    // Java's DetectStaleHeartbeatTest: another update moves the row's version, so each
    // heartbeat after it fails
    let (started, release) = (Signal::new(), Signal::new());
    let task = {
        let (started, release) = (started.clone(), release.clone());
        Tasks::one_time("custom-a")
            .on_dead_execution(CancelDeadExecution)
            .execute(move |_, _| {
                started.give();
                let release = release.clone();
                async move {
                    release.within(PATIENCE).await;
                    TaskResult::Ok(())
                }
            })
    };
    let watch = Arc::new(Watch::default());
    let scheduler = Scheduler::create(ctx.data_source.clone(), vec![AnyTask::of(task)])
        .table_name(&ctx.table)
        .polling_interval(Duration::from_millis(30))
        .heartbeat_interval(Duration::from_millis(30))
        .missed_heartbeats_limit(10)
        .scheduler_name(Fixed::new("test"))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    let one = TaskInstance::new("custom-a", "1", ());
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&one, Utc::now())
        .await
        .unwrap();
    scheduler.start().await;
    assert!(started.wait_for(1).await);
    ctx.sql(&format!("UPDATE {} SET version = version + 1", ctx.table))
        .await;
    let at_update = watch.count(SchedulerEventType::RanUpdateHeartbeats);
    wait_until("three more heartbeat runs", || async {
        watch.count(SchedulerEventType::RanUpdateHeartbeats) >= at_update + 3
    })
    .await;
    let failing = scheduler.currently_executing_with_stale_heartbeat();
    release.give();
    assert_eq!(failing.len(), 1);
    let state = failing[0].heartbeat_state();
    assert!(state.has_stale_heartbeat());
    assert!(state.failed_heartbeats() >= 2, "{}", state.describe());
    scheduler.stop().await;
}

/// Java's ExecutorPoolTest: the poll comes once a minute, so every execution is done long before
/// it only if each batch asks for the next. Java's `pollingLimit` argument is not used by its
/// test, and is left out.
async fn execute_until_none_left(ctx: &Ctx, threads: usize, executions_to_run: usize) {
    // Java's bound is 1.1 s, for 200 runs on PostgreSQL on its machine. Here the four databases
    // are tested at once, beside cases that run dozens of schedulers: 200 runs on MySQL took
    // 1.103 s in one full run and 6.6 s in another (load average 28 on ten cores); alone, about
    // 0.7 s, writing the rows included. What the bound proves is that no run waited for the next
    // poll, a minute away; half that minute proves it on a loaded machine too.
    const DONE_WITHIN: TimeDelta = TimeDelta::seconds(30);
    let watch = Arc::new(Watch::default());
    let scheduler = Scheduler::create(
        ctx.data_source.clone(),
        vec![signalling("onetime-a", &Signal::new())],
    )
    .table_name(&ctx.table)
    .threads(threads)
    .polling_interval(Duration::from_secs(60))
    .scheduler_name(Fixed::new("test"))
    .add_scheduler_listener(watch.clone())
    .build()
    .await
    .unwrap();
    let now = Utc::now();
    let client = scheduler.client();
    for i in 0..executions_to_run {
        let instance = TaskInstance::new("onetime-a", i.to_string(), ());
        client.schedule_if_not_exists(&instance, now).await.unwrap();
    }
    scheduler.start().await;
    wait_until_within("every run", DONE_WITHIN.to_std().unwrap(), || async {
        watch.completed().len() >= executions_to_run
    })
    .await;
    let completed = watch.completed();
    assert_eq!(completed.len(), executions_to_run);
    for complete in &completed {
        assert_eq!(complete.result(), ExecutionResult::Ok);
        let took = complete.time_done() - now;
        assert!(took < DONE_WITHIN, "done after {took}");
    }
    watch.assert_no_failures();
    scheduler.stop().await;
}

async fn test_execute_until_none_left_happy(ctx: Ctx) {
    execute_until_none_left(&ctx, 2, 20).await;
}

async fn test_execute_until_none_left_low_polling_limit(ctx: Ctx) {
    execute_until_none_left(&ctx, 10, 20).await;
}

async fn test_execute_until_none_left_high_volume(ctx: Ctx) {
    execute_until_none_left(&ctx, 4, 200).await;
}

/// Java's ImmediateExecutionTest's scheduler: a poll once a minute, immediate execution on.
async fn immediately(ctx: &Ctx, task: AnyTask, watch: &Arc<Watch>) -> Scheduler {
    let scheduler = Scheduler::create(ctx.data_source.clone(), vec![task])
        .table_name(&ctx.table)
        .polling_interval(Duration::from_secs(60))
        .enable_immediate_execution()
        .scheduler_name(Fixed::new("test"))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    wait_until("the first poll", || async {
        watch.count(SchedulerEventType::RanExecuteDue) >= 1
    })
    .await;
    scheduler
}

async fn test_immediate_execution(ctx: Ctx) {
    let watch = Arc::new(Watch::default());
    let task = signalling("onetime-a", &Signal::new());
    let scheduler = immediately(&ctx, task, &watch).await;
    let now = Utc::now();
    let one = TaskInstance::new("onetime-a", "1", ());
    let client = scheduler.client();
    client.schedule_if_not_exists(&one, now).await.unwrap();
    wait_until("the run", || async { !watch.completed().is_empty() }).await;
    let completed = watch.completed();
    assert_eq!(completed.len(), 1);
    assert_eq!(completed[0].result(), ExecutionResult::Ok);
    assert!(completed[0].time_done() - now < TimeDelta::seconds(1));
    watch.assert_no_failures();
    scheduler.stop().await;
}

async fn test_immediate_execution_by_completion_handler(ctx: Ctx) {
    // the second step is scheduled by the first run's completion, for now
    let task = Tasks::custom::<i32>("two-step").execute(|instance, _| {
        let data = *instance.data();
        async move {
            let next: Box<dyn CompletionHandler<i32>> = if data >= 2 {
                Box::new(OnCompleteRemove)
            } else {
                Box::new(OnCompleteReschedule::with_data(Now, data + 1))
            };
            TaskResult::Ok(next)
        }
    });
    let watch = Arc::new(Watch::default());
    let scheduler = immediately(&ctx, AnyTask::of(task), &watch).await;
    let now = Utc::now();
    let id1 = TaskInstance::new("two-step", "id1", 1);
    let client = scheduler.client();
    client.schedule_if_not_exists(&id1, now).await.unwrap();
    wait_until("both runs", || async { watch.completed().len() >= 2 }).await;
    let completed = watch.completed();
    assert_eq!(completed.len(), 2);
    for complete in &completed {
        assert_eq!(complete.result(), ExecutionResult::Ok);
        assert!(complete.time_done() - now < TimeDelta::seconds(1));
    }
    wait_until("the row being removed", || async {
        row(&scheduler, "two-step", "id1").await.is_none()
    })
    .await;
    watch.assert_no_failures();
    scheduler.stop().await;
}

/// Java's PriorityExecutionTest: one thread, so the runs come one after another, in the order
/// they were fetched.
async fn priority_runs(ctx: &Ctx, enable_priority: bool) -> Vec<ExecutionComplete> {
    let watch = Arc::new(Watch::default());
    let builder = Scheduler::create(
        ctx.data_source.clone(),
        vec![signalling("onetime-a", &Signal::new())],
    )
    .table_name(&ctx.table)
    .threads(1)
    .polling_interval(Duration::from_secs(60))
    .scheduler_name(Fixed::new("test"))
    .add_scheduler_listener(watch.clone());
    let builder = if enable_priority {
        builder.enable_priority()
    } else {
        builder
    };
    let scheduler = builder.build().await.unwrap();
    let client = scheduler.client();
    for (id, priority, time) in [
        ("three", 3, "2020-01-01T20:00:00Z"),
        ("one", 1, "2020-01-01T18:00:00Z"),
        ("zero", 0, "2020-01-01T10:00:00Z"),
        ("two", 2, "2020-01-01T09:00:00Z"),
    ] {
        let instance = TaskInstance::<()>::builder("onetime-a", id)
            .priority(priority)
            .build();
        let time: Instant = time.parse().unwrap();
        client
            .schedule_if_not_exists(&instance, time)
            .await
            .unwrap();
    }
    if !enable_priority {
        // Java schedules "two" again, for now: it is there already, so nothing changes
        let again = TaskInstance::<()>::builder("onetime-a", "two")
            .priority(2)
            .build();
        let added = client.schedule_if_not_exists(&again, Utc::now()).await;
        assert!(!added.unwrap());
    }
    scheduler.start().await;
    wait_until("four runs", || async { watch.completed().len() >= 4 }).await;
    scheduler.stop().await;
    watch.assert_no_failures();
    watch.completed()
}

fn priorities_and_times(completed: &[ExecutionComplete]) -> (Vec<i32>, Vec<String>) {
    let executions = completed.iter().map(ExecutionComplete::execution);
    let priorities = executions
        .clone()
        .map(|execution| execution.task_instance.priority())
        .collect();
    let times = executions
        .map(|execution| execution.execution_time.to_rfc3339())
        .collect();
    (priorities, times)
}

async fn test_when_priority_is_enabled(ctx: Ctx) {
    // whenever they are due, the highest priority runs first, then the earliest
    let (priorities, times) = priorities_and_times(&priority_runs(&ctx, true).await);
    assert_eq!(priorities, [3, 2, 1, 0]);
    assert_eq!(
        times,
        [
            "2020-01-01T20:00:00+00:00",
            "2020-01-01T09:00:00+00:00",
            "2020-01-01T18:00:00+00:00",
            "2020-01-01T10:00:00+00:00"
        ]
    );
}

async fn test_when_priority_is_disabled(ctx: Ctx) {
    // the priorities are ignored: the earliest runs first
    let (_, times) = priorities_and_times(&priority_runs(&ctx, false).await);
    assert_eq!(
        times,
        [
            "2020-01-01T09:00:00+00:00",
            "2020-01-01T10:00:00+00:00",
            "2020-01-01T18:00:00+00:00",
            "2020-01-01T20:00:00+00:00"
        ]
    );
}

async fn onstartup_should_always_commit(ctx: Ctx) {
    // Java's NoAutocommitTest. Diesel runs a statement outside a transaction in autocommit,
    // there is no setting that turns it off; what is left to check is that the start task's
    // row is in the table, seen from another connection, once start() returns.
    let task =
        Tasks::recurring("recurring1", InAMinute).execute(|_, _| async { TaskResult::Ok(()) });
    let scheduler = Scheduler::create(ctx.data_source.clone(), Vec::new())
        .table_name(&ctx.table)
        .start_task(task)
        .scheduler_name(Fixed::new("test"))
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let elsewhere = Arc::new(PooledDataSource::connect(&ctx.url, 1).await.unwrap());
    let client = SchedulerClient::builder(elsewhere, Vec::new())
        .table_name(&ctx.table)
        .build()
        .await
        .unwrap();
    let recurring = TaskInstance::new("recurring1", "recurring", ());
    let found = client.get_scheduled_execution(&recurring).await.unwrap();
    assert!(found.is_some());
    scheduler.stop().await;
}

/// Java's CompatibilityTest: a one-time task and a recurring one, each taking 200 ms, until
/// twelve runs are done.
async fn compatibility(ctx: &Ctx, lock_and_fetch: bool) {
    let one_time_runs = Arc::new(AtomicUsize::new(0));
    let recurring_runs = Arc::new(AtomicUsize::new(0));
    let one_time = {
        let runs = one_time_runs.clone();
        Tasks::one_time_with_data::<String>("oneTime").execute(move |_, _| {
            let runs = runs.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                runs.fetch_add(1, Ordering::SeqCst);
                TaskResult::Ok(())
            }
        })
    };
    let recurring = {
        let runs = recurring_runs.clone();
        Tasks::recurring("recurring", FixedDelay::of_millis(10).unwrap()).execute(move |_, _| {
            let runs = runs.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                runs.fetch_add(1, Ordering::SeqCst);
                TaskResult::Ok(())
            }
        })
    };
    let watch = Arc::new(Watch::default());
    let builder = Scheduler::create(
        ctx.data_source.clone(),
        vec![AnyTask::of(one_time), AnyTask::of(recurring)],
    )
    .table_name(&ctx.table)
    .polling_interval(Duration::from_millis(10))
    .scheduler_name(Fixed::new("test"))
    .add_scheduler_listener(watch.clone());
    let builder = if lock_and_fetch {
        builder
            .poll_using_lock_and_fetch(0.5, 1.0)
            .heartbeat_interval(Duration::from_millis(500))
    } else {
        builder
            .poll_using_fetch(
                0.0,
                SchedulerBuilder::UPPER_LIMIT_FRACTION_OF_THREADS_FOR_FETCH,
            )
            .heartbeat_interval(Duration::from_millis(100))
    };
    let scheduler = builder.build().await.unwrap();
    let client = scheduler.client();
    let now = Utc::now();
    let id1 = TaskInstance::new("oneTime", "id1", "some data".to_owned());
    assert!(client.schedule_if_not_exists(&id1, now).await.unwrap());
    assert!(!client.schedule_if_not_exists(&id1, now).await.unwrap()); // a duplicate
    for id in ["id1", "id2", "id3", "id4"] {
        let recurring = TaskInstance::new("recurring", id, ());
        client
            .schedule_if_not_exists(&recurring, now)
            .await
            .unwrap();
    }
    scheduler.start().await;
    wait_until("twelve runs", || async { watch.completed().len() >= 12 }).await;
    scheduler.stop().await;
    watch.assert_no_failures();
    assert!(recurring_runs.load(Ordering::SeqCst) > 10);
    assert_eq!(one_time_runs.load(Ordering::SeqCst), 1);
}

async fn test_compatibility_fetch_and_lock_on_execute(ctx: Ctx) {
    compatibility(&ctx, false).await;
}

async fn test_compatibility_lock_and_fetch(ctx: Ctx) {
    if ctx.supports_lock_and_fetch() {
        compatibility(&ctx, true).await;
    }
}

/// Java's `RecordResultAndStopExecutionOnComplete`: writes down each run's result, removes the
/// row, and says it is done.
#[derive(Clone)]
struct RecordResultAndStop {
    ok: Arc<Mutex<Vec<String>>>,
    failed: Arc<Mutex<Vec<String>>>,
    completed: Signal,
}

impl CompletionHandler<()> for RecordResultAndStop {
    fn complete<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<()>,
    ) -> crate::task::handler::HandlerFuture<'a> {
        Box::pin(async move {
            let id = execution_complete.execution().task_instance.id().to_owned();
            if execution_complete.result() == ExecutionResult::Ok {
                self.ok.lock().unwrap().push(id);
            } else {
                self.failed.lock().unwrap().push(id);
            }
            if let Err(error) = execution_operations.stop().await {
                tracing::error!("Error during completion! ({error})");
            }
            self.completed.give();
            Ok(())
        })
    }
}

/// The ERROR lines of `logs`, the first five in full, for a failure message.
fn first_errors(logs: &Logs) -> String {
    let text = logs.text();
    let errors: Vec<&str> = text
        .lines()
        .filter(|line| line.contains(" ERROR "))
        .collect();
    format!(
        "{} in all:\n{}",
        errors.len(),
        errors[..errors.len().min(5)].join("\n")
    )
}

/// Java's ClusterTests: two schedulers of ten threads each run many executions between them,
/// each exactly once, with nothing unexpected. Java writes 10,000 rows one at a time while the
/// schedulers run; here they are written 100 at a time, which takes seconds, not minutes.
async fn concurrency_for_polling_strategy(
    ctx: &Ctx,
    customize: impl Fn(SchedulerBuilder) -> SchedulerBuilder,
) {
    const IDS: usize = 10_000;
    let (logs, _guard) = Logs::capture();
    let record = RecordResultAndStop {
        ok: Arc::default(),
        failed: Arc::default(),
        completed: Signal::new(),
    };
    let stats = Arc::new(SimpleStatsRegistry::default());
    // one pool for both, as Java's test gives both one data source
    let pool: Arc<dyn DataSource> =
        Arc::new(PooledDataSource::connect(&ctx.url, 26).await.unwrap());
    let a_scheduler = |name: &'static str| {
        let record = record.clone();
        let task = Tasks::custom::<()>("Custom").execute(move |_, _| {
            let record = record.clone();
            async move {
                let next: Box<dyn CompletionHandler<()>> = Box::new(record);
                TaskResult::Ok(next)
            }
        });
        let builder = Scheduler::create(pool.clone(), vec![AnyTask::of(task)])
            .table_name(&ctx.table)
            .scheduler_name(Fixed::new(name))
            .threads(10)
            .polling_interval(Duration::from_millis(50))
            .heartbeat_interval(Duration::from_millis(500))
            .stats_registry(stats.clone());
        customize(builder).build()
    };
    let scheduler1 = a_scheduler("scheduler1").await.unwrap();
    let scheduler2 = a_scheduler("scheduler2").await.unwrap();
    scheduler1.start().await;
    scheduler2.start().await;
    let ids: Vec<String> = (1..=IDS).map(|n| n.to_string()).collect();
    for chunk in ids.chunks(100) {
        let instances: Vec<_> = chunk
            .iter()
            .map(|id| TaskInstance::new("Custom", id.as_str(), ()))
            .collect();
        let client = scheduler1.client();
        client.schedule_batch(&instances, Utc::now()).await.unwrap();
    }
    let all_done = tokio::time::timeout(
        Duration::from_secs(60),
        record.completed.0.acquire_many(IDS as u32),
    )
    .await;
    scheduler1.stop().await;
    scheduler2.stop().await;
    let ok = record.ok.lock().unwrap().clone();
    assert!(
        all_done.is_ok(),
        "{} of {IDS} done in a minute; {} failed, {} unexpected errors",
        ok.len(),
        record.failed.lock().unwrap().len(),
        stats.unexpected_errors()
    );
    assert!(record.failed.lock().unwrap().is_empty());
    assert_eq!(ok.len(), IDS);
    let distinct: std::collections::HashSet<_> = ok.iter().collect();
    assert_eq!(distinct.len(), IDS, "should contain no duplicates");
    assert_eq!(
        stats.unexpected_errors(),
        0,
        "the first errors logged: {}",
        first_errors(&logs)
    );
    assert_eq!(stats.dead_executions(), 0);
    assert_eq!(stats.failed_multiple_heartbeats(), 0);
    assert!(scheduler1.currently_executing().is_empty());
    assert!(scheduler2.currently_executing().is_empty());
}

async fn test_concurrency_optimistic_locking(ctx: Ctx) {
    concurrency_for_polling_strategy(&ctx, |builder| builder.poll_using_fetch(0.0, 30.0)).await;
}

async fn test_concurrency_select_for_update(ctx: Ctx) {
    // PostgreSQL claims in one statement; MySQL in a transaction (its only way); MariaDB cannot
    if !ctx.supports_lock_and_fetch() {
        return;
    }
    let customization = ctx.customization();
    concurrency_for_polling_strategy(&ctx, |builder| {
        builder
            .poll_using_lock_and_fetch(5.0, 10.0)
            .jdbc_customization(customization)
    })
    .await;
}

async fn test_concurrency_select_for_update_generic(ctx: Ctx) {
    // PostgreSQL told to claim in a transaction; elsewhere that is what the case above ran
    if ctx.database != crate::jdbc::Database::Postgresql {
        return;
    }
    let generic = JdbcCustomization::PostgreSql {
        use_generic_lock_and_fetch: true,
    };
    concurrency_for_polling_strategy(&ctx, |builder| {
        builder
            .poll_using_lock_and_fetch(5.0, 10.0)
            .jdbc_customization(generic)
    })
    .await;
}

async fn test_concurrency_recurring(ctx: Ctx) {
    // Java's recurring task has no delay at all; the shortest a FixedDelay takes here is 1 ms
    let stats = Arc::new(SimpleStatsRegistry::default());
    let watch = Arc::new(Watch::default());
    let a_scheduler = |name: &'static str| {
        let task = Tasks::recurring("task1", FixedDelay::of_millis(1).unwrap())
            .execute(|_, _| async { TaskResult::Ok(()) });
        Scheduler::create(ctx.data_source.clone(), Vec::new())
            .table_name(&ctx.table)
            .start_task(task)
            .scheduler_name(Fixed::new(name))
            .threads(10)
            .polling_interval(Duration::from_millis(50))
            .heartbeat_interval(Duration::from_millis(500))
            .stats_registry(stats.clone())
            .add_scheduler_listener(watch.clone())
            .build()
    };
    let scheduler1 = a_scheduler("scheduler1").await.unwrap();
    let scheduler2 = a_scheduler("scheduler2").await.unwrap();
    scheduler1.start().await;
    scheduler2.start().await;
    tokio::time::sleep(Duration::from_secs(5)).await;
    scheduler1.stop().await;
    scheduler2.stop().await;
    assert_eq!(stats.unexpected_errors(), 0);
    assert_eq!(stats.dead_executions(), 0);
    assert_eq!(stats.failed_multiple_heartbeats(), 0);
    assert!(scheduler1.currently_executing().is_empty());
    assert!(scheduler2.currently_executing().is_empty());
    assert!(watch.completed().len() > 10, "it hardly ran");
}

async fn a_running_task_can_schedule_other_executions(ctx: Ctx) {
    // Java's SchedulerClientTest.should_be_able_to_schedule_other_executions_from_an_
    // executionhandler, on a real scheduler: a run's context carries the scheduler's own client
    let ran_a = Signal::new();
    let listener = Arc::new(RecordingListener::default());
    let schedule_another =
        Tasks::one_time("ScheduleAnotherTask").execute(|_, context| async move {
            let in_a_second = Utc::now() + TimeDelta::seconds(1);
            let a = TaskInstance::new("OneTimeA", "1", ());
            let client = context.scheduler_client();
            client.schedule_if_not_exists(&a, in_a_second).await?;
            TaskResult::Ok(())
        });
    let scheduler = builder(
        &ctx,
        vec![
            AnyTask::of(schedule_another),
            signalling("OneTimeA", &ran_a),
        ],
    )
    .add_scheduler_listener(listener.clone())
    .build()
    .await
    .unwrap();
    scheduler.start().await;
    let first = TaskInstance::new("ScheduleAnotherTask", "1", ());
    let client = scheduler.client();
    client
        .schedule_if_not_exists(&first, Utc::now())
        .await
        .unwrap();
    wait_until("the other being scheduled", || async {
        let scheduled = listener.scheduled.lock().unwrap();
        scheduled.iter().any(|(task, _, _)| task == "OneTimeA")
    })
    .await;
    assert!(
        !ran_a.within(Duration::from_millis(300)).await,
        "it ran before its time"
    );
    assert!(ran_a.wait_for(1).await, "it never ran");
    scheduler.stop().await;
}

// --------------------------------------------------------------------------- the port's own

async fn start_tasks_that_fail_are_logged_and_the_rest_still_run(ctx: Ctx) {
    // with the table gone, each start task fails on its own, and each is logged
    let (logs, _guard) = Logs::capture();
    let watch = Arc::new(Watch::default());
    let recurring = |name: &str| {
        Tasks::recurring(name, FixedDelay::of_hours(1).unwrap())
            .execute(|_, _| async { TaskResult::Ok(()) })
    };
    let scheduler = builder(&ctx, Vec::new())
        .start_task(recurring("first"))
        .start_task(recurring("second"))
        .polling_interval(Duration::from_secs(30))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    ctx.sql(&format!("DROP TABLE {}", ctx.table)).await;
    scheduler.start().await;
    assert!(
        scheduler.scheduler_state().is_started(),
        "the start gave up"
    );
    scheduler.stop().await;
    let text = logs.text();
    let failed = "Unexpected error while executing OnStartup tasks. Continuing.";
    assert_eq!(text.matches(failed).count(), 2, "{text}");
    assert!(watch.count(SchedulerEventType::UnexpectedError) >= 2);
}

async fn start_tasks_schedule_without_telling_the_listeners(ctx: Ctx) {
    // Java's start tasks schedule through a client of their own, which tells nobody. (A run
    // that reschedules does tell the listeners, as Java's ExecutionOperations does, so this task
    // first runs a minute from now, after the case is over.)
    let listener = Arc::new(RecordingListener::default());
    let task = Tasks::recurring("nightly", InAMinute).execute(|_, _| async { TaskResult::Ok(()) });
    let scheduler = builder(&ctx, Vec::new())
        .start_task(task)
        .add_scheduler_listener(listener.clone())
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    assert!(row(&scheduler, "nightly", "recurring").await.is_some());
    scheduler.stop().await;
    assert!(listener.scheduled.lock().unwrap().is_empty());
}

async fn a_dead_execution_handler_that_fails_is_tried_again_later(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let calls = Arc::new(AtomicUsize::new(0));
    let task = {
        let calls = calls.clone();
        Tasks::one_time(TASK)
            .on_dead_execution(handler_fn::<(), _>(move |_, _| {
                let call = calls.fetch_add(1, Ordering::SeqCst) + 1;
                Box::pin(async move {
                    if call == 1 {
                        panic!("the handler panicked");
                    }
                    Err(Error::illegal_argument("the handler failed"))
                })
            }))
            .execute(|_, _| async { TaskResult::Ok(()) })
    };
    let watch = Arc::new(Watch::default());
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    abandon(&scheduler, "an-id").await;
    scheduler.detect_dead_executions().await.unwrap();
    scheduler.detect_dead_executions().await.unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 2, "not tried again");
    assert_eq!(watch.count(SchedulerEventType::DeadExecution), 2);
    assert_eq!(watch.count(SchedulerEventType::UnexpectedError), 2);
    assert_eq!(watch.count(SchedulerEventType::RanDetectDead), 2);
    let text = logs.text();
    let failed = "Will be tried again later.";
    assert_eq!(text.matches(failed).count(), 2, "{text}");
    assert!(text.contains("(panic: 'the handler panicked')"), "{text}");
    assert!(text.contains("('the handler failed')"), "{text}");
    assert!(row(&scheduler, TASK, "an-id").await.unwrap().picked);
}

async fn each_failed_heartbeat_is_reported_and_two_are_warned_of(ctx: Ctx) {
    // the heartbeat pass run by hand, on an execution started by a poll run by hand
    let (logs, _guard) = Logs::capture();
    let (started, release) = (Signal::new(), Signal::new());
    let watch = Arc::new(Watch::default());
    let listener = Arc::new(RecordingListener::default());
    let scheduler = builder(&ctx, vec![gated(TASK, &started, &release)])
        .add_scheduler_listener(watch.clone())
        .add_scheduler_listener(listener.clone())
        .build()
        .await
        .unwrap();
    scheduler.update_heartbeats().await; // nothing runs: nothing to say
    assert_eq!(watch.count(SchedulerEventType::RanUpdateHeartbeats), 0);
    schedule_now(&scheduler, "an-id").await;
    scheduler.execute_due().await.unwrap();
    assert!(started.wait_for(1).await);
    let first = row(&scheduler, TASK, "an-id").await.unwrap();
    tokio::time::sleep(Duration::from_millis(5)).await;
    scheduler.update_heartbeats().await;
    let beat = row(&scheduler, TASK, "an-id").await.unwrap();
    assert!(beat.last_heartbeat > first.last_heartbeat, "no heartbeat");
    assert_eq!(watch.count(SchedulerEventType::FailedHeartbeat), 0);
    ctx.sql(&format!("UPDATE {} SET version = version + 1", ctx.table))
        .await;
    scheduler.update_heartbeats().await;
    assert_eq!(watch.count(SchedulerEventType::FailedHeartbeat), 1);
    assert_eq!(watch.count(SchedulerEventType::FailedMultipleHeartbeats), 0);
    scheduler.update_heartbeats().await;
    assert_eq!(watch.count(SchedulerEventType::FailedHeartbeat), 2);
    assert_eq!(watch.count(SchedulerEventType::FailedMultipleHeartbeats), 1);
    assert_eq!(watch.count(SchedulerEventType::RanUpdateHeartbeats), 3);
    assert_eq!(
        *listener.failed_heartbeats.lock().unwrap(),
        ["a-task_an-id", "a-task_an-id"]
    );
    let text = logs.text();
    assert!(
        text.contains(
            "Execution has more than 1 failed heartbeats. Should not happen. Risk of being \
             considered dead. See heartbeat-state. Heartbeat-state="
        ),
        "{text}"
    );
    assert!(
        text.contains("Execution=Execution: task=a-task, id=an-id"),
        "{text}"
    );
    release.give();
    scheduler.stop().await;
}

async fn failing_executions_can_be_listed(ctx: Ctx) {
    let attempted = Signal::new();
    let task = {
        let attempted = attempted.clone();
        Tasks::one_time(TASK).execute(move |instance, _| {
            attempted.give();
            let fails = instance.id() == "failing";
            async move {
                if fails {
                    return TaskResult::Err("boom".into());
                }
                TaskResult::Ok(())
            }
        })
    };
    let scheduler = builder(&ctx, vec![AnyTask::of(task)])
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    schedule_now(&scheduler, "failing").await;
    schedule_now(&scheduler, "fine").await;
    assert!(attempted.wait_for(2).await);
    wait_until("the failure being written", || async {
        row(&scheduler, TASK, "failing")
            .await
            .is_some_and(|row| row.consecutive_failures == 1)
    })
    .await;
    scheduler.stop().await;
    let failing = scheduler.get_failing_executions(Duration::ZERO).await;
    let ids: Vec<String> = failing
        .unwrap()
        .iter()
        .map(|execution| execution.task_instance.id().to_owned())
        .collect();
    assert_eq!(ids, ["failing"]);
}

async fn dropping_a_running_scheduler_stops_its_loops(ctx: Ctx) {
    // The housekeeping loops hold the scheduler's insides, so dropping the scheduler alone
    // would not end them: only the stop signal its drop sends does.
    let (logs, _guard) = Logs::capture();
    let watch = Arc::new(Watch::default());
    let scheduler = builder(&ctx, Vec::new())
        .heartbeat_interval(Duration::from_millis(100))
        .add_scheduler_listener(watch.clone())
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    wait_until("two polls and two dead-execution checks", || async {
        watch.count(SchedulerEventType::RanExecuteDue) >= 2
            && watch.count(SchedulerEventType::RanDetectDead) >= 2
    })
    .await;
    drop(scheduler);
    tokio::time::sleep(Duration::from_millis(200)).await;
    let polls = watch.count(SchedulerEventType::RanExecuteDue);
    let checks = watch.count(SchedulerEventType::RanDetectDead);
    tokio::time::sleep(Duration::from_millis(500)).await;
    assert_eq!(
        watch.count(SchedulerEventType::RanExecuteDue),
        polls,
        "it polls on"
    );
    assert_eq!(
        watch.count(SchedulerEventType::RanDetectDead),
        checks,
        "it checks for dead executions on"
    );
    assert!(
        logs.text()
            .contains("Scheduler dropped without 'stop()'. Stopping its loops")
    );
}

async fn the_scheduler_logs_its_steps(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let scheduler = builder(&ctx, Vec::new()).build().await.unwrap();
    scheduler.start().await;
    scheduler.stop().await;
    let text = logs.text();
    for step in [
        format!(
            "Creating scheduler with configuration: threads=2, pollInterval=0s, heartbeat=1s, \
             enable-immediate-execution=false, enable-priority=false, table-name={}, \
             name=test-scheduler",
            ctx.table
        ),
        format!(
            "Using polling-strategy: {}",
            PollingStrategyConfig::DEFAULT_FETCH.describe()
        ),
        "Starting scheduler.".to_owned(),
        "Shutting down Scheduler.".to_owned(),
        "Letting running executions finish.".to_owned(),
        "Scheduler stopped.".to_owned(),
    ] {
        assert!(text.contains(&step), "{step}\n{text}");
    }
    // a stop with nothing hanging ends every loop without cancelling one
    assert!(!text.contains("Interrupting"), "{text}");
}

// ----------------------------------------------------------------------- the stats registry

/// A one-time task that always fails (its failure handler retries in five minutes).
fn failing(name: &str) -> AnyTask {
    AnyTask::of(Tasks::one_time(name).execute(|_, _| async { TaskResult::Err("boom".into()) }))
}

async fn a_stats_registry_hears_what_the_scheduler_does(ctx: Ctx) {
    // Java's `statsRegistry`, on a real scheduler: its loops, what became of each execution it
    // fetched, each run as it ends, and the resolver's unknown task
    let stats = Arc::new(CountingStats::default());
    let (started, release) = (Signal::new(), Signal::new());
    let tasks = vec![
        signalling(TASK, &Signal::new()),
        failing("fails"),
        gated("slow", &started, &release),
    ];
    let scheduler = builder(&ctx, tasks)
        .stats_registry(stats.clone())
        .build()
        .await
        .unwrap();
    an_unknown_task_s_row(&scheduler).await;
    scheduler.start().await;
    schedule_now(&scheduler, "works").await;
    let client = scheduler.client();
    let fails = TaskInstance::new("fails", "1", ());
    assert!(
        client
            .schedule_if_not_exists(&fails, Utc::now())
            .await
            .unwrap()
    );
    // the heartbeats are written, and reported, only while something runs (Java skips them
    // otherwise): one run is held past a heartbeat, a second at most
    let slow = TaskInstance::new("slow", "1", ());
    assert!(
        client
            .schedule_if_not_exists(&slow, Utc::now())
            .await
            .unwrap()
    );
    assert!(started.wait_for(1).await);
    wait_until("a heartbeat while the slow run runs", || async {
        stats.count("scheduler RAN_UPDATE_HEARTBEATS") > 0
    })
    .await;
    release.give();
    wait_until(
        "the three runs counted, and the dead-execution check",
        || async { stats.completions().len() == 3 && stats.count("scheduler RAN_DETECT_DEAD") > 0 },
    )
    .await;
    scheduler.stop().await;

    assert_eq!(stats.count("candidate EXECUTED"), 3);
    assert_eq!(stats.count("execution COMPLETED"), 2);
    assert_eq!(stats.count("execution FAILED"), 1);
    assert!(stats.count("scheduler RAN_EXECUTE_DUE") > 0);
    assert!(stats.count("scheduler UNRESOLVED_TASK") > 0);
    assert_eq!(stats.count("scheduler UNEXPECTED_ERROR"), 0);
    let mut ended: Vec<String> = stats
        .completions()
        .iter()
        .map(|complete| {
            let instance = complete.execution().task_instance.task_and_instance();
            format!("{instance} {:?}", complete.result())
        })
        .collect();
    ended.sort();
    assert_eq!(ended, ["a-task_works Ok", "fails_1 Failed", "slow_1 Ok"]);
}

async fn the_open_telemetry_registry_reports_each_task_s_runs(ctx: Ctx) {
    // Java's `MicrometerStatsRegistry`, here on OpenTelemetry, on a real scheduler
    let readings = MetricReadings::new();
    let tasks = vec![signalling(TASK, &Signal::new()), failing("fails")];
    let stats = OpenTelemetryStatsRegistry::new(&readings.meter(), &tasks);
    let scheduler = builder(&ctx, tasks)
        .stats_registry(Arc::new(stats))
        .build()
        .await
        .unwrap();
    let began = Utc::now().timestamp();
    scheduler.start().await;
    schedule_now(&scheduler, "1").await;
    schedule_now(&scheduler, "2").await;
    let client = scheduler.client();
    let fails = TaskInstance::new("fails", "1", ());
    assert!(
        client
            .schedule_if_not_exists(&fails, Utc::now())
            .await
            .unwrap()
    );
    let has = |now: &[String], line: &str| now.iter().any(|one| one == line);
    wait_until("the three runs reported", || async {
        let now = readings.now();
        has(
            &now,
            "dbscheduler_task_completions{result=ok,task=a-task} 2",
        ) && has(
            &now,
            "dbscheduler_task_completions{result=failed,task=fails} 1",
        )
    })
    .await;
    scheduler.stop().await;

    let now = readings.now();
    assert!(has(
        &now,
        "dbscheduler_task_completions{result=failed,task=a-task} 0"
    ));
    assert!(has(
        &now,
        "dbscheduler_task_completions{result=ok,task=fails} 0"
    ));
    let starting = |prefix: &str| {
        now.iter()
            .find_map(|line| line.strip_prefix(prefix))
            .unwrap_or_else(|| panic!("no {prefix}... in {now:?}"))
            .to_owned()
    };
    assert!(starting("dbscheduler_task_duration{task=a-task} count=").starts_with("2 "));
    assert!(starting("dbscheduler_task_duration{task=fails} count=").starts_with("1 "));
    for task in [TASK, "fails"] {
        let prefix = format!("dbscheduler_task_last_run_timestamp_seconds{{task={task}}} ");
        let ended: i64 = starting(&prefix).parse().unwrap();
        assert!(
            ended >= began && ended <= Utc::now().timestamp(),
            "{task} ended at {ended}"
        );
        let prefix = format!("dbscheduler_task_last_run_duration{{task={task}}} ");
        let took: f64 = starting(&prefix).parse().unwrap();
        assert!((0.0..5.0).contains(&took), "{task} took {took}");
    }
}
