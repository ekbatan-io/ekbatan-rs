//! Java's `ZoneId`: a named region (`Europe/Rome`) or a fixed offset (`+01:00`, `UTC`).
//!
//! Daily and cron schedules read their times in a zone. The ids Java accepts are accepted here,
//! written back the way Java writes them, and compared the way Java compares them: by id.

use std::fmt;
use std::str::FromStr;

use chrono::{
    DateTime, FixedOffset, LocalResult, NaiveDate, NaiveDateTime, Offset, TimeDelta, TimeZone, Utc,
};

use crate::{Error, Instant};

/// A time zone: Java's `ZoneId`.
///
/// Equal when the ids are, as in Java: `UTC` and `Z` are the same offset but not the same zone.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct ZoneId {
    id: String,
    rules: Rules,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum Rules {
    Region(chrono_tz::Tz),
    Fixed(FixedOffset),
}

impl ZoneId {
    /// Java's `ZoneId.of(id)`: a region id from the tz database (`Europe/Rome`, `UTC`), an
    /// offset (`Z`, `+1`, `+01`, `+01:00`, `+0100`, `+01:00:30`), or an offset after `UTC`,
    /// `GMT` or `UT` (`UTC+01:00`, `GMT-5`).
    pub fn of(id: &str) -> Result<ZoneId, Error> {
        if id.len() <= 1 || id.starts_with('+') || id.starts_with('-') {
            let offset = parse_offset(id)?;
            return Ok(ZoneId::from_offset(offset));
        }
        for prefix in ["UTC", "GMT", "UT"] {
            if let Some(rest) = id.strip_prefix(prefix) {
                if rest.is_empty() {
                    return Ok(ZoneId::prefixed(prefix, FixedOffset::east_opt(0).unwrap()));
                }
                if rest.starts_with('+') || rest.starts_with('-') {
                    let offset = parse_offset(rest).map_err(|_| {
                        Error::illegal_argument(format!("Invalid ID for offset-based ZoneId: {id}"))
                    })?;
                    return Ok(ZoneId::prefixed(prefix, offset));
                }
                // "UTC" or "GMT" followed by anything else is a region id ("GMT0", "UCT" is not
                // reached here): looked up below, as Java does.
                break;
            }
        }
        ZoneId::region(id)
    }

    /// `UTC`: Java's `ZoneId.of("UTC")`.
    pub fn utc() -> ZoneId {
        ZoneId::prefixed("UTC", FixedOffset::east_opt(0).unwrap())
    }

    /// The machine's zone: Java's `ZoneId.systemDefault()`, the default zone of Daily and cron
    /// schedules, as in Java. Found where Java finds it: first the zone the `TZ` environment
    /// variable names (`America/New_York`; a leading `:` or `posix/` is passed over), then the
    /// system's setting (`/etc/localtime` on Linux), then `UTC`. A `TZ` that names no zone is
    /// passed over with a warning. `TZ` is read on Unix only, as Java reads it.
    pub fn system_default() -> ZoneId {
        let tz = if cfg!(unix) {
            std::env::var_os("TZ").map(|value| value.to_string_lossy().into_owned())
        } else {
            None
        };
        ZoneId::system_default_from(tz.as_deref(), || iana_time_zone::get_timezone().ok())
    }

    /// [`ZoneId::system_default`] from what it reads: the value of `TZ`, and the system's zone,
    /// asked for only when `TZ` names none.
    fn system_default_from(tz: Option<&str>, system: impl FnOnce() -> Option<String>) -> ZoneId {
        if let Some(value) = tz.filter(|value| !value.is_empty()) {
            let name = value.strip_prefix(':').unwrap_or(value);
            let name = name.strip_prefix("posix/").unwrap_or(name);
            match ZoneId::region(name) {
                Ok(zone) => return zone,
                Err(_) => tracing::warn!(
                    "TZ names no zone this crate knows, so the system's zone is used: {value}"
                ),
            }
        }
        system()
            .and_then(|name| ZoneId::region(&name).ok())
            .unwrap_or_else(ZoneId::utc)
    }

