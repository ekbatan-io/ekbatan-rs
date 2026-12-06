//! The client: its database cases (run by [`crate::db_tests`] on each database) and the tests that
//! need none.
//!
//! The cases are Java's `SchedulerClientTest` (what the client schedules, and a manual scheduler
//! running it, as Java's does), `SchedulerClientExceptionsTest` (its mocked rows are real ones
//! here) and `ScrollingPostgresTest` through the client; ekbatan-py's `test_client.py`; the
//! scheduling on startup of ekbatan-py's `test_schedule_on_startup.py` (its fake client is the real
//! one here) and `test_tasks.py`; then the port's own.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{NaiveTime, TimeDelta};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use super::*;
use crate::SettableClock;
use crate::db_tests::{Case, Ctx, cases, now};
use crate::event::tests::RecordingListener;
use crate::repository::ExecutionTimeAndId;
use crate::task::helper::{
    OnStartup, OneTimeTask, ScheduleOnStartup, ScheduleOnceOnStartup, ScheduleRecurringOnStartup,
    Tasks,
};
use crate::task::schedule::{Daily, DisabledSchedule, FixedDelay};
use crate::task::{
    NextExecutionTime, Priority, SchedulableTaskInstance, Task, TaskResult,
    handler::CompletionHandler,
};
use crate::test_support::Logs;
use crate::testhelper::{ManualScheduler, TestHelper};
use crate::zone::ZoneId;

const ONE_TIME_A: &str = "OneTimeA";
const ONE_TIME_B: &str = "OneTimeB";
const SAVING_TASK: &str = "SavingTask";
const ONE_TIME_C: &str = "OneTimeC";
const RECURRING: &str = "recurring-a";

pub(crate) fn cases() -> Vec<(&'static str, Case)> {
    cases![
        // Java's SchedulerClientTest (the client's half)
        client_should_be_able_to_schedule_executions,
        client_should_be_able_to_schedule_batch_executions,
        client_should_be_able_to_fetch_executions_for_task,
        client_should_be_able_to_fetch_single_scheduled_execution,
        client_should_be_able_to_reschedule_executions,
        client_should_be_able_to_reschedule_executions_via_schedule_when_exists_reschedule,
        client_should_do_nothing_when_task_instance_exists_and_schedule_with_when_exists_do_nothing,
        raw_client_should_be_able_to_fetch_executions,
        // Java's SchedulerClientExceptionsTest
        fails_to_reschedule_when_task_is_not_found,
        fails_to_reschedule_when_a_task_is_picked_and_executing,
        fails_to_cancel_when_task_is_not_found,
        fails_to_cancel_when_a_task_is_picked_and_executing,
        // Java's ScrollingPostgresTest, through the client
        test_scrolling,
        // ekbatan-py's test_client.py
        it_writes_a_row,
        a_schedulable_instance_carries_its_own_time,
        it_says_what_it_scheduled_and_nothing_when_it_declined,
        data_goes_with_it,
        a_batch_shares_one_execution_time_and_says_what_it_scheduled,
        a_batch_of_schedulable_instances_keeps_its_own_times,
        a_collision_fails_the_whole_batch,
        a_long_iterator_is_written_in_chunks,
        rescheduling_moves_it_and_resets_the_failure_history,
        a_schedulable_instance_says_it_all_at_once,
        it_says_what_it_rescheduled,
        cancel_removes_the_row,
        the_default_listing_leaves_out_what_is_running,
        a_filter_can_ask_for_everything,
        a_summary_by_task,
        the_builder_passes_on_every_setting,
        // ekbatan-py's test_schedule_on_startup.py
        once_on_startup_schedules_the_named_instance_at_now,
        once_on_startup_carries_data,
        once_on_startup_first_time_is_a_function_of_now,
        once_on_startup_leaves_an_existing_row,
        recurring_on_startup_creates_the_initial_execution,
        recurring_on_startup_daily_starts_at_its_next_time,
        recurring_on_startup_carries_initial_data,
        a_disabled_schedule_removes_an_existing_execution,
        a_disabled_schedule_creates_nothing,
        a_failed_cancel_is_survivable,
        an_execution_due_within_ten_seconds_is_left_alone,
        a_deterministic_schedule_that_moved_reschedules_the_row,
        a_deterministic_schedule_that_agrees_changes_nothing,
        a_second_of_drift_is_not_a_changed_schedule,
        a_non_deterministic_schedule_only_ever_moves_earlier,
        a_non_deterministic_schedule_never_moves_later,
        rescheduling_on_startup_leaves_the_data_alone,
        // ekbatan-py's test_tasks.py, scheduling on startup
        a_recurring_task_schedules_itself_on_startup,
        initial_data_reaches_the_scheduled_instance,
        do_not_schedule_on_startup_does_exactly_that,
        a_custom_task_can_schedule_one_execution_on_startup,
        schedule_on_startup_can_take_a_schedule,
        nothing_happens_on_startup_when_none_was_asked_for,
        // the port's own
        rescheduling_with_null_data_keeps_the_data,
        schedule_when_exists_reschedule_refuses_a_running_execution,
        a_failed_chunk_keeps_the_chunks_before_it,
        data_that_cannot_be_serialized_is_refused_before_any_statement,
        the_builder_refuses_two_tasks_with_one_name_and_a_bad_table_name,
        a_task_of_each_data_type_in_one_batch,
        a_recurring_task_started_twice_keeps_one_row,
        its_client_schedules_what_a_scheduler_over_the_same_table_runs,
    ]
}

// ---------------------------------------------------------------- fixtures

fn noop<T: Send + 'static>()
-> impl Fn(TaskInstance<T>, crate::task::ExecutionContext) -> futures_util::future::Ready<TaskResult>
+ Send
+ Sync
+ 'static {
    |_, _| futures_util::future::ready(Ok(()))
}

fn one_time(name: &str) -> OneTimeTask<()> {
    Tasks::one_time(name).execute(noop())
}

fn saving_task() -> OneTimeTask<String> {
    Tasks::one_time_with_data::<String>(SAVING_TASK).execute(noop())
}

fn one_time_c() -> OneTimeTask<i32> {
    Tasks::one_time_with_data::<i32>(ONE_TIME_C).execute(noop())
}

fn known_tasks() -> Vec<AnyTask> {
    vec![
        AnyTask::of(one_time(ONE_TIME_A)),
        AnyTask::of(one_time(ONE_TIME_B)),
        AnyTask::of(saving_task()),
        AnyTask::of(one_time_c()),
    ]
}

/// A client over the case's table, with a listener and a settable clock at [`now`].
struct Fixture {
    listener: Arc<RecordingListener>,
    clock: Arc<SettableClock>,
    repository: Arc<JdbcTaskRepository>,
    client: SchedulerClient,
}

async fn fixture_with(ctx: &Ctx, tasks: Vec<AnyTask>) -> Fixture {
    let listener = Arc::new(RecordingListener::default());
    let clock = Arc::new(SettableClock::at(now()));
    let resolver =
        Arc::new(TaskResolver::new(SchedulerListeners::noop(), clock.clone(), tasks).unwrap());
    let repository = Arc::new(
        ctx.builder(resolver)
            .clock(clock.clone())
            .build()
            .await
            .unwrap(),
    );
    let listeners: Vec<Arc<dyn SchedulerListener>> = vec![listener.clone()];
    let client = SchedulerClient::new(
        repository.clone(),
        Arc::new(JsonSerializer),
        SchedulerListeners::new(listeners),
        clock.clone(),
    );
    Fixture {
        listener,
        clock,
        repository,
        client,
    }
}

async fn fixture(ctx: &Ctx) -> Fixture {
    fixture_with(ctx, known_tasks()).await
}

impl Fixture {
    async fn row(&self, task: &str, id: &str) -> Option<Execution> {
        self.repository.get_execution(task, id).await.unwrap()
    }

