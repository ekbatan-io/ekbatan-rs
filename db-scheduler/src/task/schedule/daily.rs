//! Java's `Daily`: at fixed times of day, in a zone.

use std::fmt;

use chrono::NaiveTime;

use super::Schedule;
use crate::task::ExecutionComplete;
use crate::{Error, Instant, ZoneId, java_fmt};

/// At fixed times every day, read in a zone: Java's `Daily`.
///
/// On the day the clocks go forward, a time they skip runs the gap's length later (02:30 runs at
/// 03:30); on the day they go back, a time that happens twice runs once, the first time. Both as
/// Java's `ZonedDateTime.of` resolves them.
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct Daily {
    times: Vec<NaiveTime>,
    zone: ZoneId,
}

impl Daily {
    /// At `times`, in the machine's zone: Java's `new Daily(LocalTime...)`.
    pub fn new(times: impl IntoIterator<Item = NaiveTime>) -> Result<Daily, Error> {
        Self::with_zone(ZoneId::system_default(), times)
    }

    /// At `times`, in `zone`: Java's `new Daily(ZoneId, LocalTime...)`. The times may come in
    /// any order.
    pub fn with_zone(
        zone: ZoneId,
        times: impl IntoIterator<Item = NaiveTime>,
    ) -> Result<Daily, Error> {
        let mut times: Vec<NaiveTime> = times.into_iter().collect();
        if times.is_empty() {
            return Err(Error::illegal_argument("times cannot be empty"));
        }
        times.sort();
        Ok(Daily { times, zone })
    }

    /// The times of day, earliest first.
    pub fn times(&self) -> &[NaiveTime] {
        &self.times
    }

    pub fn zone(&self) -> &ZoneId {
        &self.zone
    }
}

impl Schedule for Daily {
    /// The first of the times after the run ended, on the day it ended; else the first time on
    /// the next day.
    fn next_execution_time(
        &self,
        execution_complete: &ExecutionComplete,
    ) -> Result<Instant, Error> {
        let done = execution_complete.time_done();
        let done_date = self.zone.local_date(done);
        for time in &self.times {
            let candidate = self.zone.resolve(done_date.and_time(*time));
            if candidate > done {
                return Ok(candidate);
            }
        }
        let next_day = done_date
            .succ_opt()
            .ok_or_else(|| Error::illegal_state(format!("no day follows {done_date}")))?;
        Ok(self.zone.resolve(next_day.and_time(self.times[0])))
    }

    fn is_deterministic(&self) -> bool {
        true
    }
}

impl fmt::Display for Daily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Daily times={}, zone={}",
            java_fmt::list(self.times.iter().map(|t| java_fmt::local_time(*t))),
            self.zone
        )
    }
}

impl fmt::Debug for Daily {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::{NaiveDate, TimeDelta, Utc};

    use super::*;

    // Java's DailyTest, test for test.

