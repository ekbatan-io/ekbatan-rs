//! Java's AbstractTaskTest, OneTimeTaskTest, RecurringTaskTest, CustomTaskTest and
//! RecurringTaskWithPersistentScheduleTest; ekbatan-py's test_tasks.py (but scheduling on
//! startup, which runs through the client: its cases are in `client::tests`); then what Rust
//! adds. A task is run for real: its body, then the handler it returns, against a recording
//! repository.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use chrono::{NaiveTime, TimeDelta, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use super::*;
use crate::repository::recording::Call;
use crate::task::handler::{CancelDeadExecution, OnCompleteRemove, OnCompleteReplace, handler_fn};
use crate::task::operations::tests::{Fixture, now};
use crate::task::schedule::{Daily, FixedDelay, PersistentCronSchedule, Schedule, Schedules};
use crate::task::{
    CompletionHandler, Execution, ExecutionComplete, ExecutionContext, ExecutionOperations,
    HasTaskName, NewValue, Priority, SchedulableInstance, SimpleTaskDescriptor,
    StandardTaskInstanceId, Task, TaskData, TaskInstance, TaskInstanceId, TaskResult,
};
use crate::{Error, Instant, ZoneId};

fn every_10s() -> FixedDelay {
    FixedDelay::of_seconds(10).unwrap()
}

fn at_eight() -> Daily {
    Daily::with_zone(ZoneId::utc(), [NaiveTime::from_hms_opt(8, 0, 0).unwrap()]).unwrap()
}

fn next_eight() -> Instant {
    Utc.with_ymd_and_hms(2026, 1, 2, 8, 0, 0).unwrap()
}

fn execution_of(task: &str, data: TaskData) -> Execution {
    Execution::new(now(), TaskInstance::new(task, "an-id", data))
}

fn context(execution: &Execution) -> ExecutionContext {
    crate::test_support::execution_context(execution)
}

fn failed(execution: &Execution) -> ExecutionComplete {
    let cause: crate::task::FailureCause = Arc::new(Error::illegal_state("x"));
    ExecutionComplete::failure(execution.clone(), now(), now(), Some(cause))
}

/// Runs `task` on `data` (stored as `stored`), then the completion handler it returns, and
/// gives back what was asked of the repository.
async fn run<T, K>(task: &K, data: T, stored: TaskData) -> Fixture
where
    K: Task<T>,
    T: 'static,
{
    let fixture = Fixture::new();
    let execution = execution_of(task.task_name(), stored);
    let instance = TaskInstance::new(task.task_name(), "an-id", data);
    let handler = task.execute(instance, context(&execution)).await.unwrap();
    let complete = ExecutionComplete::success(execution.clone(), now(), now());
    handler
        .complete(&complete, &fixture.operations(&execution))
        .await
        .unwrap();
    fixture
}

/// Runs `task`'s failure handler on a failed run.
async fn fail<T: 'static, K: Task<T>>(task: &K, stored: TaskData) -> Fixture {
    let fixture = Fixture::new();
    let execution = execution_of(task.task_name(), stored);
    task.failure_handler()
        .on_failure(&failed(&execution), &fixture.operations(&execution))
        .await
        .unwrap();
    fixture
}

/// Runs `task`'s dead-execution handler.
async fn die<T: 'static, K: Task<T>>(task: &K, stored: TaskData) -> Fixture {
    let fixture = Fixture::new();
    let execution = execution_of(task.task_name(), stored);
    let found_dead = ExecutionComplete::failure(execution.clone(), now(), now(), None);
    task.dead_execution_handler()
        .dead_execution(&found_dead, &fixture.operations(&execution))
        .await
        .unwrap();
    fixture
}

fn removed(fixture: &Fixture) -> bool {
    matches!(fixture.calls().as_slice(), [Call::Remove(_)])
}

fn rescheduled_to(fixture: &Fixture) -> Instant {
    fixture.rescheduled().execution_time
}

async fn nothing(_: TaskInstance<()>, _: ExecutionContext) -> TaskResult {
    Ok(())
}

// ------------------------------------------------------------------------------- one-time

