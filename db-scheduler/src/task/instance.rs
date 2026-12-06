//! Java's `TaskInstance` and its `Builder`.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::marker::PhantomData;

use super::helper::ScheduleAndData;
use super::schedulable::{NextExecutionTime, SchedulableTaskInstance};
use super::{HasTaskName, Priority, TaskInstanceId};
use crate::Instant;

/// One instance of a task: Java's `TaskInstance<T>`. Equal when the task name, the id and the
/// priority are; the data is not compared (as in Java: two rows with the same key are the same
/// row, whatever they carry).
///
/// It holds its data. Java holds a supplier, so that a fetched row is deserialized only when its
/// data is read; here an [`Execution`](super::Execution) carries the stored bytes instead, and a
/// task deserializes only the executions it runs.
#[derive(Clone)]
pub struct TaskInstance<T> {
    task_name: String,
    id: String,
    data: T,
    priority: i32,
}

impl<T> TaskInstance<T> {
    /// Java's `new TaskInstance(taskName, id, data)`: priority [`Priority::MEDIUM`].
    pub fn new(task_name: impl Into<String>, id: impl Into<String>, data: T) -> Self {
        Self::with_priority(task_name, id, data, Priority::MEDIUM)
    }

    /// Java's `new TaskInstance(taskName, id, dataSupplier, priority)`.
    pub fn with_priority(
        task_name: impl Into<String>,
        id: impl Into<String>,
        data: T,
        priority: i32,
    ) -> Self {
        TaskInstance {
            task_name: task_name.into(),
            id: id.into(),
            data,
            priority,
        }
    }

    /// Java's `new TaskInstance.Builder(taskName, id)`.
    pub fn builder(task_name: impl Into<String>, id: impl Into<String>) -> TaskInstanceBuilder<T> {
        TaskInstanceBuilder::new(task_name, id)
    }

    /// `task_name + "_" + id`: Java's `getTaskAndInstance()`.
    pub fn task_and_instance(&self) -> String {
        format!("{}_{}", self.task_name, self.id)
    }

    pub fn data(&self) -> &T {
        &self.data
    }

    pub fn into_data(self) -> T {
        self.data
    }

    pub fn priority(&self) -> i32 {
        self.priority
    }

    /// The same instance with other data (the typed form of a stored instance, and back).
    pub fn with_data<U>(&self, data: U) -> TaskInstance<U> {
        TaskInstance {
            task_name: self.task_name.clone(),
            id: self.id.clone(),
            data,
            priority: self.priority,
        }
    }
}

impl TaskInstance<()> {
    /// Java's `new TaskInstance(taskName, id)`: no data.
    pub fn without_data(task_name: impl Into<String>, id: impl Into<String>) -> Self {
        Self::new(task_name, id, ())
    }
}

impl<T> HasTaskName for TaskInstance<T> {
    fn task_name(&self) -> &str {
        &self.task_name
    }
}

impl<T> TaskInstanceId for TaskInstance<T> {
    fn id(&self) -> &str {
        &self.id
    }
}

impl<T> PartialEq for TaskInstance<T> {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.task_name == other.task_name && self.id == other.id
    }
}

impl<T> Eq for TaskInstance<T> {}

impl<T> Hash for TaskInstance<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.task_name.hash(state);
        self.id.hash(state);
        self.priority.hash(state);
    }
}

impl<T> fmt::Display for TaskInstance<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TaskInstance: task={}, id={}, priority={}",
            self.task_name, self.id, self.priority
        )
    }
}

impl<T> fmt::Debug for TaskInstance<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Java's `TaskInstance.Builder`. `D` is the data given so far: [`NoData`] until
/// [`data`](Self::data) is called. An instance built without data gets `T::default()` (where
/// Java gives null), so that needs `T: Default`; with data, any `T` will do:
///
/// ```compile_fail,E0599
/// # use db_scheduler::task::TaskInstance;
/// struct Email { to: String }
/// // no data, and no default for it
/// let instance = TaskInstance::<Email>::builder("send-email", "1").build();
/// ```
pub struct TaskInstanceBuilder<T, D = NoData> {
    task_name: String,
    id: String,
    data: D,
    priority: i32,
    data_type: PhantomData<fn() -> T>,
}