    /// The id, as Java writes it (`Europe/Rome`, `+01:00`, `Z`, `UTC+01:00`).
    pub fn id(&self) -> &str {
        &self.id
    }

    fn region(id: &str) -> Result<ZoneId, Error> {
        // Java's ZoneRegion.checkName: a letter, then letters, digits and ~/._+-
        let well_formed = id.len() >= 2
            && id.starts_with(|c: char| c.is_ascii_alphabetic())
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "~/._+-".contains(c));
        if !well_formed {
            return Err(Error::illegal_argument(format!(
                "Invalid ID for region-based ZoneId, invalid format: {id}"
            )));
        }
        let tz = chrono_tz::Tz::from_str(id)
            .map_err(|_| Error::illegal_argument(format!("Unknown time-zone ID: {id}")))?;
        Ok(ZoneId {
            id: id.to_owned(),
            rules: Rules::Region(tz),
        })
    }

    fn from_offset(offset: FixedOffset) -> ZoneId {
        ZoneId {
            id: offset_id(offset),
            rules: Rules::Fixed(offset),
        }
    }

    fn prefixed(prefix: &str, offset: FixedOffset) -> ZoneId {
        let id = if offset.local_minus_utc() == 0 {
            prefix.to_owned()
        } else {
            format!("{prefix}{}", offset_id(offset))
        };
        ZoneId {
            id,
            rules: Rules::Fixed(offset),
        }
    }

    /// The local date at `instant` in this zone.
    pub fn local_date(&self, instant: Instant) -> NaiveDate {
        self.local_date_time(instant).date()
    }

    /// The local date and time at `instant` in this zone.
    pub fn local_date_time(&self, instant: Instant) -> NaiveDateTime {
        match self.rules {
            Rules::Region(tz) => instant.with_timezone(&tz).naive_local(),
            Rules::Fixed(offset) => instant.with_timezone(&offset).naive_local(),
        }
    }

    /// The instant a local date and time names in this zone, resolved as Java's
    /// `ZonedDateTime.of` resolves it: a time the clocks skip (spring forward) moves later by
    /// the length of the gap; a time that happens twice (fall back) is the first of the two.
    pub fn resolve(&self, local: NaiveDateTime) -> Instant {
        match self.rules {
            Rules::Region(tz) => resolve_like_java(&tz, local),
            Rules::Fixed(offset) => resolve_like_java(&offset, local),
        }
    }

    /// Calls `f` with this zone's rules as a `chrono` time zone.
    pub(crate) fn with_rules<R>(&self, f: impl RulesFn<R>) -> R {
        match self.rules {
            Rules::Region(tz) => f.call(&tz),
            Rules::Fixed(offset) => f.call(&offset),
        }
    }
}

/// Something done with a zone's rules, whichever kind they are (a closure can't be generic).
pub(crate) trait RulesFn<R> {
    fn call<Tz: TimeZone>(self, zone: &Tz) -> R
    where
        Tz::Offset: Copy;
}

fn resolve_like_java<Tz: TimeZone>(zone: &Tz, local: NaiveDateTime) -> Instant {
    match zone.from_local_datetime(&local) {
        LocalResult::Single(t) => t.with_timezone(&Utc),
        // The earlier offset ("summer"), which is the earlier instant.
        LocalResult::Ambiguous(a, b) => a.with_timezone(&Utc).min(b.with_timezone(&Utc)),
        LocalResult::None => {
            // In a gap: read the local time with the offset in force before it, which lands
            // the gap's length later on the clock (Java's ZonedDateTime.ofLocal). The offset
            // before is the one a day and a bit earlier; clock changes are months apart.
            let earlier = local
                .checked_sub_signed(TimeDelta::hours(30))
                .unwrap_or(local);
            let before = zone.offset_from_utc_datetime(&earlier).fix();
            let utc = local
                .checked_sub_signed(TimeDelta::seconds(i64::from(before.local_minus_utc())))
                .unwrap_or(local);
            DateTime::from_naive_utc_and_offset(utc, Utc)
        }
    }
}