#[tokio::test]
async fn a_one_time_task_removes_itself_when_it_completes() {
    let task = Tasks::one_time("t").execute(nothing);
    assert!(removed(&run(&task, (), None).await));
}

#[test]
fn a_one_time_task_s_default_priority_is_medium() {
    // Java's OneTimeTaskTest.should_have_default_priority
    let task = Tasks::one_time("name").execute(nothing);
    assert_eq!(task.default_priority(), Priority::MEDIUM);
    assert_eq!(
        task.instance("id1").priority(),
        OneTimeTask::<()>::DEFAULT_PRIORITY
    );
}

#[test]
fn a_one_time_task_s_default_priority_can_be_set() {
    // Java's OneTimeTaskTest.should_override_default_priority
    let task = Tasks::one_time("name")
        .default_priority(Priority::LOW)
        .execute(nothing);
    assert_eq!(task.instance("id1").priority(), Priority::LOW);
}

#[tokio::test]
async fn a_one_time_task_retries_after_five_minutes_by_default() {
    let task = Tasks::one_time("t").execute(nothing);
    assert_eq!(
        rescheduled_to(&fail(&task, None).await),
        now() + TimeDelta::minutes(5)
    );
    let reset = Tasks::one_time("t")
        .on_failure(CancelOnFailure)
        .on_failure_retry_later()
        .execute(nothing);
    assert_eq!(
        rescheduled_to(&fail(&reset, None).await),
        now() + TimeDelta::minutes(5)
    );
}

#[tokio::test]
async fn a_one_time_task_revives_a_dead_execution_by_default() {
    let task = Tasks::one_time("t").execute(nothing);
    assert_eq!(rescheduled_to(&die(&task, None).await), now());
}

#[test]
fn a_one_time_task_s_schedulable_instance_runs_when_scheduled() {
    let task = Tasks::one_time("t").execute(nothing);
    let schedulable = task.schedulable_instance("i");
    assert_eq!(schedulable.next_execution_time(now()).unwrap(), now());
    assert_eq!(schedulable.task_instance().priority(), Priority::MEDIUM);
    let with_data = Tasks::one_time_with_data::<u32>("t")
        .execute(|_, _| async { Ok(()) })
        .schedulable_instance_with_data("i", 4);
    assert_eq!(with_data.task_instance().data(), &4);
}

/// A failure handler that removes the execution.
struct CancelOnFailure;

impl<T> crate::task::FailureHandler<T> for CancelOnFailure {
    fn on_failure<'a>(
        &'a self,
        _: &'a ExecutionComplete,
        operations: &'a ExecutionOperations<T>,
    ) -> crate::task::handler::HandlerFuture<'a> {
        Box::pin(operations.remove())
    }
}

#[tokio::test]
async fn a_one_time_task_s_handlers_can_be_replaced() {
    let task = Tasks::one_time("t")
        .on_failure(CancelOnFailure)
        .on_dead_execution(CancelDeadExecution)
        .execute(nothing);
    assert!(removed(&fail(&task, None).await));
    assert!(removed(&die(&task, None).await));
    let revived = Tasks::one_time("t")
        .on_dead_execution(CancelDeadExecution)
        .on_dead_execution_revive()
        .execute(nothing);
    assert_eq!(rescheduled_to(&die(&revived, None).await), now());
}

// ------------------------------------------------------------------------------ recurring

#[tokio::test]
async fn a_recurring_task_reschedules_itself_when_it_completes() {
    let task = Tasks::recurring("t", every_10s()).execute(nothing);
    let fixture = run(&task, (), None).await;
    let update = fixture.rescheduled();
    assert_eq!(update.execution_time, now() + TimeDelta::seconds(10));
    assert_eq!(update.data, None, "the data stays as it is");
}

#[test]
fn a_recurring_task_s_single_instance_is_called_recurring() {
    assert_eq!(RecurringTask::<()>::INSTANCE, "recurring");
    let task = Tasks::recurring("t", every_10s()).execute(nothing);
    assert_eq!(
        task.default_task_instance(),
        StandardTaskInstanceId::of("t", "recurring")
    );
}