    async fn existing(&self, task: &str, id: &str) -> Execution {
        self.row(task, id)
            .await
            .unwrap_or_else(|| panic!("no execution {task}/{id}"))
    }

    /// Claims the row, as a scheduler running it would.
    async fn pick(&self, task: &str, id: &str) {
        let execution = self.existing(task, id).await;
        self.repository
            .pick(&execution, now())
            .await
            .unwrap()
            .expect("picked");
    }

    fn scheduled(&self) -> Vec<(String, String, Instant)> {
        self.listener.scheduled.lock().unwrap().clone()
    }

    /// Every row's id, picked or not, sorted.
    async fn ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self
            .repository
            .get_scheduled_executions(&ScheduledExecutionsFilter::all())
            .await
            .unwrap()
            .iter()
            .map(|e| e.task_instance.id().to_owned())
            .collect();
        ids.sort();
        ids
    }
}

fn read<T: DeserializeOwned>(execution: &Execution) -> T {
    let serializer: &dyn Serializer = &JsonSerializer;
    serializer
        .deserialize_data(execution.task_instance.data().as_deref())
        .unwrap()
}

fn instance(task: &str, id: &str) -> TaskInstance<()> {
    TaskInstance::new(task, id, ())
}

/// Java's `SchedulerClientTest` scheduler: a manual one over the case's table, on the fixture's
/// clock, started, that counts the runs of OneTimeA and keeps the data of SavingTask's last run.
struct Runner {
    scheduler: ManualScheduler,
    one_time_a_runs: Arc<AtomicUsize>,
    saved_data: Arc<Mutex<Option<String>>>,
}

impl Runner {
    async fn new(ctx: &Ctx, fx: &Fixture) -> Runner {
        let one_time_a_runs = Arc::new(AtomicUsize::new(0));
        let counter = one_time_a_runs.clone();
        let one_time_a = Tasks::one_time(ONE_TIME_A).execute(move |_, _| {
            counter.fetch_add(1, Ordering::SeqCst);
            futures_util::future::ready(TaskResult::Ok(()))
        });
        let saved_data = Arc::new(Mutex::new(None));
        let saving_into = saved_data.clone();
        let saving =
            Tasks::one_time_with_data::<String>(SAVING_TASK).execute(move |instance, _| {
                *saving_into.lock().unwrap() = Some(instance.data().clone());
                futures_util::future::ready(TaskResult::Ok(()))
            });
        let tasks = vec![
            AnyTask::of(one_time_a),
            AnyTask::of(one_time(ONE_TIME_B)),
            AnyTask::of(saving),
        ];
        let scheduler = TestHelper::create_manual_scheduler(ctx.data_source.clone(), tasks)
            .table_name(&ctx.table)
            .clock(fx.clock.clone())
            .start()
            .await
            .unwrap();
        Runner {
            scheduler,
            one_time_a_runs,
            saved_data,
        }
    }

    async fn run_any_due_executions(&self) {
        self.scheduler.run_any_due_executions().await.unwrap();
    }

    fn one_time_a_runs(&self) -> usize {
        self.one_time_a_runs.load(Ordering::SeqCst)
    }

    fn saved_data(&self) -> Option<String> {
        self.saved_data.lock().unwrap().clone()
    }
}

fn saving(id: &str, data: &str) -> TaskInstance<String> {
    TaskInstance::new(SAVING_TASK, id, data.to_owned())
}

fn seconds(s: i64) -> Instant {
    now() + TimeDelta::seconds(s)
}

fn scheduled_ids(executions: &[ScheduledExecution]) -> Vec<&str> {
    executions.iter().map(|e| e.task_instance().id()).collect()
}

fn recorded(task: &str, id: &str, time: Instant) -> (String, String, Instant) {
    (task.to_owned(), id.to_owned(), time)
}

/// 08:00 UTC each day.
fn at_eight() -> Daily {
    Daily::with_zone(ZoneId::utc(), [NaiveTime::from_hms_opt(8, 0, 0).unwrap()]).unwrap()
}

/// The first 08:00 after [`now`] (2026-03-01T12:00): the next morning.
fn next_eight() -> Instant {
    chrono::NaiveDate::from_ymd_opt(2026, 3, 2)
        .unwrap()
        .and_hms_opt(8, 0, 0)
        .unwrap()
        .and_utc()
}

fn every_hour() -> FixedDelay {
    FixedDelay::of_hours(1).unwrap()
}

/// A recurring task named [`RECURRING`] with data of type `i32`, for the startup cases.
fn recurring_task() -> crate::task::helper::RecurringTask<i32> {
    Tasks::recurring_with_data::<i32>(RECURRING, every_hour()).execute(noop())
}

async fn recurring_on_startup(
    fx: &Fixture,
    data: Option<i32>,
    schedule: impl crate::task::schedule::IntoSchedule,
) {
    let task = recurring_task();
    let unit = ScheduleRecurringOnStartup::new(
        crate::task::helper::RecurringTask::<i32>::INSTANCE,
        data,
        schedule,
    );
    unit.apply(&fx.client, &*fx.clock, &task).await.unwrap();
}

/// The recurring row, already there at `time` with `data`.
async fn existing_recurring_row(fx: &Fixture, time: Instant, data: i32) {
    let instance = TaskInstance::new(RECURRING, "recurring", data);
    assert!(
        fx.client
            .schedule_if_not_exists(&instance, time)
            .await
            .unwrap()
    );
}

async fn recurring_row(fx: &Fixture) -> Option<Execution> {
    fx.row(RECURRING, "recurring").await
}

// ---------------------------------------------------------------- Java's SchedulerClientTest

async fn client_should_be_able_to_schedule_executions(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    assert!(
        c.schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
            .await
            .unwrap()
    );
    assert!(
        !c.schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
            .await
            .unwrap()
    );
    assert_eq!(fx.existing(ONE_TIME_A, "1").await.execution_time, now());
    let runner = Runner::new(&ctx, &fx).await;
    runner.run_any_due_executions().await;
    assert_eq!(runner.one_time_a_runs(), 1);
    // once it has run, it can be scheduled again
    assert!(
        c.schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
            .await
            .unwrap()
    );
    assert!(
        !c.schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
            .await
            .unwrap()
    );
    runner.run_any_due_executions().await;
    assert_eq!(runner.one_time_a_runs(), 2);
}

async fn client_should_be_able_to_schedule_batch_executions(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    // Java streams the instances: the chunked form
    fx.client
        .schedule_batch_in_chunks(
            [instance(ONE_TIME_A, "1"), instance(ONE_TIME_A, "2")],
            now(),
        )
        .await
        .unwrap();
    assert_eq!(fx.ids().await, ["1", "2"]);
    let runner = Runner::new(&ctx, &fx).await;
    runner.run_any_due_executions().await;
    assert_eq!(runner.one_time_a_runs(), 2);
}

async fn client_should_be_able_to_fetch_executions_for_task(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    for (task, id) in [
        (ONE_TIME_A, "1"),
        (ONE_TIME_A, "2"),
        (ONE_TIME_B, "10"),
        (ONE_TIME_B, "11"),
        (ONE_TIME_B, "12"),
    ] {
        c.schedule_if_not_exists(&instance(task, id), now())
            .await
            .unwrap();
    }
    assert_eq!(c.get_scheduled_executions().await.unwrap().len(), 5);
    let for_a = c
        .get_scheduled_executions_for_task(ONE_TIME_A)
        .await
        .unwrap();
    assert_eq!(scheduled_ids(&for_a), ["1", "2"]);
    let for_b = c
        .get_scheduled_executions_for_task(ONE_TIME_B)
        .await
        .unwrap();
    assert_eq!(scheduled_ids(&for_b), ["10", "11", "12"]);
}

