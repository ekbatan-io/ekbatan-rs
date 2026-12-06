//! What happens to an execution after its run: Java's `CompletionHandler`, `FailureHandler`,
//! `DeadExecutionHandler` and `MaxRetriesExceededListener`, with the implementations Java ships
//! under the same names.
//!
//! Every handler acts through [`ExecutionOperations`], so it can only remove the execution, move
//! it, or replace it. Handlers are async (they run statements) and return what failed; the
//! scheduler logs a handler's error, as Java logs what a handler throws.

use std::fmt;
use std::marker::PhantomData;
use std::sync::Arc;
use std::time::Duration;

use chrono::TimeDelta;
use futures_util::future::BoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::helper::ScheduleAndData;
use super::schedule::{IntoSchedule, Schedule};
use super::{
    ExecutionComplete, ExecutionOperations, NextExecutionTime, SchedulableTaskInstance,
    TaskDescriptor, TaskInstance, TaskInstanceId,
};
use crate::{Error, Instant, java_fmt};

/// What a handler returns: a future of whether its statements ran.
pub type HandlerFuture<'a> = BoxFuture<'a, Result<(), Error>>;

/// What to do when a run finished: Java's `CompletionHandler<T>`. A task's run returns one.
pub trait CompletionHandler<T>: Send + Sync {
    fn complete<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a>;
}

/// What to do when a run failed: Java's `FailureHandler<T>`.
pub trait FailureHandler<T>: Send + Sync {
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a>;
}

/// What to do about an execution whose scheduler stopped sending heartbeats while running it:
/// Java's `DeadExecutionHandler<T>`.
pub trait DeadExecutionHandler<T>: Send + Sync {
    fn dead_execution<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a>;
}

/// Told when a task has failed more times than it may: Java's `MaxRetriesExceededListener`. A
/// closure taking `&ExecutionComplete` is one.
pub trait MaxRetriesExceededListener: Send + Sync {
    fn on_max_retries_exceeded(&self, execution_complete: &ExecutionComplete);
}

impl<F: Fn(&ExecutionComplete) + Send + Sync> MaxRetriesExceededListener for F {
    fn on_max_retries_exceeded(&self, execution_complete: &ExecutionComplete) {
        self(execution_complete)
    }
}

macro_rules! shared_handlers {
    ($handler:ident, $method:ident) => {
        impl<T, H: $handler<T> + ?Sized> $handler<T> for Arc<H> {
            fn $method<'a>(
                &'a self,
                execution_complete: &'a ExecutionComplete,
                execution_operations: &'a ExecutionOperations<T>,
            ) -> HandlerFuture<'a> {
                (**self).$method(execution_complete, execution_operations)
            }
        }

        impl<T, H: $handler<T> + ?Sized> $handler<T> for Box<H> {
            fn $method<'a>(
                &'a self,
                execution_complete: &'a ExecutionComplete,
                execution_operations: &'a ExecutionOperations<T>,
            ) -> HandlerFuture<'a> {
                (**self).$method(execution_complete, execution_operations)
            }
        }

        impl<T, F> $handler<T> for HandlerFn<F>
        where
            F: for<'a> Fn(&'a ExecutionComplete, &'a ExecutionOperations<T>) -> HandlerFuture<'a>
                + Send
                + Sync,
        {
            fn $method<'a>(
                &'a self,
                execution_complete: &'a ExecutionComplete,
                execution_operations: &'a ExecutionOperations<T>,
            ) -> HandlerFuture<'a> {
                (self.0)(execution_complete, execution_operations)
            }
        }
    };
}

shared_handlers!(CompletionHandler, complete);
shared_handlers!(FailureHandler, on_failure);
shared_handlers!(DeadExecutionHandler, dead_execution);

/// A closure as a handler of any of the three kinds (Java's handlers are lambdas): see
/// [`handler_fn`].
pub struct HandlerFn<F>(F);