#[test]
fn a_recurring_task_s_default_priority_is_high() {
    // Java's RecurringTaskTest.should_have_default_priority
    let task = Tasks::recurring("recurring-a", at_eight()).execute(nothing);
    assert_eq!(task.default_priority(), Priority::HIGH);
    assert_eq!(
        task.instance("id1").priority(),
        RecurringTask::<()>::DEFAULT_PRIORITY
    );
}

#[test]
fn a_recurring_task_s_default_priority_can_be_set() {
    // Java's RecurringTaskTest.should_override_default_priority
    let task = Tasks::recurring("recurring-a", at_eight())
        .default_priority(Priority::LOW)
        .execute(nothing);
    assert_eq!(task.instance("id1").priority(), Priority::LOW);
}

#[tokio::test]
async fn a_recurring_task_s_failure_leaves_the_schedule_alone() {
    // the next run is the next scheduled one, not a hurried retry
    let task = Tasks::recurring("t", at_eight()).execute(nothing);
    assert_eq!(rescheduled_to(&fail(&task, None).await), next_eight());
    let reset = Tasks::recurring("t", at_eight())
        .on_failure(CancelOnFailure)
        .on_failure_reschedule()
        .execute(nothing);
    assert_eq!(rescheduled_to(&fail(&reset, None).await), next_eight());
}

#[tokio::test]
async fn a_recurring_task_revives_a_dead_execution_and_its_handlers_can_be_replaced() {
    let task = Tasks::recurring("t", at_eight()).execute(nothing);
    assert_eq!(rescheduled_to(&die(&task, None).await), now());
    let replaced = Tasks::recurring("t", at_eight())
        .on_failure(CancelOnFailure)
        .on_dead_execution(CancelDeadExecution)
        .execute(nothing);
    assert!(removed(&fail(&replaced, None).await));
    assert!(removed(&die(&replaced, None).await));
    let revived = Tasks::recurring("t", at_eight())
        .on_dead_execution(CancelDeadExecution)
        .on_dead_execution_revive()
        .execute(nothing);
    assert_eq!(rescheduled_to(&die(&revived, None).await), now());
}

#[tokio::test]
async fn execute_stateful_carries_data_to_the_next_run() {
    let task = Tasks::recurring_with_data::<u32>("t", every_10s())
        .execute_stateful(|instance, _| async move { Ok(instance.data() + 1) });
    let fixture = run(&task, 41, Some(b"41".to_vec())).await;
    let update = fixture.rescheduled();
    assert_eq!(update.execution_time, now() + TimeDelta::seconds(10));
    assert_eq!(update.data, Some(NewValue::of(b"42".to_vec())));
}

#[test]
fn default_priority_with_data() {
    // Java's AbstractTaskTest.test_default_priority_with_data
    let task = Tasks::recurring_with_data::<String>("task", at_eight())
        .execute_stateful(|_, _| async { Ok(String::new()) });
    assert_eq!(
        task.default_priority(),
        task.instance_with_data("id", "data".into()).priority()
    );
}

#[test]
fn default_priority_without_data() {
    // Java's AbstractTaskTest.test_default_priority_without_data
    let task = Tasks::recurring("task", at_eight()).execute(nothing);
    assert_eq!(task.default_priority(), task.instance("id").priority());
}

#[test]
fn default_priority_with_instance_builder() {
    // Java's AbstractTaskTest.test_default_priority_with_instance_builder
    let task = Tasks::recurring("task", at_eight()).execute(nothing);
    assert_eq!(
        task.default_priority(),
        task.instance_builder("id").build().priority()
    );
}

#[test]
fn a_recurring_task_s_schedulable_instance_starts_at_the_first_scheduled_time() {
    let task = Tasks::recurring("t", at_eight()).execute(nothing);
    let schedulable = task.schedulable_instance("other");
    assert_eq!(
        schedulable.next_execution_time(now()).unwrap(),
        next_eight()
    );
    // the task's default priority (Java's gives MEDIUM here; PORTING.md)
    assert_eq!(schedulable.task_instance().priority(), Priority::HIGH);
    let with_data = Tasks::recurring_with_data::<u8>("t", at_eight())
        .execute(|_, _| async { Ok(()) })
        .schedulable_instance_with_data("other", 9);
    assert_eq!(with_data.task_instance().data(), &9);
}

