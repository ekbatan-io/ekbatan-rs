//! Java's `DisabledSchedule`: a recurring task that is switched off (the schedule string `-`).

use std::fmt;

use super::Schedule;
use crate::task::ExecutionComplete;
use crate::{Error, Instant};

/// A schedule that is switched off: Java's `DisabledSchedule`. The task is not scheduled at all;
/// anything asking it for a time has a bug, and gets Java's message as an error.
#[derive(Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct DisabledSchedule;

impl DisabledSchedule {
    fn unsupported() -> Error {
        Error::UnsupportedOperation(
            "DisabledSchedule does not support any other operations than 'isDisabled()'. This \
             appears to be a bug."
                .to_owned(),
        )
    }
}

impl Schedule for DisabledSchedule {
    fn next_execution_time(&self, _: &ExecutionComplete) -> Result<Instant, Error> {
        Err(Self::unsupported())
    }

    fn initial_execution_time(&self, _: Instant) -> Result<Instant, Error> {
        Err(Self::unsupported())
    }

    /// `false`. (Java throws here too; a `bool` has no room for an error, and nothing asks a
    /// disabled schedule this: it is checked for being disabled first.)
    fn is_deterministic(&self) -> bool {
        false
    }

    fn is_disabled(&self) -> bool {
        true
    }
}

impl fmt::Display for DisabledSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("DisabledSchedule")
    }
}

impl fmt::Debug for DisabledSchedule {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use chrono::Utc;

    use super::*;

    #[test]
    fn it_reports_disabled_and_refuses_everything_else() {
        let schedule = DisabledSchedule;
        assert!(schedule.is_disabled());
        let next = schedule.next_execution_time(&ExecutionComplete::simulated_success(Utc::now()));
        let initial = schedule.initial_execution_time(Utc::now());
        for refused in [next, initial] {
            let error = refused.unwrap_err();
            assert!(matches!(error, Error::UnsupportedOperation(_)));
            assert!(error.to_string().contains("does not support"));
        }
    }
}
