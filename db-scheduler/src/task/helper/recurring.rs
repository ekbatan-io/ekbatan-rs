//! Java's `RecurringTask` and `Tasks.RecurringTaskBuilder`.

use std::fmt;
use std::future::Future;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde::Serialize;

use super::startup::{OnStartup, ScheduleOnStartup, ScheduleRecurringOnStartup};
use crate::Error;
use crate::client::SchedulerClient;
use crate::clock::Clock;

use crate::task::abstract_task::{AbstractTask, Body, async_body, blocking_body, task_basics};
use crate::task::handler::{OnCompleteReschedule, OnFailureReschedule, ReviveDeadExecution};
use crate::task::schedule::{IntoSchedule, Schedule};
use crate::task::{
    DeadExecutionHandler, ExecuteFuture, ExecutionContext, FailureHandler, NextExecutionTime,
    Priority, SchedulableTaskInstance, StandardTaskInstanceId, Task, TaskInstance, TaskResult,
};

/// A task that runs on a schedule, rescheduling itself after each run: Java's `RecurringTask`.
/// It has one instance, [`INSTANCE`](Self::INSTANCE), cluster-wide, which it schedules when the
/// scheduler starts (see [`ScheduleRecurringOnStartup`]) unless built with
/// [`do_not_schedule_on_startup`](RecurringTaskBuilder::do_not_schedule_on_startup). A failure
/// waits for the next scheduled time; a dead execution is revived. Built with
/// [`Tasks::recurring`](super::Tasks::recurring).
pub struct RecurringTask<T> {
    core: AbstractTask<T>,
    schedule: Arc<dyn Schedule>,
    on_complete: Arc<OnCompleteReschedule<T>>,
    schedule_on_startup: Option<ScheduleRecurringOnStartup<T>>,
    body: RecurringBody<T>,
}

enum RecurringBody<T> {
    /// Runs, and the data stays as it is.
    Plain(Body<T, ()>),
    /// Runs, and returns the data for the next run.
    Stateful(Body<T, T>),
}

task_basics!(RecurringTask);

impl<T> RecurringTask<T> {
    /// The id of a recurring task's one instance: Java's `RecurringTask.INSTANCE`.
    pub const INSTANCE: &'static str = "recurring";

    /// Java's `RecurringTask.DEFAULT_PRIORITY`.
    pub const DEFAULT_PRIORITY: i32 = Priority::HIGH;

    pub fn schedule(&self) -> &dyn Schedule {
        &*self.schedule
    }

    /// The task's one instance: Java's `getDefaultTaskInstance()`.
    pub fn default_task_instance(&self) -> StandardTaskInstanceId {
        self.core.instance_id(Self::INSTANCE)
    }

    /// The instance `id` with its data's default (Java's `instance(id)`, whose data is null).
    pub fn instance(&self, id: impl Into<String>) -> TaskInstance<T>
    where
        T: Default,
    {
        self.core.instance(id)
    }

    /// The instance `id`, to run at the schedule's first time after it is scheduled.
    pub fn schedulable_instance(&self, id: impl Into<String>) -> SchedulableTaskInstance<T>
    where
        T: Default,
    {
        self.first_run_by_schedule(self.core.instance(id))
    }

    /// The instance `id` with `data`, to run at the schedule's first time after it is
    /// scheduled.
    pub fn schedulable_instance_with_data(
        &self,
        id: impl Into<String>,
        data: T,
    ) -> SchedulableTaskInstance<T> {
        self.first_run_by_schedule(self.core.instance_with_data(id, data))
    }

    fn first_run_by_schedule(&self, instance: TaskInstance<T>) -> SchedulableTaskInstance<T> {
        let schedule = self.schedule.clone();
        SchedulableTaskInstance::with_next_execution_time(
            instance,
            NextExecutionTime::from_fn(move |now| schedule.initial_execution_time(now)),
        )
    }
}