#[test]
fn a_recurring_task_reads_as_java_writes_it() {
    let task = Tasks::recurring("t", every_10s()).execute(nothing);
    assert_eq!(
        task.to_string(),
        "RecurringTask name=t, onComplete=OnCompleteReschedule with FixedDelay duration=PT10S"
    );
    assert_eq!(task.schedule().to_string(), "FixedDelay duration=PT10S");
}

#[tokio::test]
async fn a_recurring_task_takes_its_schedule_in_any_form() {
    let parsed = Schedules::parse_schedule("FIXED_DELAY|10s").unwrap();
    let shared: Arc<dyn Schedule> = Arc::new(every_10s());
    for task in [
        Tasks::recurring("t", parsed).execute(nothing),
        Tasks::recurring("t", shared).execute(nothing),
        Tasks::recurring("t", Arc::new(every_10s())).execute(nothing),
    ] {
        assert_eq!(
            rescheduled_to(&run(&task, (), None).await),
            now() + TimeDelta::seconds(10)
        );
    }
}

// --------------------------------------------------------------------------------- custom

#[tokio::test]
async fn a_custom_task_s_body_decides_what_happens_next() {
    let task = Tasks::custom::<u32>("t").execute(|instance, _| async move {
        let next: Box<dyn CompletionHandler<u32>> = if *instance.data() > 1 {
            Box::new(OnCompleteRemove)
        } else {
            Box::new(OnCompleteReplace::new("next-task"))
        };
        Ok(next)
    });
    assert!(removed(&run(&task, 2, None).await));
    let replaced = run(&task, 1, None).await;
    assert!(matches!(replaced.calls().as_slice(), [Call::Replace(..)]));
}

#[test]
fn a_custom_task_s_default_execution_time_can_be_set() {
    let task = Tasks::custom::<()>("t")
        .default_execution_time(|now| now + TimeDelta::hours(1))
        .execute(|_, _| async { Ok(Box::new(OnCompleteRemove) as Box<dyn CompletionHandler<()>>) });
    let schedulable = task.schedulable_instance("i");
    assert_eq!(
        schedulable.next_execution_time(now()).unwrap(),
        now() + TimeDelta::hours(1)
    );
    let default = Tasks::custom::<u8>("t")
        .execute(|_, _| async { Ok(Box::new(OnCompleteRemove) as Box<dyn CompletionHandler<u8>>) });
    let with_data = default.schedulable_instance_with_data("i", 3);
    assert_eq!(
        with_data.next_execution_time(now()).unwrap(),
        now(),
        "by default, then"
    );
    assert_eq!(with_data.task_instance().data(), &3);
}

fn custom_done(
    _: TaskInstance<()>,
    _: ExecutionContext,
) -> futures_util::future::Ready<TaskResult<Box<dyn CompletionHandler<()>>>> {
    futures_util::future::ready(Ok(
        Box::new(OnCompleteRemove) as Box<dyn CompletionHandler<()>>
    ))
}

#[test]
fn a_custom_task_s_default_priority() {
    // Java's CustomTaskTest
    let task = Tasks::custom::<()>("name").execute(custom_done);
    assert_eq!(task.default_priority(), CustomTask::<()>::DEFAULT_PRIORITY);
    assert_eq!(task.default_priority(), Priority::MEDIUM);
    let low = Tasks::custom::<()>("name")
        .default_priority(Priority::LOW)
        .execute(custom_done);
    assert_eq!(low.default_priority(), Priority::LOW);
}

#[tokio::test]
async fn a_custom_task_s_handlers() {
    let task = Tasks::custom::<()>("t").execute(custom_done);
    assert_eq!(
        rescheduled_to(&fail(&task, None).await),
        now() + TimeDelta::minutes(5)
    );
    assert_eq!(rescheduled_to(&die(&task, None).await), now());
    let by_schedule = Tasks::custom::<()>("t")
        .on_failure_reschedule(at_eight())
        .on_dead_execution(CancelDeadExecution)
        .execute(custom_done);
    assert_eq!(
        rescheduled_to(&fail(&by_schedule, None).await),
        next_eight()
    );
    assert!(removed(&die(&by_schedule, None).await));
    let replaced = Tasks::custom::<()>("t")
        .on_failure(CancelOnFailure)
        .on_dead_execution(CancelDeadExecution)
        .on_dead_execution_revive()
        .execute(custom_done);
    assert!(removed(&fail(&replaced, None).await));
    assert_eq!(rescheduled_to(&die(&replaced, None).await), now());
}

