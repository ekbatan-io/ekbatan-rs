//! When a task runs next: Java's `task.schedule` package.
//!
//! `Schedule` is the contract. `FixedDelay`, `Daily`, `CronSchedule` and `DisabledSchedule` are
//! the schedules Java ships; `Schedules` builds them and parses schedule strings such as
//! `FIXED_DELAY|120s` and `DAILY|12:00,13:45|Europe/Rome`. `PersistentCronSchedule` is a cron
//! schedule kept in a task's data; the three shipped schedules can be kept in task data too, as
//! Java's serializers keep them (`{"type": "cron", ...}`; see `stored.rs`).

use std::any::Any;
use std::fmt;
use std::sync::{Arc, LazyLock};

use chrono::{TimeZone, Utc};

use crate::task::ExecutionComplete;
use crate::{Error, Instant};

mod cron;
mod daily;
mod disabled;
mod fixed_delay;
mod parser;
mod persistent_cron;
mod schedules;
mod stored;

pub use cron::{CronSchedule, CronStyle};
pub use daily::Daily;
pub use disabled::DisabledSchedule;
pub use fixed_delay::FixedDelay;
pub use persistent_cron::PersistentCronSchedule;
pub use schedules::Schedules;

/// "Never": a time no execution reaches (Java's `Schedule.NEVER`, 2500-01-01T12:00:00Z).
pub static NEVER: LazyLock<Instant> =
    LazyLock::new(|| Utc.with_ymd_and_hms(2500, 1, 1, 12, 0, 0).unwrap());

/// When a recurring task runs next: Java's `Schedule`.
///
/// The two time functions return a `Result` where Java's may throw: a disabled schedule, asked
/// for a time, answers with an error, and the caller takes the same path it takes for any
/// other failure, instead of the process stopping.
pub trait Schedule: Any + Send + Sync + fmt::Debug + fmt::Display {
    /// The next time after a run that ended as `execution_complete` describes.
    fn next_execution_time(&self, execution_complete: &ExecutionComplete)
    -> Result<Instant, Error>;

    /// The first execution time: as after a successful run ending `now` (Java's default).
    fn initial_execution_time(&self, now: Instant) -> Result<Instant, Error> {
        self.next_execution_time(&ExecutionComplete::simulated_success(now))
    }

    /// Whether the next time depends only on the clock, not on when the last run ended: a
    /// changed schedule is applied to an existing execution only when this is true.
    fn is_deterministic(&self) -> bool;

    fn is_disabled(&self) -> bool {
        false
    }
}

impl dyn Schedule {
    /// The schedule as its concrete type, when it is one.
    pub fn downcast_ref<T: Schedule>(&self) -> Option<&T> {
        (self as &dyn Any).downcast_ref()
    }

    /// Whether the schedule is a `T`: Java's `instanceof`.
    pub fn is<T: Schedule>(&self) -> bool {
        (self as &dyn Any).is::<T>()
    }
}

/// Anything a task or handler takes as its schedule: a schedule, or one already shared or boxed
/// (what [`Schedules::parse_schedule`] returns).
pub trait IntoSchedule {
    fn into_schedule(self) -> Arc<dyn Schedule>;
}

impl<S: Schedule> IntoSchedule for S {
    fn into_schedule(self) -> Arc<dyn Schedule> {
        Arc::new(self)
    }
}

impl<S: Schedule> IntoSchedule for Arc<S> {
    fn into_schedule(self) -> Arc<dyn Schedule> {
        self
    }
}

impl IntoSchedule for Arc<dyn Schedule> {
    fn into_schedule(self) -> Arc<dyn Schedule> {
        self
    }
}

impl IntoSchedule for Box<dyn Schedule> {
    fn into_schedule(self) -> Arc<dyn Schedule> {
        Arc::from(self)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_is_the_far_future_sentinel() {
        assert_eq!(*NEVER, Utc.with_ymd_and_hms(2500, 1, 1, 12, 0, 0).unwrap());
    }

    #[test]
    fn the_initial_time_of_a_schedule_comes_from_a_simulated_success() {
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 6, 0, 0).unwrap();
        let daily = Daily::with_zone(
            crate::ZoneId::utc(),
            [chrono::NaiveTime::from_hms_opt(8, 0, 0).unwrap()],
        )
        .unwrap();
        assert_eq!(
            daily.initial_execution_time(now).unwrap(),
            Utc.with_ymd_and_hms(2026, 1, 1, 8, 0, 0).unwrap()
        );
    }

    #[test]
    fn a_schedule_behind_dyn_can_be_told_apart() {
        let schedule: Box<dyn Schedule> = Box::new(FixedDelay::of_seconds(5).unwrap());
        assert!(schedule.is::<FixedDelay>());
        assert!(!schedule.is::<Daily>());
        assert_eq!(
            schedule.downcast_ref::<FixedDelay>(),
            Some(&FixedDelay::of_seconds(5).unwrap())
        );
    }
}