/// Makes a closure a handler:
///
/// ```
/// # use db_scheduler::task::handler::{handler_fn, max_retries};
/// # use std::time::Duration;
/// let handler = max_retries::<()>(3)
///     .retry_every(Duration::from_secs(60))
///     .then(handler_fn(|_complete, operations| {
///         Box::pin(async move { operations.remove().await })
///     }));
/// ```
pub fn handler_fn<T, F>(handler: F) -> HandlerFn<F>
where
    F: for<'a> Fn(&'a ExecutionComplete, &'a ExecutionOperations<T>) -> HandlerFuture<'a>
        + Send
        + Sync,
{
    HandlerFn(handler)
}

impl<F> fmt::Debug for HandlerFn<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("HandlerFn")
    }
}

/// `time + duration`, or an error past the latest time (where Java's `Instant.plus` throws).
fn plus(time: Instant, duration: TimeDelta) -> Result<Instant, Error> {
    time.checked_add_signed(duration).ok_or_else(|| {
        Error::illegal_argument(format!(
            "{} plus {} is past the latest time",
            java_fmt::instant(time),
            java_fmt::duration(duration.to_std().unwrap_or(Duration::MAX))
        ))
    })
}

fn delta(duration: Duration) -> TimeDelta {
    TimeDelta::from_std(duration).unwrap_or(TimeDelta::MAX)
}

// ------------------------------------------------------------------------------- completion

/// Deletes the execution: Java's `OnCompleteRemove`, what a one-time task does.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OnCompleteRemove;

impl<T> CompletionHandler<T> for OnCompleteRemove {
    fn complete<'a>(
        &'a self,
        _: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(execution_operations.stop())
    }
}

/// Moves the execution to its schedule's next time, and if given, sets new data: Java's
/// `OnCompleteReschedule`, what a recurring task does.
pub struct OnCompleteReschedule<T> {
    schedule: Arc<dyn Schedule>,
    new_data: Option<T>,
}

impl<T> OnCompleteReschedule<T> {
    pub fn new(schedule: impl IntoSchedule) -> Self {
        OnCompleteReschedule {
            schedule: schedule.into_schedule(),
            new_data: None,
        }
    }

    /// With new data for the next run (for data that may be null, make `T` an `Option`).
    pub fn with_data(schedule: impl IntoSchedule, new_data: T) -> Self {
        OnCompleteReschedule {
            schedule: schedule.into_schedule(),
            new_data: Some(new_data),
        }
    }

    pub fn schedule(&self) -> &dyn Schedule {
        &*self.schedule
    }

    pub fn new_data(&self) -> Option<&T> {
        self.new_data.as_ref()
    }
}

impl<T: Serialize + Send + Sync> CompletionHandler<T> for OnCompleteReschedule<T> {
    fn complete<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let next_execution = self.schedule.next_execution_time(execution_complete)?;
            tracing::debug!(
                "Rescheduling task {} to {}",
                execution_complete.execution().task_instance,
                java_fmt::instant(next_execution)
            );
            match &self.new_data {
                Some(new_data) => {
                    execution_operations
                        .reschedule_with_data(execution_complete, next_execution, new_data)
                        .await
                }
                None => {
                    execution_operations
                        .reschedule(execution_complete, next_execution)
                        .await
                }
            }
        })
    }
}

impl<T> fmt::Display for OnCompleteReschedule<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OnCompleteReschedule with {}", self.schedule)
    }
}

impl<T> fmt::Debug for OnCompleteReschedule<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

type NewInstanceCreator<C, N> =
    dyn Fn(&ExecutionOperations<C>) -> Result<SchedulableTaskInstance<N>, Error> + Send + Sync;

/// Replaces the execution with an instance of another task, in one statement, so a crash in
/// between cannot lose the work: Java's `OnCompleteReplace`, a hand-off between steps. `C` is
/// this task's data type, `N` the next one's.
///
/// Named by task name or descriptor, the next instance keeps this one's id and runs now, by
/// the scheduler's clock (Java reads the system clock here, which a test clock cannot move).
pub struct OnCompleteReplace<C, N> {
    new_task_name: String,
    new_instance_creator: Box<NewInstanceCreator<C, N>>,
}