// ------------------------------------------------------------------- instances of a task

#[test]
fn a_task_makes_instances_of_itself() {
    let task = Tasks::one_time_with_data::<String>("t").execute(|_, _| async { Ok(()) });
    let instance = task.instance("i");
    assert_eq!(
        (
            instance.task_name(),
            instance.id(),
            instance.data().as_str()
        ),
        ("t", "i", "")
    );
    let with_data = task.instance_with_data("j", "x".into());
    assert_eq!(with_data.data(), "x");
    assert_eq!(task.instance_id("i"), StandardTaskInstanceId::of("t", "i"));
    assert_eq!(task.name(), "t");
}

#[test]
fn an_instance_inherits_the_task_s_default_priority_and_can_set_its_own() {
    let task = Tasks::one_time("t")
        .default_priority(Priority::HIGH)
        .execute(nothing);
    assert_eq!(task.instance("i").priority(), Priority::HIGH);
    assert_eq!(
        task.instance_builder("i")
            .priority(Priority::LOW)
            .build()
            .priority(),
        Priority::LOW
    );
}

// --------------------------------------------------------- recurring with persistent schedule

fn cron_at_eight() -> PersistentCronSchedule {
    PersistentCronSchedule::with_zone("0 0 8 * * ?", ZoneId::utc()).unwrap()
}

/// The schedule as the crate stores it (through its serializer, so with sorted keys).
fn stored(schedule: &PersistentCronSchedule) -> TaskData {
    let serializer: &dyn crate::serializer::Serializer = &crate::serializer::JsonSerializer;
    serializer.serialize_data(schedule).unwrap()
}

async fn nothing_persistent(
    _: TaskInstance<PersistentCronSchedule>,
    _: ExecutionContext,
) -> TaskResult {
    Ok(())
}

#[tokio::test]
async fn it_reschedules_by_the_schedule_in_its_data() {
    let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
        .execute(nothing_persistent);
    let fixture = run(&task, cron_at_eight(), stored(&cron_at_eight())).await;
    let update = fixture.rescheduled();
    assert_eq!(update.execution_time, next_eight());
    assert_eq!(update.data, None, "the data stays as it is");
}

#[tokio::test]
async fn execute_stateful_reschedules_by_the_new_data_s_schedule() {
    let at_nine = PersistentCronSchedule::with_zone("0 0 9 * * ?", ZoneId::utc()).unwrap();
    let next = at_nine.clone();
    let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
        .execute_stateful(move |_, _| {
            let next = next.clone();
            async move { Ok(next) }
        });
    let fixture = run(&task, cron_at_eight(), stored(&cron_at_eight())).await;
    let update = fixture.rescheduled();
    assert_eq!(
        update.execution_time,
        Utc.with_ymd_and_hms(2026, 1, 2, 9, 0, 0).unwrap()
    );
    assert_eq!(update.data, Some(NewValue::of(stored(&at_nine).unwrap())));
}

#[test]
fn its_schedulable_instance_starts_at_the_data_s_first_time() {
    let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
        .execute(nothing_persistent);
    let schedulable = task.schedulable_instance_with_data("i", cron_at_eight());
    assert_eq!(
        schedulable.next_execution_time(now()).unwrap(),
        next_eight()
    );
    assert_eq!(schedulable.task_instance().priority(), Priority::HIGH);
}

#[tokio::test]
async fn a_failure_also_goes_by_the_data_s_schedule() {
    let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
        .execute(nothing_persistent);
    assert_eq!(
        rescheduled_to(&fail(&task, stored(&cron_at_eight())).await),
        next_eight()
    );
}

