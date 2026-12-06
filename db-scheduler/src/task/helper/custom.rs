//! Java's `CustomTask` and `Tasks.TaskBuilder`.

use std::fmt;
use std::future::Future;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde::Serialize;

use super::startup::{OnStartup, ScheduleOnStartup, ScheduleOnceOnStartup};
use crate::client::SchedulerClient;
use crate::clock::Clock;
use crate::task::abstract_task::{AbstractTask, Body, async_body, blocking_body, task_basics};
use crate::task::handler::{OnFailureReschedule, OnFailureRetryLater, ReviveDeadExecution};
use crate::task::schedule::IntoSchedule;
use crate::task::{
    CompletionHandler, DeadExecutionHandler, ExecuteFuture, ExecutionComplete, ExecutionContext,
    FailureHandler, NextExecutionTime, Priority, SchedulableTaskInstance, Task, TaskInstance,
    TaskResult,
};
use crate::{Error, Instant};

use super::Tasks;

/// A task whose body decides what happens after each run, by returning a completion handler:
/// Java's `CustomTask`. A failure is retried five minutes later; a dead execution is revived.
/// It can schedule an instance when the scheduler starts
/// ([`schedule_on_startup`](TaskBuilder::schedule_on_startup)). Built with
/// [`Tasks::custom`](super::Tasks::custom).
pub struct CustomTask<T> {
    core: AbstractTask<T>,
    default_execution_time: NextExecutionTime,
    schedule_on_startup: Option<Arc<dyn ScheduleOnStartup<T>>>,
    body: Body<T, Box<dyn CompletionHandler<T>>>,
}

task_basics!(CustomTask);

impl<T> CustomTask<T> {
    /// Java's `CustomTask.DEFAULT_PRIORITY`.
    pub const DEFAULT_PRIORITY: i32 = Priority::MEDIUM;

    /// The instance `id` with its data's default (Java's `instance(id)`, whose data is null).
    pub fn instance(&self, id: impl Into<String>) -> TaskInstance<T>
    where
        T: Default,
    {
        self.core.instance(id)
    }

    /// The instance `id`, to run at the task's default execution time.
    pub fn schedulable_instance(&self, id: impl Into<String>) -> SchedulableTaskInstance<T>
    where
        T: Default,
    {
        SchedulableTaskInstance::with_next_execution_time(
            self.core.instance(id),
            self.default_execution_time.clone(),
        )
    }

    /// The instance `id` with `data`, to run at the task's default execution time.
    pub fn schedulable_instance_with_data(
        &self,
        id: impl Into<String>,
        data: T,
    ) -> SchedulableTaskInstance<T> {
        SchedulableTaskInstance::with_next_execution_time(
            self.core.instance_with_data(id, data),
            self.default_execution_time.clone(),
        )
    }
}

impl<T: Send + Sync + 'static> Task<T> for CustomTask<T> {
    fn execute(
        &self,
        task_instance: TaskInstance<T>,
        execution_context: ExecutionContext,
    ) -> ExecuteFuture<'_, T> {
        (self.body)(task_instance, execution_context)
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

impl<T: Send + Sync + 'static> OnStartup for CustomTask<T> {
    /// Schedules the instance asked for with
    /// [`schedule_on_startup`](TaskBuilder::schedule_on_startup), if any (Java's `onStartup`).
    fn on_startup<'a>(
        &'a self,
        scheduler: &'a SchedulerClient,
        clock: &'a dyn Clock,
    ) -> BoxFuture<'a, Result<(), Error>> {
        match &self.schedule_on_startup {
            Some(schedule_on_startup) => schedule_on_startup.apply(scheduler, clock, self),
            None => Box::pin(async { Ok(()) }),
        }
    }
}

impl<T> fmt::Display for CustomTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CustomTask name={}", self.core.name())
    }
}

impl<T> fmt::Debug for CustomTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Java's `Tasks.TaskBuilder`.
pub struct TaskBuilder<T> {
    name: String,
    on_failure: Arc<dyn FailureHandler<T>>,
    on_dead_execution: Arc<dyn DeadExecutionHandler<T>>,
    default_execution_time: NextExecutionTime,
    default_priority: i32,
    schedule_on_startup: Option<Arc<dyn ScheduleOnStartup<T>>>,
}

