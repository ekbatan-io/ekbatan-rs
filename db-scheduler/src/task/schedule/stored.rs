//! How the shipped schedules are kept in task data: Java's `ScheduleMixin` (Jackson) and the
//! `RuntimeTypeAdapterFactory` setup and adapters of `GsonSerializer`.
//!
//! A schedule is an object tagged with its kind, then its own fields, as Java's serializers write
//! it:
//!
//! - `{"type": "cron", "pattern": "0 0 8 * * ?", "zoneId": "UTC", "cronStyle": "SPRING53"}`
//! - `{"type": "fixedDelay", "duration": 3600000}` (milliseconds, as Gson writes it)
//! - `{"type": "daily", "times": ["08:00:00", "18:30:00"], "zone": "Europe/Rome"}`
//!
//! The concrete types read only their own kind. A `Box<dyn Schedule>` reads any of the three and
//! writes whichever it holds, so data can carry a schedule whose kind is not fixed (Java's
//! `PlainScheduleAndData` holds an abstract `Schedule` the same way). A disabled schedule, or a
//! schedule of your own, cannot be kept this way: writing one is an error that says so.

use std::time::Duration;

use chrono::NaiveTime;
use serde::de::{self, Deserializer};
use serde::ser::{self, SerializeStruct, Serializer};
use serde::{Deserialize, Serialize};

use super::{CronSchedule, CronStyle, Daily, FixedDelay, Schedule};
use crate::{ZoneId, java_fmt};

const TYPE: &str = "type";
const CRON: &str = "cron";
const FIXED_DELAY: &str = "fixedDelay";
const DAILY: &str = "daily";

impl Serialize for CronSchedule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let mut state = serializer.serialize_struct("CronSchedule", 4)?;
        state.serialize_field(TYPE, CRON)?;
        state.serialize_field("pattern", self.pattern())?;
        state.serialize_field("zoneId", self.zone())?;
        state.serialize_field("cronStyle", &self.cron_style())?;
        state.end()
    }
}

impl Serialize for FixedDelay {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let millis = whole_millis(self.duration()).ok_or_else(|| {
            ser::Error::custom(format!(
                "a fixed delay is kept in whole milliseconds, and {} is not",
                java_fmt::duration(self.duration())
            ))
        })?;
        let mut state = serializer.serialize_struct("FixedDelay", 2)?;
        state.serialize_field(TYPE, FIXED_DELAY)?;
        state.serialize_field("duration", &millis)?;
        state.end()
    }
}

/// The duration in milliseconds, when it is a whole number of them: Java's Gson keeps
/// `toMillis()`, dropping the rest, which would bring a different delay back.
fn whole_millis(duration: Duration) -> Option<u64> {
    if !duration.subsec_nanos().is_multiple_of(1_000_000) {
        return None;
    }
    u64::try_from(duration.as_millis()).ok()
}

impl Serialize for Daily {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let times: Vec<String> = self.times().iter().map(NaiveTime::to_string).collect();
        let mut state = serializer.serialize_struct("Daily", 3)?;
        state.serialize_field(TYPE, DAILY)?;
        state.serialize_field("times", &times)?;
        state.serialize_field("zone", self.zone())?;
        state.end()
    }
}

/// Writes the schedule held, if it is one of the three that can be kept in data.
impl Serialize for dyn Schedule {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        if let Some(cron) = self.downcast_ref::<CronSchedule>() {
            return cron.serialize(serializer);
        }
        if let Some(fixed_delay) = self.downcast_ref::<FixedDelay>() {
            return fixed_delay.serialize(serializer);
        }
        if let Some(daily) = self.downcast_ref::<Daily>() {
            return daily.serialize(serializer);
        }
        Err(ser::Error::custom(format!(
            "the schedule '{self}' cannot be kept in task data: only a cron, fixed delay or \
             daily schedule can"
        )))
    }
}

/// The stored forms.
#[derive(Deserialize)]
#[serde(tag = "type")]
enum Stored {
    #[serde(rename = "cron", rename_all = "camelCase")]
    Cron {
        pattern: String,
        zone_id: ZoneId,
        cron_style: CronStyle,
    },
    #[serde(rename = "fixedDelay")]
    FixedDelay { duration: u64 },
    #[serde(rename = "daily")]
    Daily { times: Vec<String>, zone: ZoneId },
}

/// A stored schedule, read and checked.
enum Read {
    Cron(CronSchedule),
    FixedDelay(FixedDelay),
    Daily(Daily),
}

