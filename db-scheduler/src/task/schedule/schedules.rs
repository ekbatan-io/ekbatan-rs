//! Java's `Schedules`: building schedules, and reading schedule strings.

use std::sync::LazyLock;
use std::time::Duration;

use chrono::NaiveTime;

use super::parser::{
    CompositeParser, Parser, daily_parser, disabled_schedule_parser, fixed_delay_parser,
};
use super::{CronSchedule, Daily, FixedDelay, Schedule};
use crate::{Error, ZoneId};

static SCHEDULE_PARSER: LazyLock<CompositeParser> = LazyLock::new(|| {
    CompositeParser::of(vec![
        Box::new(fixed_delay_parser()),
        Box::new(daily_parser()),
        Box::new(disabled_schedule_parser()),
    ])
    .expect("three parsers")
});

/// Builds schedules: Java's `Schedules`. Java's overloads that add a zone are the `_in_zone`
/// functions here.
pub struct Schedules;

impl Schedules {
    /// At `times` every day, in the machine's zone ([`ZoneId::system_default`]: the zone `TZ`
    /// names, or else the system's setting).
    pub fn daily(times: impl IntoIterator<Item = NaiveTime>) -> Result<Daily, Error> {
        Daily::new(times)
    }

    /// At `times` every day, in `zone`.
    pub fn daily_in_zone(
        zone: ZoneId,
        times: impl IntoIterator<Item = NaiveTime>,
    ) -> Result<Daily, Error> {
        Daily::with_zone(zone, times)
    }

    pub fn fixed_delay(delay: Duration) -> Result<FixedDelay, Error> {
        FixedDelay::of(delay)
    }

    /// A cron pattern, in the machine's zone ([`ZoneId::system_default`]), in the default style
    /// (`SPRING53`).
    pub fn cron(pattern: &str) -> Result<CronSchedule, Error> {
        CronSchedule::new(pattern)
    }

    /// A cron pattern, in `zone`, in the default style (`SPRING53`).
    pub fn cron_in_zone(pattern: &str, zone: ZoneId) -> Result<CronSchedule, Error> {
        CronSchedule::with_zone(pattern, zone)
    }

    /// Reads a schedule string: `FIXED_DELAY|120s`, `DAILY|12:00,13:45`,
    /// `DAILY|12:00,13:45|Europe/Rome`, or `-` (disabled). Java's `parseSchedule`.
    ///
    /// A string none of those is gets `Error::UnrecognizableSchedule`, naming the examples; one
    /// that is, with a wrong part (a zone that does not exist, a zero delay), gets the error
    /// about that part, as in Java.
    pub fn parse_schedule(schedule: &str) -> Result<Box<dyn Schedule>, Error> {
        SCHEDULE_PARSER.parse(schedule)?.ok_or_else(|| {
            Error::unrecognizable_schedule(schedule, Some(&SCHEDULE_PARSER.examples()))
        })
    }
}

#[cfg(test)]
mod tests {
    use chrono::{TimeDelta, Utc};

    use super::*;
    use crate::task::ExecutionComplete;
    use crate::task::schedule::DisabledSchedule;

    // Java's SchedulesTest, with ekbatan-py's additions.

    fn complete(done: crate::Instant) -> ExecutionComplete {
        ExecutionComplete::simulated_success(done)
    }

    fn noon_today(zone: &ZoneId) -> crate::Instant {
        let today = zone.local_date(Utc::now());
        zone.resolve(today.and_hms_opt(12, 0, 0).unwrap())
    }

