//! The manual scheduler's tests. Its database cases, run by [`crate::db_tests`] on each
//! database: Java's tests that drive a manual scheduler (eight of SchedulerTest,
//! DeadExecutionsTest, one of CompatibilityTest, DisabledCronTaskTest, DynamicRecurringTaskTest,
//! two of MaxRetriesFailureHandlerTest, RecurringTaskScheduleTest, DeleteUnresolvedTest, and the
//! one of SchedulerClientTest that is not the client's; the client's own run theirs in
//! [`crate::client`]'s tests), ekbatan-py's test_testhelper.py, then the port's own. Java's call `executeDue()` on the manual scheduler,
//! whose executor runs what it is handed at once; that is `run_any_due_executions()` here. Then
//! the tests that need no database.

use std::fmt;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use chrono::{NaiveDate, NaiveTime, TimeDelta, TimeZone, Timelike, Utc};
use serde::de::DeserializeOwned;

use super::*;
use crate::client::ScheduledExecution;
use crate::db_tests::{Case, Ctx, cases};
use crate::event::{ExecutionChain, ExecutionInterceptor};
use crate::event::{SchedulerEventType, SchedulerListeners};
use crate::jdbc::JdbcCustomization;
use crate::repository::{ScheduledExecutionsFilter, TaskRepository};
use crate::resolver::TaskResolver;
use crate::scheduler::tests::NoDatabase;
use crate::serializer::JsonSerializer;
use crate::stats::ExecutionStatsEvent;
use crate::task::handler::{
    CancelDeadExecution, ExponentialBackoffFailureHandler, HandlerFuture, OnFailureRetryLater,
    ReviveDeadExecution, handler_fn, max_retries,
};
use crate::task::helper::{PlainScheduleAndData, RecurringTask, Tasks};
use crate::task::schedule::{Daily, DisabledSchedule, FixedDelay, IntoSchedule, Schedules};
use crate::task::{
    AnyCompletionHandler, CompletionHandler, DeadExecutionHandler, ExecutionComplete,
    ExecutionContext, ExecutionOperations, ExecutionResult, FailureHandler, Priority,
    StandardTaskInstanceId, TaskData, TaskInstance, TaskInstanceId, TaskResult,
};
use crate::test_support::Logs;
use crate::zone::ZoneId;
use futures_util::future::BoxFuture;

pub(crate) fn cases() -> Vec<(&'static str, Case)> {
    cases![
        // Java's SchedulerTest
        scheduler_should_execute_task_when_exactly_due,
        scheduler_should_execute_rescheduled_task_when_exactly_due,
        scheduler_should_not_execute_canceled_tasks,
        scheduler_should_execute_recurring_task_and_reschedule,
        should_expose_cause_of_failure_to_completion_handler,
        should_only_attempt_task_when_max_retries_handler_used,
        should_reschedule_failure_on_exponential_backoff_with_default_rate,
        should_reschedule_failure_on_exponential_backoff_with_defined_rate,
        // DeadExecutionsTest
        scheduler_should_handle_dead_executions,
        scheduler_should_detect_dead_execution_that_never_updated_heartbeat,
        // CompatibilityTest
        test_compatibility_manual_scheduler,
        // DisabledCronTaskTest
        should_remove_existing_executions_for_tasks_with_disabled_schedule,
        // DeleteUnresolvedTest
        should_delete_executions_with_old_unresolved_tasknames,
        // SchedulerClientTest
        should_be_able_to_schedule_other_executions_from_an_executionhandler,
        // DynamicRecurringTaskTest
        should_schedule_multiple_instances_with_different_schedules,
        should_support_statechanging_tasks,
        // MaxRetriesFailureHandlerTest
        max_retries_then_remove_should_remove_after_max_failures,
        max_retries_then_callback_should_run_when_max_exceeded,
        // RecurringTaskScheduleTest
        should_have_starttime_according_to_schedule_by_default,
        should_have_starttime_now_if_overridden_by_schedule,
        should_update_preexisting_exeutions_with_new_schedule_if_new_next_execution_time_before_preexisting,
        should_update_preexisting_exeutions_with_new_deterministic_schedule_if_new_next_execution_time_after_preexisting,
        should_not_update_data_of_preexisting_exeutions_even_if_rescheduling_because_of_updated_schedule,
        // ekbatan-py's test_testhelper.py
        nothing_runs_until_it_is_asked_to,
        work_in_the_future_is_not_due_yet,
        the_clock_can_be_set_outright,
        it_runs_in_the_calling_task,
        an_hour_of_backoff_asserted_without_waiting_an_hour,
        a_recurring_task_schedules_itself_at_start,
        and_reschedules_itself_after_each_run,
        a_dead_execution_is_produced_without_killing_anything,
        a_task_that_refuses_revival_has_its_row_dropped,
        tasks_can_be_given_at_creation,
        starting_returns_a_started_scheduler,
        the_scheduler_is_named_manual,
        it_is_a_client_too,
        an_unchanged_schedule_leaves_the_row_alone,
        a_changed_deterministic_schedule_moves_the_row,
        a_non_deterministic_schedule_never_pushes_the_row_later,
        but_it_does_move_the_row_earlier,
        disabling_the_schedule_removes_the_row,
        and_a_disabled_schedule_creates_nothing,
        // the port's own
        the_poll_reports_after_its_runs_and_listeners_and_the_registry_hear_them,
        fetch_picks_each_one_at_its_turn,
        lock_and_fetch_picks_them_all_before_running_them,
        a_poll_fetches_three_times_the_threads,
        priority_orders_the_runs_when_enabled,
        an_interceptor_wraps_each_run,
        the_serializer_given_writes_and_reads_the_data,
        unresolved_rows_go_after_the_time_given,
        a_failed_run_is_logged_at_debug_with_its_chain,
        after_a_stop_fetched_executions_are_skipped_as_in_java,
    ]
}

// ------------------------------------------------------------------------------ the helpers

/// A manual scheduler of `tasks` over the case's table, on `clock`: Java's
/// `TestHelper.createManualScheduler(dataSource, tasks).clock(clock)`. It asks the database which
/// it is, as Java's does.
fn manual(ctx: &Ctx, tasks: Vec<AnyTask>, clock: &Arc<SettableClock>) -> ManualSchedulerBuilder {
    TestHelper::create_manual_scheduler(ctx.data_source.clone(), tasks)
        .table_name(&ctx.table)
        .clock(clock.clone())
}

/// Java's `schedulerFor(tasks)`: the manual scheduler, started.
async fn started(ctx: &Ctx, tasks: Vec<AnyTask>, clock: &Arc<SettableClock>) -> ManualScheduler {
    manual(ctx, tasks, clock).start().await.unwrap()
}

/// Counts runs: Java's `TestTasks.CountingHandler`.
#[derive(Clone, Default)]
struct Counting(Arc<AtomicUsize>);

impl Counting {
    fn times_executed(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }

    /// A one-time task named `name` that counts its runs.
    fn one_time(&self, name: &str) -> AnyTask {
        let counter = self.0.clone();
        AnyTask::of(Tasks::one_time(name).execute(move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            async { TaskResult::Ok(()) }
        }))
    }
}

async fn run(scheduler: &ManualScheduler) {
    scheduler.run_any_due_executions().await.unwrap();
}

fn instance(task: &str, id: &str) -> TaskInstance<()> {
    TaskInstance::new(task, id, ())
}

async fn schedule(scheduler: &ManualScheduler, instance: &TaskInstance<()>, at: Instant) {
    let client = scheduler.client();
    assert!(client.schedule_if_not_exists(instance, at).await.unwrap());
}

async fn found(scheduler: &ManualScheduler, task: &str, id: &str) -> Option<ScheduledExecution> {
    let id = StandardTaskInstanceId::of(task, id);
    scheduler
        .client()
        .get_scheduled_execution(&id)
        .await
        .unwrap()
}

/// Java's `assertScheduled`: the execution is there, at `expected_execution_time`, with
/// `task_data` if given.
async fn assert_scheduled<D>(
    scheduler: &ManualScheduler,
    task: &str,
    id: &str,
    expected_execution_time: Instant,
    task_data: Option<&D>,
) where
    D: DeserializeOwned + PartialEq + fmt::Debug,
{
    let execution = found(scheduler, task, id).await;
    let execution = execution.unwrap_or_else(|| panic!("{task}/{id} is not scheduled"));
    assert_eq!(execution.execution_time(), expected_execution_time);
    if let Some(task_data) = task_data {
        assert_eq!(&execution.data::<D>().unwrap(), task_data);
    }
}