async fn client_should_be_able_to_fetch_single_scheduled_execution(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    c.schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
        .await
        .unwrap();
    let found = c
        .get_scheduled_execution(&StandardTaskInstanceId::of(ONE_TIME_A, "1"))
        .await
        .unwrap()
        .expect("found");
    assert_eq!(
        (
            found.task_instance().task_name(),
            found.task_instance().id()
        ),
        (ONE_TIME_A, "1")
    );
    assert_eq!(found.execution_time(), now());
    assert!(!found.is_picked());
    assert_eq!(found.picked_by(), None);
    assert_eq!(found.consecutive_failures(), 0);
    assert_eq!((found.last_success(), found.last_failure()), (None, None));
    let not_there = [
        StandardTaskInstanceId::of(ONE_TIME_A, "2"),
        StandardTaskInstanceId::of(ONE_TIME_B, "1"),
    ];
    for id in &not_there {
        assert_eq!(c.get_scheduled_execution(id).await.unwrap(), None);
    }
    // a running one is found too
    fx.pick(ONE_TIME_A, "1").await;
    let running = c
        .get_scheduled_execution(&instance(ONE_TIME_A, "1"))
        .await
        .unwrap()
        .expect("found");
    assert!(running.is_picked());
    assert_eq!(running.picked_by(), Some(crate::db_tests::SCHEDULER_NAME));
}

async fn client_should_be_able_to_reschedule_executions(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    c.schedule_if_not_exists(&saving("1", "data1"), seconds(1))
        .await
        .unwrap();
    assert!(c.reschedule(&saving("1", "ignored"), now()).await.unwrap());
    let first = fx.existing(SAVING_TASK, "1").await;
    assert_eq!(first.execution_time, now());
    assert_eq!(read::<String>(&first), "data1");
    let runner = Runner::new(&ctx, &fx).await;
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data1"));

    c.schedule_if_not_exists(&saving("2", "none"), seconds(1))
        .await
        .unwrap();
    assert!(
        c.reschedule_with_data(&saving("2", "ignored"), now(), "data2")
            .await
            .unwrap()
    );
    let second = fx.existing(SAVING_TASK, "2").await;
    assert_eq!(second.execution_time, now());
    assert_eq!(read::<String>(&second), "data2");
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data2"));
    runner.scheduler.tick(Duration::from_secs(1));
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data2"));
}

async fn client_should_be_able_to_reschedule_executions_via_schedule_when_exists_reschedule(
    ctx: Ctx,
) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    let reschedule = ScheduleOptions::WHEN_EXISTS_RESCHEDULE;
    assert!(
        c.schedule(&saving("1", "data1"), now(), reschedule)
            .await
            .unwrap()
    );
    assert_eq!(
        read::<String>(&fx.existing(SAVING_TASK, "1").await),
        "data1"
    );
    let runner = Runner::new(&ctx, &fx).await;
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data1"));

    assert!(
        c.schedule(&saving("2", "data3"), seconds(1), reschedule)
            .await
            .unwrap()
    );
    assert!(
        c.schedule(&saving("2", "data2"), now(), reschedule)
            .await
            .unwrap()
    );
    let moved = fx.existing(SAVING_TASK, "2").await;
    assert_eq!(moved.execution_time, now());
    assert_eq!(read::<String>(&moved), "data2");
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data2"));
    runner.scheduler.tick(Duration::from_secs(1));
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data2"));
}

async fn client_should_do_nothing_when_task_instance_exists_and_schedule_with_when_exists_do_nothing(
    ctx: Ctx,
) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    let do_nothing = ScheduleOptions::WHEN_EXISTS_DO_NOTHING;
    assert!(
        c.schedule(
            &saving("1", "data1"),
            now(),
            ScheduleOptions::WHEN_EXISTS_RESCHEDULE
        )
        .await
        .unwrap()
    );
    let runner = Runner::new(&ctx, &fx).await;
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data1"));
    assert!(
        c.schedule(&saving("2", "data3"), seconds(1), do_nothing)
            .await
            .unwrap()
    );
    // trying to overwrite with new data
    assert!(
        !c.schedule(&saving("2", "data2"), now(), do_nothing)
            .await
            .unwrap()
    );
    let kept = fx.existing(SAVING_TASK, "2").await;
    assert_eq!(kept.execution_time, seconds(1));
    assert_eq!(read::<String>(&kept), "data3");
    runner.run_any_due_executions().await;
    assert_eq!(
        runner.saved_data().as_deref(),
        Some("data1"),
        "nothing was due"
    );
    runner.scheduler.tick(Duration::from_secs(1));
    runner.run_any_due_executions().await;
    assert_eq!(runner.saved_data().as_deref(), Some("data3"));
}

async fn raw_client_should_be_able_to_fetch_executions(ctx: Ctx) {
    let with_types = fixture_with(&ctx, vec![AnyTask::of(one_time_c())]).await;
    let five = TaskInstance::new(ONE_TIME_C, "1", 5);
    with_types
        .client
        .schedule_if_not_exists(&five, now())
        .await
        .unwrap();

    let without_types = fixture_with(&ctx, vec![]).await;
    let c = &without_types.client;
    let assert_raw_data = |se: &ScheduledExecution| {
        assert_eq!(se.raw_data(), Some(&b"5"[..]));
        assert_eq!(se.data::<i32>().unwrap(), 5);
    };
    assert_raw_data(
        &c.get_scheduled_execution(&five)
            .await
            .unwrap()
            .expect("found"),
    );
    let all_scheduled = c.get_scheduled_executions().await.unwrap();
    assert_eq!(all_scheduled.len(), 1);
    assert_raw_data(&all_scheduled[0]);
    let for_task = c
        .get_scheduled_executions_for_task(ONE_TIME_C)
        .await
        .unwrap();
    assert_eq!(for_task.len(), 1);
    assert_raw_data(&for_task[0]);
    // the task being unknown: only_resolved leaves it out
    let resolved = c
        .get_scheduled_executions_with_filter(&ScheduledExecutionsFilter::only_resolved())
        .await
        .unwrap();
    assert!(resolved.is_empty(), "{resolved:?}");
}

// ---------------------------------------------------------------- Java's SchedulerClientExceptionsTest

const NOT_FOUND: &str = "Failed to perform action on task because it was not found. (task name: \
                         a-task, instance id: an-id)";

const CURRENTLY_EXECUTING: &str = "Cannot use SchedulerClient to modify a task-instance that is \
     currently executing. If this occurs often, consider only modifying executions not picked \
     that has the next execution-time a certain time into the future. (task name: OneTimeA, \
     instance id: an-id)";

async fn fails_to_reschedule_when_task_is_not_found(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let error = fx
        .client
        .reschedule(&StandardTaskInstanceId::of("a-task", "an-id"), now())
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::TaskInstanceNotFound { .. }),
        "{error:?}"
    );
    assert_eq!(error.to_string(), NOT_FOUND);
}

async fn fails_to_reschedule_when_a_task_is_picked_and_executing(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "an-id"), now())
        .await
        .unwrap();
    fx.pick(ONE_TIME_A, "an-id").await;
    let error = fx
        .client
        .reschedule_with_data(&instance(ONE_TIME_A, "an-id"), seconds(60), &())
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::TaskInstanceCurrentlyExecuting { .. }),
        "{error:?}"
    );
    assert_eq!(error.to_string(), CURRENTLY_EXECUTING);
    assert_eq!(fx.existing(ONE_TIME_A, "an-id").await.execution_time, now());
}

async fn fails_to_cancel_when_task_is_not_found(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let error = fx
        .client
        .cancel(&StandardTaskInstanceId::of("a-task", "an-id"))
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::TaskInstanceNotFound { .. }),
        "{error:?}"
    );
    assert_eq!(error.to_string(), NOT_FOUND);
}