#[test]
fn its_default_priority_matches_a_recurring_task() {
    // Java's RecurringTaskWithPersistentScheduleTest priority tests
    let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("name")
        .execute(nothing_persistent);
    assert_eq!(
        task.default_priority(),
        RecurringTaskWithPersistentSchedule::<PersistentCronSchedule>::DEFAULT_PRIORITY
    );
    assert_eq!(
        task.default_priority(),
        RecurringTask::<()>::DEFAULT_PRIORITY
    );
    let low = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("name")
        .default_priority(Priority::LOW)
        .execute(nothing_persistent);
    assert_eq!(low.default_priority(), Priority::LOW);
}

#[tokio::test]
async fn it_revives_a_dead_execution_by_default_and_the_handler_can_be_replaced() {
    // Java's should_have_ReviveDeadExecution_as_default_DeadExecutionHandler and
    // should_overwrite_DeadExecutionHandler, for a plain and a stateful body
    let builder = || Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("name");
    let stateful = |_: TaskInstance<PersistentCronSchedule>, _: ExecutionContext| async {
        Ok(cron_at_eight())
    };
    for task in [
        builder().execute(nothing_persistent),
        builder().execute_stateful(stateful),
    ] {
        assert_eq!(rescheduled_to(&die(&task, None).await), now());
    }
    for task in [
        builder()
            .on_dead_execution(CancelDeadExecution)
            .execute(nothing_persistent),
        builder()
            .on_dead_execution(CancelDeadExecution)
            .execute_stateful(stateful),
    ] {
        assert!(removed(&die(&task, None).await));
    }
    let revived = builder()
        .on_dead_execution(CancelDeadExecution)
        .on_dead_execution_revive()
        .on_failure(CancelOnFailure)
        .execute(nothing_persistent);
    assert_eq!(rescheduled_to(&die(&revived, None).await), now());
    assert!(removed(&fail(&revived, None).await));
}