fn time(hour: u32, minute: u32) -> NaiveTime {
    NaiveTime::from_hms_opt(hour, minute, 0).unwrap()
}

/// Java's `ZonedDateTime.of(DATE, time, ZONE).toInstant()`: 2018-03-01 at `time` in the machine's
/// zone, the date and zone of Java's functional tests.
fn on_the_date(time: NaiveTime) -> Instant {
    let date = NaiveDate::from_ymd_opt(2018, 3, 1).unwrap();
    ZoneId::system_default().resolve(date.and_time(time))
}

/// Java's functional tests' clock: 2018-03-01 08:00 in the machine's zone.
fn at_eight_on_the_date() -> Arc<SettableClock> {
    Arc::new(SettableClock::at(on_the_date(time(8, 0))))
}

const RECURRING_A: &str = "recurring-a";
const RECURRING: &str = RecurringTask::<()>::INSTANCE;

async fn do_nothing<T>(_: TaskInstance<T>, _: ExecutionContext) -> TaskResult {
    Ok(())
}

// ------------------------------------------------------------------- Java's SchedulerTest

async fn scheduler_should_execute_task_when_exactly_due(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let handler = Counting::default();
    let scheduler = started(&ctx, vec![handler.one_time("OneTime")], &clock).await;
    let execution_time = clock.now() + TimeDelta::minutes(1);
    schedule(&scheduler, &instance("OneTime", "1"), execution_time).await;
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 0);
    clock.set(execution_time);
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 1);
}

async fn scheduler_should_execute_rescheduled_task_when_exactly_due(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let handler = Counting::default();
    let scheduler = started(&ctx, vec![handler.one_time("OneTime")], &clock).await;
    let execution_time = clock.now() + TimeDelta::minutes(1);
    let one_time_instance = instance("OneTime", "1");
    schedule(&scheduler, &one_time_instance, execution_time).await;
    let rescheduled_execution_time = clock.now() + TimeDelta::minutes(2);
    let client = scheduler.client();
    let rescheduled = client
        .reschedule(&one_time_instance, rescheduled_execution_time)
        .await;
    assert!(rescheduled.unwrap());
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 0);
    clock.set(execution_time);
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 0);
    clock.set(rescheduled_execution_time);
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 1);
}

async fn scheduler_should_not_execute_canceled_tasks(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let handler = Counting::default();
    let scheduler = started(&ctx, vec![handler.one_time("OneTime")], &clock).await;
    let execution_time = clock.now() + TimeDelta::minutes(1);
    let one_time_instance = instance("OneTime", "1");
    schedule(&scheduler, &one_time_instance, execution_time).await;
    scheduler.client().cancel(&one_time_instance).await.unwrap();
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 0);
    clock.set(execution_time);
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 0);
}

async fn scheduler_should_execute_recurring_task_and_reschedule(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let handler = Counting::default();
    let counter = handler.0.clone();
    let hourly = FixedDelay::of(Duration::from_secs(60 * 60)).unwrap();
    let recurring = Tasks::recurring("Recurring", hourly).execute(move |_, _| {
        counter.fetch_add(1, Ordering::SeqCst);
        async { TaskResult::Ok(()) }
    });
    // known, not a start task, as in Java: the test schedules its instance itself
    let scheduler = started(&ctx, vec![AnyTask::of(recurring)], &clock).await;
    schedule(&scheduler, &instance("Recurring", "single"), clock.now()).await;
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 1);
    clock.set(clock.now() + TimeDelta::hours(1));
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 2);
}

async fn should_expose_cause_of_failure_to_completion_handler(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    // Java's `TestTasks.ResultRegisteringFailureHandler`: the result, and the cause's message
    type Registered = Option<(ExecutionResult, Option<String>)>;
    let seen: Arc<Mutex<Registered>> = Arc::default();
    let record = seen.clone();
    let failure_handler = handler_fn::<(), _>(move |complete, operations| {
        let cause = complete.cause().map(|cause| cause.to_string());
        *record.lock().unwrap() = Some((complete.result(), cause));
        Box::pin(operations.stop())
    });
    let task = Tasks::custom::<()>("cause-testing-task")
        .on_failure(failure_handler)
        .execute(|_, _| async {
            TaskResult::<Box<dyn CompletionHandler<()>>>::Err("Failed!".into())
        });
    let scheduler = started(&ctx, vec![AnyTask::of(task)], &clock).await;
    schedule(
        &scheduler,
        &instance("cause-testing-task", "1"),
        clock.now(),
    )
    .await;
    run(&scheduler).await;
    let seen = seen.lock().unwrap().clone();
    let expected = (ExecutionResult::Failed, Some("Failed!".to_owned()));
    assert_eq!(seen, Some(expected));
}

async fn should_only_attempt_task_when_max_retries_handler_used(ctx: Ctx) {
    // Java draws the limit at random from 1 to 9: here both ends and a middle, each a task of its
    // own on the one table. Java's handler is the deprecated MaxRetriesFailureHandler, which
    // stops the execution after the limit; the builder's then_remove does the same.
    for max_retries_allowed in [1, 5, 9] {
        let clock = Arc::new(SettableClock::new());
        let handler = Counting::default();
        let counter = handler.0.clone();
        let name = format!("max-retries-task-{max_retries_allowed}");
        let failure_handler = max_retries::<()>(max_retries_allowed)
            .retry_every(Duration::from_secs(60))
            .then_remove();
        let task = Tasks::one_time(name.as_str())
            .on_failure(failure_handler)
            .execute(move |_, _| {
                counter.fetch_add(1, Ordering::SeqCst);
                async { TaskResult::Err("Failed!".into()) }
            });
        let scheduler = started(&ctx, vec![AnyTask::of(task)], &clock).await;
        schedule(&scheduler, &instance(&name, "1"), clock.now()).await;
        run(&scheduler).await;
        // 15 minutes, to see that it ran no more than it should
        for _ in 1..=15 {
            clock.set(clock.now() + TimeDelta::minutes(1));
            run(&scheduler).await;
        }
        let expected = usize::try_from(max_retries_allowed).unwrap() + 1;
        assert_eq!(
            handler.times_executed(),
            expected,
            "the first run, then {max_retries_allowed} retries"
        );
    }
}

/// A one-time task that writes down the execution time of each run and fails the first nine.
fn failing_nine_times(
    name: &str,
    failure_handler: impl FailureHandler<()> + 'static,
    execution_times: &Arc<Mutex<Vec<Instant>>>,
) -> AnyTask {
    let execution_times = execution_times.clone();
    let task = Tasks::one_time(name)
        .on_failure(failure_handler)
        .execute(move |_, context| {
            let mut times = execution_times.lock().unwrap();
            times.push(context.execution().execution_time);
            let outcome: TaskResult = if times.len() < 10 {
                Err("Failed!".into())
            } else {
                Ok(())
            };
            async move { outcome }
        });
    AnyTask::of(task)
}

/// Runs the first execution, then 80 minutes, a minute at a time; the execution times seen.
async fn eighty_minutes_of_retries(
    ctx: &Ctx,
    task: AnyTask,
    name: &str,
    execution_times: &Arc<Mutex<Vec<Instant>>>,
) -> (Instant, Vec<Instant>) {
    let clock = Arc::new(SettableClock::new());
    let scheduler = started(ctx, vec![task], &clock).await;
    let first_execution = clock.now();
    schedule(&scheduler, &instance(name, "1"), first_execution).await;
    run(&scheduler).await;
    for _ in 1..=80 {
        clock.set(clock.now() + TimeDelta::minutes(1));
        run(&scheduler).await;
    }
    let seen = execution_times.lock().unwrap().clone();
    (first_execution, seen)
}

/// `milliseconds`, rounded as Java's `Math.round` does.
fn rounded(milliseconds: f64) -> i64 {
    let rounded = (milliseconds + 0.5).floor();
    format!("{rounded}").parse().unwrap()
}

async fn should_reschedule_failure_on_exponential_backoff_with_default_rate(ctx: Ctx) {
    let name = "exponential-defaults-task";
    let expected_sleep_duration = Duration::from_secs(60);
    let execution_times = Arc::default();
    let backoff = ExponentialBackoffFailureHandler::new(expected_sleep_duration);
    let task = failing_nine_times(name, backoff, &execution_times);
    let (first_execution, execution_times) =
        eighty_minutes_of_retries(&ctx, task, name, &execution_times).await;
    assert_eq!(execution_times.len(), 10);
    // the first run went by the schedule, not the backoff
    for (i, execution_time) in execution_times.iter().enumerate().skip(1) {
        let exponent = i32::try_from(i - 1).unwrap();
        let retry_duration_ms = rounded(60_000.0 * 1.5f64.powi(exponent));
        let schedule_time_difference_from_first_call =
            (*execution_time - first_execution).num_seconds();
        assert!(schedule_time_difference_from_first_call >= 60 - 1);
        assert!(
            schedule_time_difference_from_first_call >= (retry_duration_ms - 1000).div_euclid(1000)
        );
    }
}

