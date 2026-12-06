//! Java's `Task`, `ExecutionHandler`, `ExecutionContext` and `AbstractTask`.

use std::fmt;
use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use futures_util::future::BoxFuture;

use super::{
    CompletionHandler, DeadExecutionHandler, Execution, FailureHandler, HasTaskName, Priority,
    StandardTaskInstanceId, TaskInstance, TaskInstanceBuilder,
};
use crate::client::SchedulerClient;
use crate::error::Cause;
use crate::executor::CurrentlyExecuting;
use crate::state::SchedulerState;

/// What a task's body returns: its value, or why it failed (any error converts with `?`).
pub type TaskResult<R = ()> = Result<R, Cause>;

/// What [`Task::execute`] returns: the completion handler that decides what happens next.
pub type ExecuteFuture<'a, T> = BoxFuture<'a, TaskResult<Box<dyn CompletionHandler<T>>>>;

/// A task: Java's `Task<T>` with its `ExecutionHandler<T>`. `T` is the type of its data.
///
/// The shipped kinds are [`OneTimeTask`](super::helper::OneTimeTask),
/// [`RecurringTask`](super::helper::RecurringTask),
/// [`RecurringTaskWithPersistentSchedule`](super::helper::RecurringTaskWithPersistentSchedule)
/// and [`CustomTask`](super::helper::CustomTask), built with
/// [`Tasks`](super::helper::Tasks). Anything else can implement this.
pub trait Task<T>: HasTaskName + Send + Sync {
    /// Runs one execution. A failure (an `Err`) goes to the
    /// [`failure_handler`](Self::failure_handler); on success, the completion handler returned
    /// decides what happens to the execution.
    fn execute(
        &self,
        task_instance: TaskInstance<T>,
        execution_context: ExecutionContext,
    ) -> ExecuteFuture<'_, T>;

    fn failure_handler(&self) -> &dyn FailureHandler<T>;

    fn dead_execution_handler(&self) -> &dyn DeadExecutionHandler<T>;

    /// The priority of the instances it makes.
    fn default_priority(&self) -> i32 {
        Priority::MEDIUM
    }
}

impl<T, K: Task<T> + ?Sized> Task<T> for Arc<K> {
    fn execute(
        &self,
        task_instance: TaskInstance<T>,
        execution_context: ExecutionContext,
    ) -> ExecuteFuture<'_, T> {
        (**self).execute(task_instance, execution_context)
    }

    fn failure_handler(&self) -> &dyn FailureHandler<T> {
        (**self).failure_handler()
    }

    fn dead_execution_handler(&self) -> &dyn DeadExecutionHandler<T> {
        (**self).dead_execution_handler()
    }

    fn default_priority(&self) -> i32 {
        (**self).default_priority()
    }
}

/// What a running task can see: Java's `ExecutionContext`. The execution being run, the
/// scheduler's state (a long run should stop early once it is shutting down), the scheduler's
/// client, to schedule other executions, and how the run's heartbeats are going.
#[derive(Clone)]
pub struct ExecutionContext {
    scheduler_state: Arc<dyn SchedulerState>,
    execution: Execution,
    scheduler_client: SchedulerClient,
    currently_executing: Arc<CurrentlyExecuting>,
}

impl ExecutionContext {
    pub fn new(
        scheduler_state: Arc<dyn SchedulerState>,
        execution: Execution,
        scheduler_client: SchedulerClient,
        currently_executing: Arc<CurrentlyExecuting>,
    ) -> Self {
        ExecutionContext {
            scheduler_state,
            execution,
            scheduler_client,
            currently_executing,
        }
    }

    pub fn scheduler_state(&self) -> &dyn SchedulerState {
        &*self.scheduler_state
    }

    /// Mainly for scheduling other executions. It cannot change the execution being run: what
    /// happens to that is the completion handler's to say.
    pub fn scheduler_client(&self) -> &SchedulerClient {
        &self.scheduler_client
    }

    pub fn execution(&self) -> &Execution {
        &self.execution
    }

    pub fn currently_executing(&self) -> &CurrentlyExecuting {
        &self.currently_executing
    }
}

impl fmt::Debug for ExecutionContext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ExecutionContext{{execution={}}}", self.execution)
    }
}

/// What every shipped task has: Java's `AbstractTask`. A name, the handlers for a failed and a
/// dead execution, and the priority of the instances it makes.
pub struct AbstractTask<T> {
    name: String,
    failure_handler: Arc<dyn FailureHandler<T>>,
    dead_execution_handler: Arc<dyn DeadExecutionHandler<T>>,
    default_priority: i32,
}

