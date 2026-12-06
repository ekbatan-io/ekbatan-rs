//! What the client schedules: Java's `SchedulableInstance`, `SchedulableTaskInstance`,
//! `NextExecutionTime` and `ScheduledTaskInstance`.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use super::helper::ScheduleAndData;
use super::{HasTaskName, TaskInstance, TaskInstanceId};
use crate::{Clock, Error, Instant};

/// When an instance should run, given the time it is scheduled at: Java's `NextExecutionTime`.
#[derive(Clone)]
pub struct NextExecutionTime(Arc<dyn Fn(Instant) -> Result<Instant, Error> + Send + Sync>);

impl NextExecutionTime {
    /// Always `time`, whenever it is scheduled.
    pub fn at(time: Instant) -> Self {
        NextExecutionTime(Arc::new(move |_| Ok(time)))
    }

    /// Worked out from the time it is scheduled at: Java's `NextExecutionTime.from`.
    pub fn from_fn(
        next: impl Fn(Instant) -> Result<Instant, Error> + Send + Sync + 'static,
    ) -> Self {
        NextExecutionTime(Arc::new(next))
    }

    pub fn next_execution_time(&self, current_time: Instant) -> Result<Instant, Error> {
        (self.0)(current_time)
    }
}

impl From<Instant> for NextExecutionTime {
    fn from(time: Instant) -> Self {
        NextExecutionTime::at(time)
    }
}

impl fmt::Debug for NextExecutionTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("NextExecutionTime")
    }
}

/// Something the client can schedule: Java's `SchedulableInstance`. A task instance, and when it
/// should run.
pub trait SchedulableInstance<T>: TaskInstanceId {
    fn task_instance(&self) -> &TaskInstance<T>;

    /// When it should run, if it is scheduled at `current_time`.
    fn next_execution_time(&self, current_time: Instant) -> Result<Instant, Error>;
}

/// A task instance and when it should run: Java's `SchedulableTaskInstance`, what
/// `SchedulableInstance.of` makes. Java's `SchedulableInstance.Builder` is
/// [`TaskInstanceBuilder`](super::TaskInstanceBuilder), which has the same methods.
#[derive(Clone, Debug)]
pub struct SchedulableTaskInstance<T> {
    task_instance: TaskInstance<T>,
    execution_time: When<T>,
}

/// When a schedulable instance runs: as given, or by the schedule in its own data (read from the
/// data when asked, so the data need not be cloned).
enum When<T> {
    Given(NextExecutionTime),
    ByData(fn(&T, Instant) -> Result<Instant, Error>),
}

impl<T> Clone for When<T> {
    fn clone(&self) -> Self {
        match self {
            When::Given(next) => When::Given(next.clone()),
            When::ByData(by_data) => When::ByData(*by_data),
        }
    }
}

impl<T> fmt::Debug for When<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            When::Given(next) => fmt::Debug::fmt(next, f),
            When::ByData(_) => f.write_str("ByTheScheduleInItsData"),
        }
    }
}

impl<T> SchedulableTaskInstance<T> {
    /// To run at `execution_time`.
    pub fn new(task_instance: TaskInstance<T>, execution_time: Instant) -> Self {
        Self::with_next_execution_time(task_instance, NextExecutionTime::at(execution_time))
    }

    /// To run at a time worked out when it is scheduled.
    pub fn with_next_execution_time(
        task_instance: TaskInstance<T>,
        execution_time: NextExecutionTime,
    ) -> Self {
        SchedulableTaskInstance {
            task_instance,
            execution_time: When::Given(execution_time),
        }
    }

    /// To run at the first time of the schedule in its data.
    pub(crate) fn according_to_data(task_instance: TaskInstance<T>) -> Self
    where
        T: ScheduleAndData,
    {
        SchedulableTaskInstance {
            task_instance,
            execution_time: When::ByData(|data, now| data.schedule().initial_execution_time(now)),
        }
    }

    pub fn into_task_instance(self) -> TaskInstance<T> {
        self.task_instance
    }
}

impl<T> HasTaskName for SchedulableTaskInstance<T> {
    fn task_name(&self) -> &str {
        self.task_instance.task_name()
    }
}

impl<T> TaskInstanceId for SchedulableTaskInstance<T> {
    fn id(&self) -> &str {
        self.task_instance.id()
    }
}

impl<T> SchedulableInstance<T> for SchedulableTaskInstance<T> {
    fn task_instance(&self) -> &TaskInstance<T> {
        &self.task_instance
    }

    fn next_execution_time(&self, current_time: Instant) -> Result<Instant, Error> {
        match &self.execution_time {
            When::Given(next) => next.next_execution_time(current_time),
            When::ByData(by_data) => by_data(self.task_instance.data(), current_time),
        }
    }
}

/// A task instance with its execution time settled: Java's `ScheduledTaskInstance`. Equal when
/// the instance and the time are.
#[derive(Clone)]
pub struct ScheduledTaskInstance<T> {
    task_instance: TaskInstance<T>,
    execution_time: Instant,
}

impl<T> ScheduledTaskInstance<T> {
    pub fn new(task_instance: TaskInstance<T>, execution_time: Instant) -> Self {
        ScheduledTaskInstance {
            task_instance,
            execution_time,
        }
    }