async fn should_reschedule_failure_on_exponential_backoff_with_defined_rate(ctx: Ctx) {
    let name = "exponential-custom-rate-task";
    let custom_rate = 1.4;
    let expected_sleep_duration = Duration::from_secs(60);
    let execution_times = Arc::default();
    let backoff = ExponentialBackoffFailureHandler::with_rate(expected_sleep_duration, custom_rate);
    let task = failing_nine_times(name, backoff, &execution_times);
    let (first_execution, execution_times) =
        eighty_minutes_of_retries(&ctx, task, name, &execution_times).await;
    assert_eq!(execution_times.len(), 10);
    let mut last_schedule_time_difference_from_first_call = TimeDelta::zero();
    for (i, execution_time) in execution_times.iter().enumerate().skip(1) {
        let exponent = i32::try_from(i - 1).unwrap();
        let retry_duration_ms = rounded(60_000.0 * custom_rate.powi(exponent));
        let expected_time_difference_from_first_call = TimeDelta::milliseconds(retry_duration_ms)
            + last_schedule_time_difference_from_first_call;
        last_schedule_time_difference_from_first_call = *execution_time - first_execution;
        let seconds = last_schedule_time_difference_from_first_call.num_seconds();
        assert!(seconds >= 60 - 1);
        assert!(
            seconds
                >= (expected_time_difference_from_first_call - TimeDelta::seconds(1)).num_seconds()
        );
    }
}

// --------------------------------------------------------------- Java's DeadExecutionsTest

const POLLING_LIMIT: usize = 10_000;

/// Java's `DeadExecutionsTest.ReviveDead`: counts, then revives.
struct ReviveDead {
    times_called: Arc<AtomicUsize>,
    revive: ReviveDeadExecution,
}

impl DeadExecutionHandler<()> for ReviveDead {
    fn dead_execution<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<()>,
    ) -> HandlerFuture<'a> {
        self.times_called.fetch_add(1, Ordering::SeqCst);
        self.revive
            .dead_execution(execution_complete, execution_operations)
    }
}

/// Java's `DeadExecutionsTest.NonCompletingTask`: counts its runs and fails, and its failure
/// handler does nothing, so the row stays picked; a dead one is revived through `revived`.
fn non_completing(name: &str, runs: &Counting, revived: &Arc<AtomicUsize>) -> AnyTask {
    let counter = runs.0.clone();
    let leave_it = handler_fn::<(), _>(|_, _| Box::pin(async { Ok(()) }));
    let revive_dead = ReviveDead {
        times_called: revived.clone(),
        revive: ReviveDeadExecution,
    };
    let task = Tasks::one_time(name)
        .on_failure(leave_it)
        .on_dead_execution(revive_dead)
        .execute(move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            async { TaskResult::Err("simulated unexpected exception".into()) }
        });
    AnyTask::of(task)
}

async fn scheduler_should_handle_dead_executions(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let one_time = Counting::default().one_time("OneTime");
    let revived = Arc::new(AtomicUsize::new(0));
    let non_completing = non_completing("NonCompleting", &Counting::default(), &revived);
    let tasks = vec![one_time, non_completing];
    // Java's repository, picking as another scheduler
    let resolver = TaskResolver::new(SchedulerListeners::noop(), clock.clone(), tasks.clone());
    let repository = ctx.repository(Arc::new(resolver.unwrap()), false).await;
    let scheduler = started(&ctx, tasks, &clock).await;
    let now = clock.now();
    schedule(
        &scheduler,
        &instance("OneTime", "id1"),
        now - TimeDelta::days(1),
    )
    .await;
    let due = repository.get_due(now, POLLING_LIMIT).await.unwrap();
    assert_eq!(due.len(), 1);
    let picked = repository.pick(&due[0], now).await.unwrap();
    let picked = picked.expect("picked");
    let an_hour_ago = now - TimeDelta::hours(1);
    assert!(
        repository
            .update_heartbeat(&picked, an_hour_ago)
            .await
            .unwrap()
    );
    scheduler.run_dead_execution_detection().await.unwrap();
    let rescheduled = repository.get_execution("OneTime", "id1").await.unwrap();
    let rescheduled = rescheduled.expect("still there");
    assert!(!rescheduled.picked);
    assert_eq!(rescheduled.picked_by, None);
    let due = repository.get_due(Utc::now(), POLLING_LIMIT).await.unwrap();
    assert_eq!(due.len(), 1);
}

async fn scheduler_should_detect_dead_execution_that_never_updated_heartbeat(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let one_time = Counting::default().one_time("OneTime");
    let non_completing_runs = Counting::default();
    let revived = Arc::new(AtomicUsize::new(0));
    let non_completing = non_completing("NonCompleting", &non_completing_runs, &revived);
    let scheduler = started(&ctx, vec![one_time, non_completing], &clock).await;
    clock.set(Utc::now() - TimeDelta::hours(1));
    let one_hour_ago = clock.now();
    schedule(&scheduler, &instance("NonCompleting", "id1"), one_hour_ago).await;
    run(&scheduler).await;
    assert_eq!(non_completing_runs.times_executed(), 1);
    run(&scheduler).await;
    assert_eq!(
        non_completing_runs.times_executed(),
        1,
        "it is still picked"
    );
    clock.set(Utc::now());
    scheduler.run_dead_execution_detection().await.unwrap();
    assert_eq!(revived.load(Ordering::SeqCst), 1);
    clock.set(Utc::now());
    run(&scheduler).await;
    assert_eq!(non_completing_runs.times_executed(), 2);
}

// -------------------------------------------------------------- Java's CompatibilityTest

async fn test_compatibility_manual_scheduler(ctx: Ctx) {
    // Java repeats it five times, its handler taking 200 ms a run; the run is over when the call
    // returns
    for repetition in 1..=5 {
        let clock = Arc::new(SettableClock::new());
        let times_executed = Arc::new(AtomicUsize::new(0));
        let counter = times_executed.clone();
        let one_time = Tasks::one_time("oneTime").execute(move |_, _| {
            let counter = counter.clone();
            async move {
                tokio::time::sleep(Duration::from_millis(200)).await;
                counter.fetch_add(1, Ordering::SeqCst);
                TaskResult::Ok(())
            }
        });
        let scheduler = manual(&ctx, vec![AnyTask::of(one_time)], &clock)
            .jdbc_customization(ctx.customization())
            .build()
            .await
            .unwrap();
        let truncated = clock.now().with_nanosecond(0).unwrap();
        schedule(&scheduler, &instance("oneTime", "1"), truncated).await;
        run(&scheduler).await;
        assert_eq!(
            times_executed.load(Ordering::SeqCst),
            1,
            "repetition {repetition}"
        );
    }
}

// ----------------------------------------------------------- Java's DisabledCronTaskTest

async fn should_remove_existing_executions_for_tasks_with_disabled_schedule(ctx: Ctx) {
    let clock = at_eight_on_the_date();
    let noon = Schedules::cron("0 0 12 * * ?").unwrap();
    let recurring_task = Tasks::recurring(RECURRING_A, noon).execute(do_nothing);
    let scheduler = manual(&ctx, Vec::new(), &clock)
        .start_task(recurring_task)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    scheduler.stop().await;
    assert!(found(&scheduler, RECURRING_A, RECURRING).await.is_some());

    let disabled = Schedules::cron("-").unwrap();
    let disabled_recurring_task = Tasks::recurring(RECURRING_A, disabled).execute(do_nothing);
    let restarted_scheduler = manual(&ctx, Vec::new(), &clock)
        .start_task(disabled_recurring_task)
        .build()
        .await
        .unwrap();
    restarted_scheduler.start().await;
    restarted_scheduler.stop().await;
    assert!(found(&scheduler, RECURRING_A, RECURRING).await.is_none());

    restarted_scheduler.start().await;
    assert!(found(&scheduler, RECURRING_A, RECURRING).await.is_none());
}

// ------------------------------------------------------------ Java's DeleteUnresolvedTest

async fn count_executions(scheduler: &ManualScheduler) -> usize {
    let all = ScheduledExecutionsFilter::all();
    let rows = scheduler
        .client()
        .get_scheduled_executions_with_filter(&all);
    rows.await.unwrap().len()
}