impl<T> TaskInstanceBuilder<T> {
    pub fn new(task_name: impl Into<String>, id: impl Into<String>) -> Self {
        TaskInstanceBuilder {
            task_name: task_name.into(),
            id: id.into(),
            data: NoData,
            priority: Priority::MEDIUM,
            data_type: PhantomData,
        }
    }
}

impl<T, D> TaskInstanceBuilder<T, D> {
    pub fn data(self, data: T) -> TaskInstanceBuilder<T, WithData<T>> {
        TaskInstanceBuilder {
            task_name: self.task_name,
            id: self.id,
            data: WithData(data),
            priority: self.priority,
            data_type: PhantomData,
        }
    }

    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }
}

impl<T, D: BuilderData<T>> TaskInstanceBuilder<T, D> {
    pub fn build(self) -> TaskInstance<T> {
        TaskInstance::with_priority(
            self.task_name,
            self.id,
            self.data.into_data(),
            self.priority,
        )
    }

    /// To run at `execution_time`: Java's `scheduledTo`.
    pub fn scheduled_to(self, execution_time: Instant) -> SchedulableTaskInstance<T> {
        SchedulableTaskInstance::new(self.build(), execution_time)
    }

    /// To run at the first time of the schedule its data carries: Java's
    /// `scheduledAccordingToData`, for a task whose schedule lives in its own row, so it can be
    /// changed without a deploy. Java checks when this is called that the data has a schedule;
    /// here its type must implement [`ScheduleAndData`]:
    ///
    /// ```compile_fail,E0277
    /// # use db_scheduler::task::TaskInstance;
    /// // an i32 carries no schedule
    /// let schedulable = TaskInstance::<i32>::builder("t", "i").data(7).scheduled_according_to_data();
    /// ```
    pub fn scheduled_according_to_data(self) -> SchedulableTaskInstance<T>
    where
        T: ScheduleAndData + Clone + Send + Sync + 'static,
    {
        let instance = self.build();
        let data = instance.data().clone();
        SchedulableTaskInstance::with_next_execution_time(
            instance,
            NextExecutionTime::from_fn(move |now| data.schedule().initial_execution_time(now)),
        )
    }
}

/// No data given to a [`TaskInstanceBuilder`] yet.
#[derive(Clone, Copy, Debug, Default)]
pub struct NoData;

/// The data given to a [`TaskInstanceBuilder`].
#[derive(Clone, Debug)]
pub struct WithData<T>(T);

/// What a builder's data becomes: the data given, or `T::default()` when none was.
pub trait BuilderData<T>: sealed::Sealed {
    fn into_data(self) -> T;
}

impl<T: Default> BuilderData<T> for NoData {
    fn into_data(self) -> T {
        T::default()
    }
}

impl<T> BuilderData<T> for WithData<T> {
    fn into_data(self) -> T {
        self.0
    }
}