/// Java's `ZoneOffset.of(id)`.
fn parse_offset(id: &str) -> Result<FixedOffset, Error> {
    let invalid =
        || Error::illegal_argument(format!("Invalid ID for ZoneOffset, invalid format: {id}"));
    if id == "Z" {
        return Ok(FixedOffset::east_opt(0).unwrap());
    }
    let (sign, digits) = match id.as_bytes().first() {
        Some(b'+') => (1, &id[1..]),
        Some(b'-') => (-1, &id[1..]),
        _ => return Err(invalid()),
    };
    if !digits.bytes().all(|b| b.is_ascii_digit() || b == b':') {
        return Err(invalid());
    }
    let number = |s: &str| s.parse::<i32>().map_err(|_| invalid());
    let (hours, minutes, seconds) = match digits.len() {
        1 | 2 if !digits.contains(':') => (number(digits)?, 0, 0),
        4 if !digits.contains(':') => (number(&digits[..2])?, number(&digits[2..])?, 0),
        5 if digits.as_bytes()[2] == b':' => (number(&digits[..2])?, number(&digits[3..])?, 0),
        6 if !digits.contains(':') => (
            number(&digits[..2])?,
            number(&digits[2..4])?,
            number(&digits[4..])?,
        ),
        8 if digits.as_bytes()[2] == b':' && digits.as_bytes()[5] == b':' => (
            number(&digits[..2])?,
            number(&digits[3..5])?,
            number(&digits[6..])?,
        ),
        _ => return Err(invalid()),
    };
    if hours > 18 || minutes > 59 || seconds > 59 {
        return Err(Error::illegal_argument(format!(
            "Zone offset not in valid range: {id}"
        )));
    }
    let total = sign * (hours * 3600 + minutes * 60 + seconds);
    if total.abs() > 18 * 3600 {
        return Err(Error::illegal_argument(
            "Zone offset not in valid range: -18:00 to +18:00",
        ));
    }
    FixedOffset::east_opt(total).ok_or_else(invalid)
}

/// Java's `ZoneOffset.getId()`: `Z`, `+01:00`, `-05:30`, `+01:00:30`.
fn offset_id(offset: FixedOffset) -> String {
    let total = offset.local_minus_utc();
    if total == 0 {
        return "Z".to_owned();
    }
    let sign = if total < 0 { '-' } else { '+' };
    let total = total.abs();
    let (hours, minutes, seconds) = (total / 3600, total / 60 % 60, total % 60);
    if seconds == 0 {
        format!("{sign}{hours:02}:{minutes:02}")
    } else {
        format!("{sign}{hours:02}:{minutes:02}:{seconds:02}")
    }
}

impl fmt::Display for ZoneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.id)
    }
}

impl fmt::Debug for ZoneId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ZoneId({})", self.id)
    }
}

impl FromStr for ZoneId {
    type Err = Error;

    fn from_str(id: &str) -> Result<Self, Error> {
        ZoneId::of(id)
    }
}

impl serde::Serialize for ZoneId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.id)
    }
}

