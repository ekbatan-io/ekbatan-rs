//! Java's `task.helper` package: the shipped kinds of task and their builders
//! ([`Tasks`]), and the schedule a task can keep in its own data ([`ScheduleAndData`]).
//! Scheduling a task's instances when the scheduler starts comes with the client (layer 8).

mod custom;
mod one_time;
mod persistent;
mod recurring;
mod tasks;

pub use custom::{CustomTask, TaskBuilder};
pub use one_time::{OneTimeTask, OneTimeTaskBuilder};
pub use persistent::{
    RecurringTaskWithPersistentSchedule, RecurringTaskWithPersistentScheduleBuilder,
};
pub use recurring::{RecurringTask, RecurringTaskBuilder};
pub use tasks::Tasks;

#[cfg(test)]
mod tests;

use std::fmt;

use super::schedule::Schedule;

/// Data that carries a schedule: Java's `ScheduleAndData`, for a recurring task whose schedule
/// lives in its own row, so it can be changed without a deploy. Java's `getData()` is the rest
/// of the implementing type.
pub trait ScheduleAndData {
    fn schedule(&self) -> &dyn Schedule;
}

/// A schedule and, if wanted, data: Java's `PlainScheduleAndData`, what `ScheduleAndData.of`
/// makes. Equal when the schedule and the data are.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct PlainScheduleAndData<S, D = ()> {
    schedule: S,
    data: Option<D>,
}

impl<S> PlainScheduleAndData<S> {
    /// A schedule with no data: Java's `new PlainScheduleAndData(schedule)`. (For data that may
    /// be missing, make `D` an `Option`.)
    pub fn new(schedule: S) -> Self {
        PlainScheduleAndData {
            schedule,
            data: None,
        }
    }
}

impl<S, D> PlainScheduleAndData<S, D> {
    /// Java's `ScheduleAndData.of(schedule, data)`.
    pub fn of(schedule: S, data: D) -> Self {
        PlainScheduleAndData {
            schedule,
            data: Some(data),
        }
    }

    pub fn schedule(&self) -> &S {
        &self.schedule
    }

    pub fn data(&self) -> Option<&D> {
        self.data.as_ref()
    }
}

impl<S: Schedule, D> ScheduleAndData for PlainScheduleAndData<S, D> {
    fn schedule(&self) -> &dyn Schedule {
        &self.schedule
    }
}

impl<S: fmt::Display, D: fmt::Debug> fmt::Display for PlainScheduleAndData<S, D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PlainScheduleAndData{{schedule={}, data=", self.schedule)?;
        match &self.data {
            Some(data) => write!(f, "{data:?}}}"),
            None => f.write_str("null}"),
        }
    }
}

#[cfg(test)]
mod schedule_and_data_tests {
    use super::*;
    use crate::task::schedule::FixedDelay;

    fn every(seconds: u64) -> FixedDelay {
        FixedDelay::of_seconds(seconds).unwrap()
    }

    // ekbatan-py's TestScheduleAndData.

    #[test]
    fn of_builds_a_plain_one() {
        let both = PlainScheduleAndData::of(every(10), 1);
        assert_eq!(both.schedule(), &every(10));
        assert_eq!(both.data(), Some(&1));
    }

    #[test]
    fn a_schedule_with_no_data() {
        assert_eq!(PlainScheduleAndData::new(every(1)).data(), None);
    }

    #[test]
    fn equality_and_how_it_reads() {
        let one = PlainScheduleAndData::of(every(10), "n");
        assert_eq!(one, PlainScheduleAndData::of(every(10), "n"));
        assert_ne!(one, PlainScheduleAndData::of(every(11), "n"));
        assert_ne!(one, PlainScheduleAndData::of(every(10), "m"));
        assert_eq!(
            one.to_string(),
            "PlainScheduleAndData{schedule=FixedDelay duration=PT10S, data=\"n\"}"
        );
        assert_eq!(
            PlainScheduleAndData::new(every(10)).to_string(),
            "PlainScheduleAndData{schedule=FixedDelay duration=PT10S, data=null}"
        );
    }

    #[test]
    fn its_schedule_is_a_schedule() {
        let both = PlainScheduleAndData::of(every(10), ());
        let schedule = ScheduleAndData::schedule(&both);
        assert_eq!(schedule.downcast_ref::<FixedDelay>(), Some(&every(10)));
    }
}
