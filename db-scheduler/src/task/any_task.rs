//! A task whatever the type of its data: Java's `Task<?>`, as the resolver and the scheduler
//! hold the tasks they know. With it, the other pieces of a run whose data type is hidden: what
//! runs at the end of an interceptor chain ([`AnyExecutionHandler`]), and the completion handler
//! a run returned ([`AnyCompletionHandler`]).

use std::any::{Any, type_name};
use std::fmt;
use std::future::Future;
use std::marker::PhantomData;
use std::sync::Arc;

use futures_util::future::BoxFuture;
use serde::Serialize;
use serde::de::DeserializeOwned;

use super::handler::{HandlerFuture, OnCompleteRemove};
use super::{
    CompletionHandler, ExecutionComplete, ExecutionContext, ExecutionOperations, HasTaskName, Task,
    TaskData, TaskInstance, TaskResult,
};
use crate::Error;
use crate::serializer::Serializer;

/// A task of any data type: Java's `Task<?>`. Made from a typed task with [`AnyTask::of`]; cheap
/// to clone (the task is shared).
#[derive(Clone)]
pub struct AnyTask {
    task: Arc<dyn Erased>,
}

impl AnyTask {
    /// The task, with its data type hidden. `T` is found from the task's type
    /// (`AnyTask::of(one_time_task)`).
    pub fn of<T, K>(task: K) -> Self
    where
        K: Task<T> + 'static,
        T: Serialize + DeserializeOwned + Send + Sync + 'static,
    {
        AnyTask {
            task: Arc::new(Typed {
                task,
                data: PhantomData,
            }),
        }
    }

    pub fn name(&self) -> &str {
        self.task.name()
    }

    pub fn default_priority(&self) -> i32 {
        self.task.default_priority()
    }

    // These are called by the scheduler.
    /// The task's run, for the end of an interceptor chain: the stored data is read as the
    /// task's type with `serializer` first. Data that cannot be read fails the run, as in Java
    /// the task fails when it reads it.
    pub(crate) fn execution_handler<'a>(
        &'a self,
        serializer: &'a dyn Serializer,
    ) -> Box<dyn AnyExecutionHandler + 'a> {
        self.task.execution_handler(serializer)
    }

    /// Calls `completion`, which a run of this task returned. A handler for another data type
    /// is an error, as a mistyped handler would fail in Java.
    pub(crate) fn complete<'a>(
        &'a self,
        completion: AnyCompletionHandler,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a> {
        self.task
            .complete(completion, execution_complete, execution_operations)
    }

    /// Calls the task's failure handler.
    pub(crate) fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a> {
        self.task
            .on_failure(execution_complete, execution_operations)
    }

    /// Calls the task's dead-execution handler, for an execution whose scheduler stopped
    /// heartbeating.
    pub(crate) fn dead_execution<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a> {
        self.task
            .dead_execution(execution_complete, execution_operations)
    }
}

impl HasTaskName for AnyTask {
    fn task_name(&self) -> &str {
        self.task.name()
    }
}

impl fmt::Debug for AnyTask {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "AnyTask(name={})", self.name())
    }
}

/// What the scheduler asks of a task without knowing its data type.
trait Erased: Send + Sync {
    fn name(&self) -> &str;
    fn default_priority(&self) -> i32;
    fn execution_handler<'a>(
        &'a self,
        serializer: &'a dyn Serializer,
    ) -> Box<dyn AnyExecutionHandler + 'a>;
    fn complete<'a>(
        &'a self,
        completion: AnyCompletionHandler,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a>;
    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a>;
    fn dead_execution<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a>;
}

/// A typed task behind [`Erased`]. `fn() -> T` keeps it `Send` and `Sync` whatever `T` is.
struct Typed<T, K> {
    task: K,
    data: PhantomData<fn() -> T>,
}

impl<T, K> Erased for Typed<T, K>
where
    K: Task<T>,
    T: DeserializeOwned + Send + 'static,
{
    fn name(&self) -> &str {
        self.task.task_name()
    }

    fn default_priority(&self) -> i32 {
        self.task.default_priority()
    }

    fn execution_handler<'a>(
        &'a self,
        serializer: &'a dyn Serializer,
    ) -> Box<dyn AnyExecutionHandler + 'a> {
        Box::new(TypedHandler {
            task: &self.task,
            serializer,
            data: PhantomData::<fn() -> T>,
        })
    }

    fn complete<'a>(
        &'a self,
        completion: AnyCompletionHandler,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let handler = completion.into_typed::<T>(self.task.task_name())?;
            let operations = execution_operations.retyped::<T>();
            handler.complete(execution_complete, &operations).await
        })
    }

    fn on_failure<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let operations = execution_operations.retyped::<T>();
            self.task
                .failure_handler()
                .on_failure(execution_complete, &operations)
                .await
        })
    }

    fn dead_execution<'a>(
        &'a self,
        execution_complete: &'a ExecutionComplete,
        execution_operations: ExecutionOperations<TaskData>,
    ) -> HandlerFuture<'a> {
        Box::pin(async move {
            let operations = execution_operations.retyped::<T>();
            self.task
                .dead_execution_handler()
                .dead_execution(execution_complete, &operations)
                .await
        })
    }
}

/// A typed task's run, its data read from the stored bytes first.
struct TypedHandler<'a, T, K> {
    task: &'a K,
    serializer: &'a dyn Serializer,
    data: PhantomData<fn() -> T>,
}

