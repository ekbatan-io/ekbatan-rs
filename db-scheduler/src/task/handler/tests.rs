//! ekbatan-py's test_handlers.py, then what Rust adds. Each test runs a handler against a real
//! `ExecutionOperations` over a recording repository, and asserts the statements it asked for.

use std::io;
use std::sync::{Mutex, OnceLock};

use chrono::{NaiveTime, TimeZone, Utc};
use serde::Deserialize;

use super::*;
use crate::ZoneId;
use crate::repository::recording::{Call, RecordingRepository};
use crate::task::operations::tests::{Fixture, an_execution, failure, now, success};
use crate::task::schedule::{Daily, FixedDelay};
use crate::task::{
    Execution, HasTaskName, NewValue, RescheduleUpdate, SimpleTaskDescriptor,
    StandardTaskInstanceId,
};

fn every(seconds: u64) -> Arc<dyn Schedule> {
    Arc::new(FixedDelay::of_seconds(seconds).unwrap())
}

fn minutes(n: u64) -> Duration {
    Duration::from_secs(60 * n)
}

/// The time of the one reschedule the handler asked for.
fn rescheduled_to(fixture: &Fixture) -> Instant {
    fixture.rescheduled().execution_time
}

fn removed(fixture: &Fixture, execution: &Execution) -> bool {
    fixture.calls() == vec![Call::Remove(execution.clone())]
}

