//! Java's `PersistentCronSchedule`: a cron schedule kept in a task's data, so changing when a
//! task runs is an update of its row, not a deploy.

use std::fmt;

use serde::de::Error as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use super::{CronSchedule, Schedule};
use crate::task::helper::ScheduleAndData;
use crate::{Error, ZoneId};

/// A cron pattern, its zone and, if wanted, data: the data of a
/// [`RecurringTaskWithPersistentSchedule`](crate::task::helper::RecurringTaskWithPersistentSchedule).
/// The pattern is read when it is made (Java reads it each time the schedule is asked for), so
/// one Java would fail on later is refused here at once.
///
/// It is stored as Java's serializers write it: `{"cronPattern": ..., "zoneId": ..., "data": ...}`.
#[derive(Clone)]
pub struct PersistentCronSchedule<D = ()> {
    schedule: CronSchedule,
    data: Option<D>,
}

impl PersistentCronSchedule {
    /// In the machine's zone, without data: Java's `new PersistentCronSchedule(cronPattern)`.
    pub fn new(cron_pattern: &str) -> Result<Self, Error> {
        Self::with_zone(cron_pattern, ZoneId::system_default())
    }

    /// Without data.
    pub fn with_zone(cron_pattern: &str, zone: ZoneId) -> Result<Self, Error> {
        Ok(PersistentCronSchedule {
            schedule: CronSchedule::with_zone(cron_pattern, zone)?,
            data: None,
        })
    }
}

impl<D> PersistentCronSchedule<D> {
    /// In the machine's zone, with data.
    pub fn with_data(cron_pattern: &str, data: D) -> Result<Self, Error> {
        Self::with_zone_and_data(cron_pattern, ZoneId::system_default(), data)
    }

    pub fn with_zone_and_data(cron_pattern: &str, zone: ZoneId, data: D) -> Result<Self, Error> {
        Ok(PersistentCronSchedule {
            schedule: CronSchedule::with_zone(cron_pattern, zone)?,
            data: Some(data),
        })
    }

    pub fn cron_pattern(&self) -> &str {
        self.schedule.pattern()
    }

    pub fn zone(&self) -> &ZoneId {
        self.schedule.zone()
    }

    pub fn data(&self) -> Option<&D> {
        self.data.as_ref()
    }

    /// The schedule, as its concrete type.
    pub fn cron_schedule(&self) -> &CronSchedule {
        &self.schedule
    }
}

impl<D> ScheduleAndData for PersistentCronSchedule<D> {
    fn schedule(&self) -> &dyn Schedule {
        &self.schedule
    }
}

impl<D: PartialEq> PartialEq for PersistentCronSchedule<D> {
    fn eq(&self, other: &Self) -> bool {
        self.cron_pattern() == other.cron_pattern()
            && self.zone() == other.zone()
            && self.data == other.data
    }
}

impl<D> fmt::Display for PersistentCronSchedule<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PersistentCronSchedule pattern={}", self.cron_pattern())
    }
}

impl<D: fmt::Debug> fmt::Debug for PersistentCronSchedule<D> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PersistentCronSchedule")
            .field("cron_pattern", &self.cron_pattern())
            .field("zone", self.zone())
            .field("data", &self.data)
            .finish()
    }
}

/// The stored form: Java's field names.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Stored<D> {
    cron_pattern: String,
    zone_id: ZoneId,
    data: Option<D>,
}

impl<D: Serialize> Serialize for PersistentCronSchedule<D> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        #[derive(Serialize)]
        #[serde(rename_all = "camelCase")]
        struct Borrowed<'a, D> {
            cron_pattern: &'a str,
            zone_id: &'a ZoneId,
            data: &'a Option<D>,
        }
        Borrowed {
            cron_pattern: self.cron_pattern(),
            zone_id: self.zone(),
            data: &self.data,
        }
        .serialize(serializer)
    }
}