impl<'de> serde::Deserialize<'de> for ZoneId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let id = String::deserialize(deserializer)?;
        ZoneId::of(&id).map_err(serde::de::Error::custom)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Logs;

    fn at(text: &str) -> Instant {
        DateTime::parse_from_rfc3339(text)
            .unwrap()
            .with_timezone(&Utc)
    }

    fn local(text: &str) -> NaiveDateTime {
        NaiveDateTime::parse_from_str(text, "%Y-%m-%dT%H:%M").unwrap()
    }

    #[test]
    fn ids_are_read_and_written_the_way_java_does() {
        for (given, written) in [
            ("Europe/Rome", "Europe/Rome"),
            ("UTC", "UTC"),
            ("GMT", "GMT"),
            ("UT", "UT"),
            ("Z", "Z"),
            ("+1", "+01:00"),
            ("+01", "+01:00"),
            ("+0100", "+01:00"),
            ("+01:00", "+01:00"),
            ("-05:30", "-05:30"),
            ("+01:00:30", "+01:00:30"),
            ("+010030", "+01:00:30"),
            ("+00:00", "Z"),
            ("UTC+1", "UTC+01:00"),
            ("UTC+00:00", "UTC"),
            ("GMT-05:30", "GMT-05:30"),
            ("UT+18", "UT+18:00"),
            ("EST", "EST"),
        ] {
            assert_eq!(ZoneId::of(given).unwrap().id(), written, "{given}");
        }
    }

    #[test]
    fn ids_java_refuses_are_refused() {
        for bad in [
            "",
            "X",
            "+",
            "+123",
            "+19",
            "+18:01",
            "+1:00",
            "+01:60",
            "UTC+",
            "UTC+x",
            "Nowhere/Nothing",
            "1Europe",
            "Europe/Rome!",
            "europe/rome",
        ] {
            assert!(ZoneId::of(bad).is_err(), "{bad:?} was accepted");
        }
        assert_eq!(
            ZoneId::of("Nowhere/Nothing").unwrap_err().to_string(),
            "Unknown time-zone ID: Nowhere/Nothing"
        );
    }

    #[test]
    fn zones_are_equal_when_their_ids_are() {
        assert_eq!(ZoneId::of("UTC").unwrap(), ZoneId::utc());
        assert_ne!(ZoneId::of("UTC").unwrap(), ZoneId::of("Z").unwrap());
        assert_eq!(ZoneId::of("+1").unwrap(), ZoneId::of("+01:00").unwrap());
    }

    #[test]
    fn a_time_the_clocks_skip_moves_later_by_the_gap() {
        // Rome springs forward at 02:00 on 2020-03-29: 02:30 does not exist.
        let rome = ZoneId::of("Europe/Rome").unwrap();
        assert_eq!(
            rome.resolve(local("2020-03-29T02:30")),
            at("2020-03-29T03:30:00+02:00")
        );
        assert_eq!(
            rome.resolve(local("2020-03-29T02:00")),
            at("2020-03-29T03:00:00+02:00")
        );
        assert_eq!(
            rome.resolve(local("2020-03-29T01:59")),
            at("2020-03-29T01:59:00+01:00")
        );
    }

    #[test]
    fn a_time_that_happens_twice_is_the_first_of_the_two() {
        // Rome falls back at 03:00 on 2020-10-25: 02:00 to 02:59 happen twice.
        let rome = ZoneId::of("Europe/Rome").unwrap();
        assert_eq!(
            rome.resolve(local("2020-10-25T02:30")),
            at("2020-10-25T02:30:00+02:00")
        );
        assert_eq!(
            rome.resolve(local("2020-10-25T03:00")),
            at("2020-10-25T03:00:00+01:00")
        );
    }

    #[test]
    fn local_dates_are_read_in_the_zone() {
        let new_york = ZoneId::of("America/New_York").unwrap();
        assert_eq!(
            new_york.local_date(at("2026-01-02T03:00:00Z")),
            NaiveDate::from_ymd_opt(2026, 1, 1).unwrap()
        );
        let plus_14 = ZoneId::of("+14:00").unwrap();
        assert_eq!(
            plus_14.local_date(at("2026-01-01T11:00:00Z")),
            NaiveDate::from_ymd_opt(2026, 1, 2).unwrap()
        );
    }

    #[test]
    fn the_system_default_is_a_zone() {
        assert!(!ZoneId::system_default().id().is_empty());
    }

    /// What the system says its zone is, for `system_default_from`.
    fn system_says(name: &'static str) -> impl FnOnce() -> Option<String> {
        move || Some(name.to_owned())
    }

    #[test]
    fn the_zone_tz_names_comes_first() {
        for (tz, zone) in [
            ("America/New_York", "America/New_York"),
            (":America/New_York", "America/New_York"),
            ("posix/America/New_York", "America/New_York"),
            (":posix/America/New_York", "America/New_York"),
            ("UTC", "UTC"),
            ("Etc/UTC", "Etc/UTC"),
            ("EST5EDT", "EST5EDT"),
        ] {
            let found = ZoneId::system_default_from(Some(tz), || panic!("the system was asked"));
            assert_eq!(found.id(), zone, "TZ={tz}");
        }
    }

    #[test]
    fn without_tz_the_system_s_zone_is_taken() {
        let unset = ZoneId::system_default_from(None, system_says("Europe/Rome"));
        assert_eq!(unset.id(), "Europe/Rome");
        let empty = ZoneId::system_default_from(Some(""), system_says("Europe/Rome"));
        assert_eq!(empty.id(), "Europe/Rome");
    }

    /// As in ekbatan-py. Java takes the C library's offset at that moment as a fixed zone (`GMT`,
    /// `GMT+01:00`), or, for its own three-letter ids, the zone it maps them to.
    #[test]
    fn a_tz_that_names_no_zone_is_passed_over_with_a_warning() {
        for tz in [
            "Nowhere/Nothing",
            ":",
            "america/new_york",
            "CET-1CEST,M3.5.0,M10.5.0/3",
            "UTC+1",
            "GMT+5",
            "+01:00",
            "PST",
            "/usr/share/zoneinfo/America/New_York",
        ] {
            let (logs, _guard) = Logs::capture();
            let found = ZoneId::system_default_from(Some(tz), system_says("Europe/Rome"));
            assert_eq!(found.id(), "Europe/Rome", "TZ={tz}");
            let warning = format!(
                " WARN db_scheduler::zone: TZ names no zone this crate knows, so the system's \
                 zone is used: {tz}\n"
            );
            assert!(logs.text().contains(&warning), "TZ={tz}: {}", logs.text());
        }
    }

    #[test]
    fn utc_when_nothing_names_a_zone() {
        assert_eq!(ZoneId::system_default_from(None, || None), ZoneId::utc());
        let unknown = ZoneId::system_default_from(None, system_says("Nowhere/Nothing"));
        assert_eq!(unknown, ZoneId::utc());
        let neither = ZoneId::system_default_from(Some("Nowhere/Nothing"), || None);
        assert_eq!(neither, ZoneId::utc());
    }

    const ZONE_CHILD: &str = "DB_SCHEDULER_ZONE_CHILD";

    /// Run as a child process by the test below, with `TZ` set: the machine's zone is the one
    /// it is told.
    #[test]
    fn zone_child() {
        let Ok(expected) = std::env::var(ZONE_CHILD) else {
            return;
        };
        assert_eq!(ZoneId::system_default().id(), expected);
    }

    /// The real lookup reads the real `TZ`: this test program runs again, for the test above
    /// only, with `TZ` set (a test can't safely change its own process's environment). Linux's
    /// system lookup never reads `TZ`, and macOS's doesn't take the `:`, so before `TZ` was read
    /// here this failed on both.
    #[cfg(unix)]
    #[test]
    fn tz_names_the_machine_s_zone() {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "zone::tests::zone_child", "--test-threads=1"])
            .env("TZ", ":Pacific/Chatham")
            .env(ZONE_CHILD, "Pacific/Chatham")
            .output()
            .unwrap();
        let stdout = String::from_utf8_lossy(&output.stdout);
        assert!(output.status.success(), "{stdout}");
        assert!(
            stdout.contains("1 passed"),
            "the child ran no test: {stdout}"
        );
    }
}