    #[test]
    fn strings_that_are_no_schedule_are_refused_with_the_examples() {
        for text in [
            "",
            "LALA|123s",
            "DAILY|",
            "DAILY|1200",
            "DAILY|12:00;13:00",
            "DAILY|12:00,13:00,",
            "DAILY|UTC",
            "DAILY|UTC1200",
            "DAILY|UTC1200|",
            "DAILY||12:00,13:00",
            "DAILY|WRONG|12:00,13:00",
            "DAILY|UTC|UTC|12:00,13:00",
            "DAILY|UTC|UTC12:00,13:00",
            "FIXED_DELAY|10",
            "FIXED_DELAY|s",
            "FIXED_DELAY|",
            "NONSENSE",
        ] {
            let error = Schedules::parse_schedule(text).unwrap_err();
            assert!(
                matches!(error, Error::UnrecognizableSchedule(_)),
                "{text}: {error}"
            );
            assert_eq!(
                error.to_string(),
                format!(
                    "Unrecognized schedule: '{text}'. Parsable examples: [FIXED_DELAY|120s, \
                     DAILY|12:00, DAILY|12:00,13:45, DAILY|12:00,13:45|Europe/Rome, -]"
                )
            );
        }
    }

    #[test]
    fn schedules_are_recognised() {
        let daily = Schedules::parse_schedule("DAILY|12:00").unwrap();
        assert!(daily.is::<Daily>());

        let zone = ZoneId::system_default();
        let two_times = Schedules::parse_schedule("DAILY|12:00,13:00").unwrap();
        assert_eq!(
            two_times
                .next_execution_time(&complete(noon_today(&zone)))
                .unwrap(),
            noon_today(&zone) + TimeDelta::hours(1)
        );

        let rome = ZoneId::of("Europe/Rome").unwrap();
        assert!(
            Schedules::parse_schedule("DAILY|12:00|Europe/Rome")
                .unwrap()
                .is::<Daily>()
        );
        let in_rome = Schedules::parse_schedule("DAILY|10:00,14:00|Europe/Rome").unwrap();
        assert_eq!(
            in_rome
                .next_execution_time(&complete(noon_today(&rome)))
                .unwrap(),
            noon_today(&rome) + TimeDelta::hours(2)
        );

        let fixed = Schedules::parse_schedule("FIXED_DELAY|10s").unwrap();
        assert_eq!(
            fixed.downcast_ref::<FixedDelay>(),
            Some(&FixedDelay::of_seconds(10).unwrap())
        );
        assert_eq!(
            fixed
                .next_execution_time(&complete(noon_today(&zone)))
                .unwrap(),
            noon_today(&zone) + TimeDelta::seconds(10)
        );

        let disabled = Schedules::parse_schedule("-").unwrap();
        assert!(disabled.is::<DisabledSchedule>());
        assert!(disabled.is_disabled());
    }

    #[test]
    fn a_zone_that_does_not_exist_is_the_zone_error_not_unrecognizable() {
        // As Java: the string is a Daily schedule; its zone is what is wrong.
        let error = Schedules::parse_schedule("DAILY|12:00|Nowhere/Nothing").unwrap_err();
        assert_eq!(error.to_string(), "Unknown time-zone ID: Nowhere/Nothing");
    }

    #[test]
    fn the_builders_build_what_they_say() {
        let noon = NaiveTime::from_hms_opt(12, 0, 0).unwrap();
        assert_eq!(
            Schedules::daily([noon]).unwrap(),
            Daily::new([noon]).unwrap()
        );
        assert_eq!(
            Schedules::daily_in_zone(ZoneId::utc(), [noon]).unwrap(),
            Daily::with_zone(ZoneId::utc(), [noon]).unwrap()
        );
        assert_eq!(
            Schedules::fixed_delay(Duration::from_secs(5)).unwrap(),
            FixedDelay::of_seconds(5).unwrap()
        );
        assert!(Schedules::cron("-").unwrap().is_disabled());
        assert!(!Schedules::cron("0 * * * * ?").unwrap().is_disabled());
        assert_eq!(
            Schedules::cron_in_zone("0 0 12 * * ?", ZoneId::utc()).unwrap(),
            CronSchedule::with_zone("0 0 12 * * ?", ZoneId::utc()).unwrap()
        );
    }
}
