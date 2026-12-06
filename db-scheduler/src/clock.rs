//! What the scheduler believes the time is: Java's `Clock`, `SystemClock`, and the `testhelper`
//! package's `SettableClock`.
//!
//! Everything that needs "now" asks a `Clock` instead of the system, so a test moves time on
//! purpose instead of sleeping.

use std::fmt;
use std::sync::Mutex;
use std::time::Duration;

use chrono::{TimeZone, Utc};

use crate::Instant;

/// The current time: Java's `Clock`.
pub trait Clock: Send + Sync + fmt::Debug {
    fn now(&self) -> Instant;
}

/// The wall clock, in UTC: Java's `SystemClock`.
///
/// Truncated to whole microseconds, the precision of every database column it is written to, so
/// a time written reads back equal to the one the scheduler holds. (Java's `Instant.now()` can
/// carry nanoseconds, which the database rounds away.)
#[derive(Clone, Copy, Debug, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now(&self) -> Instant {
        let now = Utc::now();
        let micros = now.timestamp_micros();
        Utc.timestamp_micros(micros).single().unwrap_or(now)
    }
}

/// A clock a test moves by hand: Java's `SettableClock`.
///
/// Starts at 2024-01-01 12:00 UTC (Java starts at that wall time in the machine's zone, so the
/// instant differed by machine; UTC makes it the same everywhere).
pub struct SettableClock {
    now: Mutex<Instant>,
}

impl SettableClock {
    pub fn new() -> Self {
        Self::at(Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap())
    }

    /// A clock reading `now`.
    pub fn at(now: Instant) -> Self {
        SettableClock {
            now: Mutex::new(now),
        }
    }

    pub fn set(&self, now: Instant) {
        *self.now.lock().unwrap_or_else(|e| e.into_inner()) = now;
    }

    /// Moves the clock forward by `amount`, and returns the new time.
    pub fn tick(&self, amount: Duration) -> Instant {
        let mut now = self.now.lock().unwrap_or_else(|e| e.into_inner());
        *now += chrono::TimeDelta::from_std(amount).expect("a duration a clock can move by");
        *now
    }
}

impl Default for SettableClock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock for SettableClock {
    fn now(&self) -> Instant {
        *self.now.lock().unwrap_or_else(|e| e.into_inner())
    }
}

impl fmt::Debug for SettableClock {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("SettableClock").field(&self.now()).finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_system_clock_reads_whole_microseconds() {
        let now = SystemClock.now();
        assert_eq!(now.timestamp_subsec_nanos() % 1_000, 0);
        assert!((Utc::now() - now).num_seconds().abs() < 5);
    }

    #[test]
    fn a_settable_clock_moves_only_when_told() {
        let clock = SettableClock::new();
        let start = clock.now();
        assert_eq!(start, Utc.with_ymd_and_hms(2024, 1, 1, 12, 0, 0).unwrap());
        assert_eq!(clock.now(), start);
        let later = clock.tick(Duration::from_secs(90));
        assert_eq!(later, start + chrono::TimeDelta::seconds(90));
        assert_eq!(clock.now(), later);
        let set = Utc.with_ymd_and_hms(2030, 6, 1, 0, 0, 0).unwrap();
        clock.set(set);
        assert_eq!(clock.now(), set);
    }
}