#[tokio::test]
async fn stored_data_that_does_not_read_is_an_error_and_no_statement() {
    // ekbatan-py's "data that lost its type": here the stored bytes must read as the data type
    let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
        .execute(nothing_persistent);
    let fixture = Fixture::new();
    let execution = execution_of("t", Some(br#"{"n":1}"#.to_vec()));
    let handler = task
        .execute(
            TaskInstance::new("t", "an-id", cron_at_eight()),
            context(&execution),
        )
        .await
        .unwrap();
    let complete = ExecutionComplete::success(execution.clone(), now(), now());
    let result = handler
        .complete(&complete, &fixture.operations(&execution))
        .await;
    assert!(matches!(result, Err(Error::Serialization { .. })));
    assert!(fixture.calls().is_empty());
}

#[tokio::test]
async fn a_persistent_task_can_keep_any_shipped_schedule_in_its_data() {
    // the schedule's kind is not fixed by the type, and the data cannot be cloned
    type AnySchedule = PlainScheduleAndData<Box<dyn Schedule>, String>;
    let task = Tasks::recurring_with_persistent_schedule::<AnySchedule>("t").execute(
        |instance: TaskInstance<AnySchedule>, _| async move {
            assert_eq!(instance.data().data().map(String::as_str), Some("report"));
            Ok(())
        },
    );
    let data =
        || -> AnySchedule { PlainScheduleAndData::of(Box::new(at_eight()), "report".into()) };
    let schedulable = task.schedulable_instance_with_data("i", data());
    assert_eq!(
        schedulable.next_execution_time(now()).unwrap(),
        next_eight()
    );
    let serializer: &dyn crate::serializer::Serializer = &crate::serializer::JsonSerializer;
    let stored = serializer.serialize_data(&data()).unwrap();
    let fixture = run(&task, data(), stored).await;
    assert_eq!(fixture.rescheduled().execution_time, next_eight());
}

#[test]
fn a_persistent_task_reads_as_its_name() {
    let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
        .execute(nothing_persistent);
    assert_eq!(
        task.to_string(),
        "RecurringTaskWithPersistentSchedule name=t"
    );
}

// ---------------------------------------------------------------------------- descriptors

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
struct Order {
    number: u32,
}

#[tokio::test]
async fn a_task_can_be_declared_from_a_descriptor() {
    // so code that only schedules shares the name and data type with the code that runs
    let descriptor = SimpleTaskDescriptor::<Order>::of("remote-task");
    let task = Tasks::one_time_for(&descriptor).execute(|instance, _| async move {
        assert_eq!(instance.data().number, 5);
        Ok(())
    });
    assert_eq!(task.task_name(), "remote-task");
    assert!(removed(&run(&task, Order { number: 5 }, None).await));
    let recurring = Tasks::recurring_for(&descriptor, every_10s()).execute(|_, _| async { Ok(()) });
    assert_eq!(recurring.instance("x").data(), &Order::default());
    let custom = Tasks::custom_for(&descriptor).execute(|_, _| async {
        Ok(Box::new(OnCompleteRemove) as Box<dyn CompletionHandler<Order>>)
    });
    assert_eq!(custom.name(), "remote-task");
    let persistent = Tasks::recurring_with_persistent_schedule_for(&SimpleTaskDescriptor::<
        PersistentCronSchedule,
    >::of("remote-persistent"))
    .execute(nothing_persistent);
    assert_eq!(persistent.name(), "remote-persistent");
}

// --------------------------------------------------------------------------- what Rust adds

#[tokio::test]
async fn the_body_sees_the_execution_in_its_context() {
    let seen = Arc::new(Mutex::new(None));
    let saw = seen.clone();
    let task = Tasks::one_time("t").execute(move |instance, context| {
        let saw = saw.clone();
        async move {
            *saw.lock().unwrap() = Some((instance.id().to_owned(), context.execution().version));
            Ok(())
        }
    });
    run(&task, (), None).await;
    assert_eq!(*seen.lock().unwrap(), Some(("an-id".to_owned(), 1)));
}

#[tokio::test]
async fn a_failing_body_s_error_comes_back_from_execute() {
    let task = Tasks::one_time("t")
        .execute(|_, _| async { Err::<(), _>("the mail server is down".into()) });
    let execution = execution_of("t", None);
    let result = task
        .execute(
            TaskInstance::without_data("t", "an-id"),
            context(&execution),
        )
        .await;
    assert_eq!(
        result.err().map(|error| error.to_string()),
        Some("the mail server is down".to_owned())
    );
}

#[tokio::test]
async fn errors_convert_with_the_question_mark() {
    let task = Tasks::one_time_with_data::<String>("t").execute(|instance, _| async move {
        let _number: u32 = instance.data().parse()?;
        Ok(())
    });
    let execution = execution_of("t", None);
    let result = task
        .execute(
            TaskInstance::new("t", "an-id", "seven".to_owned()),
            context(&execution),
        )
        .await;
    assert_eq!(
        result.err().map(|error| error.to_string()),
        Some("invalid digit found in string".to_owned())
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocking_body_runs_off_the_async_threads() {
    let runs = Arc::new(AtomicUsize::new(0));
    let counted = runs.clone();
    let task = Tasks::one_time("t").execute_blocking(move |_, _| {
        // blocking here is allowed: this is a blocking thread
        std::thread::sleep(std::time::Duration::from_millis(5));
        counted.fetch_add(1, Ordering::SeqCst);
        Ok(())
    });
    assert!(removed(&run(&task, (), None).await));
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    let failing = Tasks::one_time("t").execute_blocking(|_, _| Err("no".into()));
    let execution = execution_of("t", None);
    let result = failing
        .execute(
            TaskInstance::without_data("t", "an-id"),
            context(&execution),
        )
        .await;
    assert_eq!(
        result.err().map(|error| error.to_string()),
        Some("no".to_owned())
    );
}

#[tokio::test]
async fn a_panic_in_a_blocking_body_carries_on_as_a_panic() {
    let task = Arc::new(
        Tasks::one_time("t").execute_blocking(|_, _| -> TaskResult { panic!("the body broke") }),
    );
    let execution = execution_of("t", None);
    let joined = tokio::spawn(async move {
        let _ = task
            .execute(
                TaskInstance::without_data("t", "an-id"),
                context(&execution),
            )
            .await;
    })
    .await;
    let panic = joined.unwrap_err().into_panic();
    assert_eq!(panic.downcast_ref::<&str>(), Some(&"the body broke"));
}

#[tokio::test]
async fn the_blocking_and_stateful_forms_of_every_builder() {
    let recurring = Tasks::recurring("t", every_10s()).execute_blocking(|_, _| Ok(()));
    assert_eq!(
        rescheduled_to(&run(&recurring, (), None).await),
        now() + TimeDelta::seconds(10)
    );
    let stateful = Tasks::recurring_with_data::<u8>("t", every_10s())
        .execute_stateful_blocking(|instance, _| Ok(instance.data() * 2));
    assert_eq!(
        run(&stateful, 4, None).await.rescheduled().data,
        Some(NewValue::of(b"8".to_vec()))
    );
    let custom = Tasks::custom::<()>("t")
        .execute_blocking(|_, _| Ok(Box::new(OnCompleteRemove) as Box<dyn CompletionHandler<()>>));
    assert!(removed(&run(&custom, (), None).await));
    let persistent = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
        .execute_blocking(|_, _| Ok(()));
    assert_eq!(
        rescheduled_to(&run(&persistent, cron_at_eight(), stored(&cron_at_eight())).await),
        next_eight()
    );
    let persistent_stateful =
        Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
            .execute_stateful_blocking(|instance, _| Ok(instance.into_data()));
    assert_eq!(
        run(
            &persistent_stateful,
            cron_at_eight(),
            stored(&cron_at_eight())
        )
        .await
        .rescheduled()
        .data,
        Some(NewValue::of(stored(&cron_at_eight()).unwrap()))
    );
}

#[tokio::test]
async fn a_shared_task_is_a_task() {
    let shared: Arc<dyn Task<()>> = Arc::new(Tasks::one_time("t").execute(nothing));
    assert_eq!(shared.task_name(), "t");
    assert_eq!(shared.default_priority(), Priority::MEDIUM);
    assert!(removed(&run(&shared, (), None).await));
    assert_eq!(
        rescheduled_to(&fail(&shared, None).await),
        now() + TimeDelta::minutes(5)
    );
    assert_eq!(rescheduled_to(&die(&shared, None).await), now());
}

#[tokio::test]
async fn anything_can_be_a_task() {
    struct Ping {
        handled: AtomicUsize,
    }

    impl HasTaskName for Ping {
        fn task_name(&self) -> &str {
            "ping"
        }
    }

    impl Task<()> for Ping {
        fn execute(
            &self,
            _: TaskInstance<()>,
            _: ExecutionContext,
        ) -> crate::task::ExecuteFuture<'_, ()> {
            Box::pin(async move {
                // the future may borrow the task
                self.handled.fetch_add(1, Ordering::SeqCst);
                Ok(
                    Box::new(handler_fn(|_, operations: &ExecutionOperations<()>| {
                        Box::pin(operations.remove())
                    })) as _,
                )
            })
        }

        fn failure_handler(&self) -> &dyn crate::task::FailureHandler<()> {
            &CancelOnFailure
        }

        fn dead_execution_handler(&self) -> &dyn crate::task::DeadExecutionHandler<()> {
            &CancelDeadExecution
        }
    }

    let ping = Ping {
        handled: AtomicUsize::new(0),
    };
    assert!(removed(&run(&ping, (), None).await));
    assert_eq!(ping.handled.load(Ordering::SeqCst), 1);
    assert_eq!(ping.default_priority(), Priority::MEDIUM);
}

#[test]
fn the_tasks_read_as_java_writes_them() {
    assert_eq!(
        Tasks::one_time("t").execute(nothing).to_string(),
        "OneTimeTask name=t"
    );
    assert_eq!(
        Tasks::custom::<()>("t").execute(custom_done).to_string(),
        "CustomTask name=t"
    );
    let core: crate::task::AbstractTask<()> = crate::task::AbstractTask::new(
        "t",
        Arc::new(CancelOnFailure),
        Arc::new(CancelDeadExecution),
        Priority::LOW,
    );
    assert_eq!(core.to_string(), "Task name=t");
    assert_eq!(core.default_priority(), Priority::LOW);
}

#[test]
fn the_ids_line_up() {
    let task = Tasks::one_time("t").execute(nothing);
    let id = task.instance_id("i");
    let as_id: &dyn TaskInstanceId = &id;
    assert_eq!((as_id.task_name(), as_id.id()), ("t", "i"));
}