impl Read {
    fn from_stored<E: de::Error>(stored: Stored) -> Result<Read, E> {
        match stored {
            Stored::Cron {
                pattern,
                zone_id,
                cron_style,
            } => CronSchedule::with_style(&pattern, zone_id, cron_style)
                .map(Read::Cron)
                .map_err(E::custom),
            Stored::FixedDelay { duration } => FixedDelay::of_millis(duration)
                .map(Read::FixedDelay)
                .map_err(E::custom),
            Stored::Daily { times, zone } => {
                let times = times
                    .iter()
                    .map(|time| parse_time(time))
                    .collect::<Result<Vec<_>, E>>()?;
                Daily::with_zone(zone, times)
                    .map(Read::Daily)
                    .map_err(E::custom)
            }
        }
    }

    fn kind(&self) -> &'static str {
        match self {
            Read::Cron(_) => CRON,
            Read::FixedDelay(_) => FIXED_DELAY,
            Read::Daily(_) => DAILY,
        }
    }
}

impl<'de> Deserialize<'de> for Read {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Read::from_stored(Stored::deserialize(deserializer)?)
    }
}

/// `HH:MM:SS` with a fraction if there is one, as written here, or `HH:MM`, as Java's schedule
/// strings write a time.
fn parse_time<E: de::Error>(time: &str) -> Result<NaiveTime, E> {
    time.parse::<NaiveTime>()
        .or_else(|_| NaiveTime::parse_from_str(time, "%H:%M"))
        .map_err(|_| E::custom(format!("'{time}' is not a time of day (HH:MM:SS)")))
}

fn wrong_kind<E: de::Error>(expected: &str, read: &Read) -> E {
    E::custom(format!(
        "expected a schedule of type \"{expected}\", found one of type \"{}\"",
        read.kind()
    ))
}

impl<'de> Deserialize<'de> for CronSchedule {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Read::deserialize(deserializer)? {
            Read::Cron(cron) => Ok(cron),
            other => Err(wrong_kind(CRON, &other)),
        }
    }
}

impl<'de> Deserialize<'de> for FixedDelay {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Read::deserialize(deserializer)? {
            Read::FixedDelay(fixed_delay) => Ok(fixed_delay),
            other => Err(wrong_kind(FIXED_DELAY, &other)),
        }
    }
}

impl<'de> Deserialize<'de> for Daily {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        match Read::deserialize(deserializer)? {
            Read::Daily(daily) => Ok(daily),
            other => Err(wrong_kind(DAILY, &other)),
        }
    }
}