async fn should_delete_executions_with_old_unresolved_tasknames(ctx: Ctx) {
    let clock = at_eight_on_the_date();
    let testable_listener = Arc::new(InOrder::default());
    // it does not know the task 'onetime'
    let scheduler = manual(&ctx, Vec::new(), &clock)
        .add_scheduler_listener(testable_listener.clone())
        .build()
        .await
        .unwrap();
    schedule(&scheduler, &instance("onetime", "id1"), clock.now()).await;
    let unresolved_tasks = || testable_listener.count("UNRESOLVED_TASK");
    assert_eq!(unresolved_tasks(), 0);
    run(&scheduler).await;
    assert_eq!(unresolved_tasks(), 1);
    assert_eq!(count_executions(&scheduler).await, 1);
    scheduler.run_dead_execution_detection().await.unwrap();
    assert_eq!(count_executions(&scheduler).await, 1);
    clock.set(clock.now() + TimeDelta::days(30));
    scheduler.run_dead_execution_detection().await.unwrap();
    assert_eq!(count_executions(&scheduler).await, 0);
    scheduler.run_dead_execution_detection().await.unwrap();
}

// -------------------------------------------------------------- Java's SchedulerClientTest

async fn should_be_able_to_schedule_other_executions_from_an_executionhandler(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let one_time_a = Counting::default();
    // Java's `ScheduleAnotherTaskHandler`
    let schedule_another_runs = Arc::new(AtomicUsize::new(0));
    let counter = schedule_another_runs.clone();
    let second_task_at = clock.now() + TimeDelta::seconds(1);
    let schedule_another = Tasks::one_time("ScheduleAnotherTask").execute(move |_, context| {
        let counter = counter.clone();
        async move {
            let second_task = TaskInstance::new("OneTimeA", "secondTask", ());
            let client = context.scheduler_client();
            client
                .schedule_if_not_exists(&second_task, second_task_at)
                .await?;
            counter.fetch_add(1, Ordering::SeqCst);
            TaskResult::Ok(())
        }
    });
    let tasks = vec![
        one_time_a.one_time("OneTimeA"),
        AnyTask::of(schedule_another),
    ];
    let scheduler = started(&ctx, tasks, &clock).await;
    schedule(
        &scheduler,
        &instance("ScheduleAnotherTask", "1"),
        clock.now(),
    )
    .await;
    run(&scheduler).await;
    assert_eq!(schedule_another_runs.load(Ordering::SeqCst), 1);
    assert_eq!(one_time_a.times_executed(), 0);
    scheduler.tick(Duration::from_secs(1));
    run(&scheduler).await;
    assert_eq!(one_time_a.times_executed(), 1);
}

// ------------------------------------------------------- Java's DynamicRecurringTaskTest

async fn should_schedule_multiple_instances_with_different_schedules(ctx: Ctx) {
    type Data = PlainScheduleAndData<Daily>;
    let clock = at_eight_on_the_date();
    let task_name = "dynamic-recurring";
    let task =
        Arc::new(Tasks::recurring_with_persistent_schedule::<Data>(task_name).execute(do_nothing));
    let scheduler = manual(&ctx, vec![AnyTask::of(task.clone())], &clock)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let daily = |at| PlainScheduleAndData::new(Schedules::daily([at]).unwrap());
    let schedule1 = daily(time(23, 51));
    let schedule2 = daily(time(23, 50));
    let schedule3 = daily(time(23, 55));
    let client = scheduler.client();
    for (id, schedule) in [("id1", &schedule1), ("id2", &schedule2)] {
        let instance = task.schedulable_instance_with_data(id, schedule.clone());
        let added = client.schedule_if_not_exists_schedulable(&instance).await;
        assert!(added.unwrap());
    }
    let at_23_51 = on_the_date(time(23, 51));
    assert_scheduled(&scheduler, task_name, "id1", at_23_51, Some(&schedule1)).await;
    let at_23_50 = on_the_date(time(23, 50));
    assert_scheduled(&scheduler, task_name, "id2", at_23_50, Some(&schedule2)).await;

    let instance = task.schedulable_instance_with_data("id1", schedule3.clone());
    assert!(client.reschedule_schedulable(&instance).await.unwrap());
    let at_23_55 = on_the_date(time(23, 55));
    assert_scheduled(&scheduler, task_name, "id1", at_23_55, Some(&schedule3)).await;
}

/// Java's `DynamicRecurringTaskTest.PersistentFixedDelaySchedule`: a fixed delay and a number.
type PersistentFixedDelaySchedule = PlainScheduleAndData<FixedDelay, i32>;

/// Java's `PersistentFixedDelaySchedule.returnIncremented`.
fn return_incremented(data: &PersistentFixedDelaySchedule) -> PersistentFixedDelaySchedule {
    let number = data.data().copied().unwrap_or_default();
    PlainScheduleAndData::of(*data.schedule(), number + 1)
}

async fn should_support_statechanging_tasks(ctx: Ctx) {
    let clock = at_eight_on_the_date();
    let every_ten_seconds = FixedDelay::of(Duration::from_secs(10)).unwrap();
    let schedule_and_data1 = PlainScheduleAndData::of(every_ten_seconds, 1);
    let task_name = "dynamic-recurring";
    let task = Tasks::recurring_with_persistent_schedule::<PersistentFixedDelaySchedule>(task_name)
        .execute_stateful(|task_instance, _| {
            let next = return_incremented(task_instance.data());
            async move { TaskResult::Ok(next) }
        });
    let task = Arc::new(task);
    let scheduler = manual(&ctx, vec![AnyTask::of(task.clone())], &clock)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let instance = task.schedulable_instance_with_data("id1", schedule_and_data1.clone());
    let client = scheduler.client();
    assert!(
        client
            .schedule_if_not_exists_schedulable(&instance)
            .await
            .unwrap()
    );
    // a fixed delay's first time is now
    let now = clock.now();
    assert_scheduled(&scheduler, task_name, "id1", now, Some(&schedule_and_data1)).await;
    run(&scheduler).await;
    let ten_seconds_on = clock.now() + TimeDelta::seconds(10);
    let incremented = return_incremented(&schedule_and_data1);
    assert_scheduled(
        &scheduler,
        task_name,
        "id1",
        ten_seconds_on,
        Some(&incremented),
    )
    .await;
}

// --------------------------------------------------- Java's MaxRetriesFailureHandlerTest

const RETRY_INTERVAL: Duration = Duration::from_secs(1);
const TICK: Duration = Duration::from_secs(2);
/// Java's `TestTasks.ONETIME`.
const ONETIME: &str = "task-onetime";

/// Java's `setupSchedulerAndFailingTask`: a one-time task that always fails, handled by
/// `failure_handler`, and its instance "1" due now, on a manual scheduler built but not started.
async fn setup_scheduler_and_failing_task(
    ctx: &Ctx,
    clock: &Arc<SettableClock>,
    failure_handler: impl FailureHandler<()> + 'static,
) -> ManualScheduler {
    let task = Tasks::one_time(ONETIME)
        .on_failure(failure_handler)
        .execute(|_, _| async { TaskResult::Err("simulated failure".into()) });
    let scheduler = manual(ctx, vec![AnyTask::of(task)], clock)
        .build()
        .await
        .unwrap();
    schedule(&scheduler, &instance(ONETIME, "1"), clock.now()).await;
    scheduler
}

/// Java's `runTimes`: a run, then the clock moved past the retry interval, `times` times.
async fn run_times(scheduler: &ManualScheduler, times: usize) {
    for _ in 0..times {
        run(scheduler).await;
        scheduler.tick(TICK);
    }
}

async fn max_retries_then_remove_should_remove_after_max_failures(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let invoked = Arc::new(AtomicBool::new(false));
    let callback_tracker = invoked.clone();
    let failure_handler = max_retries::<()>(3)
        .retry_every(RETRY_INTERVAL)
        .then_remove_with(move |_: &ExecutionComplete| {
            callback_tracker.store(true, Ordering::SeqCst);
        });
    let scheduler = setup_scheduler_and_failing_task(&ctx, &clock, failure_handler).await;
    run_times(&scheduler, 3).await;
    assert!(found(&scheduler, ONETIME, "1").await.is_some());
    assert!(!invoked.load(Ordering::SeqCst));
    run_times(&scheduler, 1).await;
    assert!(found(&scheduler, ONETIME, "1").await.is_none());
    assert!(invoked.load(Ordering::SeqCst));
}

