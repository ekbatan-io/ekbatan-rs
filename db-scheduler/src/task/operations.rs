//! Java's `ExecutionOperations`: what a completion, failure or dead-execution handler may do to
//! the execution it was called about. Remove it, move it to a new time, or replace it with
//! another task's instance; each move is also told to the listeners, so a scheduler that has
//! gone to sleep wakes for work it created itself.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::{
    Execution, ExecutionComplete, ExecutionResult, HasTaskName, RescheduleUpdate,
    RescheduleUpdateBuilder, SchedulableInstance, ScheduledTaskInstance, StandardTaskInstanceId,
    TaskInstance, TaskInstanceId,
};
use crate::event::SchedulerListener;
use crate::repository::TaskRepository;
use crate::serializer::Serializer;
use crate::{Clock, Error, Instant};

/// What a handler may do to one execution: Java's `ExecutionOperations<T>`, `T` being the
/// task's data type.
pub struct ExecutionOperations<T> {
    task_repository: Arc<dyn TaskRepository>,
    scheduler_listeners: Arc<dyn SchedulerListener>,
    execution: Execution,
    clock: Arc<dyn Clock>,
    serializer: Arc<dyn Serializer>,
    data_type: PhantomData<fn() -> T>,
}

impl<T> ExecutionOperations<T> {
    pub fn new(
        task_repository: Arc<dyn TaskRepository>,
        scheduler_listeners: Arc<dyn SchedulerListener>,
        execution: Execution,
        clock: Arc<dyn Clock>,
        serializer: Arc<dyn Serializer>,
    ) -> Self {
        ExecutionOperations {
            task_repository,
            scheduler_listeners,
            execution,
            clock,
            serializer,
            data_type: PhantomData,
        }
    }

    /// The same operations, for a task whose data is a `U`.
    #[cfg_attr(not(test), allow(dead_code))] // the scheduler's (layer 10)
    pub(crate) fn retyped<U>(self) -> ExecutionOperations<U> {
        ExecutionOperations {
            task_repository: self.task_repository,
            scheduler_listeners: self.scheduler_listeners,
            execution: self.execution,
            clock: self.clock,
            serializer: self.serializer,
            data_type: PhantomData,
        }
    }

    /// The execution, as it was when the handler was called.
    pub fn execution(&self) -> &Execution {
        &self.execution
    }

    /// The execution's instance with its data as a `T`, read from the stored bytes (only
    /// when asked, as Java reads the data only when a handler asks for it).
    pub fn task_instance(&self) -> Result<TaskInstance<T>, Error>
    where
        T: DeserializeOwned,
    {
        let stored = &self.execution.task_instance;
        let data = self.serializer.deserialize_data(stored.data().as_deref())?;
        Ok(stored.with_data(data))
    }

    /// Done for good: the same as [`remove`](Self::remove), since the row is what would run it
    /// again.
    pub async fn stop(&self) -> Result<(), Error> {
        self.remove().await
    }

    pub async fn remove(&self) -> Result<(), Error> {
        self.task_repository.remove(&self.execution).await
    }

    /// Replaces the execution with `schedulable`, of this task or another, in one statement:
    /// a crash in between cannot lose the work. Its time is worked out from the clock once.
    pub async fn remove_and_schedule_new<N: Serialize>(
        &self,
        schedulable: &(impl SchedulableInstance<N> + ?Sized),
    ) -> Result<(), Error> {
        let execution_time = schedulable.next_execution_time(self.clock.now())?;
        let instance = schedulable.task_instance();
        let data = self.serializer.serialize_data(instance.data())?;
        let id = StandardTaskInstanceId::of(instance.task_name(), instance.id());
        let new_instance = ScheduledTaskInstance::new(instance.with_data(data), execution_time);
        let execution_time = self
            .task_repository
            .replace(&self.execution, new_instance)
            .await?;
        self.hint_execution_scheduled(&id, execution_time);
        Ok(())
    }

    /// Moves the execution to `next_execution_time`, recording how this run went: a success
    /// sets the last success and zeroes the failure count, a failure sets the last failure and
    /// counts one more. The data is left as it is.
    pub async fn reschedule(
        &self,
        completed: &ExecutionComplete,
        next_execution_time: Instant,
    ) -> Result<(), Error> {
        let update = RescheduleUpdate::to_execution_time(next_execution_time);
        self.reschedule_with(completed, update).await
    }