impl<T, K> AnyExecutionHandler for TypedHandler<'_, T, K>
where
    K: Task<T>,
    T: DeserializeOwned + Send + 'static,
{
    fn execute(
        &self,
        task_instance: TaskInstance<TaskData>,
        execution_context: ExecutionContext,
    ) -> BoxFuture<'_, TaskResult<AnyCompletionHandler>> {
        Box::pin(async move {
            let data: T = self
                .serializer
                .deserialize_data(task_instance.data().as_deref())?;
            let handler = self
                .task
                .execute(task_instance.with_data(data), execution_context)
                .await?;
            Ok(AnyCompletionHandler::of(handler))
        })
    }
}

/// What runs at the end of an [`ExecutionChain`](crate::event::ExecutionChain): a run of a task
/// whatever its data type, given the instance with its data as stored. Java's
/// `ExecutionHandler<?>`. A closure taking the instance and the context and returning a future
/// of the result is one.
pub trait AnyExecutionHandler: Send + Sync {
    fn execute(
        &self,
        task_instance: TaskInstance<TaskData>,
        execution_context: ExecutionContext,
    ) -> BoxFuture<'_, TaskResult<AnyCompletionHandler>>;
}

impl<F, Fut> AnyExecutionHandler for F
where
    F: Fn(TaskInstance<TaskData>, ExecutionContext) -> Fut + Send + Sync,
    Fut: Future<Output = TaskResult<AnyCompletionHandler>> + Send + 'static,
{
    fn execute(
        &self,
        task_instance: TaskInstance<TaskData>,
        execution_context: ExecutionContext,
    ) -> BoxFuture<'_, TaskResult<AnyCompletionHandler>> {
        Box::pin(self(task_instance, execution_context))
    }
}

/// The completion handler a run returned, whatever the task's data type: Java's
/// `CompletionHandler<?>`, as an interceptor passes it on.
pub struct AnyCompletionHandler {
    handler: Completion,
}

enum Completion {
    /// [`OnCompleteRemove`], which fits a task of any data type.
    Remove,
    /// A `Box<dyn CompletionHandler<T>>`, and the name of `T`.
    Typed {
        handler: Box<dyn Any + Send>,
        data_type: &'static str,
    },
}

impl AnyCompletionHandler {
    /// Removes the execution: Java's `OnCompleteRemove`, for a task of any data type. What an
    /// interceptor that does not proceed usually returns.
    pub fn remove() -> Self {
        AnyCompletionHandler {
            handler: Completion::Remove,
        }
    }

    /// A completion handler for tasks whose data is a `T`.
    pub fn of<T: 'static>(handler: Box<dyn CompletionHandler<T>>) -> Self {
        AnyCompletionHandler {
            handler: Completion::Typed {
                handler: Box::new(handler),
                data_type: type_name::<T>(),
            },
        }
    }

    /// Whether it is [`remove`](Self::remove).
    pub fn is_remove(&self) -> bool {
        matches!(self.handler, Completion::Remove)
    }

    /// The handler for the task `task_name`, whose data is a `T`; an error if it was made for
    /// another data type.
    pub(crate) fn into_typed<T: 'static>(
        self,
        task_name: &str,
    ) -> Result<Box<dyn CompletionHandler<T>>, Error> {
        match self.handler {
            Completion::Remove => Ok(Box::new(OnCompleteRemove)),
            Completion::Typed { handler, data_type } => handler
                .downcast::<Box<dyn CompletionHandler<T>>>()
                .map(|handler| *handler)
                .map_err(|_| {
                    Error::illegal_argument(format!(
                        "The completion handler returned for task '{task_name}' is for data of \
                         type {data_type}, but the task's data is of type {}",
                        type_name::<T>()
                    ))
                }),
        }
    }
}

impl fmt::Debug for AnyCompletionHandler {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.handler {
            Completion::Remove => f.write_str("AnyCompletionHandler(remove)"),
            Completion::Typed { data_type, .. } => {
                write!(f, "AnyCompletionHandler(for data of type {data_type})")
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::helper::Tasks;
    use crate::task::{Priority, TaskResult};

    #[test]
    fn it_keeps_the_task_s_name_and_default_priority() {
        let one_time = Tasks::one_time_with_data::<i32>("numbers")
            .default_priority(Priority::LOW)
            .execute(|_, _| async { TaskResult::Ok(()) });
        let any = AnyTask::of(one_time);
        assert_eq!(any.name(), "numbers");
        assert_eq!(any.task_name(), "numbers");
        assert_eq!(any.default_priority(), Priority::LOW);
        assert_eq!(format!("{any:?}"), "AnyTask(name=numbers)");
    }

    #[test]
    fn a_shared_task_and_tasks_of_different_data_types_sit_side_by_side() {
        let recurring = Arc::new(
            Tasks::recurring(
                "ticks",
                crate::task::schedule::FixedDelay::of_seconds(1).unwrap(),
            )
            .execute(|_, _| async { TaskResult::Ok(()) }),
        );
        let tasks = [
            AnyTask::of(recurring.clone()),
            AnyTask::of(
                Tasks::one_time_with_data::<String>("texts")
                    .execute(|_, _| async { TaskResult::Ok(()) }),
            ),
        ];
        let names: Vec<_> = tasks.iter().map(AnyTask::name).collect();
        assert_eq!(names, ["ticks", "texts"]);
        assert_eq!(tasks[0].default_priority(), Priority::HIGH);
        let copy = tasks[1].clone();
        assert_eq!(copy.name(), "texts");
    }
}