async fn max_retries_then_callback_should_run_when_max_exceeded(ctx: Ctx) {
    let clock = Arc::new(SettableClock::new());
    let tomorrow = clock.now() + TimeDelta::days(1);
    let invoked = Arc::new(AtomicBool::new(false));
    let callback_tracker = invoked.clone();
    let then = handler_fn::<(), _>(move |complete, operations| {
        callback_tracker.store(true, Ordering::SeqCst);
        Box::pin(operations.reschedule(complete, tomorrow))
    });
    let failure_handler = max_retries::<()>(2).retry_every(RETRY_INTERVAL).then(then);
    let scheduler = setup_scheduler_and_failing_task(&ctx, &clock, failure_handler).await;
    run_times(&scheduler, 3).await;
    let execution = found(&scheduler, ONETIME, "1").await.expect("scheduled");
    assert_eq!(execution.execution_time(), tomorrow);
    assert!(invoked.load(Ordering::SeqCst));
}

// ------------------------------------------------------ Java's RecurringTaskScheduleTest

async fn should_have_starttime_according_to_schedule_by_default(ctx: Ctx) {
    let clock = at_eight_on_the_date();
    let daily = Schedules::daily([time(23, 59)]).unwrap();
    let recurring_task = Tasks::recurring(RECURRING_A, daily).execute(do_nothing);
    let scheduler = manual(&ctx, Vec::new(), &clock)
        .start_task(recurring_task)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let at_23_59 = on_the_date(time(23, 59));
    assert_scheduled::<()>(&scheduler, RECURRING_A, RECURRING, at_23_59, None).await;
}

async fn should_have_starttime_now_if_overridden_by_schedule(ctx: Ctx) {
    let clock = at_eight_on_the_date();
    let hourly = Schedules::fixed_delay(Duration::from_secs(60 * 60)).unwrap();
    let recurring_task = Tasks::recurring(RECURRING_A, hourly).execute(do_nothing);
    let scheduler = manual(&ctx, Vec::new(), &clock)
        .start_task(recurring_task)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    let at_eight = on_the_date(time(8, 0));
    assert_scheduled::<()>(&scheduler, RECURRING_A, RECURRING, at_eight, None).await;
}

/// A deploy of [`RECURRING_A`] on `schedule` with `initial_data`, as Java's tests restart: a
/// fresh manual scheduler over the case's table, started.
async fn deploy_recurring_a<T>(
    ctx: &Ctx,
    clock: &Arc<SettableClock>,
    schedule: Daily,
    initial_data: Option<T>,
) -> ManualScheduler
where
    T: serde::Serialize + DeserializeOwned + Send + Sync + 'static,
{
    let builder = Tasks::recurring_with_data::<T>(RECURRING_A, schedule);
    let builder = match initial_data {
        Some(initial_data) => builder.initial_data(initial_data),
        None => builder,
    };
    let recurring_task = builder.execute(do_nothing);
    let scheduler = manual(ctx, Vec::new(), clock)
        .start_task(recurring_task)
        .build()
        .await
        .unwrap();
    scheduler.start().await;
    scheduler
}

async fn should_update_preexisting_exeutions_with_new_schedule_if_new_next_execution_time_before_preexisting(
    ctx: Ctx,
) {
    let clock = at_eight_on_the_date();
    let daily = Schedules::daily([time(23, 59)]).unwrap();
    let scheduler = deploy_recurring_a::<()>(&ctx, &clock, daily, None).await;
    let at_23_59 = on_the_date(time(23, 59));
    assert_scheduled::<()>(&scheduler, RECURRING_A, RECURRING, at_23_59, None).await;
    // an additional time in the daily schedule; restarted, with the execution already there
    let new_schedule = Schedules::daily([time(12, 0), time(23, 59)]).unwrap();
    let scheduler_updated_task = deploy_recurring_a::<()>(&ctx, &clock, new_schedule, None).await;
    let at_noon = on_the_date(time(12, 0));
    assert_scheduled::<()>(
        &scheduler_updated_task,
        RECURRING_A,
        RECURRING,
        at_noon,
        None,
    )
    .await;
}

async fn should_update_preexisting_exeutions_with_new_deterministic_schedule_if_new_next_execution_time_after_preexisting(
    ctx: Ctx,
) {
    let clock = at_eight_on_the_date();
    let daily = Schedules::daily([time(12, 0)]).unwrap();
    let scheduler = deploy_recurring_a::<()>(&ctx, &clock, daily, None).await;
    let at_noon = on_the_date(time(12, 0));
    assert_scheduled::<()>(&scheduler, RECURRING_A, RECURRING, at_noon, None).await;
    let new_schedule = Schedules::daily([time(23, 59)]).unwrap();
    let scheduler_updated_task = deploy_recurring_a::<()>(&ctx, &clock, new_schedule, None).await;
    // moved later, the schedule being deterministic
    let at_23_59 = on_the_date(time(23, 59));
    assert_scheduled::<()>(
        &scheduler_updated_task,
        RECURRING_A,
        RECURRING,
        at_23_59,
        None,
    )
    .await;
}

async fn should_not_update_data_of_preexisting_exeutions_even_if_rescheduling_because_of_updated_schedule(
    ctx: Ctx,
) {
    let clock = at_eight_on_the_date();
    let daily = Schedules::daily([time(23, 59)]).unwrap();
    let scheduler = deploy_recurring_a(&ctx, &clock, daily, Some(1)).await;
    let at_23_59 = on_the_date(time(23, 59));
    assert_scheduled(&scheduler, RECURRING_A, RECURRING, at_23_59, Some(&1)).await;
    let new_schedule = Schedules::daily([time(12, 0), time(23, 59)]).unwrap();
    let scheduler_updated_task = deploy_recurring_a(&ctx, &clock, new_schedule, Some(2)).await;
    let at_noon = on_the_date(time(12, 0));
    // moved, the data unchanged
    assert_scheduled(
        &scheduler_updated_task,
        RECURRING_A,
        RECURRING,
        at_noon,
        Some(&1),
    )
    .await;
}

// -------------------------------------------------------- ekbatan-py's test_testhelper.py

/// ekbatan-py's `NOW`: 2026-01-01 12:00 UTC.
fn py_now() -> Instant {
    Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
}

fn py_clock() -> Arc<SettableClock> {
    Arc::new(SettableClock::at(py_now()))
}

/// A one-time task "a-task" that writes down each instance it runs.
fn recording(ran: &Arc<Mutex<Vec<String>>>) -> AnyTask {
    let ran = ran.clone();
    AnyTask::of(Tasks::one_time("a-task").execute(move |instance, _| {
        ran.lock().unwrap().push(instance.id().to_owned());
        async { TaskResult::Ok(()) }
    }))
}

fn ran_so_far(ran: &Arc<Mutex<Vec<String>>>) -> Vec<String> {
    ran.lock().unwrap().clone()
}

async fn nothing_runs_until_it_is_asked_to(ctx: Ctx) {
    // which is the point: a test that fails does so at its assertion, not in a worker
    let ran = Arc::default();
    let scheduler = started(&ctx, vec![recording(&ran)], &py_clock()).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    assert!(ran_so_far(&ran).is_empty());
    run(&scheduler).await;
    assert_eq!(ran_so_far(&ran), ["an-id"]);
}

async fn work_in_the_future_is_not_due_yet(ctx: Ctx) {
    let ran = Arc::default();
    let scheduler = started(&ctx, vec![recording(&ran)], &py_clock()).await;
    let in_an_hour = py_now() + TimeDelta::hours(1);
    schedule(&scheduler, &instance("a-task", "an-id"), in_an_hour).await;
    run(&scheduler).await;
    assert!(ran_so_far(&ran).is_empty());
    scheduler.tick(Duration::from_secs(60 * 60));
    run(&scheduler).await;
    assert_eq!(ran_so_far(&ran), ["an-id"]);
}

async fn the_clock_can_be_set_outright(ctx: Ctx) {
    let scheduler = started(&ctx, Vec::new(), &py_clock()).await;
    let then = Utc.with_ymd_and_hms(2030, 6, 1, 0, 0, 0).unwrap();
    scheduler.set_time(then);
    assert_eq!(scheduler.clock().now(), then);
    assert_eq!(
        scheduler.client().clock().now(),
        then,
        "the clock it runs on"
    );
}

async fn it_runs_in_the_calling_task(ctx: Ctx) {
    // so the assertion on the next line sees the result, with nothing to wait for (ekbatan-py
    // checks the thread; here what runs is a tokio task, and a case's own body is not one, so it
    // runs in one of its own)
    let (here, seen) = tokio::spawn(async move {
        let seen: Arc<Mutex<Vec<Option<tokio::task::Id>>>> = Arc::default();
        let record = seen.clone();
        let task = Tasks::one_time("a-task").execute(move |_, _| {
            record.lock().unwrap().push(tokio::task::try_id());
            async { TaskResult::Ok(()) }
        });
        let scheduler = started(&ctx, vec![AnyTask::of(task)], &py_clock()).await;
        schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
        run(&scheduler).await;
        let seen = seen.lock().unwrap().clone();
        (tokio::task::try_id(), seen)
    })
    .await
    .unwrap();
    assert!(here.is_some());
    assert_eq!(seen, [here]);
}