    /// As [`reschedule`](Self::reschedule), and the data becomes `new_data`.
    pub async fn reschedule_with_data(
        &self,
        completed: &ExecutionComplete,
        next_execution_time: Instant,
        new_data: &T,
    ) -> Result<(), Error>
    where
        T: Serialize,
    {
        let data = self.serializer.serialize_data(new_data)?;
        let update = RescheduleUpdate::to_execution_time(next_execution_time).data(data);
        self.reschedule_with(completed, update).await
    }

    async fn reschedule_with(
        &self,
        completed: &ExecutionComplete,
        update: RescheduleUpdateBuilder<Vec<u8>>,
    ) -> Result<(), Error> {
        let update = match completed.result() {
            ExecutionResult::Ok => update
                .last_success(completed.time_done())
                .last_failure(self.execution.last_failure)
                .consecutive_failures(0),
            ExecutionResult::Failed => update
                .last_success(self.execution.last_success)
                .last_failure(completed.time_done())
                .consecutive_failures(self.execution.consecutive_failures.saturating_add(1)),
        }
        .build();
        let next_execution_time = update.execution_time;
        self.task_repository
            .reschedule(&self.execution, update)
            .await?;
        self.hint_execution_scheduled(&completed.execution().task_instance, next_execution_time);
        Ok(())
    }

    fn hint_execution_scheduled(&self, id: &dyn TaskInstanceId, next_execution_time: Instant) {
        self.scheduler_listeners
            .on_execution_scheduled(id, next_execution_time);
    }
}

