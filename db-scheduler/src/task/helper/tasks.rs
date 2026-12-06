//! Java's `Tasks`: where task builders start.

use std::time::Duration;

use serde::de::DeserializeOwned;

use super::{
    OneTimeTaskBuilder, RecurringTaskBuilder, RecurringTaskWithPersistentScheduleBuilder,
    ScheduleAndData, TaskBuilder,
};
use crate::task::TaskDescriptor;
use crate::task::schedule::IntoSchedule;

/// Starts a task builder: Java's `Tasks`.
///
/// ```
/// # use db_scheduler::task::helper::Tasks;
/// # use db_scheduler::task::schedule::FixedDelay;
/// let cleanup = Tasks::recurring("cleanup", FixedDelay::of_seconds(3600).unwrap())
///     .execute(|_instance, _context| async { Ok(()) });
///
/// let send_email = Tasks::one_time_with_data::<String>("send-email")
///     .execute(|instance, _context| async move {
///         let _to = instance.data();
///         Ok(())
///     });
/// ```
pub struct Tasks;

impl Tasks {
    /// How long after a failure a one-time or custom task tries again, by default.
    pub const DEFAULT_RETRY_INTERVAL: Duration = Duration::from_secs(5 * 60);

    /// A recurring task without data.
    pub fn recurring(
        name: impl Into<String>,
        schedule: impl IntoSchedule,
    ) -> RecurringTaskBuilder<()> {
        RecurringTaskBuilder::new(name, schedule)
    }

    /// A recurring task with data of type `T`: Java's `recurring(name, schedule, dataClass)`.
    pub fn recurring_with_data<T: 'static>(
        name: impl Into<String>,
        schedule: impl IntoSchedule,
    ) -> RecurringTaskBuilder<T> {
        RecurringTaskBuilder::new(name, schedule)
    }

    /// A recurring task with the name and data type `descriptor` gives.
    pub fn recurring_for<T: 'static>(
        descriptor: &impl TaskDescriptor<T>,
        schedule: impl IntoSchedule,
    ) -> RecurringTaskBuilder<T> {
        RecurringTaskBuilder::new(descriptor.task_name(), schedule)
    }

    /// A recurring task whose schedule is in each instance's data.
    pub fn recurring_with_persistent_schedule<T>(
        name: impl Into<String>,
    ) -> RecurringTaskWithPersistentScheduleBuilder<T>
    where
        T: ScheduleAndData + DeserializeOwned + 'static,
    {
        RecurringTaskWithPersistentScheduleBuilder::new(name)
    }

    /// As [`recurring_with_persistent_schedule`](Self::recurring_with_persistent_schedule),
    /// named by `descriptor`.
    pub fn recurring_with_persistent_schedule_for<T>(
        descriptor: &impl TaskDescriptor<T>,
    ) -> RecurringTaskWithPersistentScheduleBuilder<T>
    where
        T: ScheduleAndData + DeserializeOwned + 'static,
    {
        RecurringTaskWithPersistentScheduleBuilder::new(descriptor.task_name())
    }

    /// A one-time task without data.
    pub fn one_time(name: impl Into<String>) -> OneTimeTaskBuilder<()> {
        OneTimeTaskBuilder::new(name)
    }

    /// A one-time task with data of type `T`: Java's `oneTime(name, dataClass)`.
    pub fn one_time_with_data<T: 'static>(name: impl Into<String>) -> OneTimeTaskBuilder<T> {
        OneTimeTaskBuilder::new(name)
    }

    /// A one-time task with the name and data type `descriptor` gives.
    pub fn one_time_for<T: 'static>(descriptor: &impl TaskDescriptor<T>) -> OneTimeTaskBuilder<T> {
        OneTimeTaskBuilder::new(descriptor.task_name())
    }

    /// A custom task with data of type `T` (`()` for none): Java's `custom(name, dataClass)`.
    pub fn custom<T: 'static>(name: impl Into<String>) -> TaskBuilder<T> {
        TaskBuilder::new(name)
    }

    /// A custom task with the name and data type `descriptor` gives.
    pub fn custom_for<T: 'static>(descriptor: &impl TaskDescriptor<T>) -> TaskBuilder<T> {
        TaskBuilder::new(descriptor.task_name())
    }
}