/// Reads whichever of the three it finds.
impl<'de> Deserialize<'de> for Box<dyn Schedule> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Ok(match Read::deserialize(deserializer)? {
            Read::Cron(cron) => Box::new(cron),
            Read::FixedDelay(fixed_delay) => Box::new(fixed_delay),
            Read::Daily(daily) => Box::new(daily),
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};
    use serde_json::{Value, json};

    use super::*;
    use crate::Instant;
    use crate::serializer::{JsonSerializer, Serializer as _};
    use crate::task::schedule::{DisabledSchedule, Schedules};

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn rome() -> ZoneId {
        ZoneId::of("Europe/Rome").unwrap()
    }

    fn time(hour: u32, minute: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(hour, minute, 0).unwrap()
    }

    /// Through the crate's JSON serializer, as task data goes.
    fn round_trip<T: Serialize + serde::de::DeserializeOwned>(value: &T) -> T {
        let serializer: &dyn crate::serializer::Serializer = &JsonSerializer;
        let bytes = serializer.serialize_data(value).unwrap();
        serializer.deserialize_data(bytes.as_deref()).unwrap()
    }

    fn stored(value: &impl Serialize) -> Value {
        serde_json::to_value(value).unwrap()
    }

    #[test]
    fn a_cron_schedule_round_trips() {
        // Java's serialize_cron
        let cron = CronSchedule::with_zone("* * * * * *", ZoneId::utc()).unwrap();
        let read = round_trip(&cron);
        assert_eq!(read.pattern(), cron.pattern());
        assert_eq!(
            read.initial_execution_time(now()).unwrap(),
            cron.initial_execution_time(now()).unwrap()
        );
    }

    #[test]
    fn a_cron_schedule_keeps_its_style_and_zone() {
        // Java's serialize_cron_schedule_with_unix_cron_style_and_custom_object_mapper
        let unix = CronSchedule::with_style("* * * * *", rome(), CronStyle::Unix).unwrap();
        let read = round_trip(&unix);
        assert_eq!(read.cron_style(), CronStyle::Unix);
        assert_eq!(read.zone(), &rome());
        let done = crate::task::ExecutionComplete::simulated_success(now());
        assert!(read.next_execution_time(&done).is_ok());
        assert_eq!(
            read.initial_execution_time(now()).unwrap(),
            unix.initial_execution_time(now()).unwrap()
        );
    }

    #[test]
    fn a_daily_schedule_round_trips() {
        // Java's serialize_daily
        let daily = Schedules::daily([NaiveTime::MIN]).unwrap();
        let read = round_trip(&daily);
        assert_eq!(
            read.initial_execution_time(now()).unwrap(),
            daily.initial_execution_time(now()).unwrap()
        );
        assert_eq!(read, daily);
    }

    #[test]
    fn a_daily_schedule_with_several_times_keeps_them_all() {
        let daily = Daily::with_zone(rome(), [time(18, 30), time(8, 0), time(12, 15)]).unwrap();
        let read = round_trip(&daily);
        assert_eq!(read.times(), &[time(8, 0), time(12, 15), time(18, 30)]);
        assert_eq!(read.zone(), &rome());
    }

    #[test]
    fn a_fixed_delay_round_trips() {
        // Java's serialize_fixed_delay
        let hourly = FixedDelay::of_hours(1).unwrap();
        let read = round_trip(&hourly);
        assert_eq!(read, hourly);
        assert_eq!(
            read.initial_execution_time(now()).unwrap(),
            hourly.initial_execution_time(now()).unwrap()
        );
    }

    #[test]
    fn the_tagged_shapes_are_the_ones_java_writes() {
        let cron = CronSchedule::with_zone("0 0 8 * * ?", ZoneId::utc()).unwrap();
        assert_eq!(
            stored(&cron),
            json!({"type": "cron", "pattern": "0 0 8 * * ?", "zoneId": "UTC", "cronStyle": "SPRING53"})
        );
        assert_eq!(
            stored(&FixedDelay::of_seconds(90).unwrap()),
            json!({"type": "fixedDelay", "duration": 90_000})
        );
        let daily = Daily::with_zone(rome(), [time(8, 0), time(18, 30)]).unwrap();
        assert_eq!(
            stored(&daily),
            json!({"type": "daily", "times": ["08:00:00", "18:30:00"], "zone": "Europe/Rome"})
        );
    }

    #[test]
    fn a_fixed_delay_goes_as_milliseconds() {
        assert_eq!(
            stored(&FixedDelay::of_millis(1_500).unwrap())["duration"],
            json!(1_500)
        );
        let read: FixedDelay =
            serde_json::from_value(json!({"type": "fixedDelay", "duration": 250})).unwrap();
        assert_eq!(read.duration(), Duration::from_millis(250));
    }

    #[test]
    fn a_fixed_delay_that_is_not_whole_milliseconds_is_refused_rather_than_changed() {
        let odd = FixedDelay::of(Duration::from_micros(1_500)).unwrap();
        let refused = serde_json::to_value(odd).unwrap_err().to_string();
        assert_eq!(
            refused,
            "a fixed delay is kept in whole milliseconds, and PT0.0015S is not"
        );
    }

    #[test]
    fn a_boxed_schedule_writes_and_reads_any_of_the_three() {
        let schedules: Vec<Box<dyn Schedule>> = vec![
            Box::new(CronSchedule::with_zone("0 0 8 * * ?", ZoneId::utc()).unwrap()),
            Box::new(FixedDelay::of_seconds(10).unwrap()),
            Box::new(Daily::with_zone(rome(), [time(8, 0)]).unwrap()),
        ];
        for schedule in schedules {
            let read = round_trip(&schedule);
            assert_eq!(read.to_string(), schedule.to_string());
            assert_eq!(
                read.initial_execution_time(now()).unwrap(),
                schedule.initial_execution_time(now()).unwrap()
            );
        }
        let parsed = Schedules::parse_schedule("DAILY|12:00,13:45|Europe/Rome").unwrap();
        assert!(round_trip(&parsed).is::<Daily>());
    }

    #[test]
    fn a_schedule_that_cannot_be_kept_says_so() {
        let disabled: Box<dyn Schedule> = Box::new(DisabledSchedule);
        let refused = serde_json::to_value(&disabled).unwrap_err().to_string();
        assert_eq!(
            refused,
            "the schedule 'DisabledSchedule' cannot be kept in task data: only a cron, fixed \
             delay or daily schedule can"
        );
    }

    #[test]
    fn a_disabled_cron_pattern_is_kept() {
        // Java's way of pausing a schedule kept in data: the cron pattern "-"
        let disabled = CronSchedule::with_zone("-", ZoneId::utc()).unwrap();
        let read = round_trip(&disabled);
        assert!(read.is_disabled());
    }

    #[test]
    fn a_concrete_type_reads_only_its_own_kind() {
        let daily = json!({"type": "daily", "times": ["08:00:00"], "zone": "UTC"});
        let refused = serde_json::from_value::<CronSchedule>(daily)
            .unwrap_err()
            .to_string();
        assert_eq!(
            refused,
            "expected a schedule of type \"cron\", found one of type \"daily\""
        );
        let cron = json!({"type": "cron", "pattern": "* * * * * *", "zoneId": "UTC", "cronStyle": "SPRING53"});
        assert!(serde_json::from_value::<FixedDelay>(cron.clone()).is_err());
        assert!(serde_json::from_value::<Daily>(cron).is_err());
    }

    #[test]
    fn a_stored_schedule_without_its_tag_or_with_another_is_refused() {
        let untagged = json!({"pattern": "* * * * * *", "zoneId": "UTC", "cronStyle": "SPRING53"});
        let missing = serde_json::from_value::<Box<dyn Schedule>>(untagged).unwrap_err();
        assert_eq!(missing.to_string(), "missing field `type`");
        let unknown = serde_json::from_value::<Box<dyn Schedule>>(json!({"type": "weekly"}));
        assert!(
            unknown
                .unwrap_err()
                .to_string()
                .contains("unknown variant `weekly`")
        );
    }

    #[test]
    fn a_stored_schedule_that_does_not_hold_is_refused_when_read() {
        let refuse = |stored: Value| serde_json::from_value::<Box<dyn Schedule>>(stored).is_err();
        assert!(refuse(
            json!({"type": "cron", "pattern": "not cron", "zoneId": "UTC", "cronStyle": "SPRING53"})
        ));
        assert!(refuse(
            json!({"type": "cron", "pattern": "* * * * * *", "zoneId": "Mars/Olympus", "cronStyle": "SPRING53"})
        ));
        assert!(refuse(
            json!({"type": "cron", "pattern": "* * * * * *", "zoneId": "UTC", "cronStyle": "VIXIE"})
        ));
        assert!(refuse(
            json!({"type": "cron", "pattern": "* * * * * *", "zoneId": "UTC"})
        ));
        assert!(refuse(json!({"type": "fixedDelay", "duration": 0})));
        assert!(refuse(json!({"type": "fixedDelay", "duration": -5})));
        assert!(refuse(json!({"type": "daily", "times": [], "zone": "UTC"})));
        assert!(refuse(
            json!({"type": "daily", "times": ["25:00"], "zone": "UTC"})
        ));
        let bad_time = serde_json::from_value::<Daily>(
            json!({"type": "daily", "times": ["noon"], "zone": "UTC"}),
        );
        assert_eq!(
            bad_time.unwrap_err().to_string(),
            "'noon' is not a time of day (HH:MM:SS)"
        );
    }

    #[test]
    fn a_time_without_seconds_reads_as_schedule_strings_write_it() {
        let read: Daily =
            serde_json::from_value(json!({"type": "daily", "times": ["08:30"], "zone": "UTC"}))
                .unwrap();
        assert_eq!(read.times(), &[time(8, 30)]);
    }

    #[test]
    fn a_time_with_a_fraction_keeps_it() {
        let precise = NaiveTime::from_hms_milli_opt(8, 0, 1, 500).unwrap();
        let daily = Daily::with_zone(ZoneId::utc(), [precise]).unwrap();
        assert_eq!(stored(&daily)["times"], json!(["08:00:01.500"]));
        assert_eq!(round_trip(&daily).times(), &[precise]);
    }

    #[test]
    fn fields_it_does_not_know_are_ignored() {
        // as Java's Jackson setup, which does not fail on unknown properties
        let read: FixedDelay = serde_json::from_value(
            json!({"type": "fixedDelay", "duration": 1000, "note": "added later"}),
        )
        .unwrap();
        assert_eq!(read.duration(), Duration::from_secs(1));
    }

    #[test]
    fn bytes_on_disk_are_what_the_serializer_writes() {
        // keys sorted, compact
        let bytes = JsonSerializer
            .serialize(&stored(&FixedDelay::of_seconds(1).unwrap()))
            .unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            r#"{"duration":1000,"type":"fixedDelay"}"#
        );
    }
}