impl<C> OnCompleteReplace<C, ()> {
    /// To the task `new_task_name`, without data: Java's `new OnCompleteReplace(newTaskName)`.
    pub fn new(new_task_name: impl Into<String>) -> Self {
        Self::with_data(new_task_name, ())
    }
}

impl<C, N> OnCompleteReplace<C, N> {
    /// To the task `new_task_name`, with `new_data`.
    pub fn with_data(new_task_name: impl Into<String>, new_data: N) -> Self
    where
        N: Clone + Send + Sync + 'static,
    {
        let new_task_name = new_task_name.into();
        let name = new_task_name.clone();
        OnCompleteReplace {
            new_task_name,
            new_instance_creator: Box::new(move |operations: &ExecutionOperations<C>| {
                let id = operations.execution().task_instance.id();
                Ok(run_now(TaskInstance::new(
                    name.clone(),
                    id,
                    new_data.clone(),
                )))
            }),
        }
    }

    /// To the task `new_task` describes, with `new_data`.
    pub fn to_task(new_task: &impl TaskDescriptor<N>, new_data: N) -> Self
    where
        N: Clone + Send + Sync + 'static,
    {
        Self::with_data(new_task.task_name(), new_data)
    }

    /// To whatever `new_instance_creator` makes of this instance, when the next step depends on
    /// this one's data. Its name is not known: it reads as `<hidden>`, as in Java.
    pub fn with_creator(
        new_instance_creator: impl Fn(&TaskInstance<C>) -> SchedulableTaskInstance<N>
        + Send
        + Sync
        + 'static,
    ) -> Self
    where
        C: DeserializeOwned,
    {
        OnCompleteReplace {
            new_task_name: "<hidden>".to_owned(),
            new_instance_creator: Box::new(move |operations: &ExecutionOperations<C>| {
                Ok(new_instance_creator(&operations.task_instance()?))
            }),
        }
    }

    /// The next task's name, or `<hidden>`.
    pub fn new_task_name(&self) -> &str {
        &self.new_task_name
    }
}

fn run_now<N>(instance: TaskInstance<N>) -> SchedulableTaskInstance<N> {
    SchedulableTaskInstance::with_next_execution_time(instance, NextExecutionTime::from_fn(Ok))
}

impl<C, N: Serialize + Send + Sync> CompletionHandler<C> for OnCompleteReplace<C, N> {
    fn complete<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<C>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let next_instance = (self.new_instance_creator)(execution_operations)?;
            tracing::debug!(
                "Removing instance {} and scheduling instance {}",
                execution_complete.execution().task_instance,
                super::SchedulableInstance::task_instance(&next_instance)
            );
            execution_operations
                .remove_and_schedule_new(&next_instance)
                .await
        })
    }
}

impl<C, N> fmt::Display for OnCompleteReplace<C, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "OnCompleteReplace with task '{}'", self.new_task_name)
    }
}

impl<C, N> fmt::Debug for OnCompleteReplace<C, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

// ---------------------------------------------------------------------------------- failure

/// The backoff multiplier when none is given: each retry waits half again as long as the last.
pub const DEFAULT_MULTIPLIER: f64 = 1.5;

/// Tries again a fixed time after the failure: Java's `OnFailureRetryLater`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct OnFailureRetryLater {
    sleep_duration: Duration,
}

impl OnFailureRetryLater {
    pub fn new(sleep_duration: Duration) -> Self {
        OnFailureRetryLater { sleep_duration }
    }
}

impl<T> FailureHandler<T> for OnFailureRetryLater {
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let next_try = plus(execution_complete.time_done(), delta(self.sleep_duration))?;
            tracing::debug!(
                "Execution failed. Retrying task {} at {}",
                execution_complete.execution().task_instance,
                java_fmt::instant(next_try)
            );
            execution_operations
                .reschedule(execution_complete, next_try)
                .await
        })
    }
}

