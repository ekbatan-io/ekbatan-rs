//! Java's `task.helper` package: the shipped kinds of task and their builders
//! ([`Tasks`]), the schedule a task can keep in its own data ([`ScheduleAndData`]), and
//! scheduling a task's instance when the scheduler starts ([`ScheduleOnStartup`]).

mod custom;
mod one_time;
mod persistent;
mod recurring;
mod startup;
mod tasks;

pub use custom::{CustomTask, TaskBuilder};
pub use one_time::{OneTimeTask, OneTimeTaskBuilder};
pub use persistent::{
    RecurringTaskWithPersistentSchedule, RecurringTaskWithPersistentScheduleBuilder,
};
pub use recurring::{RecurringTask, RecurringTaskBuilder};
pub use startup::{
    OnStartup, ScheduleOnStartup, ScheduleOnceOnStartup, ScheduleRecurringOnStartup,
};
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
///
/// Kept in task data as `{"schedule": ..., "data": ...}` (data null when there is none). The
/// schedule is a concrete schedule type, or a `Box<dyn Schedule>` for any of the shipped three
/// (a cron, fixed delay or daily schedule), as Java's field holds any `Schedule`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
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

impl<D> ScheduleAndData for PlainScheduleAndData<Box<dyn Schedule>, D> {
    fn schedule(&self) -> &dyn Schedule {
        &*self.schedule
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

    // Kept in task data: Java's serialize_plain_schedule_and_data and
    // serialize_schedule_and_data; ekbatan-py's test_plain_schedule_and_data(_without_data).

    fn round_trip<T: serde::Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let serializer: &dyn crate::serializer::Serializer = &crate::serializer::JsonSerializer;
        let bytes = serializer.serialize_data(value).unwrap();
        serializer.deserialize_data(bytes.as_deref()).unwrap()
    }

    fn now() -> crate::Instant {
        use chrono::TimeZone;
        chrono::Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    #[test]
    fn it_is_kept_with_any_shipped_schedule_and_its_data() {
        let hourly: Box<dyn Schedule> = Box::new(FixedDelay::of_hours(1).unwrap());
        let both = PlainScheduleAndData::of(hourly, 50);
        let read = round_trip(&both);
        assert_eq!(
            ScheduleAndData::schedule(&read)
                .initial_execution_time(now())
                .unwrap(),
            ScheduleAndData::schedule(&both)
                .initial_execution_time(now())
                .unwrap()
        );
        assert!(read.schedule().is::<FixedDelay>());
        assert_eq!(read.data(), Some(&50));
    }

    #[test]
    fn a_type_of_your_own_keeps_a_concrete_schedule() {
        use crate::task::schedule::CronSchedule;

        #[derive(serde::Serialize, serde::Deserialize)]
        struct ScheduleAndDataForTest {
            schedule: CronSchedule,
            data: i64,
        }

        impl ScheduleAndData for ScheduleAndDataForTest {
            fn schedule(&self) -> &dyn Schedule {
                &self.schedule
            }
        }

        let cron = CronSchedule::with_zone("* * * * * *", crate::ZoneId::utc()).unwrap();
        let both = ScheduleAndDataForTest {
            schedule: cron,
            data: 50,
        };
        let read = round_trip(&both);
        assert_eq!(
            ScheduleAndData::schedule(&read)
                .initial_execution_time(now())
                .unwrap(),
            ScheduleAndData::schedule(&both)
                .initial_execution_time(now())
                .unwrap()
        );
        assert_eq!(read.data, 50);
    }

    #[test]
    fn its_stored_shape_and_no_data_as_null() {
        let with_data = PlainScheduleAndData::of(every(10), "n");
        assert_eq!(
            serde_json::to_value(&with_data).unwrap(),
            serde_json::json!({"schedule": {"type": "fixedDelay", "duration": 10_000}, "data": "n"})
        );
        let without = PlainScheduleAndData::new(every(10));
        assert_eq!(
            serde_json::to_value(&without).unwrap()["data"],
            serde_json::Value::Null
        );
        let read: PlainScheduleAndData<FixedDelay> = round_trip(&without);
        assert_eq!(read, without);
        let missing: PlainScheduleAndData<FixedDelay> = serde_json::from_value(
            serde_json::json!({"schedule": {"type": "fixedDelay", "duration": 10_000}}),
        )
        .unwrap();
        assert_eq!(missing.data(), None);
    }

    #[test]
    fn data_that_cannot_be_cloned_still_schedules_by_its_schedule() {
        use crate::task::{SchedulableInstance, TaskInstance};
        let daily: Box<dyn Schedule> = Box::new(
            crate::task::schedule::Daily::with_zone(
                crate::ZoneId::utc(),
                [chrono::NaiveTime::from_hms_opt(8, 0, 0).unwrap()],
            )
            .unwrap(),
        );
        let schedulable = TaskInstance::builder("t", "i")
            .data(PlainScheduleAndData::new(daily))
            .scheduled_according_to_data();
        assert_eq!(schedulable.next_execution_time(now()).unwrap(), {
            use chrono::TimeZone;
            chrono::Utc.with_ymd_and_hms(2026, 1, 2, 8, 0, 0).unwrap()
        });
    }

    #[test]
    fn its_schedule_is_a_schedule() {
        let both = PlainScheduleAndData::of(every(10), ());
        let schedule = ScheduleAndData::schedule(&both);
        assert_eq!(schedule.downcast_ref::<FixedDelay>(), Some(&every(10)));
    }
}