async fn fails_to_cancel_when_a_task_is_picked_and_executing(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "an-id"), now())
        .await
        .unwrap();
    fx.pick(ONE_TIME_A, "an-id").await;
    let error = fx
        .client
        .cancel(&instance(ONE_TIME_A, "an-id"))
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), CURRENTLY_EXECUTING);
    assert!(fx.row(ONE_TIME_A, "an-id").await.is_some());
}

// ---------------------------------------------------------------- Java's ScrollingPostgresTest

async fn test_scrolling(ctx: Ctx) {
    // Java's: a client built knowing no task, the database found by asking it
    let client = SchedulerClient::builder(ctx.data_source.clone(), vec![])
        .table_name(&ctx.table)
        .build()
        .await
        .unwrap();
    for i in 1..=10 {
        let id = format!("task-{i:03}");
        client
            .schedule_if_not_exists(&instance("testTask", &id), seconds(i))
            .await
            .unwrap();
    }
    let all = ScheduledExecutionsFilter::all;
    let of = |filter: ScheduledExecutionsFilter| {
        let client = client.clone();
        async move {
            client
                .get_scheduled_executions_for_task_with_filter("testTask", &filter)
                .await
                .unwrap()
        }
    };
    let first_half = of(all().limit(5).unwrap()).await;
    assert_eq!(first_half.len(), 5);
    let fifth = ExecutionTimeAndId::from(&first_half[4]);
    let second_half = of(all().after(fifth.clone()).limit(10).unwrap()).await;
    assert_eq!(
        scheduled_ids(&second_half),
        ["task-006", "task-007", "task-008", "task-009", "task-010"]
    );
    let all_before_fifth = of(all().before(fifth.clone()).limit(10).unwrap()).await;
    assert_eq!(all_before_fifth.len(), 4);
    let all_results = of(all().limit(200).unwrap()).await;
    assert_eq!(all_results.len(), 10);
    let first = ExecutionTimeAndId::from(&all_results[0]);
    let between = of(all().after(first).before(fifth)).await;
    assert_eq!(
        scheduled_ids(&between),
        ["task-002", "task-003", "task-004"]
    );
}

// ---------------------------------------------------------------- ekbatan-py's test_client.py

async fn it_writes_a_row(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let high = TaskInstance::with_priority(ONE_TIME_A, "an-id", (), Priority::HIGH);
    assert!(
        fx.client
            .schedule_if_not_exists(&high, now())
            .await
            .unwrap()
    );
    let row = fx.existing(ONE_TIME_A, "an-id").await;
    assert_eq!(row.execution_time, now());
    assert!(!row.picked);
    assert_eq!(row.picked_by, None);
    assert_eq!(row.version, 1);
    assert_eq!(row.consecutive_failures, 0);
    assert_eq!(row.task_instance.priority(), Priority::HIGH);
    assert_eq!(row.task_instance.data(), &None);
}

async fn a_schedulable_instance_carries_its_own_time(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    let fixed = SchedulableTaskInstance::new(instance(ONE_TIME_A, "fixed"), seconds(60));
    assert!(c.schedule_if_not_exists_schedulable(&fixed).await.unwrap());
    // a time worked out from now asks the client's clock
    let in_an_hour = SchedulableTaskInstance::with_next_execution_time(
        instance(ONE_TIME_A, "worked-out"),
        NextExecutionTime::from_fn(|now| Ok(now + TimeDelta::hours(1))),
    );
    fx.clock.set(seconds(5));
    assert!(
        c.schedule_schedulable(&in_an_hour, ScheduleOptions::WHEN_EXISTS_DO_NOTHING)
            .await
            .unwrap()
    );
    assert_eq!(
        fx.existing(ONE_TIME_A, "fixed").await.execution_time,
        seconds(60)
    );
    assert_eq!(
        fx.existing(ONE_TIME_A, "worked-out").await.execution_time,
        seconds(5) + TimeDelta::hours(1)
    );
    // and declining is still declining
    assert!(!c.schedule_if_not_exists_schedulable(&fixed).await.unwrap());
}

async fn it_says_what_it_scheduled_and_nothing_when_it_declined(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
        .await
        .unwrap();
    assert_eq!(fx.scheduled(), [recorded(ONE_TIME_A, "1", now())]);
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "1"), seconds(9))
        .await
        .unwrap();
    fx.client
        .schedule(
            &instance(ONE_TIME_A, "1"),
            seconds(9),
            ScheduleOptions::WHEN_EXISTS_DO_NOTHING,
        )
        .await
        .unwrap();
    assert_eq!(fx.scheduled(), [recorded(ONE_TIME_A, "1", now())]);
}

async fn data_goes_with_it(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    c.schedule_if_not_exists(&saving("1", "hello"), now())
        .await
        .unwrap();
    c.schedule_if_not_exists(&TaskInstance::new(ONE_TIME_C, "1", 7), now())
        .await
        .unwrap();
    c.schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
        .await
        .unwrap();
    assert_eq!(
        read::<String>(&fx.existing(SAVING_TASK, "1").await),
        "hello"
    );
    assert_eq!(read::<i32>(&fx.existing(ONE_TIME_C, "1").await), 7);
    // no data is NULL, as Java's null
    assert_eq!(
        fx.existing(ONE_TIME_A, "1").await.task_instance.data(),
        &None
    );
    let listed = c
        .get_scheduled_execution(&saving("1", ""))
        .await
        .unwrap()
        .unwrap();
    assert_eq!(listed.data::<String>().unwrap(), "hello");
    assert_eq!(listed.raw_data(), Some(&b"\"hello\""[..]));
}

async fn a_batch_shares_one_execution_time_and_says_what_it_scheduled(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let batch: Vec<_> = (0..3)
        .map(|n| instance(ONE_TIME_A, &n.to_string()))
        .collect();
    // by reference, so the instances stay the caller's
    fx.client.schedule_batch(&batch, now()).await.unwrap();
    assert_eq!(fx.ids().await, ["0", "1", "2"]);
    for id in ["0", "1", "2"] {
        assert_eq!(fx.existing(ONE_TIME_A, id).await.execution_time, now());
    }
    assert_eq!(
        fx.scheduled(),
        [
            recorded(ONE_TIME_A, "0", now()),
            recorded(ONE_TIME_A, "1", now()),
            recorded(ONE_TIME_A, "2", now())
        ]
    );
    assert_eq!(batch.len(), 3);
}

async fn a_batch_of_schedulable_instances_keeps_its_own_times(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_batch_schedulable([
            SchedulableTaskInstance::new(instance(ONE_TIME_A, "soon"), now()),
            SchedulableTaskInstance::new(instance(ONE_TIME_A, "later"), seconds(86_400)),
        ])
        .await
        .unwrap();
    assert_eq!(fx.existing(ONE_TIME_A, "soon").await.execution_time, now());
    assert_eq!(
        fx.existing(ONE_TIME_A, "later").await.execution_time,
        seconds(86_400)
    );
    fx.client
        .schedule_batch_schedulable_in_chunks((0..3).map(|n| {
            SchedulableTaskInstance::new(instance(ONE_TIME_B, &n.to_string()), seconds(n))
        }))
        .await
        .unwrap();
    assert_eq!(
        fx.existing(ONE_TIME_B, "2").await.execution_time,
        seconds(2)
    );
}

async fn a_collision_fails_the_whole_batch(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
        .await
        .unwrap();
    let listened = fx.scheduled().len();
    let error = fx
        .client
        .schedule_batch(
            [instance(ONE_TIME_A, "1"), instance(ONE_TIME_A, "2")],
            now(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::FailedToScheduleBatch { .. }),
        "{error:?}"
    );
    assert_eq!(fx.ids().await, ["1"]);
    assert_eq!(fx.scheduled().len(), listened, "nothing was scheduled");
}