impl<T> fmt::Debug for ExecutionOperations<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ExecutionOperations({})", self.execution)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::{TimeDelta, TimeZone, Utc};
    use serde::Deserialize;

    use super::*;
    use crate::SettableClock;
    use crate::event::tests::RecordingListener;
    use crate::repository::recording::{Call, RecordingRepository};
    use crate::serializer::JsonSerializer;
    use crate::task::{NewValue, SchedulableTaskInstance, TaskData};

    pub(crate) fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    /// An execution of `a-task`/`an-id` at `now()`, with these failures before it and this data.
    pub(crate) fn an_execution(consecutive_failures: i32, data: TaskData) -> Execution {
        let mut execution = Execution::new(now(), TaskInstance::new("a-task", "an-id", data));
        execution.consecutive_failures = consecutive_failures;
        execution
    }

    pub(crate) fn success(execution: &Execution, done: Instant) -> ExecutionComplete {
        ExecutionComplete::success(execution.clone(), done - TimeDelta::seconds(1), done)
    }

    pub(crate) fn failure(execution: &Execution, done: Instant) -> ExecutionComplete {
        let cause: crate::task::FailureCause = Arc::new(Error::illegal_state("x"));
        ExecutionComplete::failure(
            execution.clone(),
            done - TimeDelta::seconds(1),
            done,
            Some(cause),
        )
    }

    /// The pieces an `ExecutionOperations` is made of, kept to look at afterwards.
    pub(crate) struct Fixture {
        pub(crate) repository: Arc<RecordingRepository>,
        pub(crate) listener: Arc<RecordingListener>,
        pub(crate) clock: Arc<SettableClock>,
    }

    impl Fixture {
        pub(crate) fn new() -> Self {
            Self::with_repository(RecordingRepository::default())
        }

        pub(crate) fn with_repository(repository: RecordingRepository) -> Self {
            Fixture {
                repository: Arc::new(repository),
                listener: Arc::new(RecordingListener::default()),
                clock: Arc::new(SettableClock::at(now())),
            }
        }

        pub(crate) fn operations<T>(&self, execution: &Execution) -> ExecutionOperations<T> {
            ExecutionOperations::new(
                self.repository.clone(),
                self.listener.clone(),
                execution.clone(),
                self.clock.clone(),
                Arc::new(JsonSerializer),
            )
        }

        pub(crate) fn calls(&self) -> Vec<Call> {
            self.repository.calls()
        }

        pub(crate) fn hints(&self) -> Vec<(String, String, Instant)> {
            self.listener.scheduled.lock().unwrap().clone()
        }

        /// The one call made, which must be a reschedule.
        pub(crate) fn rescheduled(&self) -> RescheduleUpdate<Vec<u8>> {
            match self.calls().as_slice() {
                [Call::Reschedule(_, update)] => update.clone(),
                calls => panic!("expected one reschedule, got {calls:?}"),
            }
        }
    }

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Counter {
        n: u32,
    }

    #[tokio::test]
    async fn removing_deletes_the_execution() {
        let fixture = Fixture::new();
        let execution = an_execution(0, None);
        fixture.operations::<()>(&execution).remove().await.unwrap();
        fixture.operations::<()>(&execution).stop().await.unwrap();
        assert_eq!(
            fixture.calls(),
            vec![Call::Remove(execution.clone()), Call::Remove(execution)]
        );
        assert!(fixture.hints().is_empty(), "a removal schedules nothing");
    }

    #[tokio::test]
    async fn a_success_records_the_success_and_zeroes_the_failures() {
        let fixture = Fixture::new();
        let mut execution = an_execution(3, None);
        let earlier_failure = now() - TimeDelta::hours(2);
        execution.last_failure = Some(earlier_failure);
        execution.last_success = Some(now() - TimeDelta::days(1));
        let done = now() + TimeDelta::seconds(5);
        let next = now() + TimeDelta::hours(1);
        let operations = fixture.operations::<()>(&execution);
        operations
            .reschedule(&success(&execution, done), next)
            .await
            .unwrap();
        assert_eq!(
            fixture.rescheduled(),
            RescheduleUpdate::to_execution_time(next)
                .last_success(done)
                .last_failure(earlier_failure)
                .consecutive_failures(0)
                .build()
        );
        assert_eq!(
            fixture.hints(),
            vec![("a-task".into(), "an-id".into(), next)]
        );
    }

    #[tokio::test]
    async fn a_failure_records_the_failure_and_counts_it() {
        let fixture = Fixture::new();
        let mut execution = an_execution(3, None);
        let earlier_success = now() - TimeDelta::days(1);
        execution.last_success = Some(earlier_success);
        let done = now() + TimeDelta::seconds(5);
        let next = now() + TimeDelta::minutes(1);
        let operations = fixture.operations::<()>(&execution);
        operations
            .reschedule(&failure(&execution, done), next)
            .await
            .unwrap();
        assert_eq!(
            fixture.rescheduled(),
            RescheduleUpdate::to_execution_time(next)
                .last_success(earlier_success)
                .last_failure(done)
                .consecutive_failures(4)
                .build()
        );
    }

    #[tokio::test]
    async fn a_first_failure_keeps_the_empty_columns_empty() {
        let fixture = Fixture::new();
        let execution = an_execution(0, None);
        let operations = fixture.operations::<()>(&execution);
        operations
            .reschedule(&failure(&execution, now()), now())
            .await
            .unwrap();
        let update = fixture.rescheduled();
        assert_eq!(update.last_success, Some(NewValue::of(None)));
        assert_eq!(update.consecutive_failures, Some(NewValue::of(1)));
        assert_eq!(update.data, None, "the data is left as it is");
    }

    #[tokio::test]
    async fn a_failure_count_at_the_maximum_stays_there() {
        // Java's int wraps to a negative count; here it stops at the maximum
        let fixture = Fixture::new();
        let execution = an_execution(i32::MAX, None);
        let operations = fixture.operations::<()>(&execution);
        operations
            .reschedule(&failure(&execution, now()), now())
            .await
            .unwrap();
        assert_eq!(
            fixture.rescheduled().consecutive_failures,
            Some(NewValue::of(i32::MAX))
        );
    }

    #[tokio::test]
    async fn new_data_is_serialized() {
        let fixture = Fixture::new();
        let execution = an_execution(0, Some(br#"{"n":1}"#.to_vec()));
        let operations = fixture.operations::<Counter>(&execution);
        operations
            .reschedule_with_data(&success(&execution, now()), now(), &Counter { n: 2 })
            .await
            .unwrap();
        assert_eq!(
            fixture.rescheduled().data,
            Some(NewValue::of(br#"{"n":2}"#.to_vec()))
        );
    }

    #[tokio::test]
    async fn null_new_data_clears_the_column() {
        let fixture = Fixture::new();
        let execution = an_execution(0, Some(b"5".to_vec()));
        let operations = fixture.operations::<Option<u32>>(&execution);
        operations
            .reschedule_with_data(&success(&execution, now()), now(), &None)
            .await
            .unwrap();
        assert_eq!(fixture.rescheduled().data, Some(NewValue::of(None)));
    }

    #[tokio::test]
    async fn the_data_is_read_only_when_asked() {
        let fixture = Fixture::new();
        let execution = an_execution(0, Some(b"not json".to_vec()));
        let operations = fixture.operations::<Counter>(&execution);
        // moving it does not need the data
        operations
            .reschedule(&success(&execution, now()), now())
            .await
            .unwrap();
        assert!(matches!(
            operations.task_instance().unwrap_err(),
            Error::Serialization { .. }
        ));
        let readable = an_execution(0, Some(br#"{"n":7}"#.to_vec()));
        let instance = fixture
            .operations::<Counter>(&readable)
            .task_instance()
            .unwrap();
        assert_eq!(instance.data(), &Counter { n: 7 });
        assert_eq!((instance.task_name(), instance.id()), ("a-task", "an-id"));
    }

    #[tokio::test]
    async fn replacing_fixes_the_time_from_the_clock_and_serializes_the_data() {
        let fixture = Fixture::new();
        let execution = an_execution(0, None);
        let reads = Arc::new(AtomicUsize::new(0));
        let counted = reads.clone();
        let next = SchedulableTaskInstance::with_next_execution_time(
            TaskInstance::new("next-task", "an-id", Counter { n: 3 }),
            crate::task::NextExecutionTime::from_fn(move |now| {
                counted.fetch_add(1, Ordering::SeqCst);
                Ok(now + TimeDelta::minutes(5))
            }),
        );
        fixture.clock.set(now() + TimeDelta::hours(1));
        let operations = fixture.operations::<()>(&execution);
        operations.remove_and_schedule_new(&next).await.unwrap();
        let expected_time = now() + TimeDelta::hours(1) + TimeDelta::minutes(5);
        match fixture.calls().as_slice() {
            [Call::Replace(replaced, new_instance, data)] => {
                assert_eq!(replaced, &execution);
                assert_eq!(new_instance.execution_time(), expected_time);
                assert_eq!(new_instance.task_name(), "next-task");
                assert_eq!(data.as_deref(), Some(&br#"{"n":3}"#[..]));
            }
            calls => panic!("expected one replace, got {calls:?}"),
        }
        assert_eq!(reads.load(Ordering::SeqCst), 1);
        assert_eq!(
            fixture.hints(),
            vec![("next-task".into(), "an-id".into(), expected_time)]
        );
    }

    #[tokio::test]
    async fn a_time_that_cannot_be_worked_out_replaces_nothing() {
        let fixture = Fixture::new();
        let execution = an_execution(0, None);
        let next = SchedulableTaskInstance::with_next_execution_time(
            TaskInstance::without_data("next-task", "an-id"),
            crate::task::NextExecutionTime::from_fn(|_| Err(Error::illegal_argument("no time"))),
        );
        let operations = fixture.operations::<()>(&execution);
        assert!(operations.remove_and_schedule_new(&next).await.is_err());
        assert!(fixture.calls().is_empty());
        assert!(fixture.hints().is_empty());
    }

    #[tokio::test]
    async fn a_failing_statement_comes_back_and_nothing_is_hinted() {
        let fixture =
            Fixture::with_repository(RecordingRepository::failing("the database is gone"));
        let execution = an_execution(0, None);
        let operations = fixture.operations::<()>(&execution);
        let error = operations
            .reschedule(&success(&execution, now()), now())
            .await
            .unwrap_err();
        assert_eq!(error.to_string(), "the database is gone");
        assert!(operations.remove().await.is_err());
        let next = SchedulableTaskInstance::new(TaskInstance::without_data("n", "i"), now());
        assert!(operations.remove_and_schedule_new(&next).await.is_err());
        assert_eq!(fixture.calls().len(), 3);
        assert!(fixture.hints().is_empty());
    }

    #[test]
    fn it_names_its_execution() {
        let fixture = Fixture::new();
        let operations = fixture.operations::<()>(&an_execution(0, None));
        assert!(
            format!("{operations:?}")
                .starts_with("ExecutionOperations(Execution: task=a-task, id=an-id"),
            "{operations:?}"
        );
    }
}