impl<'de, D: Deserialize<'de>> Deserialize<'de> for PersistentCronSchedule<D> {
    fn deserialize<De: Deserializer<'de>>(deserializer: De) -> Result<Self, De::Error> {
        let stored = Stored::<D>::deserialize(deserializer)?;
        let schedule = CronSchedule::with_zone(&stored.cron_pattern, stored.zone_id)
            .map_err(De::Error::custom)?;
        Ok(PersistentCronSchedule {
            schedule,
            data: stored.data,
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::Instant;

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    #[test]
    fn its_schedule_is_the_cron_pattern_in_its_zone() {
        let at_eight = PersistentCronSchedule::with_zone("0 0 8 * * ?", ZoneId::utc()).unwrap();
        assert_eq!(
            at_eight.schedule().initial_execution_time(now()).unwrap(),
            Utc.with_ymd_and_hms(2026, 1, 2, 8, 0, 0).unwrap()
        );
        let rome = ZoneId::of("Europe/Rome").unwrap();
        let in_rome = PersistentCronSchedule::with_zone("0 0 8 * * ?", rome.clone()).unwrap();
        assert_eq!(
            in_rome.schedule().initial_execution_time(now()).unwrap(),
            Utc.with_ymd_and_hms(2026, 1, 2, 7, 0, 0).unwrap()
        );
        assert_eq!(
            (in_rome.cron_pattern(), in_rome.zone()),
            ("0 0 8 * * ?", &rome)
        );
        assert_eq!(
            in_rome.cron_schedule(),
            &CronSchedule::with_zone("0 0 8 * * ?", rome.clone()).unwrap()
        );
    }

    #[test]
    fn an_instance_can_be_scheduled_by_it() {
        // it is a ScheduleAndData, so `scheduled_according_to_data` takes it, and the time comes
        // from the stored pattern
        use crate::task::SchedulableInstance;
        let at_noon = PersistentCronSchedule::with_zone("0 0 12 * * ?", ZoneId::utc()).unwrap();
        let schedulable = crate::task::TaskInstance::builder("t", "i")
            .data(at_noon)
            .scheduled_according_to_data();
        assert_eq!(
            schedulable
                .next_execution_time(Utc.with_ymd_and_hms(2026, 1, 1, 13, 0, 0).unwrap())
                .unwrap(),
            Utc.with_ymd_and_hms(2026, 1, 2, 12, 0, 0).unwrap()
        );
    }

    #[test]
    fn without_a_zone_it_takes_the_machine_s() {
        let schedule = PersistentCronSchedule::new("0 0 8 * * ?").unwrap();
        assert_eq!(schedule.zone(), &ZoneId::system_default());
        assert_eq!(schedule.data(), None);
    }

    #[test]
    fn it_carries_data() {
        let with_data =
            PersistentCronSchedule::with_zone_and_data("0 0 8 * * ?", ZoneId::utc(), "report")
                .unwrap();
        assert_eq!(with_data.data(), Some(&"report"));
        let machine_zone = PersistentCronSchedule::with_data("0 0 8 * * ?", 3).unwrap();
        assert_eq!(machine_zone.data(), Some(&3));
    }

    #[test]
    fn a_pattern_cron_cannot_read_is_refused_when_made() {
        assert!(PersistentCronSchedule::with_zone("not cron", ZoneId::utc()).is_err());
    }

    #[test]
    fn it_reads_as_java_writes_it() {
        let schedule = PersistentCronSchedule::with_zone("0 0 8 * * ?", ZoneId::utc()).unwrap();
        assert_eq!(
            schedule.to_string(),
            "PersistentCronSchedule pattern=0 0 8 * * ?"
        );
    }

    #[test]
    fn it_is_stored_with_java_s_field_names_and_read_back() {
        let schedule =
            PersistentCronSchedule::with_zone_and_data("0 0 8 * * ?", ZoneId::utc(), 7).unwrap();
        let json = serde_json::to_string(&schedule).unwrap();
        assert_eq!(
            json,
            r#"{"cronPattern":"0 0 8 * * ?","zoneId":"UTC","data":7}"#
        );
        let read: PersistentCronSchedule<i32> = serde_json::from_str(&json).unwrap();
        assert_eq!(read, schedule);
        let without: PersistentCronSchedule =
            serde_json::from_str(r#"{"cronPattern":"0 0 8 * * ?","zoneId":"UTC","data":null}"#)
                .unwrap();
        assert_eq!(without.data(), None);
    }

    #[test]
    fn a_stored_pattern_that_does_not_read_is_refused() {
        let refused = serde_json::from_str::<PersistentCronSchedule>(
            r#"{"cronPattern":"not cron","zoneId":"UTC","data":null}"#,
        );
        assert!(refused.is_err());
        let bad_zone = serde_json::from_str::<PersistentCronSchedule>(
            r#"{"cronPattern":"0 0 8 * * ?","zoneId":"Mars/Olympus","data":null}"#,
        );
        assert!(bad_zone.is_err());
    }

    #[test]
    fn equality_covers_the_pattern_zone_and_data() {
        let utc = |pattern: &str, data: i32| {
            PersistentCronSchedule::with_zone_and_data(pattern, ZoneId::utc(), data).unwrap()
        };
        assert_eq!(utc("0 0 8 * * ?", 1), utc("0 0 8 * * ?", 1));
        assert_ne!(utc("0 0 8 * * ?", 1), utc("0 0 9 * * ?", 1));
        assert_ne!(utc("0 0 8 * * ?", 1), utc("0 0 8 * * ?", 2));
        let rome = PersistentCronSchedule::with_zone_and_data(
            "0 0 8 * * ?",
            ZoneId::of("Europe/Rome").unwrap(),
            1,
        )
        .unwrap();
        assert_ne!(utc("0 0 8 * * ?", 1), rome);
    }
}