async fn an_hour_of_backoff_asserted_without_waiting_an_hour(ctx: Ctx) {
    let clock = py_clock();
    let attempts: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let (record, time_now) = (attempts.clone(), clock.clone());
    let task = Tasks::one_time("a-task")
        .on_failure(OnFailureRetryLater::new(Duration::from_secs(60 * 60)))
        .execute(move |_, _| {
            record.lock().unwrap().push(time_now.now());
            async { TaskResult::Err("boom".into()) }
        });
    let scheduler = started(&ctx, vec![AnyTask::of(task)], &clock).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    let attempted = || attempts.lock().unwrap().clone();
    run(&scheduler).await;
    assert_eq!(attempted(), [py_now()]);
    run(&scheduler).await;
    assert_eq!(attempted(), [py_now()], "still backing off");
    scheduler.tick(Duration::from_secs(60 * 60));
    run(&scheduler).await;
    assert_eq!(attempted(), [py_now(), py_now() + TimeDelta::hours(1)]);
}

async fn a_recurring_task_schedules_itself_at_start(ctx: Ctx) {
    let hourly = FixedDelay::of(Duration::from_secs(60 * 60)).unwrap();
    let task = Tasks::recurring("a-task", hourly).execute(do_nothing);
    let scheduler = manual(&ctx, Vec::new(), &py_clock())
        .start_task(task)
        .start()
        .await
        .unwrap();
    let found = scheduler.client().get_scheduled_executions().await.unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].task_instance().id(), "recurring");
}

async fn and_reschedules_itself_after_each_run(ctx: Ctx) {
    let clock = py_clock();
    let runs: Arc<Mutex<Vec<Instant>>> = Arc::default();
    let (record, time_now) = (runs.clone(), clock.clone());
    let hourly = FixedDelay::of(Duration::from_secs(60 * 60)).unwrap();
    let task = Tasks::recurring("a-task", hourly).execute(move |_, _| {
        record.lock().unwrap().push(time_now.now());
        async { TaskResult::Ok(()) }
    });
    let scheduler = manual(&ctx, Vec::new(), &clock)
        .start_task(task)
        .start()
        .await
        .unwrap();
    run(&scheduler).await;
    scheduler.tick(Duration::from_secs(60 * 60));
    run(&scheduler).await;
    scheduler.tick(Duration::from_secs(60 * 60));
    run(&scheduler).await;
    let hour = TimeDelta::hours(1);
    let expected = [py_now(), py_now() + hour, py_now() + hour * 2];
    assert_eq!(*runs.lock().unwrap(), expected);
}

/// Picks the one due execution as a scheduler that then died would have, an hour ago on the
/// clock once it is moved on an hour.
async fn pick_the_due_one(scheduler: &ManualScheduler) {
    let repository = scheduler.client().task_repository();
    let due = repository.get_due(py_now(), 10).await.unwrap();
    assert_eq!(due.len(), 1);
    let picked = repository.pick(&due[0], py_now()).await.unwrap();
    assert!(picked.is_some());
}

async fn a_dead_execution_is_produced_without_killing_anything(ctx: Ctx) {
    let ran = Arc::default();
    let scheduler = started(&ctx, vec![recording(&ran)], &py_clock()).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    pick_the_due_one(&scheduler).await;
    // far enough past the heartbeat window that no living instance could still hold it
    scheduler.tick(Duration::from_secs(60 * 60));
    scheduler.run_dead_execution_detection().await.unwrap();
    run(&scheduler).await;
    assert_eq!(
        ran_so_far(&ran),
        ["an-id"],
        "revived and run by this instance"
    );
}

async fn a_task_that_refuses_revival_has_its_row_dropped(ctx: Ctx) {
    let task = Tasks::one_time("a-task")
        .on_dead_execution(CancelDeadExecution)
        .execute(do_nothing);
    let scheduler = started(&ctx, vec![AnyTask::of(task)], &py_clock()).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    pick_the_due_one(&scheduler).await;
    scheduler.tick(Duration::from_secs(60 * 60));
    scheduler.run_dead_execution_detection().await.unwrap();
    let all = ScheduledExecutionsFilter::all();
    let left = scheduler
        .client()
        .get_scheduled_executions_with_filter(&all);
    assert!(left.await.unwrap().is_empty());
}

async fn tasks_can_be_given_at_creation(ctx: Ctx) {
    // ekbatan-py reads the builder's list; there is none to read here, so the scheduler runs it
    let ran = Arc::default();
    let scheduler =
        TestHelper::create_manual_scheduler(ctx.data_source.clone(), vec![recording(&ran)])
            .table_name(&ctx.table)
            .clock(py_clock())
            .start()
            .await
            .unwrap();
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    run(&scheduler).await;
    assert_eq!(ran_so_far(&ran), ["an-id"]);
}

async fn starting_returns_a_started_scheduler(ctx: Ctx) {
    let built = manual(&ctx, Vec::new(), &py_clock()).build().await.unwrap();
    assert!(!built.scheduler_state().is_started(), "built, not started");
    let scheduler = started(&ctx, Vec::new(), &py_clock()).await;
    assert!(scheduler.scheduler_state().is_started());
}

async fn the_scheduler_is_named_manual(ctx: Ctx) {
    // so a row picked during a test is identifiable as one
    let picked_by: Arc<Mutex<Vec<Option<String>>>> = Arc::default();
    let record = picked_by.clone();
    let task = Tasks::one_time("a-task").execute(move |_, context| {
        let picker = context.execution().picked_by.clone();
        record.lock().unwrap().push(picker);
        async { TaskResult::Ok(()) }
    });
    let scheduler = started(&ctx, vec![AnyTask::of(task)], &py_clock()).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    run(&scheduler).await;
    assert_eq!(*picked_by.lock().unwrap(), [Some("manual".to_owned())]);
}

async fn it_is_a_client_too(ctx: Ctx) {
    let scheduler = started(&ctx, Vec::new(), &py_clock()).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    let all = ScheduledExecutionsFilter::all();
    let found = scheduler
        .client()
        .get_scheduled_executions_with_filter(&all);
    assert_eq!(found.await.unwrap().len(), 1);
}

/// ekbatan-py's `_deploy`: a recurring task "nightly" on `schedule`, deployed as a fresh manual
/// scheduler over the case's table, started (a restart is just that). The time of its row, if it
/// has one.
async fn deploy(ctx: &Ctx, schedule: impl IntoSchedule) -> Option<Instant> {
    let task = Tasks::recurring("nightly", schedule).execute(do_nothing);
    let scheduler = manual(ctx, Vec::new(), &py_clock())
        .start_task(task)
        .start()
        .await
        .unwrap();
    let all = ScheduledExecutionsFilter::all();
    let rows = scheduler
        .client()
        .get_scheduled_executions_with_filter(&all);
    rows.await.unwrap().first().map(|row| row.execution_time())
}

fn daily_utc(hour: u32) -> Daily {
    Schedules::daily_in_zone(ZoneId::utc(), [time(hour, 0)]).unwrap()
}

async fn an_unchanged_schedule_leaves_the_row_alone(ctx: Ctx) {
    let first = deploy(&ctx, daily_utc(8)).await;
    assert!(first.is_some());
    assert_eq!(deploy(&ctx, daily_utc(8)).await, first);
}

async fn a_changed_deterministic_schedule_moves_the_row(ctx: Ctx) {
    // cron and daily are deterministic: a different answer means somebody edited the code, so
    // the row follows
    deploy(&ctx, daily_utc(8)).await;
    let moved = deploy(&ctx, daily_utc(9)).await;
    assert_eq!(
        moved,
        Some(Utc.with_ymd_and_hms(2026, 1, 2, 9, 0, 0).unwrap())
    );
}

async fn a_non_deterministic_schedule_never_pushes_the_row_later(ctx: Ctx) {
    // the rule that stops a service that restarts often from never running anything: a fixed
    // delay worked out again at every start would walk the execution into the future for ever
    let before = deploy(&ctx, daily_utc(9)).await;
    let a_week = FixedDelay::of(Duration::from_secs(7 * 24 * 60 * 60)).unwrap();
    let after = deploy(&ctx, a_week).await;
    assert!(before.is_some());
    assert_eq!(
        after, before,
        "a fixed delay pushed the execution further away"
    );
}