async fn a_long_iterator_is_written_in_chunks(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_batch_in_chunks(
            (0..250).map(|n| instance(ONE_TIME_A, &format!("{n:03}"))),
            now(),
        )
        .await
        .unwrap();
    assert_eq!(fx.ids().await.len(), 250);
    assert_eq!(fx.scheduled().len(), 250);
}

async fn rescheduling_moves_it_and_resets_the_failure_history(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&saving("1", "kept"), now())
        .await
        .unwrap();
    // five failures behind it
    let row = fx.existing(SAVING_TASK, "1").await;
    fx.repository
        .reschedule(
            &row,
            RescheduleUpdate::to_execution_time(seconds(30))
                .last_success(seconds(-60))
                .last_failure(seconds(-10))
                .consecutive_failures(5)
                .build(),
        )
        .await
        .unwrap();
    assert!(
        fx.client
            .reschedule(&saving("1", ""), seconds(120))
            .await
            .unwrap()
    );
    let moved = fx.existing(SAVING_TASK, "1").await;
    assert_eq!(moved.execution_time, seconds(120));
    assert_eq!(moved.consecutive_failures, 0);
    assert_eq!((moved.last_success, moved.last_failure), (None, None));
    assert_eq!(read::<String>(&moved), "kept");
    // new data can be given
    assert!(
        fx.client
            .reschedule_with_data(&saving("1", ""), seconds(180), "new")
            .await
            .unwrap()
    );
    assert_eq!(read::<String>(&fx.existing(SAVING_TASK, "1").await), "new");
}

async fn a_schedulable_instance_says_it_all_at_once(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&saving("1", "old"), now())
        .await
        .unwrap();
    let again = SchedulableTaskInstance::with_next_execution_time(
        saving("1", "new"),
        NextExecutionTime::from_fn(|now| Ok(now + TimeDelta::minutes(10))),
    );
    assert!(fx.client.reschedule_schedulable(&again).await.unwrap());
    let moved = fx.existing(SAVING_TASK, "1").await;
    assert_eq!(moved.execution_time, now() + TimeDelta::minutes(10));
    assert_eq!(read::<String>(&moved), "new");
}

async fn it_says_what_it_rescheduled(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
        .await
        .unwrap();
    fx.client
        .reschedule(&StandardTaskInstanceId::of(ONE_TIME_A, "1"), seconds(60))
        .await
        .unwrap();
    assert_eq!(
        fx.scheduled(),
        [
            recorded(ONE_TIME_A, "1", now()),
            recorded(ONE_TIME_A, "1", seconds(60))
        ]
    );
}

async fn cancel_removes_the_row(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "1"), now())
        .await
        .unwrap();
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "2"), now())
        .await
        .unwrap();
    fx.client.cancel(&instance(ONE_TIME_A, "1")).await.unwrap();
    assert_eq!(fx.ids().await, ["2"]);
}

async fn the_default_listing_leaves_out_what_is_running(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    for id in ["running", "waiting"] {
        fx.client
            .schedule_if_not_exists(&instance(ONE_TIME_A, id), now())
            .await
            .unwrap();
    }
    fx.client
        .schedule_if_not_exists(&instance("unknown-task", "waiting-too"), now())
        .await
        .unwrap();
    fx.pick(ONE_TIME_A, "running").await;
    let listed = fx.client.get_scheduled_executions().await.unwrap();
    // an unknown task's rows are listed (Java's default: everything not running)
    assert_eq!(scheduled_ids(&listed), ["waiting", "waiting-too"]);
    let for_task = fx
        .client
        .get_scheduled_executions_for_task(ONE_TIME_A)
        .await
        .unwrap();
    assert_eq!(scheduled_ids(&for_task), ["waiting"]);
}

async fn a_filter_can_ask_for_everything(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    for id in ["running", "waiting"] {
        fx.client
            .schedule_if_not_exists(&instance(ONE_TIME_A, id), now())
            .await
            .unwrap();
    }
    fx.pick(ONE_TIME_A, "running").await;
    let everything = fx
        .client
        .get_scheduled_executions_with_filter(&ScheduledExecutionsFilter::all())
        .await
        .unwrap();
    assert_eq!(scheduled_ids(&everything), ["running", "waiting"]);
    let only_running = fx
        .client
        .get_scheduled_executions_for_task_with_filter(
            ONE_TIME_A,
            &ScheduledExecutionsFilter::all().with_picked(true),
        )
        .await
        .unwrap();
    assert_eq!(scheduled_ids(&only_running), ["running"]);
}

async fn a_summary_by_task(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    for (task, id) in [(ONE_TIME_A, "1"), (ONE_TIME_A, "2"), (ONE_TIME_B, "1")] {
        fx.client
            .schedule_if_not_exists(&instance(task, id), seconds(id.parse().unwrap()))
            .await
            .unwrap();
    }
    fx.pick(ONE_TIME_A, "2").await;
    let summaries = fx
        .client
        .get_scheduled_executions_summary_by_task()
        .await
        .unwrap();
    let counts: Vec<_> = summaries
        .iter()
        .map(|s| {
            (
                s.task_name.as_str(),
                s.instance_count,
                s.running_count,
                s.scheduled_count,
            )
        })
        .collect();
    assert_eq!(counts, [(ONE_TIME_A, 2, 1, 1), (ONE_TIME_B, 1, 0, 1)]);
    assert_eq!(summaries[0].earliest_execution_time, seconds(1));
}

/// Writes a marker before the JSON, to see the builder's serializer is the one used.
#[derive(Debug)]
struct Marked;

impl Serializer for Marked {
    fn serialize(&self, data: &Value) -> Result<Vec<u8>, Error> {
        let mut bytes = b"marked:".to_vec();
        bytes.extend(serde_json::to_vec(data).unwrap());
        Ok(bytes)
    }

    fn deserialize(&self, bytes: &[u8]) -> Result<Value, Error> {
        let json = bytes.strip_prefix(b"marked:").expect("marked");
        Ok(serde_json::from_slice(json).unwrap())
    }
}

async fn its_client_schedules_what_a_scheduler_over_the_same_table_runs(ctx: Ctx) {
    // ekbatan-py's: a client built on its own, and a manual scheduler a minute later
    let ran = Arc::new(Mutex::new(Vec::new()));
    let record = ran.clone();
    let send_receipt = Tasks::one_time("send-receipt").execute(move |instance, _| {
        record.lock().unwrap().push(instance.id().to_owned());
        futures_util::future::ready(TaskResult::Ok(()))
    });
    let send_receipt = AnyTask::of(send_receipt);
    let client = SchedulerClient::builder(ctx.data_source.clone(), vec![send_receipt.clone()])
        .table_name(&ctx.table)
        .build()
        .await
        .unwrap();
    let receipt = instance("send-receipt", "r-1");
    assert!(
        client
            .schedule_if_not_exists(&receipt, now())
            .await
            .unwrap()
    );
    let listed = client.get_scheduled_executions().await.unwrap();
    assert_eq!(scheduled_ids(&listed), ["r-1"]);

    let a_minute_later = Arc::new(SettableClock::at(now() + TimeDelta::minutes(1)));
    let scheduler =
        TestHelper::create_manual_scheduler(ctx.data_source.clone(), vec![send_receipt])
            .table_name(&ctx.table)
            .clock(a_minute_later)
            .start()
            .await
            .unwrap();
    scheduler.run_any_due_executions().await.unwrap();
    assert_eq!(*ran.lock().unwrap(), ["r-1"]);
    assert!(client.get_scheduled_executions().await.unwrap().is_empty());
}