impl<T> AbstractTask<T> {
    pub fn new(
        name: impl Into<String>,
        failure_handler: Arc<dyn FailureHandler<T>>,
        dead_execution_handler: Arc<dyn DeadExecutionHandler<T>>,
        default_priority: i32,
    ) -> Self {
        AbstractTask {
            name: name.into(),
            failure_handler,
            dead_execution_handler,
            default_priority,
        }
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn failure_handler(&self) -> &dyn FailureHandler<T> {
        &*self.failure_handler
    }

    pub fn dead_execution_handler(&self) -> &dyn DeadExecutionHandler<T> {
        &*self.dead_execution_handler
    }

    pub fn default_priority(&self) -> i32 {
        self.default_priority
    }

    /// A builder for the instance `id`, at the task's default priority.
    pub fn instance_builder(&self, id: impl Into<String>) -> TaskInstanceBuilder<T> {
        TaskInstanceBuilder::new(&*self.name, id).priority(self.default_priority)
    }

    /// The instance `id` with its data's default (Java's `instance(id)`, whose data is null).
    pub fn instance(&self, id: impl Into<String>) -> TaskInstance<T>
    where
        T: Default,
    {
        self.instance_builder(id).build()
    }

    pub fn instance_with_data(&self, id: impl Into<String>, data: T) -> TaskInstance<T> {
        self.instance_builder(id).data(data).build()
    }

    pub fn instance_id(&self, id: impl Into<String>) -> StandardTaskInstanceId {
        StandardTaskInstanceId::of(&*self.name, id)
    }
}

impl<T> fmt::Display for AbstractTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Task name={}", self.name)
    }
}

impl<T> fmt::Debug for AbstractTask<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// A task's body, ready to call: an instance and its context in, a future of the result out.
pub(crate) type Body<T, R> = Arc<
    dyn Fn(TaskInstance<T>, ExecutionContext) -> BoxFuture<'static, TaskResult<R>> + Send + Sync,
>;

/// An async body.
pub(crate) fn async_body<T, R, F, Fut>(body: F) -> Body<T, R>
where
    F: Fn(TaskInstance<T>, ExecutionContext) -> Fut + Send + Sync + 'static,
    Fut: Future<Output = TaskResult<R>> + Send + 'static,
{
    Arc::new(move |instance, context| Box::pin(body(instance, context)))
}

/// A blocking body, run on tokio's blocking threads so it does not hold up the async ones. A
/// panic in it carries on as a panic, as one in an async body does.
///
/// A blocking body cannot be cancelled: when the scheduler's stop gives up waiting and cancels
/// the execution, the body runs on, its result unused, and a runtime shutting down waits for
/// it. That is logged with the execution, as ekbatan-py names an execution it cannot interrupt.
pub(crate) fn blocking_body<T, R, F>(body: F) -> Body<T, R>
where
    F: Fn(TaskInstance<T>, ExecutionContext) -> TaskResult<R> + Send + Sync + 'static,
    T: Send + 'static,
    R: Send + 'static,
{
    let body = Arc::new(body);
    Arc::new(move |instance, context: ExecutionContext| {
        let body = body.clone();
        let finished = Arc::new(AtomicBool::new(false));
        let left_behind = LeftBehind {
            finished: finished.clone(),
            execution: context.execution().to_string(),
        };
        Box::pin(async move {
            let _left_behind = left_behind;
            let ran = tokio::task::spawn_blocking(move || {
                // set however the body ends, a panic included
                let _finished = Finished(finished);
                body(instance, context)
            });
            match ran.await {
                Ok(result) => result,
                Err(error) if error.is_panic() => std::panic::resume_unwind(error.into_panic()),
                Err(error) => Err(Box::new(error) as Cause),
            }
        })
    })
}

/// Set when a blocking body has ended.
struct Finished(Arc<AtomicBool>);

impl Drop for Finished {
    fn drop(&mut self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

/// Says so when a blocking body's execution is dropped (cancelled) before the body ended.
struct LeftBehind {
    finished: Arc<AtomicBool>,
    execution: String,
}

impl Drop for LeftBehind {
    fn drop(&mut self) {
        if !self.finished.load(Ordering::SeqCst) {
            tracing::warn!(
                "Execution cancelled, but it left its blocking task body running: a blocking body \
                 cannot be interrupted, and a runtime shutting down waits for it. Check \
                 'is_shutting_down()' in long blocking bodies. {}",
                self.execution
            );
        }
    }
}

/// The common inherent methods and the `HasTaskName` impl of a shipped task holding its
/// `AbstractTask` in `core`.
macro_rules! task_basics {
    ($task:ident) => {
        impl<T> $task<T> {
            pub fn name(&self) -> &str {
                self.core.name()
            }

            /// A builder for the instance `id`, at the task's default priority.
            pub fn instance_builder(
                &self,
                id: impl Into<String>,
            ) -> $crate::task::TaskInstanceBuilder<T> {
                self.core.instance_builder(id)
            }

            pub fn instance_with_data(
                &self,
                id: impl Into<String>,
                data: T,
            ) -> $crate::task::TaskInstance<T> {
                self.core.instance_with_data(id, data)
            }

            pub fn instance_id(
                &self,
                id: impl Into<String>,
            ) -> $crate::task::StandardTaskInstanceId {
                self.core.instance_id(id)
            }
        }

        impl<T> $crate::task::HasTaskName for $task<T> {
            fn task_name(&self) -> &str {
                self.core.name()
            }
        }
    };
}

pub(crate) use task_basics;