impl<T: Serialize + Send + Sync + 'static> Task<T> for RecurringTask<T> {
    fn execute(
        &self,
        task_instance: TaskInstance<T>,
        execution_context: ExecutionContext,
    ) -> ExecuteFuture<'_, T> {
        match &self.body {
            RecurringBody::Plain(body) => {
                let run = body(task_instance, execution_context);
                let on_complete = self.on_complete.clone();
                Box::pin(async move {
                    run.await?;
                    Ok(Box::new(on_complete) as _)
                })
            }
            RecurringBody::Stateful(body) => {
                let run = body(task_instance, execution_context);
                let schedule = self.schedule.clone();
                Box::pin(async move {
                    let next_data = run.await?;
                    Ok(Box::new(OnCompleteReschedule::with_data(schedule, next_data)) as _)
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

impl<T: Serialize + Send + Sync + 'static> OnStartup for RecurringTask<T> {
    /// Schedules the one instance, or moves it to match the schedule (Java's `onStartup`).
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

impl<T> fmt::Display for RecurringTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "RecurringTask name={}, onComplete={}",
            self.core.name(),
            self.on_complete
        )
    }
}

impl<T> fmt::Debug for RecurringTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Java's `Tasks.RecurringTaskBuilder`.
pub struct RecurringTaskBuilder<T> {
    name: String,
    schedule: Arc<dyn Schedule>,
    on_failure: Arc<dyn FailureHandler<T>>,
    on_dead_execution: Arc<dyn DeadExecutionHandler<T>>,
    default_priority: i32,
    schedule_on_startup: Option<ScheduleRecurringOnStartup<T>>,
}

impl<T: 'static> RecurringTaskBuilder<T> {
    pub fn new(name: impl Into<String>, schedule: impl IntoSchedule) -> Self {
        let schedule = schedule.into_schedule();
        RecurringTaskBuilder {
            name: name.into(),
            on_failure: Arc::new(OnFailureReschedule::new(schedule.clone())),
            schedule_on_startup: Some(ScheduleRecurringOnStartup::new(
                RecurringTask::<T>::INSTANCE,
                None,
                schedule.clone(),
            )),
            schedule,
            on_dead_execution: Arc::new(ReviveDeadExecution),
            default_priority: RecurringTask::<T>::DEFAULT_PRIORITY,
        }
    }

    /// The data the instance starts with, when the scheduler starts and finds no row: Java's
    /// `initialData`. Without it the row starts with no data (NULL, as Java's null), which a
    /// data type must accept (`Option`, `()`) or each run fails to read it.
    pub fn initial_data(mut self, initial_data: T) -> Self {
        self.schedule_on_startup = Some(ScheduleRecurringOnStartup::new(
            RecurringTask::<T>::INSTANCE,
            Some(initial_data),
            self.schedule.clone(),
        ));
        self
    }

    /// The scheduler does not schedule the instance when it starts, nor keep it in step with the
    /// schedule: Java's `doNotScheduleOnStartup` ("not really recommended"). The instance is
    /// then scheduled with a client.
    pub fn do_not_schedule_on_startup(mut self) -> Self {
        self.schedule_on_startup = None;
        self
    }

    /// A failure waits for the next scheduled time (the default).
    pub fn on_failure_reschedule(mut self) -> Self {
        self.on_failure = Arc::new(OnFailureReschedule::new(self.schedule.clone()));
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

    /// The task, running `body` (async); the data stays as it is.
    pub fn execute<F, Fut>(self, body: F) -> RecurringTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = TaskResult> + Send + 'static,
    {
        self.build(RecurringBody::Plain(async_body(body)))
    }

    /// The task, running `body` on a blocking thread; the data stays as it is.
    pub fn execute_blocking<F>(self, body: F) -> RecurringTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> TaskResult + Send + Sync + 'static,
        T: Send,
    {
        self.build(RecurringBody::Plain(blocking_body(body)))
    }

    /// The task, running `body` (async), whose result is the data of the next run: Java's
    /// `executeStateful`.
    pub fn execute_stateful<F, Fut>(self, body: F) -> RecurringTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = TaskResult<T>> + Send + 'static,
    {
        self.build(RecurringBody::Stateful(async_body(body)))
    }

    /// As [`execute_stateful`](Self::execute_stateful), on a blocking thread.
    pub fn execute_stateful_blocking<F>(self, body: F) -> RecurringTask<T>
    where
        F: Fn(TaskInstance<T>, ExecutionContext) -> TaskResult<T> + Send + Sync + 'static,
        T: Send,
    {
        self.build(RecurringBody::Stateful(blocking_body(body)))
    }

    fn build(self, body: RecurringBody<T>) -> RecurringTask<T> {
        RecurringTask {
            core: AbstractTask::new(
                self.name,
                self.on_failure,
                self.on_dead_execution,
                self.default_priority,
            ),
            on_complete: Arc::new(OnCompleteReschedule::new(self.schedule.clone())),
            schedule: self.schedule,
            schedule_on_startup: self.schedule_on_startup,
            body,
        }
    }
}