    /// Settles when `schedulable` runs, asking the clock once: Java's `fixExecutionTime`.
    pub fn fix_execution_time(
        schedulable: &(impl SchedulableInstance<T> + ?Sized),
        clock: &dyn Clock,
    ) -> Result<Self, Error>
    where
        T: Clone,
    {
        let execution_time = schedulable.next_execution_time(clock.now())?;
        Ok(Self::new(
            schedulable.task_instance().clone(),
            execution_time,
        ))
    }

    pub fn task_instance(&self) -> &TaskInstance<T> {
        &self.task_instance
    }

    pub fn execution_time(&self) -> Instant {
        self.execution_time
    }
}

impl<T> HasTaskName for ScheduledTaskInstance<T> {
    fn task_name(&self) -> &str {
        self.task_instance.task_name()
    }
}

impl<T> TaskInstanceId for ScheduledTaskInstance<T> {
    fn id(&self) -> &str {
        self.task_instance.id()
    }
}

impl<T> PartialEq for ScheduledTaskInstance<T> {
    fn eq(&self, other: &Self) -> bool {
        self.task_instance == other.task_instance && self.execution_time == other.execution_time
    }
}

impl<T> Eq for ScheduledTaskInstance<T> {}

impl<T> Hash for ScheduledTaskInstance<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.task_instance.hash(state);
        self.execution_time.hash(state);
    }
}

impl<T> fmt::Debug for ScheduledTaskInstance<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ScheduledTaskInstance: {} at {}",
            self.task_instance,
            crate::java_fmt::instant(self.execution_time)
        )
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;
    use crate::SettableClock;

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    // ekbatan-py's TestSchedulableTaskInstance, and Java's SchedulableTaskInstance.

    #[test]
    fn it_takes_a_fixed_instant() {
        let made = SchedulableTaskInstance::new(TaskInstance::without_data("t", "i"), now());
        assert_eq!(
            made.next_execution_time(now() + TimeDelta::days(1))
                .unwrap(),
            now()
        );
    }

    #[test]
    fn it_takes_a_function_of_now() {
        let made = SchedulableTaskInstance::with_next_execution_time(
            TaskInstance::without_data("t", "i"),
            NextExecutionTime::from_fn(|now| Ok(now + TimeDelta::hours(1))),
        );
        assert_eq!(
            made.next_execution_time(now()).unwrap(),
            now() + TimeDelta::hours(1)
        );
    }

    #[test]
    fn it_forwards_the_name_and_id() {
        let made = SchedulableTaskInstance::new(TaskInstance::without_data("t", "i"), now());
        assert_eq!((made.task_name(), made.id()), ("t", "i"));
        assert_eq!(made.task_instance(), &TaskInstance::without_data("t", "i"));
        assert_eq!(
            made.into_task_instance(),
            TaskInstance::without_data("t", "i")
        );
    }

    #[test]
    fn a_time_is_a_next_execution_time() {
        let at: NextExecutionTime = now().into();
        assert_eq!(
            at.next_execution_time(now() - TimeDelta::days(9)).unwrap(),
            now()
        );
    }

    #[test]
    fn an_error_working_out_the_time_comes_through() {
        let made = SchedulableTaskInstance::with_next_execution_time(
            TaskInstance::without_data("t", "i"),
            NextExecutionTime::from_fn(|_| Err(Error::illegal_argument("no time"))),
        );
        assert!(made.next_execution_time(now()).is_err());
    }

    #[derive(Debug)]
    struct CountingClock {
        reads: AtomicUsize,
    }

    impl Clock for CountingClock {
        fn now(&self) -> Instant {
            self.reads.fetch_add(1, Ordering::SeqCst);
            now()
        }
    }

    #[test]
    fn fixing_the_time_asks_the_clock_once() {
        let clock = CountingClock {
            reads: AtomicUsize::new(0),
        };
        let schedulable = SchedulableTaskInstance::with_next_execution_time(
            TaskInstance::new("t", "i", 5),
            NextExecutionTime::from_fn(|now| Ok(now + TimeDelta::minutes(10))),
        );
        let fixed = ScheduledTaskInstance::fix_execution_time(&schedulable, &clock).unwrap();
        assert_eq!(clock.reads.load(Ordering::SeqCst), 1);
        assert_eq!(fixed.execution_time(), now() + TimeDelta::minutes(10));
        assert_eq!(fixed.task_instance().data(), &5);
        assert_eq!((fixed.task_name(), fixed.id()), ("t", "i"));
    }

    #[test]
    fn a_settled_instance_is_equal_by_instance_and_time() {
        let clock = SettableClock::at(now());
        let schedulable = SchedulableTaskInstance::new(TaskInstance::without_data("t", "i"), now());
        let dyn_schedulable: &dyn SchedulableInstance<()> = &schedulable;
        let fixed = ScheduledTaskInstance::fix_execution_time(dyn_schedulable, &clock).unwrap();
        assert_eq!(
            fixed,
            ScheduledTaskInstance::new(TaskInstance::without_data("t", "i"), now())
        );
        assert_ne!(
            fixed,
            ScheduledTaskInstance::new(
                TaskInstance::without_data("t", "i"),
                now() + TimeDelta::seconds(1)
            )
        );
        assert_eq!(
            format!("{fixed:?}"),
            "ScheduledTaskInstance: TaskInstance: task=t, id=i, priority=50 at 2026-01-01T12:00:00Z"
        );
    }
}
