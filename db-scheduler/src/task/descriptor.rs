//! Java's `TaskDescriptor`: a task's name and the type of its data, enough to make its instances
//! without the task itself, say to schedule them from code that does not run them.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use super::{HasTaskName, StandardTaskInstanceId, TaskInstanceBuilder};

/// A task's name and the type of its data: Java's `TaskDescriptor<T>`. The tasks are descriptors
/// too. Java's `getDataClass()` is the type parameter `T` here.
pub trait TaskDescriptor<T>: HasTaskName {
    /// A builder for the instance `id`: Java's `instance(id)`.
    fn instance(&self, id: impl Into<String>) -> TaskInstanceBuilder<T>
    where
        Self: Sized,
    {
        TaskInstanceBuilder::new(self.task_name(), id)
    }

    /// Java's `instanceId(id)`.
    fn instance_id(&self, id: impl Into<String>) -> StandardTaskInstanceId
    where
        Self: Sized,
    {
        StandardTaskInstanceId::of(self.task_name(), id)
    }
}

/// A name and a data type, nothing else: Java's `TaskDescriptor.of(name, dataClass)`
/// (`SimpleTaskDescriptor`). `SimpleTaskDescriptor::<()>` is a task without data (Java's
/// `TaskDescriptor.of(name)`, with `Void`).
pub struct SimpleTaskDescriptor<T> {
    name: String,
    data_type: PhantomData<fn() -> T>,
}

impl<T> SimpleTaskDescriptor<T> {
    pub fn of(name: impl Into<String>) -> Self {
        SimpleTaskDescriptor {
            name: name.into(),
            data_type: PhantomData,
        }
    }
}

impl<T> HasTaskName for SimpleTaskDescriptor<T> {
    fn task_name(&self) -> &str {
        &self.name
    }
}

impl<T> TaskDescriptor<T> for SimpleTaskDescriptor<T> {}

impl<T> Clone for SimpleTaskDescriptor<T> {
    fn clone(&self) -> Self {
        Self::of(self.name.clone())
    }
}

impl<T> PartialEq for SimpleTaskDescriptor<T> {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl<T> Eq for SimpleTaskDescriptor<T> {}

impl<T> Hash for SimpleTaskDescriptor<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.name.hash(state);
    }
}

impl<T> fmt::Debug for SimpleTaskDescriptor<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "SimpleTaskDescriptor({}, {})",
            self.name,
            std::any::type_name::<T>()
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::task::{Priority, TaskInstanceId};

    #[derive(Clone, Debug, PartialEq)]
    struct Order {
        number: u32,
    }

    #[test]
    fn a_descriptor_names_the_task() {
        let descriptor = SimpleTaskDescriptor::<Order>::of("place-order");
        assert_eq!(descriptor.task_name(), "place-order");
        assert_eq!(descriptor, descriptor.clone());
        assert_ne!(descriptor, SimpleTaskDescriptor::of("other"));
    }

    #[test]
    fn it_builds_instances_of_its_task_with_its_data_type() {
        let descriptor = SimpleTaskDescriptor::<Order>::of("place-order");
        let instance = descriptor
            .instance("42")
            .data(Order { number: 42 })
            .priority(Priority::HIGH)
            .build();
        assert_eq!((instance.task_name(), instance.id()), ("place-order", "42"));
        assert_eq!(instance.data(), &Order { number: 42 });
        assert_eq!(instance.priority(), Priority::HIGH);
    }

    #[test]
    fn it_makes_instance_ids() {
        let id = SimpleTaskDescriptor::<()>::of("cleanup").instance_id("nightly");
        assert_eq!(id, StandardTaskInstanceId::of("cleanup", "nightly"));
    }

    #[test]
    fn a_task_without_data() {
        let instance = SimpleTaskDescriptor::<()>::of("cleanup")
            .instance("nightly")
            .build();
        assert_eq!(instance.data(), &());
        assert_eq!(instance.task_and_instance(), "cleanup_nightly");
    }
}