mod sealed {
    pub trait Sealed {}
    impl Sealed for super::NoData {}
    impl<T> Sealed for super::WithData<T> {}
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::{NaiveTime, TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::ZoneId;
    use crate::task::SchedulableInstance;
    use crate::task::helper::PlainScheduleAndData;
    use crate::task::schedule::Daily;

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    // ekbatan-py's test_task_instance.py, and Java's TaskInstance.

    #[test]
    fn the_constructors() {
        assert_eq!(TaskInstance::without_data("t", "i").data(), &());
        assert_eq!(TaskInstance::new("t", "i", 7).data(), &7);
        let high = TaskInstance::with_priority("t", "i", "x", Priority::HIGH);
        assert_eq!((high.data(), high.priority()), (&"x", Priority::HIGH));
    }

    #[test]
    fn task_and_instance() {
        assert_eq!(
            TaskInstance::without_data("t", "i").task_and_instance(),
            "t_i"
        );
    }

    #[test]
    fn the_default_priority_is_medium() {
        assert_eq!(
            TaskInstance::without_data("t", "i").priority(),
            Priority::MEDIUM
        );
        assert_eq!(
            TaskInstance::<()>::builder("t", "i").build().priority(),
            Priority::MEDIUM
        );
    }

    #[test]
    fn equality_covers_name_id_and_priority() {
        let instance = |t: &str, i: &str, p| TaskInstance::with_priority(t, i, (), p);
        assert_eq!(instance("t", "i", 50), instance("t", "i", 50));
        assert_ne!(instance("t", "i", 50), instance("t", "j", 50));
        assert_ne!(instance("t", "i", 50), instance("u", "i", 50));
        assert_ne!(instance("t", "i", 50), instance("t", "i", Priority::LOW));
    }

    #[test]
    fn equality_ignores_the_data() {
        assert_eq!(
            TaskInstance::new("t", "i", 1),
            TaskInstance::new("t", "i", 2)
        );
    }

    #[test]
    fn hashing_matches_equality() {
        let set: HashSet<_> = [
            TaskInstance::new("t", "i", 1),
            TaskInstance::new("t", "i", 2),
        ]
        .into();
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn it_reads_as_java_writes_it() {
        assert_eq!(
            TaskInstance::without_data("t", "i").to_string(),
            "TaskInstance: task=t, id=i, priority=50"
        );
    }

    #[test]
    fn it_is_its_own_instance_id() {
        // Python's to_id(); in Java (and here) a TaskInstance is a TaskInstanceId
        let instance = TaskInstance::new("t", "i", 7);
        let id: &dyn TaskInstanceId = &instance;
        assert_eq!((id.task_name(), id.id()), ("t", "i"));
    }

    #[test]
    fn other_data_keeps_the_name_id_and_priority() {
        let stored = TaskInstance::with_priority("t", "i", Some(vec![1u8]), Priority::LOW);
        let typed = stored.with_data("decoded");
        assert_eq!(
            (
                typed.task_name(),
                typed.id(),
                typed.priority(),
                typed.data()
            ),
            ("t", "i", Priority::LOW, &"decoded")
        );
    }

    #[test]
    fn the_builder_builds_with_data_and_priority() {
        let built = TaskInstance::builder("t", "i")
            .data(vec![1, 2])
            .priority(Priority::HIGH)
            .build();
        assert_eq!(
            (
                built.task_name(),
                built.id(),
                built.data(),
                built.priority()
            ),
            ("t", "i", &vec![1, 2], Priority::HIGH)
        );
        // the priority may come before the data too
        let built = TaskInstance::builder("t", "i")
            .priority(Priority::LOW)
            .data(3)
            .build();
        assert_eq!((built.data(), built.priority()), (&3, Priority::LOW));
    }

    #[test]
    fn without_data_the_builder_gives_the_default() {
        let none: TaskInstance<Option<String>> = TaskInstance::builder("t", "i").build();
        assert_eq!(none.data(), &None);
    }

    #[test]
    fn data_without_a_default_needs_the_data() {
        #[derive(Clone, Debug, PartialEq)]
        struct Email {
            to: String,
        }
        let built = TaskInstance::builder("send", "1")
            .data(Email {
                to: "a@example.com".into(),
            })
            .build();
        assert_eq!(built.data().to, "a@example.com");
    }

    #[test]
    fn scheduled_to_fixes_the_time() {
        let schedulable = TaskInstance::<()>::builder("t", "i").scheduled_to(now());
        assert_eq!(schedulable.task_instance().id(), "i");
        assert_eq!(
            schedulable
                .next_execution_time(now() + TimeDelta::days(1))
                .unwrap(),
            now()
        );
    }

    #[test]
    fn scheduled_according_to_data_reads_the_schedule_off_the_data() {
        let eight = NaiveTime::from_hms_opt(8, 0, 0).unwrap();
        let data = PlainScheduleAndData::new(Daily::with_zone(ZoneId::utc(), [eight]).unwrap());
        let schedulable = TaskInstance::builder("t", "i")
            .data(data)
            .scheduled_according_to_data();
        assert_eq!(
            schedulable.next_execution_time(now()).unwrap(),
            Utc.with_ymd_and_hms(2026, 1, 2, 8, 0, 0).unwrap()
        );
    }

    #[test]
    fn a_disabled_schedule_in_the_data_gives_no_time() {
        let data = PlainScheduleAndData::new(crate::task::schedule::DisabledSchedule);
        let schedulable = TaskInstance::builder("t", "i")
            .data(data)
            .scheduled_according_to_data();
        assert!(schedulable.next_execution_time(now()).is_err());
    }
}