async fn but_it_does_move_the_row_earlier(ctx: Ctx) {
    // shortening the delay takes effect, or the change would be ignored
    let before = deploy(&ctx, daily_utc(9)).await.unwrap();
    let thirty_seconds = FixedDelay::of(Duration::from_secs(30)).unwrap();
    let after = deploy(&ctx, thirty_seconds).await.unwrap();
    assert!(after < before);
    assert_eq!(after, py_now() + TimeDelta::seconds(30));
}

async fn disabling_the_schedule_removes_the_row(ctx: Ctx) {
    // so a task can be switched off in configuration without deleting it by hand
    assert!(deploy(&ctx, daily_utc(8)).await.is_some());
    assert_eq!(deploy(&ctx, DisabledSchedule).await, None);
}

async fn and_a_disabled_schedule_creates_nothing(ctx: Ctx) {
    assert_eq!(deploy(&ctx, DisabledSchedule).await, None);
}

// ------------------------------------------------------------------------------ the port's own

/// Writes down, in order, each run as it ends and each poll as it is reported.
#[derive(Default)]
struct InOrder(Mutex<Vec<String>>);

impl InOrder {
    fn seen(&self) -> Vec<String> {
        self.0.lock().unwrap().clone()
    }

    fn count(&self, what: &str) -> usize {
        self.seen().iter().filter(|seen| *seen == what).count()
    }
}

impl SchedulerListener for InOrder {
    fn on_execution_complete(&self, execution_complete: &ExecutionComplete) {
        let instance = execution_complete
            .execution()
            .task_instance
            .task_and_instance();
        self.0.lock().unwrap().push(format!("ran {instance}"));
    }

    fn on_scheduler_event(&self, event_type: SchedulerEventType) {
        self.0.lock().unwrap().push(format!("{event_type}"));
    }
}

/// Counts the runs a stats registry hears of.
#[derive(Default)]
struct CompletedRuns(AtomicUsize);

impl StatsRegistry for CompletedRuns {
    fn register_execution_event(&self, event: ExecutionStatsEvent) {
        if event == ExecutionStatsEvent::Completed {
            self.0.fetch_add(1, Ordering::SeqCst);
        }
    }
}

async fn the_poll_reports_after_its_runs_and_listeners_and_the_registry_hear_them(ctx: Ctx) {
    // as in Java, whose executor runs each one as it is handed over, the poll is reported once
    // its runs are over; the builder's listeners hear the runs (Java's hear only the resolver)
    let in_order = Arc::new(InOrder::default());
    let stats = Arc::new(CompletedRuns::default());
    let handler = Counting::default();
    let scheduler = manual(&ctx, vec![handler.one_time("a-task")], &py_clock())
        .add_scheduler_listener(in_order.clone())
        .stats_registry(stats.clone())
        .start()
        .await
        .unwrap();
    for id in ["1", "2"] {
        schedule(&scheduler, &instance("a-task", id), py_now()).await;
    }
    run(&scheduler).await;
    let expected = ["ran a-task_1", "ran a-task_2", "RAN_EXECUTE_DUE"];
    assert_eq!(in_order.seen(), expected);
    assert_eq!(stats.0.load(Ordering::SeqCst), 2);
}

/// A one-time task "a-task" whose run of "1" writes down whether "2" is picked by then.
fn looking_at_the_second(second_picked: &Arc<Mutex<Option<bool>>>) -> AnyTask {
    let second_picked = second_picked.clone();
    AnyTask::of(Tasks::one_time("a-task").execute(move |instance, context| {
        let second_picked = second_picked.clone();
        async move {
            if instance.id() == "1" {
                let second = StandardTaskInstanceId::of("a-task", "2");
                let client = context.scheduler_client();
                let second = client.get_scheduled_execution(&second).await?;
                let picked = second.expect("the second is still there").is_picked();
                *second_picked.lock().unwrap() = Some(picked);
            }
            TaskResult::Ok(())
        }
    }))
}

/// Polls `scheduler` once for "1" (due first) and "2"; whether "2" was picked while "1" ran.
async fn the_second_picked_while_the_first_runs(
    scheduler: &ManualScheduler,
    second_picked: &Arc<Mutex<Option<bool>>>,
    in_order: &InOrder,
) -> bool {
    let first_at = py_now() - TimeDelta::seconds(1);
    schedule(scheduler, &instance("a-task", "1"), first_at).await;
    schedule(scheduler, &instance("a-task", "2"), py_now()).await;
    run(scheduler).await;
    let expected = ["ran a-task_1", "ran a-task_2", "RAN_EXECUTE_DUE"];
    assert_eq!(in_order.seen(), expected);
    let left = scheduler.client().get_scheduled_executions().await.unwrap();
    assert!(left.is_empty());
    second_picked.lock().unwrap().expect("the first ran")
}

async fn fetch_picks_each_one_at_its_turn(ctx: Ctx) {
    // the default, as in Java: each fetched execution is picked when its turn comes
    let (second_picked, in_order) = (Arc::default(), Arc::new(InOrder::default()));
    let scheduler = manual(
        &ctx,
        vec![looking_at_the_second(&second_picked)],
        &py_clock(),
    )
    .add_scheduler_listener(in_order.clone())
    .start()
    .await
    .unwrap();
    let picked = the_second_picked_while_the_first_runs(&scheduler, &second_picked, &in_order);
    assert!(!picked.await);
}

async fn lock_and_fetch_picks_them_all_before_running_them(ctx: Ctx) {
    if !ctx.supports_lock_and_fetch() {
        return; // MariaDB has no SKIP LOCKED; the builder refuses it there
    }
    let (second_picked, in_order) = (Arc::default(), Arc::new(InOrder::default()));
    let scheduler = manual(
        &ctx,
        vec![looking_at_the_second(&second_picked)],
        &py_clock(),
    )
    .polling_strategy(PollingStrategyConfig::DEFAULT_SELECT_FOR_UPDATE)
    .add_scheduler_listener(in_order.clone())
    .start()
    .await
    .unwrap();
    let picked = the_second_picked_while_the_first_runs(&scheduler, &second_picked, &in_order);
    assert!(picked.await);
}

async fn priority_orders_the_runs_when_enabled(ctx: Ctx) {
    let in_order = Arc::new(InOrder::default());
    let handler = Counting::default();
    let scheduler = manual(&ctx, vec![handler.one_time("a-task")], &py_clock())
        .enable_priority()
        .add_scheduler_listener(in_order.clone())
        .start()
        .await
        .unwrap();
    let low = TaskInstance::with_priority("a-task", "low", (), Priority::LOW);
    let high = TaskInstance::with_priority("a-task", "high", (), Priority::HIGH);
    // the low one is due first: by time alone, it would run first
    schedule(&scheduler, &low, py_now() - TimeDelta::seconds(60)).await;
    schedule(&scheduler, &high, py_now()).await;
    run(&scheduler).await;
    let expected = ["ran a-task_high", "ran a-task_low", "RAN_EXECUTE_DUE"];
    assert_eq!(in_order.seen(), expected);
}

/// Writes "before" and "after" around each run it wraps.
#[derive(Default)]
struct Around(Mutex<Vec<String>>);

impl ExecutionInterceptor for Around {
    fn execute<'a>(
        &'a self,
        task_instance: TaskInstance<TaskData>,
        execution_context: ExecutionContext,
        chain: ExecutionChain<'a>,
    ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>> {
        Box::pin(async move {
            let id = task_instance.id().to_owned();
            self.0.lock().unwrap().push(format!("before {id}"));
            let result = chain.proceed(task_instance, execution_context).await;
            self.0.lock().unwrap().push(format!("after {id}"));
            result
        })
    }
}

async fn an_interceptor_wraps_each_run(ctx: Ctx) {
    let around = Arc::new(Around::default());
    let handler = Counting::default();
    let scheduler = manual(&ctx, vec![handler.one_time("a-task")], &py_clock())
        .add_execution_interceptor(around.clone())
        .start()
        .await
        .unwrap();
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 1);
    assert_eq!(*around.0.lock().unwrap(), ["before an-id", "after an-id"]);
}

/// JSON with a mark in front, so its bytes can be told from the default's.
#[derive(Debug)]
struct Marked;

impl Serializer for Marked {
    fn serialize(&self, data: &serde_json::Value) -> Result<Vec<u8>, Error> {
        let mut bytes = b"marked:".to_vec();
        bytes.extend(JsonSerializer.serialize(data)?);
        Ok(bytes)
    }

    fn deserialize(&self, bytes: &[u8]) -> Result<serde_json::Value, Error> {
        let json = bytes.strip_prefix(b"marked:").expect("marked");
        JsonSerializer.deserialize(json)
    }
}