/// Waits for the schedule's next time, as if the run had worked: Java's `OnFailureReschedule`,
/// what a recurring task does by default.
#[derive(Clone, Debug)]
pub struct OnFailureReschedule {
    schedule: Arc<dyn Schedule>,
}

impl OnFailureReschedule {
    pub fn new(schedule: impl IntoSchedule) -> Self {
        OnFailureReschedule {
            schedule: schedule.into_schedule(),
        }
    }
}

impl<T> FailureHandler<T> for OnFailureReschedule {
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let next_execution = self.schedule.next_execution_time(execution_complete)?;
            tracing::debug!(
                "Execution failed. Rescheduling task {} to {}",
                execution_complete.execution().task_instance,
                java_fmt::instant(next_execution)
            );
            execution_operations
                .reschedule(execution_complete, next_execution)
                .await
        })
    }
}

/// Waits for the next time of the schedule kept in the task's data: Java's
/// `OnFailureRescheduleUsingTaskDataSchedule`, for a task whose schedule lives in its row. The
/// data must carry a schedule:
///
/// ```compile_fail,E0599
/// # use db_scheduler::task::handler::OnFailureRescheduleUsingTaskDataSchedule;
/// // an i32 carries no schedule
/// let handler = OnFailureRescheduleUsingTaskDataSchedule::<i32>::new();
/// ```
pub struct OnFailureRescheduleUsingTaskDataSchedule<T> {
    data_type: PhantomData<fn() -> T>,
}

impl<T: ScheduleAndData> OnFailureRescheduleUsingTaskDataSchedule<T> {
    pub fn new() -> Self {
        OnFailureRescheduleUsingTaskDataSchedule {
            data_type: PhantomData,
        }
    }
}

impl<T: ScheduleAndData> Default for OnFailureRescheduleUsingTaskDataSchedule<T> {
    fn default() -> Self {
        Self::new()
    }
}

impl<T> Clone for OnFailureRescheduleUsingTaskDataSchedule<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for OnFailureRescheduleUsingTaskDataSchedule<T> {}

impl<T> fmt::Debug for OnFailureRescheduleUsingTaskDataSchedule<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("OnFailureRescheduleUsingTaskDataSchedule")
    }
}

impl<T: ScheduleAndData + DeserializeOwned> FailureHandler<T>
    for OnFailureRescheduleUsingTaskDataSchedule<T>
{
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let next_execution_time = {
                let data = execution_operations.task_instance()?.into_data();
                data.schedule().next_execution_time(execution_complete)?
            };
            tracing::debug!(
                "Execution failed. Rescheduling task {} to {}",
                execution_complete.execution().task_instance,
                java_fmt::instant(next_execution_time)
            );
            execution_operations
                .reschedule(execution_complete, next_execution_time)
                .await
        })
    }
}

/// Waits longer after each failure: `sleep_duration * exponential_rate ^ consecutive_failures`,
/// rounded to the millisecond, after the failure. The count is the failures before this one,
/// so the first retry waits exactly `sleep_duration`. Java's `ExponentialBackoffFailureHandler`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExponentialBackoffFailureHandler {
    sleep_duration: Duration,
    exponential_rate: f64,
}

impl ExponentialBackoffFailureHandler {
    /// With the rate [`DEFAULT_MULTIPLIER`].
    pub fn new(sleep_duration: Duration) -> Self {
        Self::with_rate(sleep_duration, DEFAULT_MULTIPLIER)
    }

    pub fn with_rate(sleep_duration: Duration, exponential_rate: f64) -> Self {
        ExponentialBackoffFailureHandler {
            sleep_duration,
            exponential_rate,
        }
    }

    /// How long after the failure the next try is, when `consecutive_failures` failed before.
    pub fn retry_delay(&self, consecutive_failures: i32) -> TimeDelta {
        let millis = self.sleep_duration.as_millis() as f64
            * self.exponential_rate.powf(f64::from(consecutive_failures));
        // Java's Math.round: half up; NaN gives 0 and anything past the range its end, as the
        // `as` conversion does
        TimeDelta::try_milliseconds(millis.round() as i64).unwrap_or(TimeDelta::MAX)
    }
}