async fn fail<H: FailureHandler<()>>(handler: &H, consecutive_failures: i32) -> Fixture {
    let fixture = Fixture::new();
    let execution = an_execution(consecutive_failures, None);
    handler
        .on_failure(&failure(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    fixture
}

/// What the tracing macros write while `body` runs, at debug level and up.
struct Logs(Arc<Mutex<Vec<u8>>>);

impl Logs {
    fn capture() -> (Logs, tracing::subscriber::DefaultGuard) {
        let buffer = Arc::new(Mutex::new(Vec::new()));
        let writer = buffer.clone();
        let subscriber = tracing_subscriber::fmt()
            .with_ansi(false)
            .with_max_level(tracing::Level::DEBUG)
            .with_writer(move || BufferWriter(writer.clone()))
            .finish();
        (Logs(buffer), tracing::subscriber::set_default(subscriber))
    }

    fn text(&self) -> String {
        String::from_utf8(self.0.lock().unwrap().clone()).unwrap()
    }
}

struct BufferWriter(Arc<Mutex<Vec<u8>>>);

impl io::Write for BufferWriter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

const MAX_RETRIES_WARNING: &str = "Execution has failed max retries for task instance \
     TaskInstance: task=a-task, id=an-id, priority=50. Removing.";

// ------------------------------------------------------------------------------ completion

#[tokio::test]
async fn on_complete_remove_deletes_the_row() {
    let fixture = Fixture::new();
    let execution = an_execution(0, None);
    OnCompleteRemove
        .complete(
            &success(&execution, now()),
            &fixture.operations::<()>(&execution),
        )
        .await
        .unwrap();
    assert!(removed(&fixture, &execution));
}

#[tokio::test]
async fn on_complete_reschedule_uses_the_schedule() {
    let fixture = Fixture::new();
    let execution = an_execution(0, None);
    OnCompleteReschedule::<()>::new(every(10))
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    let update = fixture.rescheduled();
    assert_eq!(update.execution_time, now() + TimeDelta::seconds(10));
    assert_eq!(update.data, None, "the data is left as it is");
    assert_eq!(update.last_success, Some(NewValue::of(now())));
}

#[tokio::test]
async fn on_complete_reschedule_can_replace_the_data() {
    let fixture = Fixture::new();
    let execution = an_execution(0, Some(b"1".to_vec()));
    let handler = OnCompleteReschedule::with_data(every(10), 2);
    assert_eq!(handler.new_data(), Some(&2));
    handler
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    assert_eq!(
        fixture.rescheduled().data,
        Some(NewValue::of(b"2".to_vec()))
    );
}

#[tokio::test]
async fn on_complete_reschedule_can_clear_the_data() {
    let fixture = Fixture::new();
    let execution = an_execution(0, Some(b"1".to_vec()));
    OnCompleteReschedule::<Option<u32>>::with_data(every(10), None)
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    assert_eq!(fixture.rescheduled().data, Some(NewValue::of(None)));
}

#[tokio::test]
async fn a_disabled_schedule_gives_an_error_and_no_statement() {
    let fixture = Fixture::new();
    let execution = an_execution(0, None);
    let result = OnCompleteReschedule::<()>::new(Arc::new(crate::task::schedule::DisabledSchedule))
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await;
    assert!(result.is_err());
    assert!(fixture.calls().is_empty());
}

#[tokio::test]
async fn a_completion_handler_is_anything_that_implements_it() {
    struct Custom(Mutex<Vec<&'static str>>);

    impl CompletionHandler<()> for Custom {
        fn complete<'a>(
            &'a self,
            _: &'a ExecutionComplete,
            _: &'a ExecutionOperations<()>,
        ) -> HandlerFuture<'a> {
            self.0.lock().unwrap().push("mine");
            Box::pin(async { Ok(()) })
        }
    }

    let fixture = Fixture::new();
    let execution = an_execution(0, None);
    let custom = Custom(Mutex::default());
    custom
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    assert_eq!(*custom.0.lock().unwrap(), vec!["mine"]);

    // a closure, shared, boxed
    let closure: Arc<dyn CompletionHandler<()>> = Arc::new(handler_fn(
        |complete: &ExecutionComplete, operations: &ExecutionOperations<()>| {
            Box::pin(async move { operations.reschedule(complete, now()).await })
        },
    ));
    let boxed: Box<dyn CompletionHandler<()>> = Box::new(closure.clone());
    boxed
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    assert_eq!(rescheduled_to(&fixture), now());
}

#[test]
fn on_complete_reschedule_reads_as_java_writes_it() {
    assert_eq!(
        OnCompleteReschedule::<()>::new(every(10)).to_string(),
        "OnCompleteReschedule with FixedDelay duration=PT10S"
    );
}

// --------------------------------------------------------------------------------- failure

#[tokio::test]
async fn retry_later_adds_a_fixed_delay() {
    let fixture = fail(&OnFailureRetryLater::new(minutes(5)), 0).await;
    assert_eq!(rescheduled_to(&fixture), now() + TimeDelta::minutes(5));
    assert_eq!(
        fixture.rescheduled().consecutive_failures,
        Some(NewValue::of(1))
    );
}

#[tokio::test]
async fn reschedule_on_failure_follows_the_schedule() {
    let eight = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
    let daily = Arc::new(Daily::with_zone(ZoneId::utc(), [eight]).unwrap());
    let fixture = fail(&OnFailureReschedule::new(daily), 0).await;
    assert_eq!(
        rescheduled_to(&fixture),
        Utc.with_ymd_and_hms(2026, 1, 2, 8, 0, 0).unwrap()
    );
}

#[tokio::test]
async fn exponential_backoff_grows_with_the_failure_count() {
    // sleep * rate ^ consecutive_failures, which is Java's formula
    for (failures, millis) in [(0, 10_000), (1, 15_000), (2, 22_500), (3, 33_750)] {
        let handler = ExponentialBackoffFailureHandler::new(Duration::from_secs(10));
        let fixture = fail(&handler, failures).await;
        assert_eq!(
            rescheduled_to(&fixture),
            now() + TimeDelta::milliseconds(millis),
            "after {failures} failures"
        );
    }
}

#[tokio::test]
async fn the_backoff_multiplier_can_be_set() {
    let handler = ExponentialBackoffFailureHandler::with_rate(Duration::from_secs(1), 2.0);
    let fixture = fail(&handler, 2).await;
    assert_eq!(rescheduled_to(&fixture), now() + TimeDelta::seconds(4));
}

#[test]
fn the_backoff_rounds_to_the_millisecond_half_up() {
    // Java's Math.round: 1.5 ms -> 2, 33.75 -> 34, 2.25 -> 2
    let handler = ExponentialBackoffFailureHandler::new(Duration::from_millis(1));
    assert_eq!(handler.retry_delay(1), TimeDelta::milliseconds(2));
    assert_eq!(handler.retry_delay(2), TimeDelta::milliseconds(2));
    let ten = ExponentialBackoffFailureHandler::new(Duration::from_millis(10));
    assert_eq!(ten.retry_delay(3), TimeDelta::milliseconds(34));
    // sub-millisecond sleeps count as whole milliseconds, as Java's toMillis()
    let tiny = ExponentialBackoffFailureHandler::new(Duration::from_micros(1_999));
    assert_eq!(tiny.retry_delay(0), TimeDelta::milliseconds(1));
}

#[tokio::test]
async fn a_backoff_past_the_latest_time_is_an_error_and_no_statement() {
    let handler = ExponentialBackoffFailureHandler::new(Duration::from_secs(3600));
    let fixture = Fixture::new();
    let execution = an_execution(1000, None);
    let result = handler
        .on_failure(
            &failure(&execution, now()),
            &fixture.operations::<()>(&execution),
        )
        .await;
    assert!(
        result
            .unwrap_err()
            .to_string()
            .contains("past the latest time"),
        "1.5 ^ 1000 hours is past any date"
    );
    assert!(fixture.calls().is_empty());
}

// ----------------------------------------------------------------------------- max retries

#[tokio::test]
async fn it_retries_until_the_cap_then_removes() {
    let handler = max_retries::<()>(3).retry_every(minutes(1)).then_remove();
    assert_eq!(handler.max_retries(), 3);
    // consecutive_failures is what failed before this one, so 2 means this is the third
    for before in [0, 1, 2] {
        let fixture = fail(&handler, before).await;
        assert_eq!(
            rescheduled_to(&fixture),
            now() + TimeDelta::minutes(1),
            "attempt {} retries",
            before + 1
        );
    }
    let fixture = Fixture::new();
    let execution = an_execution(3, None);
    handler
        .on_failure(&failure(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    assert!(
        removed(&fixture, &execution),
        "the fourth failure is past max_retries=3"
    );
}

#[tokio::test]
async fn it_can_back_off_rather_than_retry_at_a_fixed_delay() {
    let handler = max_retries::<()>(5)
        .with_backoff(Duration::from_secs(10))
        .then_remove();
    let fixture = fail(&handler, 2).await;
    assert_eq!(
        rescheduled_to(&fixture),
        now() + TimeDelta::milliseconds(22_500)
    );
    let doubling = max_retries::<()>(5)
        .with_backoff_multiplier(Duration::from_secs(10), 2.0)
        .then_remove();
    let fixture = fail(&doubling, 2).await;
    assert_eq!(rescheduled_to(&fixture), now() + TimeDelta::seconds(40));
}

#[tokio::test]
async fn the_listener_is_told_when_the_cap_is_reached() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let told = seen.clone();
    let handler = max_retries::<()>(1)
        .retry_every(minutes(1))
        .then_remove_with(move |complete: &ExecutionComplete| {
            told.lock()
                .unwrap()
                .push(complete.execution().id().to_owned());
        });
    let fixture = Fixture::new();
    let execution = an_execution(1, None);
    let (logs, _guard) = Logs::capture();
    handler
        .on_failure(&failure(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    assert_eq!(*seen.lock().unwrap(), vec!["an-id".to_owned()]);
    assert!(removed(&fixture, &execution));
    // and it warns too, as Java's thenRemove(listener) does
    assert!(logs.text().contains(MAX_RETRIES_WARNING), "{}", logs.text());
}

#[tokio::test]
async fn the_default_listener_warns() {
    // Java's OnMaxRetriesLogWarn, what then_remove() and then(handler) use
    let handler = max_retries::<()>(1).retry_every(minutes(1)).then_remove();
    let (logs, _guard) = Logs::capture();
    let fixture = fail(&handler, 1).await;
    assert_eq!(fixture.calls().len(), 1);
    assert!(logs.text().contains(MAX_RETRIES_WARNING), "{}", logs.text());
    assert_eq!(logs.text().matches("failed max retries").count(), 1);
}

#[tokio::test]
async fn it_can_be_passed_explicitly() {
    let handler = max_retries::<()>(1).retry_every(minutes(1)).then_with(
        handler_fn(|_, operations: &ExecutionOperations<()>| Box::pin(operations.remove())),
        OnMaxRetriesLogWarn,
    );
    let (logs, _guard) = Logs::capture();
    let fixture = fail(&handler, 1).await;
    assert_eq!(fixture.calls().len(), 1);
    assert_eq!(logs.text().matches("failed max retries").count(), 1);
}

#[tokio::test]
async fn then_takes_an_arbitrary_final_handler() {
    let called = Arc::new(Mutex::new(Vec::new()));
    let calls = called.clone();
    let handler = max_retries::<()>(1)
        .retry_every(minutes(1))
        .then(handler_fn(
            move |_: &ExecutionComplete, _: &ExecutionOperations<()>| {
                calls.lock().unwrap().push("gave up");
                Box::pin(async { Ok(()) })
            },
        ));
    let fixture = fail(&handler, 5).await;
    assert_eq!(*called.lock().unwrap(), vec!["gave up"]);
    assert!(
        fixture.calls().is_empty(),
        "the final handler decides, and did nothing"
    );
}

#[tokio::test]
async fn when_the_final_handler_fails_the_listener_is_not_told() {
    // Java calls the listener after the handler, so a handler that throws skips it
    let told = Arc::new(Mutex::new(0));
    let count = told.clone();
    let handler = max_retries::<()>(0).retry_every(minutes(1)).then_with(
        handler_fn(|_, _: &ExecutionOperations<()>| {
            Box::pin(async { Err(Error::illegal_state("cannot give up")) })
        }),
        move |_: &ExecutionComplete| *count.lock().unwrap() += 1,
    );
    let fixture = Fixture::new();
    let execution = an_execution(0, None);
    let result = handler
        .on_failure(&failure(&execution, now()), &fixture.operations(&execution))
        .await;
    assert_eq!(result.unwrap_err().to_string(), "cannot give up");
    assert_eq!(*told.lock().unwrap(), 0);
}

#[tokio::test]
async fn the_failure_count_cannot_overflow() {
    let handler = max_retries::<()>(i32::MAX)
        .retry_every(minutes(1))
        .then_remove();
    let fixture = fail(&handler, i32::MAX).await;
    assert_eq!(
        rescheduled_to(&fixture),
        now() + TimeDelta::minutes(1),
        "i32::MAX failures before, plus this one, is still not past i32::MAX"
    );
}

#[test]
fn it_says_what_it_retries_with() {
    let handler = max_retries::<()>(3).retry_every(minutes(1)).then_remove();
    assert_eq!(
        format!("{handler:?}"),
        "MaxRetries { max_retries: 3, retry: OnFailureRetryLater { sleep_duration: 60s } }"
    );
}

// ----------------------------------------------------------------------------- dead executions

#[tokio::test]
async fn revive_reschedules_to_now() {
    // the default: a scheduler died holding the row, so another picks the work up
    let fixture = Fixture::new();
    let execution = an_execution(0, None);
    let found_dead = now() + TimeDelta::minutes(30);
    let dead = ExecutionComplete::failure(execution.clone(), found_dead, found_dead, None);
    ReviveDeadExecution
        .dead_execution(&dead, &fixture.operations::<()>(&execution))
        .await
        .unwrap();
    assert_eq!(
        rescheduled_to(&fixture),
        found_dead,
        "now by the scheduler's clock"
    );
    assert_eq!(
        fixture.hints(),
        vec![("a-task".into(), "an-id".into(), found_dead)]
    );
}

#[tokio::test]
async fn cancel_removes_the_row() {
    // for work that must not be repeated
    let fixture = Fixture::new();
    let execution = an_execution(0, None);
    let dead = ExecutionComplete::failure(execution.clone(), now(), now(), None);
    CancelDeadExecution
        .dead_execution(&dead, &fixture.operations::<()>(&execution))
        .await
        .unwrap();
    assert!(removed(&fixture, &execution));
}

#[tokio::test]
async fn reviving_and_cancelling_say_so() {
    let execution = an_execution(0, None);
    let dead = ExecutionComplete::failure(execution.clone(), now(), now(), None);
    let (logs, _guard) = Logs::capture();
    let fixture = Fixture::new();
    ReviveDeadExecution
        .dead_execution(&dead, &fixture.operations::<()>(&execution))
        .await
        .unwrap();
    CancelDeadExecution
        .dead_execution(&dead, &fixture.operations::<()>(&execution))
        .await
        .unwrap();
    let text = logs.text();
    assert!(
        text.contains(
            "Reviving dead execution: Execution: task=a-task, id=an-id, \
             executionTime=2026-01-01T12:00:00Z, picked=false, pickedBy=null, \
             lastHeartbeat=null, version=1 to 2026-01-01T12:00:00Z"
        ),
        "{text}"
    );
    assert!(
        text.contains("Cancelling dead execution: Execution: task=a-task"),
        "{text}"
    );
}

// ------------------------------------------------------- reschedule using the data's schedule

/// Data that keeps its own schedule: a fixed delay of `seconds`.
#[derive(Serialize, Deserialize)]
struct EverySeconds {
    seconds: u64,
    #[serde(skip)]
    schedule: OnceLock<FixedDelay>,
}

impl ScheduleAndData for EverySeconds {
    fn schedule(&self) -> &dyn Schedule {
        self.schedule
            .get_or_init(|| FixedDelay::of_seconds(self.seconds).unwrap())
    }
}

#[tokio::test]
async fn it_reads_the_schedule_off_the_instance_data() {
    // a failed run of a task with its schedule in its data goes back on that schedule
    let fixture = Fixture::new();
    let execution = an_execution(0, Some(br#"{"seconds":30}"#.to_vec()));
    OnFailureRescheduleUsingTaskDataSchedule::<EverySeconds>::new()
        .on_failure(&failure(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    assert_eq!(rescheduled_to(&fixture), now() + TimeDelta::seconds(30));
}

#[tokio::test]
async fn data_that_does_not_read_is_an_error_and_no_statement() {
    let fixture = Fixture::new();
    let execution = an_execution(0, Some(br#"{"n":1}"#.to_vec()));
    let result = OnFailureRescheduleUsingTaskDataSchedule::<EverySeconds>::default()
        .on_failure(&failure(&execution, now()), &fixture.operations(&execution))
        .await;
    assert!(matches!(result, Err(Error::Serialization { .. })));
    assert!(fixture.calls().is_empty());
}

// ----------------------------------------------------------------------------- handing off

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Step {
    n: u32,
}

/// What `handler` replaced `a-task`/`an-id` with: the new instance's name, id, data and time.
async fn replaced<C: Send + Sync>(
    handler: &impl CompletionHandler<C>,
    data: Option<&[u8]>,
) -> (String, String, Option<Vec<u8>>, Instant) {
    let fixture = Fixture::new();
    fixture.clock.set(now() + TimeDelta::minutes(7));
    let execution = an_execution(0, data.map(<[u8]>::to_vec));
    handler
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await
        .unwrap();
    match fixture.calls().as_slice() {
        [Call::Replace(old, new_instance, data)] => {
            assert_eq!(old, &execution);
            let hinted = fixture.hints();
            assert_eq!(
                hinted,
                vec![(
                    new_instance.task_name().to_owned(),
                    new_instance.id().to_owned(),
                    new_instance.execution_time()
                )]
            );
            (
                new_instance.task_name().to_owned(),
                new_instance.id().to_owned(),
                data.clone(),
                new_instance.execution_time(),
            )
        }
        calls => panic!("expected one replace, got {calls:?}"),
    }
}

#[tokio::test]
async fn the_next_step_keeps_the_same_instance_id() {
    let (task, id, data, _) = replaced(&OnCompleteReplace::<(), ()>::new("next-task"), None).await;
    assert_eq!(
        (task.as_str(), id.as_str(), data),
        ("next-task", "an-id", None)
    );
}

#[tokio::test]
async fn data_can_be_handed_to_the_next_step() {
    let handler = OnCompleteReplace::<(), Step>::with_data("next-task", Step { n: 1 });
    let (_, _, data, _) = replaced(&handler, None).await;
    assert_eq!(data.as_deref(), Some(&br#"{"n":1}"#[..]));
}

#[tokio::test]
async fn its_time_comes_from_the_clock_it_is_given() {
    // a function of now, not a time taken when the handler was made
    let (_, _, _, time) = replaced(&OnCompleteReplace::<(), ()>::new("next-task"), None).await;
    assert_eq!(time, now() + TimeDelta::minutes(7));
}

#[tokio::test]
async fn it_accepts_a_task_to_describe_the_next_step() {
    let next = SimpleTaskDescriptor::<Step>::of("next-task");
    let handler = OnCompleteReplace::<(), Step>::to_task(&next, Step { n: 2 });
    let (task, _, data, _) = replaced(&handler, None).await;
    assert_eq!(task, "next-task");
    assert_eq!(data.as_deref(), Some(&br#"{"n":2}"#[..]));
}

#[tokio::test]
async fn it_accepts_a_function_when_the_next_step_depends_on_this_one() {
    let handler = OnCompleteReplace::<Step, Step>::with_creator(|current| {
        SchedulableTaskInstance::new(
            TaskInstance::new(
                "next-task",
                format!("after-{}", current.id()),
                Step {
                    n: current.data().n + 1,
                },
            ),
            now(),
        )
    });
    let (task, id, data, time) = replaced(&handler, Some(br#"{"n":4}"#)).await;
    assert_eq!((task.as_str(), id.as_str()), ("next-task", "after-an-id"));
    assert_eq!(data.as_deref(), Some(&br#"{"n":5}"#[..]));
    assert_eq!(time, now());
}

#[tokio::test]
async fn a_function_over_data_that_does_not_read_replaces_nothing() {
    let handler = OnCompleteReplace::<Step, ()>::with_creator(|current| {
        SchedulableTaskInstance::new(TaskInstance::without_data("next", current.id()), now())
    });
    let fixture = Fixture::new();
    let execution = an_execution(0, Some(b"[]".to_vec()));
    let result = handler
        .complete(&success(&execution, now()), &fixture.operations(&execution))
        .await;
    assert!(matches!(result, Err(Error::Serialization { .. })));
    assert!(fixture.calls().is_empty());
}

#[test]
fn it_reads_as_java_writes_it() {
    let named = OnCompleteReplace::<(), ()>::new("next-task");
    assert_eq!(named.to_string(), "OnCompleteReplace with task 'next-task'");
    assert_eq!(named.new_task_name(), "next-task");
    let creator = OnCompleteReplace::<(), ()>::with_creator(|current| {
        SchedulableTaskInstance::new(TaskInstance::without_data("x", current.id()), now())
    });
    assert_eq!(
        creator.to_string(),
        "OnCompleteReplace with task '<hidden>'"
    );
}

#[tokio::test]
async fn a_handler_error_comes_back_from_the_repository() {
    let fixture = Fixture::with_repository(RecordingRepository::failing("deadlock"));
    let execution = an_execution(0, None);
    let operations = fixture.operations::<()>(&execution);
    let complete = success(&execution, now());
    for result in [
        OnCompleteRemove.complete(&complete, &operations).await,
        OnCompleteReschedule::new(every(1))
            .complete(&complete, &operations)
            .await,
        OnCompleteReplace::new("n")
            .complete(&complete, &operations)
            .await,
        OnFailureRetryLater::new(minutes(1))
            .on_failure(&complete, &operations)
            .await,
        ReviveDeadExecution
            .dead_execution(&complete, &operations)
            .await,
        CancelDeadExecution
            .dead_execution(&complete, &operations)
            .await,
    ] {
        assert_eq!(result.unwrap_err().to_string(), "deadlock");
    }
    assert!(fixture.hints().is_empty());
}

#[test]
fn the_identity_types_line_up() {
    // what the hint carries is a TaskInstanceId
    let id = StandardTaskInstanceId::of("t", "i");
    let as_id: &dyn TaskInstanceId = &id;
    assert_eq!(as_id.id(), "i");
    let _: RescheduleUpdate<Vec<u8>> = RescheduleUpdate::to_execution_time(now()).build();
}