async fn the_serializer_given_writes_and_reads_the_data(ctx: Ctx) {
    let received = Arc::new(Mutex::new(Vec::new()));
    let record = received.clone();
    let saving = Tasks::one_time_with_data::<String>("saving").execute(move |instance, _| {
        record.lock().unwrap().push(instance.data().clone());
        async { TaskResult::Ok(()) }
    });
    let scheduler = manual(&ctx, vec![AnyTask::of(saving)], &py_clock())
        .serializer(Marked)
        .start()
        .await
        .unwrap();
    let with_data = TaskInstance::new("saving", "an-id", "the data".to_owned());
    let client = scheduler.client();
    assert!(
        client
            .schedule_if_not_exists(&with_data, py_now())
            .await
            .unwrap()
    );
    let row = found(&scheduler, "saving", "an-id")
        .await
        .expect("scheduled");
    assert_eq!(row.raw_data(), Some(&b"marked:\"the data\""[..]));
    run(&scheduler).await;
    assert_eq!(*received.lock().unwrap(), ["the data"]);
}

async fn unresolved_rows_go_after_the_time_given(ctx: Ctx) {
    // 14 days unless given
    let scheduler = manual(&ctx, Vec::new(), &py_clock())
        .delete_unresolved_after(Duration::from_secs(60 * 60))
        .start()
        .await
        .unwrap();
    schedule(&scheduler, &instance("unknown", "an-id"), py_now()).await;
    run(&scheduler).await; // it learns the task is unknown
    scheduler.tick(Duration::from_secs(30 * 60));
    scheduler.run_dead_execution_detection().await.unwrap();
    assert_eq!(count_executions(&scheduler).await, 1);
    scheduler.tick(Duration::from_secs(31 * 60));
    scheduler.run_dead_execution_detection().await.unwrap();
    assert_eq!(count_executions(&scheduler).await, 0);
}

async fn a_poll_fetches_three_times_the_threads(ctx: Ctx) {
    // Java's default polling: up to three times the threads at a time; the rest wait for the
    // next call
    let handler = Counting::default();
    let scheduler = manual(&ctx, vec![handler.one_time("a-task")], &py_clock())
        .threads(2)
        .start()
        .await
        .unwrap();
    for id in 0..8 {
        schedule(&scheduler, &instance("a-task", &id.to_string()), py_now()).await;
    }
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 6);
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 8);
}

async fn a_failed_run_is_logged_at_debug_with_its_chain(ctx: Ctx) {
    // Java's manual builder logs failures at DEBUG, stack trace on
    let (logs, _guard) = Logs::capture();
    let task = Tasks::one_time("a-task").execute(|_, _| async { TaskResult::Err("boom".into()) });
    let scheduler = started(&ctx, vec![AnyTask::of(task)], &py_clock()).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    run(&scheduler).await;
    let text = logs.text();
    assert!(
        text.contains(
            "DEBUG db_scheduler::scheduler: Unhandled exception 'boom' during execution of task \
             with name 'a-task'. Treating as failure.\nboom"
        ),
        "{text}"
    );
}

async fn after_a_stop_fetched_executions_are_skipped_as_in_java(ctx: Ctx) {
    // Java's manual executor takes work after a stop too, and each fetched execution is skipped
    // when its turn comes, as the scheduler is shutting down
    let (logs, _guard) = Logs::capture();
    let handler = Counting::default();
    let scheduler = started(&ctx, vec![handler.one_time("a-task")], &py_clock()).await;
    schedule(&scheduler, &instance("a-task", "an-id"), py_now()).await;
    scheduler.stop().await;
    run(&scheduler).await;
    assert_eq!(handler.times_executed(), 0);
    assert!(found(&scheduler, "a-task", "an-id").await.is_some());
    assert!(
        logs.text()
            .contains("Scheduler has been shutdown. Skipping fetched due execution: a-task_an-id")
    );
}

// --------------------------------------------------------------------- without a database

/// A manual builder with no database behind it, told which database it is.
fn offline() -> ManualSchedulerBuilder {
    TestHelper::create_manual_scheduler(Arc::new(NoDatabase(Some(1))), Vec::new())
        .jdbc_customization(JdbcCustomization::POSTGRESQL)
}

#[tokio::test]
async fn the_clock_starts_where_java_s_does_unless_one_is_given() {
    let scheduler = offline().build().await.unwrap();
    let noon = Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap();
    assert_eq!(scheduler.clock().now(), noon);
    let given = Arc::new(SettableClock::at(py_now()));
    let scheduler = offline().clock(given.clone()).build().await.unwrap();
    assert!(Arc::ptr_eq(scheduler.clock(), &given));
}

#[tokio::test]
async fn tick_and_set_time_move_the_clock_the_scheduler_runs_on() {
    let scheduler = offline().clock(py_clock()).build().await.unwrap();
    scheduler.tick(Duration::from_secs(90));
    let later = py_now() + TimeDelta::seconds(90);
    assert_eq!(scheduler.clock().now(), later);
    assert_eq!(scheduler.client().clock().now(), later);
    let then = Utc.with_ymd_and_hms(2030, 6, 1, 0, 0, 0).unwrap();
    scheduler.set_time(then);
    assert_eq!(scheduler.client().clock().now(), then);
}

#[tokio::test]
async fn it_keeps_java_s_heartbeat_limit_and_takes_the_interval_given() {
    // six missed heartbeats, of five minutes unless given
    let scheduler = offline().build().await.unwrap();
    let thirty_minutes = Duration::from_secs(30 * 60);
    assert_eq!(scheduler.max_age_before_considered_dead(), thirty_minutes);
    let every_minute = offline().heartbeat_interval(Duration::from_secs(60));
    let scheduler = every_minute.build().await.unwrap();
    let six_minutes = Duration::from_secs(6 * 60);
    assert_eq!(scheduler.max_age_before_considered_dead(), six_minutes);
}

#[tokio::test]
async fn building_writes_neither_the_configuration_nor_the_pool_warning() {
    // a pool of one connection for ten threads: the real builder warns of both
    let (logs, _guard) = Logs::capture();
    offline().build().await.unwrap();
    let text = logs.text();
    assert!(
        !text.contains("Creating scheduler with configuration"),
        "{text}"
    );
    assert!(!text.contains("connection"), "{text}");
    Scheduler::create(Arc::new(NoDatabase(Some(1))), Vec::new())
        .jdbc_customization(JdbcCustomization::POSTGRESQL)
        .build()
        .await
        .unwrap();
    let text = logs.text();
    assert!(
        text.contains("Creating scheduler with configuration"),
        "{text}"
    );
    assert!(text.contains("connection"), "{text}");
}

#[tokio::test]
async fn start_marks_it_started_and_the_scheduler_s_own_start_is_refused() {
    let (logs, _guard) = Logs::capture();
    let scheduler = offline().build().await.unwrap();
    Scheduler::start(&scheduler).await;
    assert!(
        !scheduler.scheduler_state().is_started(),
        "no loops started"
    );
    assert!(
        logs.text()
            .contains("A manual scheduler starts no loops. Use ManualScheduler::start. Ignored.")
    );
    scheduler.start().await;
    assert!(scheduler.scheduler_state().is_started());
    assert!(
        logs.text()
            .contains("Starting manual scheduler. Executing on-startup tasks.")
    );
}

#[tokio::test]
async fn stopping_waits_for_nothing() {
    let (logs, _guard) = Logs::capture();
    let scheduler = offline().build().await.unwrap();
    scheduler.stop().await;
    let text = logs.text();
    assert!(
        text.contains("Letting running executions finish. Will wait up to 2xPT0S."),
        "{text}"
    );
    assert!(text.contains("Scheduler stopped."), "{text}");
}

#[tokio::test]
async fn without_a_customization_it_asks_the_database() {
    let asked = TestHelper::create_manual_scheduler(Arc::new(NoDatabase(None)), Vec::new());
    assert!(asked.build().await.is_err(), "there is no database to ask");
}

#[tokio::test]
async fn a_failing_poll_is_returned() {
    let scheduler = offline().build().await.unwrap();
    let failed = scheduler.run_any_due_executions().await;
    assert!(failed.is_err(), "there is no database");
    let failed = scheduler.run_dead_execution_detection().await;
    assert!(failed.is_err(), "there is no database");
}

#[tokio::test]
async fn it_shows_its_time() {
    let scheduler = offline().clock(py_clock()).build().await.unwrap();
    assert_eq!(
        format!("{scheduler:?}"),
        "ManualScheduler { now: 2026-01-01T12:00:00Z, .. }"
    );
}