impl<T> FailureHandler<T> for ExponentialBackoffFailureHandler {
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let delay = self.retry_delay(execution_complete.execution().consecutive_failures);
            let next_try = plus(execution_complete.time_done(), delay)?;
            tracing::debug!(
                "Execution failed {}. Retrying task {} at {}",
                java_fmt::instant(execution_complete.time_done()),
                execution_complete.execution().task_instance,
                java_fmt::instant(next_try)
            );
            execution_operations
                .reschedule(execution_complete, next_try)
                .await
        })
    }
}

/// Warns that a task failed too often, and changes nothing: Java's `OnMaxRetriesLogWarn`, the
/// listener when none is given.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OnMaxRetriesLogWarn;

impl MaxRetriesExceededListener for OnMaxRetriesLogWarn {
    fn on_max_retries_exceeded(&self, execution_complete: &ExecutionComplete) {
        tracing::warn!(
            "Execution has failed max retries for task instance {}. Removing.",
            execution_complete.execution().task_instance
        );
    }
}

/// Starts a capped retry policy: Java's `FailureHandler.maxRetries(maxRetries)`.
/// `max_retries(3).retry_every(...).then_remove()`.
pub fn max_retries<T>(max_retries: i32) -> MaxRetriesBuilder<T> {
    MaxRetriesBuilder::new(max_retries)
}

/// No retry behaviour chosen yet: a [`MaxRetriesBuilder`] cannot be finished in this state.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoRetryBehavior;

/// Java's `FailureHandler.MaxRetriesBuilder`: retries `max_retries` times with the behaviour
/// chosen, then hands over to a final handler. The behaviour must be chosen first (Java checks
/// this when the final handler is given; here it does not compile):
///
/// ```compile_fail,E0599
/// # use db_scheduler::task::handler::max_retries;
/// let handler = max_retries::<()>(3).then_remove();
/// ```
pub struct MaxRetriesBuilder<T, R = NoRetryBehavior> {
    max_retries: i32,
    retry_handler: R,
    data_type: PhantomData<fn() -> T>,
}

impl<T> MaxRetriesBuilder<T> {
    pub fn new(max_retries: i32) -> Self {
        MaxRetriesBuilder {
            max_retries,
            retry_handler: NoRetryBehavior,
            data_type: PhantomData,
        }
    }
}

impl<T, R> MaxRetriesBuilder<T, R> {
    fn retrying<S>(self, retry_handler: S) -> MaxRetriesBuilder<T, S> {
        MaxRetriesBuilder {
            max_retries: self.max_retries,
            retry_handler,
            data_type: PhantomData,
        }
    }

    /// Retries with exponential backoff, at the rate [`DEFAULT_MULTIPLIER`].
    pub fn with_backoff(
        self,
        initial_delay: Duration,
    ) -> MaxRetriesBuilder<T, ExponentialBackoffFailureHandler> {
        self.retrying(ExponentialBackoffFailureHandler::new(initial_delay))
    }

    /// Retries with exponential backoff at `multiplier`: Java's `withBackoff(initialDelay,
    /// multiplier)`.
    pub fn with_backoff_multiplier(
        self,
        initial_delay: Duration,
        multiplier: f64,
    ) -> MaxRetriesBuilder<T, ExponentialBackoffFailureHandler> {
        self.retrying(ExponentialBackoffFailureHandler::with_rate(
            initial_delay,
            multiplier,
        ))
    }

    /// Retries a fixed time after each failure.
    pub fn retry_every(self, delay: Duration) -> MaxRetriesBuilder<T, OnFailureRetryLater> {
        self.retrying(OnFailureRetryLater::new(delay))
    }
}