async fn the_builder_passes_on_every_setting(ctx: Ctx) {
    let other_table = format!("{}_other", ctx.table);
    ctx.create_table_named(&other_table).await;
    let client = SchedulerClient::builder(ctx.data_source.clone(), known_tasks())
        .table_name(&other_table)
        .enable_priority()
        .serializer(Marked)
        .jdbc_customization(ctx.customization())
        .build()
        .await
        .unwrap();
    let low = TaskInstance::with_priority(SAVING_TASK, "low", "first".to_owned(), Priority::LOW);
    let high = TaskInstance::with_priority(SAVING_TASK, "high", "later".to_owned(), Priority::HIGH);
    client
        .schedule_if_not_exists(&low, seconds(-60))
        .await
        .unwrap();
    client.schedule_if_not_exists(&high, now()).await.unwrap();
    // listings stay in time order, as Java's (its builder's comment says priority order; its
    // listing orders by time)
    let listed = client.get_scheduled_executions().await.unwrap();
    assert_eq!(scheduled_ids(&listed), ["low", "high"]);
    // due executions are fetched by priority
    let due = client.task_repository().get_due(now(), 10).await.unwrap();
    let due_ids: Vec<&str> = due.iter().map(|e| e.task_instance.id()).collect();
    assert_eq!(due_ids, ["high", "low"]);
    // the serializer writes and reads the data
    assert_eq!(listed[0].raw_data(), Some(&b"marked:\"first\""[..]));
    assert_eq!(listed[0].data::<String>().unwrap(), "first");
    // the other table holds the rows, not the case's own
    let fx = fixture(&ctx).await;
    assert!(fx.ids().await.is_empty());
    // the repository picks under the client's name (a client never does; a row picked so is a bug)
    let picked = client
        .task_repository()
        .pick(listed[0].execution(), now())
        .await
        .unwrap()
        .expect("picked");
    assert_eq!(picked.picked_by.as_deref(), Some(SchedulerClient::NAME));
    // and without a customization, the database is asked
    let asked = SchedulerClient::builder(ctx.data_source.clone(), vec![])
        .table_name(&other_table)
        .build()
        .await
        .unwrap();
    assert_eq!(asked.get_scheduled_executions().await.unwrap().len(), 1);
}

// ---------------------------------------------------------------- ekbatan-py's test_schedule_on_startup.py

async fn once_on_startup_schedules_the_named_instance_at_now(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = saving_task();
    ScheduleOnceOnStartup::<String>::new("the-one")
        .apply(&fx.client, &*fx.clock, &task)
        .await
        .unwrap();
    let row = fx.existing(SAVING_TASK, "the-one").await;
    assert_eq!(row.execution_time, now());
    assert_eq!(row.task_instance.data(), &None, "no data is NULL");
    assert_eq!(row.task_instance.priority(), task.default_priority());
}

async fn once_on_startup_carries_data(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    ScheduleOnceOnStartup::with_data("the-one", "some data".to_owned())
        .apply(&fx.client, &*fx.clock, &saving_task())
        .await
        .unwrap();
    assert_eq!(
        read::<String>(&fx.existing(SAVING_TASK, "the-one").await),
        "some data"
    );
}

async fn once_on_startup_first_time_is_a_function_of_now(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    ScheduleOnceOnStartup::<String>::with_first_execution_time(
        "the-one",
        None,
        NextExecutionTime::from_fn(|now| Ok(now + TimeDelta::days(1))),
    )
    .apply(&fx.client, &*fx.clock, &saving_task())
    .await
    .unwrap();
    assert_eq!(
        fx.existing(SAVING_TASK, "the-one").await.execution_time,
        now() + TimeDelta::days(1)
    );
}

async fn once_on_startup_leaves_an_existing_row(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&saving("the-one", "first"), seconds(600))
        .await
        .unwrap();
    // every instance in a cluster runs this at start: the row being there is the normal case
    ScheduleOnceOnStartup::with_data("the-one", "second".to_owned())
        .apply(&fx.client, &*fx.clock, &saving_task())
        .await
        .unwrap();
    let kept = fx.existing(SAVING_TASK, "the-one").await;
    assert_eq!(kept.execution_time, seconds(600));
    assert_eq!(read::<String>(&kept), "first");
}

async fn recurring_on_startup_creates_the_initial_execution(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    recurring_on_startup(&fx, None, every_hour()).await;
    let row = recurring_row(&fx).await.expect("created");
    assert_eq!(row.execution_time, now(), "a fixed delay starts at once");
    assert_eq!(row.task_instance.priority(), Priority::HIGH);
    assert!(logs.text().contains(&format!(
        "Creating initial execution for task-instance 'TaskInstance: task={RECURRING}, \
         id=recurring, priority=90'. Next execution-time: 2026-03-01T12:00:00.123456Z"
    )));
}

async fn recurring_on_startup_daily_starts_at_its_next_time(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    recurring_on_startup(&fx, None, at_eight()).await;
    assert_eq!(
        recurring_row(&fx).await.unwrap().execution_time,
        next_eight()
    );
}

async fn recurring_on_startup_carries_initial_data(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    recurring_on_startup(&fx, Some(41), every_hour()).await;
    assert_eq!(read::<i32>(&recurring_row(&fx).await.unwrap()), 41);
}

async fn a_disabled_schedule_removes_an_existing_execution(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    existing_recurring_row(&fx, seconds(3600), 1).await;
    recurring_on_startup(&fx, None, DisabledSchedule).await;
    assert!(recurring_row(&fx).await.is_none());
    assert!(logs.text().contains(
        "has a Schedule that has been marked as disabled. Removing existing execution with \
         execution-time '2026-03-01T13:00:00.123456Z'."
    ));
}

async fn a_disabled_schedule_creates_nothing(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    recurring_on_startup(&fx, Some(1), DisabledSchedule).await;
    assert!(recurring_row(&fx).await.is_none());
    assert!(logs.text().contains(
        "has a Schedule that has been marked as disabled. Will not schedule a new execution"
    ));
}

async fn a_failed_cancel_is_survivable(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    existing_recurring_row(&fx, seconds(3600), 1).await;
    // running right now, so the cancel is refused
    fx.pick(RECURRING, "recurring").await;
    recurring_on_startup(&fx, None, DisabledSchedule).await;
    assert!(recurring_row(&fx).await.is_some());
    assert!(logs.text().contains(
        "Failed to cancel existing execution for a Task with a Scheduled marked as disabled. May \
         happen if another instance already did it, or if it is currently executing. (Cannot use \
         SchedulerClient to modify a task-instance that is currently executing."
    ));
}

async fn an_execution_due_within_ten_seconds_is_left_alone(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    existing_recurring_row(&fx, seconds(5), 1).await;
    recurring_on_startup(&fx, None, at_eight()).await;
    assert_eq!(recurring_row(&fx).await.unwrap().execution_time, seconds(5));
}

async fn a_deterministic_schedule_that_moved_reschedules_the_row(ctx: Ctx) {
    let (logs, _guard) = Logs::capture();
    let fx = fixture(&ctx).await;
    existing_recurring_row(&fx, now() + TimeDelta::days(3), 1).await;
    recurring_on_startup(&fx, None, at_eight()).await;
    assert_eq!(
        recurring_row(&fx).await.unwrap().execution_time,
        next_eight()
    );
    assert!(logs.text().contains(
        "because deterministic Schedule seem to have been updated. Previous execution-time: \
         2026-03-04T12:00:00.123456Z, new execution-time: 2026-03-02T08:00:00Z"
    ));
    assert_eq!(
        fx.scheduled().last(),
        Some(&recorded(RECURRING, "recurring", next_eight()))
    );
}

async fn a_deterministic_schedule_that_agrees_changes_nothing(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    existing_recurring_row(&fx, next_eight(), 1).await;
    let version = recurring_row(&fx).await.unwrap().version;
    recurring_on_startup(&fx, None, at_eight()).await;
    let row = recurring_row(&fx).await.unwrap();
    assert_eq!((row.execution_time, row.version), (next_eight(), version));
}

