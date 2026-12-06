//! Java's `FixedDelay`: the next run starts a fixed time after the last one ended.

use std::fmt;
use std::time::Duration;

use chrono::TimeDelta;

use super::Schedule;
use crate::task::ExecutionComplete;
use crate::{Error, Instant, java_fmt};

/// Runs again a fixed time after the last run ended, and the first time at once: Java's
/// `FixedDelay`.
///
/// The delay must be more than zero. Java refuses zero and less in `ofSeconds` and its kind but
/// not in `of`, where a zero delay makes a task that runs back to back; here every constructor
/// refuses it (as ekbatan-py's port does).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct FixedDelay {
    duration: Duration,
    delta: TimeDelta,
}

impl FixedDelay {
    pub fn of(duration: Duration) -> Result<FixedDelay, Error> {
        if duration.is_zero() {
            return Err(Error::illegal_argument("argument must be greater than 0"));
        }
        let delta = TimeDelta::from_std(duration).map_err(|_| {
            Error::illegal_argument(format!("delay too long: {}", java_fmt::duration(duration)))
        })?;
        Ok(FixedDelay { duration, delta })
    }

    pub fn of_millis(millis: u64) -> Result<FixedDelay, Error> {
        Self::of(Duration::from_millis(millis))
    }

    pub fn of_seconds(seconds: u64) -> Result<FixedDelay, Error> {
        Self::of(Duration::from_secs(seconds))
    }

    pub fn of_minutes(minutes: u64) -> Result<FixedDelay, Error> {
        Self::of(seconds_of(minutes, 60)?)
    }

    pub fn of_hours(hours: u64) -> Result<FixedDelay, Error> {
        Self::of(seconds_of(hours, 3600)?)
    }

    pub fn duration(&self) -> Duration {
        self.duration
    }
}

fn seconds_of(count: u64, unit: u64) -> Result<Duration, Error> {
    count
        .checked_mul(unit)
        .map(Duration::from_secs)
        .ok_or_else(|| Error::illegal_argument("delay too long"))
}

impl Schedule for FixedDelay {
    fn next_execution_time(
        &self,
        execution_complete: &ExecutionComplete,
    ) -> Result<Instant, Error> {
        let done = execution_complete.time_done();
        done.checked_add_signed(self.delta).ok_or_else(|| {
            Error::illegal_state(format!(
                "{} after {} is later than any time can be",
                java_fmt::duration(self.duration),
                java_fmt::instant(done)
            ))
        })
    }

    /// At once: the delay is between runs, not before the first one.
    fn initial_execution_time(&self, now: Instant) -> Result<Instant, Error> {
        Ok(now)
    }

    /// Not deterministic: the next time is relative to when the last run ended.
    fn is_deterministic(&self) -> bool {
        false
    }
}

impl fmt::Display for FixedDelay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "FixedDelay duration={}",
            java_fmt::duration(self.duration)
        )
    }
}

impl fmt::Debug for FixedDelay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::{TimeZone, Utc};

    use super::*;

    fn complete(done: Instant) -> ExecutionComplete {
        ExecutionComplete::simulated_success(done)
    }

    #[test]
    fn the_next_run_is_the_delay_after_the_last_one_ended() {
        let done = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        let next = FixedDelay::of_seconds(10)
            .unwrap()
            .next_execution_time(&complete(done))
            .unwrap();
        assert_eq!(next, done + TimeDelta::seconds(10));
    }

    #[test]
    fn the_first_run_is_now_not_now_plus_the_delay() {
        let now = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap();
        assert_eq!(
            FixedDelay::of_hours(1)
                .unwrap()
                .initial_execution_time(now)
                .unwrap(),
            now
        );
    }

    #[test]
    fn the_constructors_agree() {
        assert_eq!(
            FixedDelay::of_millis(1500).unwrap().duration(),
            Duration::from_millis(1500)
        );
        assert_eq!(
            FixedDelay::of_seconds(10).unwrap().duration(),
            Duration::from_secs(10)
        );
        assert_eq!(
            FixedDelay::of_minutes(2).unwrap().duration(),
            Duration::from_secs(120)
        );
        assert_eq!(
            FixedDelay::of_hours(3).unwrap().duration(),
            Duration::from_secs(10_800)
        );
        assert_eq!(
            FixedDelay::of(Duration::from_secs(10)).unwrap(),
            FixedDelay::of_seconds(10).unwrap()
        );
    }

    #[test]
    fn a_zero_delay_is_refused_by_every_constructor() {
        for refused in [
            FixedDelay::of(Duration::ZERO),
            FixedDelay::of_millis(0),
            FixedDelay::of_seconds(0),
            FixedDelay::of_minutes(0),
            FixedDelay::of_hours(0),
        ] {
            assert_eq!(
                refused.unwrap_err().to_string(),
                "argument must be greater than 0"
            );
        }
    }

    #[test]
    fn a_delay_too_long_to_add_is_refused_not_a_panic() {
        assert!(FixedDelay::of_hours(u64::MAX).is_err());
        assert!(FixedDelay::of(Duration::MAX).is_err());
        let near_the_end = chrono::DateTime::<Utc>::MAX_UTC - TimeDelta::seconds(1);
        let delay = FixedDelay::of_hours(1).unwrap();
        assert!(delay.next_execution_time(&complete(near_the_end)).is_err());
    }

    #[test]
    fn it_is_not_deterministic() {
        assert!(!FixedDelay::of_seconds(1).unwrap().is_deterministic());
    }

    #[test]
    fn equal_when_the_delays_are() {
        // Java's EqualsVerifier test.
        assert_eq!(
            FixedDelay::of_seconds(10).unwrap(),
            FixedDelay::of_seconds(10).unwrap()
        );
        assert_eq!(
            FixedDelay::of_seconds(60).unwrap(),
            FixedDelay::of_minutes(1).unwrap()
        );
        assert_ne!(
            FixedDelay::of_seconds(10).unwrap(),
            FixedDelay::of_seconds(11).unwrap()
        );
        let set: HashSet<FixedDelay> = [
            FixedDelay::of_seconds(10).unwrap(),
            FixedDelay::of_seconds(10).unwrap(),
        ]
        .into();
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn it_reads_as_java_writes_it() {
        // Java's FixedDelayTest.to_string.
        assert_eq!(
            FixedDelay::of_millis(1500).unwrap().to_string(),
            "FixedDelay duration=PT1.5S"
        );
        assert_eq!(
            FixedDelay::of_seconds(3).unwrap().to_string(),
            "FixedDelay duration=PT3S"
        );
        assert_eq!(
            FixedDelay::of_minutes(6).unwrap().to_string(),
            "FixedDelay duration=PT6M"
        );
        assert_eq!(
            FixedDelay::of_hours(12).unwrap().to_string(),
            "FixedDelay duration=PT12H"
        );
    }
}