    fn hour(h: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, 0, 0).unwrap()
    }

    fn rome() -> ZoneId {
        ZoneId::of("Europe/Rome").unwrap()
    }

    fn utc() -> ZoneId {
        ZoneId::of("UTC").unwrap()
    }

    fn date(y: i32, m: u32, d: u32) -> NaiveDate {
        NaiveDate::from_ymd_opt(y, m, d).unwrap()
    }

    fn instant(date: NaiveDate, time: NaiveTime, zone: &ZoneId) -> Instant {
        zone.resolve(date.and_time(time))
    }

    fn complete(done: Instant) -> ExecutionComplete {
        ExecutionComplete::simulated_success(done)
    }

    fn next(daily: &Daily, done: Instant) -> Instant {
        daily.next_execution_time(&complete(done)).unwrap()
    }

    #[test]
    fn should_not_allow_empty_times() {
        assert_eq!(
            Daily::new([]).unwrap_err().to_string(),
            "times cannot be empty"
        );
    }

    #[test]
    fn should_generate_next_date_correctly() {
        let zone = ZoneId::system_default();
        let today = zone.local_date(Utc::now());
        let tomorrow = today.succ_opt().unwrap();
        let at = |d, t| instant(d, t, &zone);
        let daily = |times: &[NaiveTime]| Daily::new(times.iter().copied()).unwrap();
        assert_eq!(
            next(&daily(&[hour(8)]), at(today, hour(0))),
            at(today, hour(8))
        );
        assert_eq!(
            next(&daily(&[hour(8)]), at(today, hour(8))),
            at(tomorrow, hour(8))
        );
        assert_eq!(
            next(&daily(&[hour(8), hour(12)]), at(today, hour(0))),
            at(today, hour(8))
        );
        assert_eq!(
            next(&daily(&[hour(8), hour(12)]), at(today, hour(8))),
            at(today, hour(12))
        );
        assert_eq!(
            next(&daily(&[hour(8), hour(12)]), at(today, hour(12))),
            at(tomorrow, hour(8))
        );
        // the order the times are given in does not matter
        assert_eq!(
            next(&daily(&[hour(12), hour(8)]), at(today, hour(0))),
            at(today, hour(8))
        );
    }

    #[test]
    fn should_generate_next_date_correctly_during_standard_time() {
        // Europe/Rome is UTC+1 during standard time
        let day = date(2020, 12, 12);
        let daily = Daily::with_zone(rome(), [hour(8)]).unwrap();
        assert_eq!(
            next(&daily, instant(day, hour(0), &utc())),
            instant(day, hour(7), &utc())
        );
        assert_eq!(
            next(&daily, instant(day, hour(7), &utc())),
            instant(day.succ_opt().unwrap(), hour(7), &utc())
        );
    }

    #[test]
    fn should_generate_next_date_correctly_during_daylight_saving_time() {
        // Europe/Rome is UTC+2 during daylight saving time
        let day = date(2020, 7, 12);
        let daily = Daily::with_zone(rome(), [hour(8)]).unwrap();
        assert_eq!(
            next(&daily, instant(day, hour(0), &utc())),
            instant(day, hour(6), &utc())
        );
        assert_eq!(
            next(&daily, instant(day, hour(6), &utc())),
            instant(day.succ_opt().unwrap(), hour(6), &utc())
        );
    }

    #[test]
    fn should_generate_next_date_correctly_on_the_day_before_time_changes_to_daylight_saving() {
        // Daylight saving time begins in Rome on 29 March 2020
        let day = date(2020, 3, 28);
        let daily = Daily::with_zone(rome(), [hour(8)]).unwrap();
        assert_eq!(
            next(&daily, instant(day, hour(0), &utc())),
            instant(day, hour(7), &utc())
        );
        assert_eq!(
            next(&daily, instant(day, hour(7), &utc())),
            instant(day.succ_opt().unwrap(), hour(6), &utc())
        );
    }

    #[test]
    fn should_generate_next_date_correctly_on_the_day_before_time_changes_to_standard() {
        // Standard time begins in Rome on 25 October 2020
        let day = date(2020, 10, 24);
        let daily = Daily::with_zone(rome(), [hour(8)]).unwrap();
        assert_eq!(
            next(&daily, instant(day, hour(0), &utc())),
            instant(day, hour(6), &utc())
        );
        assert_eq!(
            next(&daily, instant(day, hour(6), &utc())),
            instant(day.succ_opt().unwrap(), hour(7), &utc())
        );
    }

    #[test]
    fn should_generate_next_date_correctly_on_the_day_when_time_changes_to_daylight_saving() {
        // Daylight saving begins on 29 March 2020 at 2AM
        let day = date(2020, 3, 29);
        let at_two = Daily::with_zone(rome(), [hour(2)]).unwrap();
        let at_three = Daily::with_zone(rome(), [hour(3)]).unwrap();
        assert_eq!(
            next(&at_two, instant(day, hour(0), &utc())),
            instant(day, hour(1), &utc())
        );
        assert_eq!(
            next(&at_three, instant(day, hour(0), &utc())),
            instant(day, hour(1), &utc())
        );
    }

    #[test]
    fn should_generate_next_date_correctly_on_the_day_when_time_changes_to_standard() {
        // Standard time begins on 25 October 2020 at 3AM
        let day = date(2020, 10, 25);
        let at_two = Daily::with_zone(rome(), [hour(2)]).unwrap();
        let at_three = Daily::with_zone(rome(), [hour(3)]).unwrap();
        assert_eq!(
            next(&at_two, instant(day.pred_opt().unwrap(), hour(23), &utc())),
            instant(day, hour(0), &utc())
        );
        assert_eq!(
            next(&at_three, instant(day, hour(0), &utc())),
            instant(day, hour(2), &utc())
        );
    }

    #[test]
    fn a_time_that_happens_twice_runs_once() {
        // 02:00 happens twice in Rome on 2020-10-25: at 00:00 UTC and at 01:00 UTC.
        let day = date(2020, 10, 25);
        let at_two = Daily::with_zone(rome(), [hour(2)]).unwrap();
        // the first of the two (02:00 at UTC+2)
        let expected_today = instant(day, hour(0), &utc());
        assert_eq!(expected_today, instant(day, hour(2), &rome()));
        // then the next day, at the new offset (UTC+1)
        let expected_tomorrow = instant(day.succ_opt().unwrap(), hour(1), &utc());
        assert_eq!(
            expected_tomorrow,
            instant(day.succ_opt().unwrap(), hour(2), &rome())
        );
        assert_eq!(
            next(&at_two, instant(day.pred_opt().unwrap(), hour(0), &utc())),
            expected_today
        );
        assert_eq!(
            next(&at_two, instant(day, hour(0), &utc())),
            expected_tomorrow
        );
    }

    #[test]
    fn a_time_that_does_not_exist_runs_later_then_recovers() {
        // 02:00 never happens in Rome on 2020-03-29: after 01:59 at UTC+1 comes 03:00 at UTC+2.
        let day = date(2020, 3, 29);
        let at_two = Daily::with_zone(rome(), [hour(2)]).unwrap();
        // the gap's length later: 03:00 at UTC+2, 01:00 UTC
        let expected_today = instant(day, hour(1), &utc());
        assert_eq!(expected_today, instant(day, hour(2), &rome()));
        let expected_tomorrow = instant(day.succ_opt().unwrap(), hour(0), &utc());
        assert_eq!(
            expected_tomorrow,
            instant(day.succ_opt().unwrap(), hour(2), &rome())
        );
        assert_eq!(
            next(&at_two, instant(day.pred_opt().unwrap(), hour(2), &rome())),
            expected_today
        );
        assert_eq!(
            next(&at_two, instant(day, hour(2), &rome())),
            expected_tomorrow
        );
    }

    #[test]
    fn equal_when_the_times_and_the_zone_are() {
        // Java's EqualsVerifier test: the order the times came in does not count.
        let a = Daily::with_zone(utc(), [hour(8), hour(12)]).unwrap();
        let b = Daily::with_zone(utc(), [hour(12), hour(8)]).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, Daily::with_zone(rome(), [hour(8), hour(12)]).unwrap());
        assert_ne!(a, Daily::with_zone(utc(), [hour(8)]).unwrap());
        let set: HashSet<Daily> = [a.clone(), b].into();
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn it_reads_as_java_writes_it() {
        assert_eq!(
            Daily::with_zone(rome(), [hour(1), hour(2)])
                .unwrap()
                .to_string(),
            "Daily times=[01:00, 02:00], zone=Europe/Rome"
        );
    }

    #[test]
    fn it_is_deterministic() {
        assert!(Daily::new([hour(8)]).unwrap().is_deterministic());
    }

    #[test]
    fn times_with_seconds_and_fractions_are_kept() {
        let t = NaiveTime::from_hms_milli_opt(8, 0, 30, 250).unwrap();
        let daily = Daily::with_zone(utc(), [t]).unwrap();
        let day = date(2026, 5, 1);
        assert_eq!(
            next(&daily, instant(day, hour(8), &utc())),
            instant(day, hour(8), &utc()) + TimeDelta::milliseconds(30_250)
        );
        assert_eq!(daily.to_string(), "Daily times=[08:00:30.250], zone=UTC");
    }
}
