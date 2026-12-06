//! When a task runs next: Java's `task.schedule` package. `Schedule` is the contract; the ported
//! schedules, `Schedules` and the parsers live beside it.

use std::fmt;
use std::sync::LazyLock;

use chrono::{TimeZone, Utc};

use crate::Instant;
use crate::task::ExecutionComplete;

/// "Never": a time no execution reaches (Java's `Schedule.NEVER`, 2500-01-01T12:00:00Z).
pub static NEVER: LazyLock<Instant> =
    LazyLock::new(|| Utc.with_ymd_and_hms(2500, 1, 1, 12, 0, 0).unwrap());

/// When a recurring task runs next: Java's `Schedule`.
pub trait Schedule: Send + Sync + fmt::Debug {
    fn next_execution_time(&self, execution_complete: &ExecutionComplete) -> Instant;

    /// The first execution time: as after a successful run ending `now` (Java's default).
    fn initial_execution_time(&self, now: Instant) -> Instant {
        self.next_execution_time(&ExecutionComplete::simulated_success(now))
    }

    fn is_deterministic(&self) -> bool;

    fn is_disabled(&self) -> bool {
        false
    }
}