impl<T: 'static, R: FailureHandler<T> + fmt::Debug + 'static> MaxRetriesBuilder<T, R> {
    /// Then deletes the execution, and warns.
    pub fn then_remove(self) -> MaxRetries<T> {
        self.then(RemoveThenTell(|_: &ExecutionComplete| {}))
    }

    /// Then deletes the execution and tells `listener`, and warns (as Java does).
    pub fn then_remove_with(
        self,
        listener: impl MaxRetriesExceededListener + 'static,
    ) -> MaxRetries<T> {
        self.then(RemoveThenTell(listener))
    }

    /// Then hands over to `handler`, and warns.
    pub fn then(self, handler: impl FailureHandler<T> + 'static) -> MaxRetries<T> {
        self.then_with(handler, OnMaxRetriesLogWarn)
    }

    /// Then hands over to `handler`, and tells `listener`.
    pub fn then_with(
        self,
        handler: impl FailureHandler<T> + 'static,
        listener: impl MaxRetriesExceededListener + 'static,
    ) -> MaxRetries<T> {
        MaxRetries {
            max_retries: self.max_retries,
            retry_description: format!("{:?}", self.retry_handler),
            retry_handler: Box::new(self.retry_handler),
            handler: Box::new(handler),
            listener: Box::new(listener),
        }
    }
}

/// Deletes the execution, then tells the listener: Java's `thenRemove` handler.
struct RemoveThenTell<L>(L);

impl<T, L: MaxRetriesExceededListener> FailureHandler<T> for RemoveThenTell<L> {
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            execution_operations.remove().await?;
            self.0.on_max_retries_exceeded(execution_complete);
            Ok(())
        })
    }
}

/// A capped retry policy, made by [`MaxRetriesBuilder`]. While the failures (this one
/// included) are at most `max_retries`, it retries; past that, it runs the final handler and
/// then tells the listener.
pub struct MaxRetries<T> {
    max_retries: i32,
    retry_description: String,
    retry_handler: Box<dyn FailureHandler<T>>,
    handler: Box<dyn FailureHandler<T>>,
    listener: Box<dyn MaxRetriesExceededListener>,
}

impl<T> MaxRetries<T> {
    pub fn max_retries(&self) -> i32 {
        self.max_retries
    }
}

impl<T> FailureHandler<T> for MaxRetries<T> {
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let total_failures = execution_complete
                .execution()
                .consecutive_failures
                .saturating_add(1);
            if total_failures > self.max_retries {
                self.handler
                    .on_failure(execution_complete, execution_operations)
                    .await?;
                self.listener.on_max_retries_exceeded(execution_complete);
                Ok(())
            } else {
                self.retry_handler
                    .on_failure(execution_complete, execution_operations)
                    .await
            }
        })
    }
}

impl<T> fmt::Debug for MaxRetries<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "MaxRetries {{ max_retries: {}, retry: {} }}",
            self.max_retries, self.retry_description
        )
    }
}

// --------------------------------------------------------------------------- dead executions

/// Moves a dead execution to now, so a live scheduler runs it again: Java's
/// `ReviveDeadExecution`, the default. "Now" is the scheduler's clock (the time the death was
/// found), where Java reads the system clock.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct ReviveDeadExecution;

impl<T> DeadExecutionHandler<T> for ReviveDeadExecution {
    fn dead_execution<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let now = execution_complete.time_done();
            tracing::info!(
                "Reviving dead execution: {} to {}",
                execution_complete.execution(),
                java_fmt::instant(now)
            );
            execution_operations
                .reschedule(execution_complete, now)
                .await
        })
    }
}

/// Deletes a dead execution, for work that must not run twice: Java's `CancelDeadExecution`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct CancelDeadExecution;

impl<T> DeadExecutionHandler<T> for CancelDeadExecution {
    fn dead_execution<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: &'a ExecutionOperations<T>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            tracing::warn!(
                "Cancelling dead execution: {}",
                execution_complete.execution()
            );
            execution_operations.stop().await
        })
    }
}

#[cfg(test)]
mod tests;
