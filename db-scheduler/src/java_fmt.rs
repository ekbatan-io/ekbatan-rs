//! Values written the way Java's `toString()` writes them, so that what this crate prints and
//! logs reads like what Java db-scheduler prints and logs.

use std::fmt::Display;
use std::time::Duration;

use chrono::{NaiveTime, SecondsFormat, Timelike};

use crate::Instant;

/// Java's `Duration.toString()` for a duration that is not negative: `PT0S`, `PT1.5S`, `PT6M`,
/// `PT12H`, `PT48H`, `PT1H0.25S`.
pub(crate) fn duration(value: Duration) -> String {
    let seconds = value.as_secs();
    let nanos = value.subsec_nanos();
    if seconds == 0 && nanos == 0 {
        return "PT0S".to_owned();
    }
    let hours = seconds / 3600;
    let minutes = seconds % 3600 / 60;
    let secs = seconds % 60;
    let mut out = String::from("PT");
    if hours != 0 {
        out.push_str(&format!("{hours}H"));
    }
    if minutes != 0 {
        out.push_str(&format!("{minutes}M"));
    }
    if secs == 0 && nanos == 0 {
        return out;
    }
    out.push_str(&secs.to_string());
    if nanos > 0 {
        let fraction = format!("{nanos:09}");
        out.push('.');
        out.push_str(fraction.trim_end_matches('0'));
    }
    out.push('S');
    out
}

/// Java's `LocalTime.toString()`: `09:30`, `09:30:15`, `09:30:15.250`, `09:30:15.000250`.
pub(crate) fn local_time(value: NaiveTime) -> String {
    let mut out = format!("{:02}:{:02}", value.hour(), value.minute());
    let (second, nano) = (value.second(), value.nanosecond());
    if second > 0 || nano > 0 {
        out.push_str(&format!(":{second:02}"));
        if nano > 0 {
            if nano % 1_000_000 == 0 {
                out.push_str(&format!(".{:03}", nano / 1_000_000));
            } else if nano % 1_000 == 0 {
                out.push_str(&format!(".{:06}", nano / 1_000));
            } else {
                out.push_str(&format!(".{nano:09}"));
            }
        }
    }
    out
}

/// Java's `Instant.toString()`: `2026-01-01T12:00:00Z`, `2026-01-01T12:00:00.300Z`.
pub(crate) fn instant(value: Instant) -> String {
    value.to_rfc3339_opts(SecondsFormat::AutoSi, true)
}

/// Java's `List.toString()`: `[a, b, c]`.
pub(crate) fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|item| item.to_string()).collect();
    format!("[{}]", items.join(", "))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_read_as_java_writes_them() {
        for (millis, written) in [
            (0, "PT0S"),
            (1_500, "PT1.5S"),
            (3_000, "PT3S"),
            (360_000, "PT6M"),
            (43_200_000, "PT12H"),
            (172_800_000, "PT48H"),
            (3_600_250, "PT1H0.25S"),
            (3_661_000, "PT1H1M1S"),
            (1, "PT0.001S"),
        ] {
            assert_eq!(duration(Duration::from_millis(millis)), written);
        }
        assert_eq!(duration(Duration::from_nanos(1)), "PT0.000000001S");
    }

    #[test]
    fn times_of_day_read_as_java_writes_them() {
        let t = |h, m, s, n| NaiveTime::from_hms_nano_opt(h, m, s, n).unwrap();
        assert_eq!(local_time(t(9, 30, 0, 0)), "09:30");
        assert_eq!(local_time(t(9, 30, 15, 0)), "09:30:15");
        assert_eq!(local_time(t(9, 30, 0, 250_000_000)), "09:30:00.250");
        assert_eq!(local_time(t(9, 30, 15, 250_000)), "09:30:15.000250");
        assert_eq!(local_time(t(0, 0, 0, 1)), "00:00:00.000000001");
    }

    #[test]
    fn lists_read_as_java_writes_them() {
        assert_eq!(list(["a", "b"]), "[a, b]");
        assert_eq!(list(Vec::<String>::new()), "[]");
    }
}