async fn a_second_of_drift_is_not_a_changed_schedule(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let drifted = next_eight() + TimeDelta::milliseconds(500);
    existing_recurring_row(&fx, drifted, 1).await;
    recurring_on_startup(&fx, None, at_eight()).await;
    assert_eq!(recurring_row(&fx).await.unwrap().execution_time, drifted);
}

async fn a_non_deterministic_schedule_only_ever_moves_earlier(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    // a fixed delay shortened from a day to an hour takes effect now
    existing_recurring_row(&fx, now() + TimeDelta::days(1), 1).await;
    recurring_on_startup(&fx, None, every_hour()).await;
    assert_eq!(
        recurring_row(&fx).await.unwrap().execution_time,
        now() + TimeDelta::hours(1)
    );
}

async fn a_non_deterministic_schedule_never_moves_later(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    existing_recurring_row(&fx, now() + TimeDelta::minutes(30), 1).await;
    recurring_on_startup(&fx, None, every_hour()).await;
    assert_eq!(
        recurring_row(&fx).await.unwrap().execution_time,
        now() + TimeDelta::minutes(30)
    );
}

async fn rescheduling_on_startup_leaves_the_data_alone(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    existing_recurring_row(&fx, now() + TimeDelta::days(3), 1).await;
    recurring_on_startup(&fx, Some(2), at_eight()).await;
    let row = recurring_row(&fx).await.unwrap();
    assert_eq!(row.execution_time, next_eight());
    assert_eq!(read::<i32>(&row), 1, "the running task's data stays");
}

// ---------------------------------------------------------------- ekbatan-py's test_tasks.py

async fn a_recurring_task_schedules_itself_on_startup(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = Tasks::recurring(RECURRING, at_eight()).execute(noop());
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    let row = recurring_row(&fx).await.expect("scheduled");
    assert_eq!(row.execution_time, next_eight());
    assert_eq!(row.task_instance.data(), &None);
}

async fn initial_data_reaches_the_scheduled_instance(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = Tasks::recurring_with_data::<i32>(RECURRING, every_hour())
        .initial_data(7)
        .execute(noop());
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert_eq!(read::<i32>(&recurring_row(&fx).await.unwrap()), 7);
    // initial data after do_not_schedule_on_startup schedules again, as Java's does
    let again = Tasks::recurring_with_data::<i32>("again", every_hour())
        .do_not_schedule_on_startup()
        .initial_data(8)
        .execute(noop());
    again.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert_eq!(read::<i32>(&fx.existing("again", "recurring").await), 8);
}

async fn do_not_schedule_on_startup_does_exactly_that(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = Tasks::recurring_with_data::<i32>(RECURRING, every_hour())
        .initial_data(7)
        .do_not_schedule_on_startup()
        .execute(noop());
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert!(recurring_row(&fx).await.is_none());
    // nor does it keep an existing row in step with the schedule
    existing_recurring_row(&fx, now() + TimeDelta::days(3), 1).await;
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert_eq!(
        recurring_row(&fx).await.unwrap().execution_time,
        now() + TimeDelta::days(3)
    );
}

fn custom_task_builder() -> crate::task::helper::TaskBuilder<String> {
    Tasks::custom::<String>("custom")
}

/// What the custom task's body returns: remove the execution.
type Removed = futures_util::future::Ready<TaskResult<Box<dyn CompletionHandler<String>>>>;

fn custom_body()
-> impl Fn(TaskInstance<String>, crate::task::ExecutionContext) -> Removed + Send + Sync + 'static {
    |_, _| {
        futures_util::future::ready(Ok(
            Box::new(crate::task::handler::OnCompleteRemove) as Box<dyn CompletionHandler<String>>
        ))
    }
}

async fn a_custom_task_can_schedule_one_execution_on_startup(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = custom_task_builder()
        .schedule_on_startup("boot", "hello".to_owned(), |now| {
            now + TimeDelta::minutes(5)
        })
        .execute(custom_body());
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    let row = fx.existing("custom", "boot").await;
    assert_eq!(row.execution_time, now() + TimeDelta::minutes(5));
    assert_eq!(read::<String>(&row), "hello");
    // a second start leaves it
    fx.clock.set(seconds(3600));
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert_eq!(
        fx.existing("custom", "boot").await.execution_time,
        now() + TimeDelta::minutes(5)
    );
}

async fn schedule_on_startup_can_take_a_schedule(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = custom_task_builder()
        .schedule_on_startup_with_schedule("boot", "hello".to_owned(), at_eight())
        .execute(custom_body());
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert_eq!(
        fx.existing("custom", "boot").await.execution_time,
        next_eight()
    );
}

async fn nothing_happens_on_startup_when_none_was_asked_for(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = custom_task_builder().execute(custom_body());
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert!(fx.ids().await.is_empty());
}

// ---------------------------------------------------------------- the port's own

async fn rescheduling_with_null_data_keeps_the_data(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let c = &fx.client;
    c.schedule_if_not_exists(&TaskInstance::new(ONE_TIME_C, "1", 5), now())
        .await
        .unwrap();
    // Java's null new data: the data stays
    assert!(
        c.reschedule_with_data(&instance(ONE_TIME_C, "1"), seconds(10), &None::<i32>)
            .await
            .unwrap()
    );
    assert_eq!(read::<i32>(&fx.existing(ONE_TIME_C, "1").await), 5);
    // and so with WHEN_EXISTS_RESCHEDULE and an instance with no data
    assert!(
        c.schedule(
            &TaskInstance::new(ONE_TIME_C, "1", None::<i32>),
            seconds(20),
            ScheduleOptions::WHEN_EXISTS_RESCHEDULE
        )
        .await
        .unwrap()
    );
    let row = fx.existing(ONE_TIME_C, "1").await;
    assert_eq!(row.execution_time, seconds(20));
    assert_eq!(read::<i32>(&row), 5);
}

async fn schedule_when_exists_reschedule_refuses_a_running_execution(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "an-id"), now())
        .await
        .unwrap();
    fx.pick(ONE_TIME_A, "an-id").await;
    let error = fx
        .client
        .schedule(
            &instance(ONE_TIME_A, "an-id"),
            seconds(5),
            ScheduleOptions::WHEN_EXISTS_RESCHEDULE,
        )
        .await
        .unwrap_err();
    assert_eq!(error.to_string(), CURRENTLY_EXECUTING);
    // DO_NOTHING declines without asking
    assert!(
        !fx.client
            .schedule(
                &instance(ONE_TIME_A, "an-id"),
                seconds(5),
                ScheduleOptions::WHEN_EXISTS_DO_NOTHING
            )
            .await
            .unwrap()
    );
}

async fn a_failed_chunk_keeps_the_chunks_before_it(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    fx.client
        .schedule_if_not_exists(&instance(ONE_TIME_A, "120"), now())
        .await
        .unwrap();
    let error = fx
        .client
        .schedule_batch_in_chunks(
            (0..250).map(|n| instance(ONE_TIME_A, &format!("{n:03}"))),
            now(),
        )
        .await
        .unwrap_err();
    assert!(
        matches!(error, Error::FailedToScheduleBatch { .. }),
        "{error:?}"
    );
    // the first chunk (000-099) is in; the second (100-199) collided and is not; the third never ran
    let ids = fx.ids().await;
    assert_eq!(ids.len(), 101, "{ids:?}");
    assert_eq!(ids.first().map(String::as_str), Some("000"));
    assert_eq!(ids.last().map(String::as_str), Some("120"));
    assert!(!ids.contains(&"100".to_owned()));
}

