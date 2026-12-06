//! Java's `OneTimeTask` and `Tasks.OneTimeTaskBuilder`.

use std::fmt;
use std::future::Future;
use std::sync::Arc;

use crate::task::abstract_task::{AbstractTask, Body, async_body, blocking_body, task_basics};
use crate::task::handler::{OnCompleteRemove, OnFailureRetryLater, ReviveDeadExecution};
use crate::task::{
    DeadExecutionHandler, ExecuteFuture, ExecutionContext, FailureHandler, NextExecutionTime,
    Priority, SchedulableTaskInstance, Task, TaskInstance, TaskResult,
};

use super::Tasks;

/// A task that runs once per instance and is then removed: Java's `OneTimeTask`. A failure is
/// retried five minutes later; a dead execution is revived. Built with
/// [`Tasks::one_time`](super::Tasks::one_time).
pub struct OneTimeTask<T> {
    core: AbstractTask<T>,
    body: Body<T, ()>,
}

task_basics!(OneTimeTask);

impl<T> OneTimeTask<T> {
    /// Java's `OneTimeTask.DEFAULT_PRIORITY`.
    pub const DEFAULT_PRIORITY: i32 = Priority::MEDIUM;

    /// The instance `id` with its data's default (Java's `instance(id)`, whose data is null).
    pub fn instance(&self, id: impl Into<String>) -> TaskInstance<T>
    where
        T: Default,
    {
        self.core.instance(id)
    }

    /// The instance `id`, to run as soon as it is scheduled.
    pub fn schedulable_instance(&self, id: impl Into<String>) -> SchedulableTaskInstance<T>
    where
        T: Default,
    {
        run_when_scheduled(self.core.instance(id))
    }

    /// The instance `id` with `data`, to run as soon as it is scheduled.
    pub fn schedulable_instance_with_data(
        &self,
        id: impl Into<String>,
        data: T,
    ) -> SchedulableTaskInstance<T> {
        run_when_scheduled(self.core.instance_with_data(id, data))
    }
}

pub(crate) fn run_when_scheduled<T>(instance: TaskInstance<T>) -> SchedulableTaskInstance<T> {
    SchedulableTaskInstance::with_next_execution_time(instance, NextExecutionTime::from_fn(Ok))
}

impl<T: Send + Sync + 'static> Task<T> for OneTimeTask<T> {
    fn execute(
        &self,
        task_instance: TaskInstance<T>,
        execution_context: ExecutionContext,
    ) -> ExecuteFuture<'_, T> {
        let run = (self.body)(task_instance, execution_context);
        Box::pin(async move {
            run.await?;
            Ok(Box::new(OnCompleteRemove) as _)
        })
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

impl<T> fmt::Display for OneTimeTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OneTimeTask name={}", self.core.name())
    }
}

impl<T> fmt::Debug for OneTimeTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Java's `Tasks.OneTimeTaskBuilder`.
pub struct OneTimeTaskBuilder<T> {
    name: String,
    on_failure: Arc<dyn FailureHandler<T>>,
    on_dead_execution: Arc<dyn DeadExecutionHandler<T>>,
    default_priority: i32,
}

impl<T: 'static> OneTimeTaskBuilder<T> {
    pub fn new(name: impl Into<String>) -> Self {
        OneTimeTaskBuilder {
            name: name.into(),
            on_failure: Arc::new(OnFailureRetryLater::new(Tasks::DEFAULT_RETRY_INTERVAL)),
            on_dead_execution: Arc::new(ReviveDeadExecution),
            default_priority: OneTimeTask::<T>::DEFAULT_PRIORITY,
        }
    }

    /// A failure is retried five minutes later (the default).
    pub fn on_failure_retry_later(mut self) -> Self {
        self.on_failure = Arc::new(OnFailureRetryLater::new(Tasks::DEFAULT_RETRY_INTERVAL));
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

    /// The task, running `body` (async).
    pub fn execute<F, Fut>(self, body: F) -> OneTimeTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = TaskResult> + Send + 'static,
    {
        self.build(async_body(body))
    }

    /// The task, running `body` on a blocking thread.
    pub fn execute_blocking<F>(self, body: F) -> OneTimeTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> TaskResult + Send + Sync + 'static,
        T: Send,
    {
        self.build(blocking_body(body))
    }

    fn build(self, body: Body<T, ()>) -> OneTimeTask<T> {
        OneTimeTask {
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
