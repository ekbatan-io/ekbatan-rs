//! Java's `RescheduleUpdate` and `NewValue`: how a handler moves an execution to a new time,
//! changing some of its columns and leaving the rest.

use crate::Instant;

/// A new value for a column, which may be NULL: Java's `NewValue`. Where a field holds `None`
/// instead of a `NewValue`, the column is left as it is.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct NewValue<T> {
    pub value: Option<T>,
}

impl<T> NewValue<T> {
    pub fn of(value: impl Into<Option<T>>) -> Self {
        NewValue {
            value: value.into(),
        }
    }
}

/// A new execution time, and the columns to change with it: Java's `RescheduleUpdate`. `T` is the
/// task's data type.
#[derive(Clone, Debug, PartialEq)]
pub struct RescheduleUpdate<T> {
    pub execution_time: Instant,
    pub data: Option<NewValue<T>>,
    pub last_success: Option<NewValue<Instant>>,
    pub last_failure: Option<NewValue<Instant>>,
    pub consecutive_failures: Option<NewValue<i32>>,
}

impl<T> RescheduleUpdate<T> {
    /// Java's `RescheduleUpdate.toExecutionTime(executionTime)`: changes nothing else until told.
    pub fn to_execution_time(execution_time: Instant) -> RescheduleUpdateBuilder<T> {
        RescheduleUpdateBuilder {
            update: RescheduleUpdate {
                execution_time,
                data: None,
                last_success: None,
                last_failure: None,
                consecutive_failures: None,
            },
        }
    }
}

/// Java's `RescheduleUpdate.Builder`.
#[derive(Clone, Debug)]
pub struct RescheduleUpdateBuilder<T> {
    update: RescheduleUpdate<T>,
}

impl<T> RescheduleUpdateBuilder<T> {
    /// New data, or `None` to clear it.
    pub fn data(mut self, data: impl Into<Option<T>>) -> Self {
        self.update.data = Some(NewValue::of(data));
        self
    }

    pub fn last_success(mut self, last_success: impl Into<Option<Instant>>) -> Self {
        self.update.last_success = Some(NewValue::of(last_success));
        self
    }

    pub fn last_failure(mut self, last_failure: impl Into<Option<Instant>>) -> Self {
        self.update.last_failure = Some(NewValue::of(last_failure));
        self
    }

    pub fn consecutive_failures(mut self, count: i32) -> Self {
        self.update.consecutive_failures = Some(NewValue::of(count));
        self
    }

    /// No failures: the count to 0, the last failure to NULL.
    pub fn reset_failures(mut self) -> Self {
        self.update.consecutive_failures = Some(NewValue::of(0));
        self.update.last_failure = Some(NewValue::of(None));
        self
    }

    pub fn build(self) -> RescheduleUpdate<T> {
        self.update
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    #[test]
    fn only_the_time_changes_until_told() {
        let update = RescheduleUpdate::<()>::to_execution_time(now()).build();
        assert_eq!(update.execution_time, now());
        assert_eq!(update.data, None);
        assert_eq!((update.last_success, update.last_failure), (None, None));
        assert_eq!(update.consecutive_failures, None);
    }

    #[test]
    fn each_column_can_be_set() {
        let earlier = now() - TimeDelta::hours(1);
        let update = RescheduleUpdate::to_execution_time(now())
            .data(7)
            .last_success(earlier)
            .last_failure(None)
            .consecutive_failures(3)
            .build();
        assert_eq!(update.data, Some(NewValue { value: Some(7) }));
        assert_eq!(
            update.last_success,
            Some(NewValue {
                value: Some(earlier)
            })
        );
        assert_eq!(update.last_failure, Some(NewValue { value: None }));
        assert_eq!(
            update.consecutive_failures,
            Some(NewValue { value: Some(3) })
        );
    }

    #[test]
    fn data_can_be_cleared() {
        let update = RescheduleUpdate::<String>::to_execution_time(now())
            .data(None)
            .build();
        assert_eq!(update.data, Some(NewValue { value: None }));
    }

    #[test]
    fn resetting_failures_zeroes_the_count_and_clears_the_last_failure() {
        let update = RescheduleUpdate::<()>::to_execution_time(now())
            .consecutive_failures(4)
            .last_failure(now())
            .reset_failures()
            .build();
        assert_eq!(update.consecutive_failures, Some(NewValue::of(0)));
        assert_eq!(update.last_failure, Some(NewValue::of(None)));
    }
}