async fn data_that_cannot_be_serialized_is_refused_before_any_statement(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    // a map with keys JSON cannot hold
    let bad = std::collections::BTreeMap::from([((1, 2), "x")]);
    let error = fx
        .client
        .schedule_if_not_exists(&TaskInstance::new(ONE_TIME_C, "1", bad.clone()), now())
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Serialization { .. }), "{error:?}");
    let error = fx
        .client
        .schedule_batch(
            [
                TaskInstance::new(ONE_TIME_C, "2", bad.clone()),
                TaskInstance::new(ONE_TIME_C, "3", std::collections::BTreeMap::new()),
            ],
            now(),
        )
        .await
        .unwrap_err();
    assert!(matches!(error, Error::Serialization { .. }), "{error:?}");
    assert!(fx.ids().await.is_empty());
    assert!(fx.scheduled().is_empty());
}

async fn the_builder_refuses_two_tasks_with_one_name_and_a_bad_table_name(ctx: Ctx) {
    let error = SchedulerClient::builder(
        ctx.data_source.clone(),
        vec![
            AnyTask::of(one_time(ONE_TIME_A)),
            AnyTask::of(one_time(ONE_TIME_A)),
        ],
    )
    .table_name(&ctx.table)
    .build()
    .await
    .unwrap_err();
    assert_eq!(
        error.to_string(),
        "Duplicate key OneTimeA: two tasks cannot have the same name"
    );
    let error = SchedulerClient::builder(ctx.data_source.clone(), vec![])
        .table_name("scheduled tasks; drop table x")
        .build()
        .await
        .unwrap_err();
    assert!(matches!(error, Error::IllegalArgument(_)), "{error:?}");
}

async fn a_task_of_each_data_type_in_one_batch(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let saving = saving("1", "text");
    let numbered = TaskInstance::new(ONE_TIME_C, "1", 3);
    let batch = [
        saving.with_data(serde_json::to_value(saving.data()).unwrap()),
        numbered.with_data(json!(numbered.data())),
    ];
    fx.client.schedule_batch(&batch, now()).await.unwrap();
    assert_eq!(read::<String>(&fx.existing(SAVING_TASK, "1").await), "text");
    assert_eq!(read::<i32>(&fx.existing(ONE_TIME_C, "1").await), 3);
}

async fn a_recurring_task_started_twice_keeps_one_row(ctx: Ctx) {
    let fx = fixture(&ctx).await;
    let task = recurring_task();
    // two schedulers starting at once, on an empty table: one adds the row, the other finds it
    let (first, second) = tokio::join!(
        task.on_startup(&fx.client, &*fx.clock),
        task.on_startup(&fx.client, &*fx.clock)
    );
    first.unwrap();
    second.unwrap();
    assert_eq!(fx.ids().await, ["recurring"]);
    // and a restart half a minute later leaves it (due too soon to touch)
    fx.clock.set(seconds(30));
    task.on_startup(&fx.client, &*fx.clock).await.unwrap();
    assert_eq!(fx.ids().await, ["recurring"]);
    assert_eq!(recurring_row(&fx).await.unwrap().execution_time, now());
}

// ---------------------------------------------------------------- without a database

fn execution(task: &str, id: &str, time: Instant, data: TaskData) -> Execution {
    Execution::new(time, TaskInstance::new(task, id, data))
}

fn scheduled_execution(execution: Execution) -> ScheduledExecution {
    ScheduledExecution::new(execution, Arc::new(JsonSerializer))
}

// Java's ScheduledExecutionTest
#[test]
fn test_equals() {
    let at = |task: &str, id: &str, time| scheduled_execution(execution(task, id, time, None));
    assert_eq!(at("task", "1", now()), at("task", "1", now()));
    assert_ne!(at("task", "1", now()), at("task2", "1", now()));
    assert_ne!(at("task", "1", now()), at("task", "2", now()));
    assert_ne!(at("task", "1", now()), at("task", "1", seconds(1)));
}

#[test]
fn test_data_class_type_equals() {
    let se = scheduled_execution(execution("OneTime", "id1", now(), Some(b"1".to_vec())));
    assert_eq!(se.data::<i32>().unwrap(), 1);
}

#[test]
fn test_data_class_type_not_equals() {
    let se = scheduled_execution(execution("OneTime", "id1", now(), Some(b"1".to_vec())));
    let error = se.data::<String>().unwrap_err();
    assert!(matches!(error, Error::Serialization { .. }), "{error:?}");
    assert!(
        error
            .to_string()
            .starts_with("Failed to deserialize task data into alloc::string::String"),
        "{error}"
    );
}

// ekbatan-py's test_scheduled_execution.py
#[test]
fn it_exposes_the_row() {
    let mut row = execution("a-task", "an-id", now(), Some(b"\"x\"".to_vec()));
    row.picked = true;
    row.picked_by = Some("node-1".to_owned());
    row.consecutive_failures = 2;
    row.last_failure = Some(seconds(-1));
    row.last_success = Some(seconds(-9));
    let se = scheduled_execution(row.clone());
    assert_eq!(se.execution(), &row);
    assert_eq!(
        (se.task_instance().task_name(), se.task_instance().id()),
        ("a-task", "an-id")
    );
    assert_eq!(se.execution_time(), now());
    assert!(se.is_picked());
    assert_eq!(se.picked_by(), Some("node-1"));
    assert_eq!(se.consecutive_failures(), 2);
    assert_eq!(se.last_failure(), Some(seconds(-1)));
    assert_eq!(se.last_success(), Some(seconds(-9)));
    assert_eq!(se.raw_data(), Some(&b"\"x\""[..]));
}

#[test]
fn no_data_is_no_data() {
    let se = scheduled_execution(execution("a-task", "an-id", now(), None));
    assert_eq!(se.raw_data(), None);
    se.data::<()>().unwrap();
    assert_eq!(se.data::<Option<i32>>().unwrap(), None);
    assert!(se.data::<i32>().is_err(), "NULL is not a number");
}

#[test]
fn a_scheduled_execution_shows_as_java_s() {
    let se = scheduled_execution(execution("a-task", "an-id", now(), None));
    assert_eq!(
        se.to_string(),
        "ScheduledExecution{execution=Execution: task=a-task, id=an-id, \
         executionTime=2026-03-01T12:00:00.123456Z, picked=false, pickedBy=null, \
         lastHeartbeat=null, version=1}"
    );
    assert_eq!(format!("{se:?}"), se.to_string());
    let mut hashes = std::collections::HashSet::new();
    hashes.insert(se.clone());
    assert!(hashes.contains(&se));
    assert_eq!(
        ExecutionTimeAndId::from(&se),
        ExecutionTimeAndId::new(now(), "an-id")
    );
}

// ekbatan-py's test_client.py
#[test]
fn the_options_object_reads_back() {
    assert_eq!(
        ScheduleOptions::WHEN_EXISTS_DO_NOTHING.when_exists(),
        WhenExists::DoNothing
    );
    assert_eq!(
        ScheduleOptions::WHEN_EXISTS_RESCHEDULE.when_exists(),
        WhenExists::Reschedule
    );
}

#[test]
fn it_names_itself() {
    assert_eq!(SchedulerClient::NAME, "SchedulerClient");
    assert_eq!(DEFAULT_BATCH_SIZE, 100);
}

#[test]
fn a_client_event_carries_what_happened() {
    let context = ClientEventContext::new(
        ClientEventType::Schedule,
        StandardTaskInstanceId::of("a-task", "an-id"),
        now(),
    );
    let event = ClientEvent::new(context.clone());
    assert_eq!(event.context(), &context);
    assert_eq!(event.context().event_type(), ClientEventType::Schedule);
    assert_eq!(
        event.context().task_instance_id(),
        &StandardTaskInstanceId::of("a-task", "an-id")
    );
    assert_eq!(event.context().execution_time(), now());
}

#[test]
fn the_three_kinds_of_client_event() {
    let kinds = [
        ClientEventType::Schedule,
        ClientEventType::Reschedule,
        ClientEventType::Cancel,
    ];
    let names: Vec<String> = kinds.iter().map(ToString::to_string).collect();
    assert_eq!(names, ["SCHEDULE", "RESCHEDULE", "CANCEL"]);
}