impl<T: 'static> TaskBuilder<T> {
    pub fn new(name: impl Into<String>) -> Self {
        TaskBuilder {
            name: name.into(),
            on_failure: Arc::new(OnFailureRetryLater::new(Tasks::DEFAULT_RETRY_INTERVAL)),
            on_dead_execution: Arc::new(ReviveDeadExecution),
            default_execution_time: NextExecutionTime::from_fn(Ok),
            default_priority: CustomTask::<T>::DEFAULT_PRIORITY,
            schedule_on_startup: None,
        }
    }

    /// A failure waits for `schedule`'s next time.
    pub fn on_failure_reschedule(mut self, schedule: impl IntoSchedule) -> Self {
        self.on_failure = Arc::new(OnFailureReschedule::new(schedule.into_schedule()));
        self
    }

    /// A dead execution is revived (the default).
    pub fn on_dead_execution_revive(mut self) -> Self {
        self.on_dead_execution = Arc::new(ReviveDeadExecution);
        self
    }

    pub fn on_failure(mut self, failure_handler: impl FailureHandler<T> + 'static) -> Self {
        self.on_failure = Arc::new(failure_handler);
        self
    }

    pub fn on_dead_execution(
        mut self,
        dead_execution_handler: impl DeadExecutionHandler<T> + 'static,
    ) -> Self {
        self.on_dead_execution = Arc::new(dead_execution_handler);
        self
    }

    pub fn default_priority(mut self, priority: i32) -> Self {
        self.default_priority = priority;
        self
    }

    /// When an instance made by `schedulable_instance` runs, from the time it is scheduled at
    /// (by default, then).
    pub fn default_execution_time(
        mut self,
        default_execution_time: impl Fn(Instant) -> Instant + Send + Sync + 'static,
    ) -> Self {
        self.default_execution_time =
            NextExecutionTime::from_fn(move |now| Ok(default_execution_time(now)));
        self
    }

    /// When the scheduler starts, schedule the instance `instance` with `initial_data` (`()` for
    /// none) at `first_execution_time` of the time it starts, unless the instance is already
    /// there: Java's `scheduleOnStartup(instance, initialData, firstExecutionTime)`.
    pub fn schedule_on_startup(
        mut self,
        instance: impl Into<String>,
        initial_data: T,
        first_execution_time: impl Fn(Instant) -> Instant + Send + Sync + 'static,
    ) -> Self
    where
        T: Serialize + Send + Sync,
    {
        self.schedule_on_startup =
            Some(Arc::new(ScheduleOnceOnStartup::with_first_execution_time(
                instance,
                Some(initial_data),
                NextExecutionTime::from_fn(move |now| Ok(first_execution_time(now))),
            )));
        self
    }

    /// As [`schedule_on_startup`](Self::schedule_on_startup), at the first time `schedule`
    /// gives after the scheduler starts: Java's `scheduleOnStartup(instance, initialData,
    /// schedule)`.
    pub fn schedule_on_startup_with_schedule(
        mut self,
        instance: impl Into<String>,
        initial_data: T,
        schedule: impl IntoSchedule,
    ) -> Self
    where
        T: Serialize + Send + Sync,
    {
        let schedule = schedule.into_schedule();
        self.schedule_on_startup =
            Some(Arc::new(ScheduleOnceOnStartup::with_first_execution_time(
                instance,
                Some(initial_data),
                NextExecutionTime::from_fn(move |now| {
                    schedule.next_execution_time(&ExecutionComplete::simulated_success(now))
                }),
            )));
        self
    }

    /// The task, running `body` (async), which returns what happens next.
    pub fn execute<F, Fut>(self, body: F) -> CustomTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = TaskResult<Box<dyn CompletionHandler<T>>>> + Send + 'static,
    {
        self.build(async_body(body))
    }

    /// As [`execute`](Self::execute), on a blocking thread.
    pub fn execute_blocking<F>(self, body: F) -> CustomTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> TaskResult<Box<dyn CompletionHandler<T>>>
            + Send
            + Sync
            + 'static,
        T: Send,
    {
        self.build(blocking_body(body))
    }

    fn build(self, body: Body<T, Box<dyn CompletionHandler<T>>>) -> CustomTask<T> {
        CustomTask {
            core: AbstractTask::new(
                self.name,
                self.on_failure,
                self.on_dead_execution,
                self.default_priority,
            ),
            default_execution_time: self.default_execution_time,
            schedule_on_startup: self.schedule_on_startup,
            body,
        }
    }
}
