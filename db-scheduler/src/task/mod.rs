//! The task model: Java's `task` package.
//!
//! A [`Task`] is what runs; the shipped kinds and their builders are in [`helper`]; an
//! [`AnyTask`] is a task whatever its data type, as the scheduler holds the tasks it knows. A
//! [`TaskInstance`] is a task's name, an instance id, its data and priority; an [`Execution`]
//! is a row of `scheduled_tasks`; an [`ExecutionComplete`] is how a run ended, and an
//! [`ExecutionFailed`] how one failed. A [`SchedulableInstance`] is what the client schedules: an
//! instance and when it should run. A [`TaskDescriptor`] names a task and the type of its data,
//! enough to make its instances. After a run, a handler ([`handler`]) decides what happens to the
//! execution, through [`ExecutionOperations`]; a [`RescheduleUpdate`] is a move with the columns
//! to change. The schedules are in [`schedule`]; the pieces tasks are built from, in [`helper`].

mod abstract_task;
mod any_task;
mod descriptor;
mod execution;
pub mod handler;
pub mod helper;
mod instance;
mod operations;
mod reschedule;
mod schedulable;
pub mod schedule;

pub use abstract_task::{AbstractTask, ExecuteFuture, ExecutionContext, Task, TaskResult};
pub use any_task::{AnyCompletionHandler, AnyExecutionHandler, AnyTask};
pub use descriptor::{SimpleTaskDescriptor, TaskDescriptor};
pub use execution::{Execution, ExecutionComplete, ExecutionFailed, ExecutionResult, FailureCause};
pub use handler::{
    CompletionHandler, DeadExecutionHandler, FailureHandler, MaxRetriesExceededListener,
};
pub use helper::OnStartup;
pub use instance::{BuilderData, NoData, TaskInstance, TaskInstanceBuilder, WithData};
pub use operations::ExecutionOperations;
pub use reschedule::{NewValue, RescheduleUpdate, RescheduleUpdateBuilder};
pub use schedulable::{
    NextExecutionTime, SchedulableInstance, SchedulableTaskInstance, ScheduledTaskInstance,
};

/// Java's `Priority`: the conventional values for a task instance's priority. Higher runs first
/// when priority ordering is on; any `i32` the column holds is allowed.
pub struct Priority;

impl Priority {
    pub const HIGH: i32 = 90;
    pub const MEDIUM: i32 = 50;
    pub const LOW: i32 = 10;
}

/// Something that names a task: Java's `HasTaskName`.
pub trait HasTaskName {
    fn task_name(&self) -> &str;
}

impl<H: HasTaskName + ?Sized> HasTaskName for std::sync::Arc<H> {
    fn task_name(&self) -> &str {
        (**self).task_name()
    }
}

/// A bare task name: Java's `HasTaskName.SimpleTaskName`, made by `HasTaskName.of(name)`.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct SimpleTaskName {
    name: String,
}

impl SimpleTaskName {
    /// Java's `HasTaskName.of(name)`.
    pub fn of(name: impl Into<String>) -> Self {
        SimpleTaskName { name: name.into() }
    }
}

impl HasTaskName for SimpleTaskName {
    fn task_name(&self) -> &str {
        &self.name
    }
}

/// A task name and an instance id: Java's `TaskInstanceId`, the key of a `scheduled_tasks` row.
pub trait TaskInstanceId: HasTaskName {
    fn id(&self) -> &str;
}

/// Java's `TaskInstanceId.StandardTaskInstanceId` (made by `TaskInstanceId.of(name, id)`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StandardTaskInstanceId {
    task_name: String,
    id: String,
}

impl StandardTaskInstanceId {
    /// Java's `TaskInstanceId.of(taskName, id)`.
    pub fn of(task_name: impl Into<String>, id: impl Into<String>) -> Self {
        StandardTaskInstanceId {
            task_name: task_name.into(),
            id: id.into(),
        }
    }
}

impl HasTaskName for StandardTaskInstanceId {
    fn task_name(&self) -> &str {
        &self.task_name
    }
}

impl TaskInstanceId for StandardTaskInstanceId {
    fn id(&self) -> &str {
        &self.id
    }
}

/// A task's data as the table holds it: the serialized bytes, or none (`task_data` is NULL).
pub type TaskData = Option<Vec<u8>>;

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[test]
    fn the_priorities_are_java_s() {
        assert_eq!(
            (Priority::HIGH, Priority::MEDIUM, Priority::LOW),
            (90, 50, 10)
        );
    }

    #[test]
    fn a_simple_task_name_is_just_the_name() {
        assert_eq!(SimpleTaskName::of("a-task").task_name(), "a-task");
    }

    #[test]
    fn a_task_instance_id_is_its_name_and_id() {
        let id = StandardTaskInstanceId::of("t", "i");
        assert_eq!((id.task_name(), id.id()), ("t", "i"));
        assert_eq!(id, StandardTaskInstanceId::of("t", "i"));
        assert_ne!(id, StandardTaskInstanceId::of("t", "j"));
        assert_ne!(id, StandardTaskInstanceId::of("u", "i"));
        let set: HashSet<_> = [id.clone(), StandardTaskInstanceId::of("t", "i")].into();
        assert_eq!(set.len(), 1);
    }
}
