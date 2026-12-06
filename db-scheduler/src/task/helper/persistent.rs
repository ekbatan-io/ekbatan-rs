//! Java's `RecurringTaskWithPersistentSchedule` and `Tasks.RecurringTaskWithPersistentScheduleBuilder`.

use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;

use super::ScheduleAndData;
use crate::java_fmt;
use crate::task::abstract_task::{AbstractTask, Body, async_body, blocking_body, task_basics};
use crate::task::handler::{
    CompletionHandler, HandlerFuture, OnFailureRescheduleUsingTaskDataSchedule, ReviveDeadExecution,
};
use crate::task::{
    DeadExecutionHandler, ExecuteFuture, ExecutionComplete, ExecutionContext, ExecutionOperations,
    FailureHandler, NextExecutionTime, Priority, SchedulableTaskInstance, Task, TaskInstance,
    TaskResult,
};

/// A recurring task whose schedule is in each instance's data, so changing when it runs is an
/// update of its row, not a deploy: Java's `RecurringTaskWithPersistentSchedule`. It can have
/// many instances, each on its own schedule. A failure waits for the data's schedule; a dead
/// execution is revived. Built with
/// [`Tasks::recurring_with_persistent_schedule`](super::Tasks::recurring_with_persistent_schedule).
///
/// An instance needs data, which holds its schedule: there is no `instance(id)` or
/// `schedulable_instance(id)` without data (Java throws when they are called).
///
/// ```compile_fail,E0599
/// # use db_scheduler::task::helper::Tasks;
/// # use db_scheduler::task::schedule::PersistentCronSchedule;
/// let task = Tasks::recurring_with_persistent_schedule::<PersistentCronSchedule>("t")
///     .execute(|_instance, _context| async { Ok(()) });
/// let instance = task.instance("i"); // no data, so no schedule
/// ```
pub struct RecurringTaskWithPersistentSchedule<T> {
    core: AbstractTask<T>,
    body: PersistentBody<T>,
}

enum PersistentBody<T> {
    /// Runs; the next run follows the schedule in the data as it is.
    Plain(Body<T, ()>),
    /// Runs, and returns the data (and so the schedule) of the next run.
    Stateful(Body<T, T>),
}

task_basics!(RecurringTaskWithPersistentSchedule);

impl<T> RecurringTaskWithPersistentSchedule<T> {
    /// Java's `RecurringTaskWithPersistentSchedule.DEFAULT_PRIORITY`, a recurring task's.
    pub const DEFAULT_PRIORITY: i32 = Priority::HIGH;

    /// The instance `id` with `data`, to run at its schedule's first time after it is
    /// scheduled.
    pub fn schedulable_instance_with_data(
        &self,
        id: impl Into<String>,
        data: T,
    ) -> SchedulableTaskInstance<T>
    where
        T: ScheduleAndData + Clone + Send + Sync + 'static,
    {
        let schedule_from = data.clone();
        SchedulableTaskInstance::with_next_execution_time(
            self.core.instance_with_data(id, data),
            NextExecutionTime::from_fn(move |now| {
                schedule_from.schedule().initial_execution_time(now)
            }),
        )
    }
}

impl<T> Task<T> for RecurringTaskWithPersistentSchedule<T>
where
    T: ScheduleAndData + Serialize + DeserializeOwned + Send + Sync + 'static,
{
    fn execute(
        &self,
        task_instance: TaskInstance<T>,
        execution_context: ExecutionContext,
    ) -> ExecuteFuture<'_, T> {
        match &self.body {
            PersistentBody::Plain(body) => {
                let run = body(task_instance, execution_context);
                Box::pin(async move {
                    run.await?;
                    Ok(Box::new(RescheduleByStoredData(PhantomData)) as _)
                })
            }
            PersistentBody::Stateful(body) => {
                let run = body(task_instance, execution_context);
                Box::pin(async move {
                    let next_data = run.await?;
                    Ok(Box::new(RescheduleByNewData(next_data)) as _)
                })
            }
        }
    }

    fn failure_handler(&self) -> &dyn FailureHandler<T> {
        self.core.failure_handler()
    }

    fn dead_execution_handler(&self) -> &dyn DeadExecutionHandler<T> {
        self.core.dead_execution_handler()
    }

    fn default_priority(&self) -> i32 {
        self.core.default_priority()
    }
}

/// After a plain run: to the next time of the schedule in the execution's data.
struct RescheduleByStoredData<T>(PhantomData<fn() -> T>);

impl<T: ScheduleAndData + DeserializeOwned> CompletionHandler<T> for RescheduleByStoredData<T> {
    fn complete<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let next_execution_time = {
                let data = execution_operations.task_instance()?.into_data();
                data.schedule().next_execution_time(execution_complete)?
            };
            execution_operations
                .reschedule(execution_complete, next_execution_time)
                .await
        })
    }
}

/// After a stateful run: to the next time of the new data's schedule, with the new data.
struct RescheduleByNewData<T>(T);

impl<T: ScheduleAndData + Serialize + Send + Sync> CompletionHandler<T> for RescheduleByNewData<T> {
    fn complete<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let next_execution_time = self.0.schedule().next_execution_time(execution_complete)?;
            tracing::debug!(
                "Rescheduling task {} to {} with its new data",
                execution_complete.execution().task_instance,
                java_fmt::instant(next_execution_time)
            );
            execution_operations
                .reschedule_with_data(execution_complete, next_execution_time, &self.0)
                .await
        })
    }
}

impl<T> fmt::Display for RecurringTaskWithPersistentSchedule<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RecurringTaskWithPersistentSchedule name={}",
            self.core.name()
        )
    }
}

impl<T> fmt::Debug for RecurringTaskWithPersistentSchedule<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Java's `Tasks.RecurringTaskWithPersistentScheduleBuilder`. The data must carry a schedule:
///
/// ```compile_fail,E0277
/// # use db_scheduler::task::helper::Tasks;
/// // an i32 carries no schedule
/// let builder = Tasks::recurring_with_persistent_schedule::<i32>("t");
/// ```
pub struct RecurringTaskWithPersistentScheduleBuilder<T> {
    name: String,
    on_failure: Arc<dyn FailureHandler<T>>,
    on_dead_execution: Arc<dyn DeadExecutionHandler<T>>,
    default_priority: i32,
}

impl<T> RecurringTaskWithPersistentScheduleBuilder<T>
where
    T: ScheduleAndData + DeserializeOwned + 'static,
{
    pub fn new(name: impl Into<String>) -> Self {
        RecurringTaskWithPersistentScheduleBuilder {
            name: name.into(),
            on_failure: Arc::new(OnFailureRescheduleUsingTaskDataSchedule::<T>::new()),
            on_dead_execution: Arc::new(ReviveDeadExecution),
            default_priority: RecurringTaskWithPersistentSchedule::<T>::DEFAULT_PRIORITY,
        }
    }

    pub fn default_priority(mut self, priority: i32) -> Self {
        self.default_priority = priority;
        self
    }

    pub fn on_failure(mut self, failure_handler: impl FailureHandler<T> + 'static) -> Self {
        self.on_failure = Arc::new(failure_handler);
        self
    }

    /// A dead execution is revived (the default).
    pub fn on_dead_execution_revive(mut self) -> Self {
        self.on_dead_execution = Arc::new(ReviveDeadExecution);
        self
    }

    pub fn on_dead_execution(
        mut self,
        dead_execution_handler: impl DeadExecutionHandler<T> + 'static,
    ) -> Self {
        self.on_dead_execution = Arc::new(dead_execution_handler);
        self
    }

    /// The task, running `body` (async); the next run follows the schedule in the data.
    pub fn execute<F, Fut>(self, body: F) -> RecurringTaskWithPersistentSchedule<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = TaskResult> + Send + 'static,
    {
        self.build(PersistentBody::Plain(async_body(body)))
    }

    /// As [`execute`](Self::execute), on a blocking thread.
    pub fn execute_blocking<F>(self, body: F) -> RecurringTaskWithPersistentSchedule<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> TaskResult + Send + Sync + 'static,
        T: Send,
    {
        self.build(PersistentBody::Plain(blocking_body(body)))
    }

    /// The task, running `body` (async), whose result is the data, and so the schedule, of the
    /// next run: Java's `executeStateful`.
    pub fn execute_stateful<F, Fut>(self, body: F) -> RecurringTaskWithPersistentSchedule<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = TaskResult<T>> + Send + 'static,
    {
        self.build(PersistentBody::Stateful(async_body(body)))
    }

    /// As [`execute_stateful`](Self::execute_stateful), on a blocking thread.
    pub fn execute_stateful_blocking<F>(self, body: F) -> RecurringTaskWithPersistentSchedule<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> TaskResult<T> + Send + Sync + 'static,
        T: Send,
    {
        self.build(PersistentBody::Stateful(blocking_body(body)))
    }

    fn build(self, body: PersistentBody<T>) -> RecurringTaskWithPersistentSchedule<T> {
        RecurringTaskWithPersistentSchedule {
            core: AbstractTask::new(
                self.name,
                self.on_failure,
                self.on_dead_execution,
                self.default_priority,
            ),
            body,
        }
    }
}
