//! Schedule strings: Java's `Parser`, `RegexBasedParser`, `FixedDelayParser`, `DailyParser`,
//! `DisabledScheduleParser` and `CompositeParser`.

use std::sync::LazyLock;

use chrono::NaiveTime;
use regex::{Captures, Regex};

use super::{Daily, DisabledSchedule, FixedDelay, Schedule};
use crate::{Error, ZoneId};

/// Reads a schedule string: Java's `Parser`. `Ok(None)` when the string is not this parser's
/// kind; an error when it is, but something in it is wrong (a zone that does not exist).
pub(crate) trait Parser: Send + Sync {
    fn parse(&self, schedule: &str) -> Result<Option<Box<dyn Schedule>>, Error>;

    fn examples(&self) -> Vec<String>;
}

type Matched = fn(&Captures<'_>) -> Result<Box<dyn Schedule>, Error>;

/// A parser that recognises its strings by a regular expression: Java's `RegexBasedParser`.
pub(crate) struct RegexBasedParser {
    pattern: &'static LazyLock<Regex>,
    examples: &'static [&'static str],
    matched: Matched,
}

impl Parser for RegexBasedParser {
    fn parse(&self, schedule: &str) -> Result<Option<Box<dyn Schedule>>, Error> {
        match self.pattern.captures(schedule) {
            Some(found) => (self.matched)(&found).map(Some),
            None => Ok(None),
        }
    }

    fn examples(&self) -> Vec<String> {
        self.examples.iter().map(|e| (*e).to_owned()).collect()
    }
}

// The patterns are Java's, anchored for a whole-string match (Java's `matches()`), with `[0-9]`
// for Java's `\d`, which matches only ASCII digits where Rust's matches any digit.

static FIXED_DELAY_PATTERN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\AFIXED_DELAY\|([0-9]+)s\z").unwrap());

static DAILY_PATTERN_WITH_TIMEZONE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\ADAILY\|([0-9]{2}:[0-9]{2}(?:,[0-9]{2}:[0-9]{2})*)(?:\|(.+))?\z").unwrap()
});

static DISABLED_PATTERN: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A-\z").unwrap());

/// `FIXED_DELAY|120s`: Java's `FixedDelayParser`.
pub(crate) fn fixed_delay_parser() -> RegexBasedParser {
    RegexBasedParser {
        pattern: &FIXED_DELAY_PATTERN,
        examples: &["FIXED_DELAY|120s"],
        matched: |found| {
            let digits = &found[1];
            // Java: Integer.parseInt, then FixedDelay.ofSeconds(int).
            let seconds: i32 = digits
                .parse()
                .map_err(|_| Error::illegal_argument(format!("For input string: \"{digits}\"")))?;
            Ok(Box::new(FixedDelay::of_seconds(seconds as u64)?))
        },
    }
}

/// `DAILY|12:00`, `DAILY|12:00,13:45`, `DAILY|12:00,13:45|Europe/Rome`: Java's `DailyParser`.
/// Without a zone, the machine's zone, as in Java.
pub(crate) fn daily_parser() -> RegexBasedParser {
    RegexBasedParser {
        pattern: &DAILY_PATTERN_WITH_TIMEZONE,
        examples: &[
            "DAILY|12:00",
            "DAILY|12:00,13:45",
            "DAILY|12:00,13:45|Europe/Rome",
        ],
        matched: |found| {
            let times = found[1]
                .split(',')
                .map(|text| {
                    NaiveTime::parse_from_str(text, "%H:%M").map_err(|_| {
                        Error::illegal_argument(format!("Text '{text}' could not be parsed"))
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let zone = match found.get(2) {
                Some(zone) => ZoneId::of(zone.as_str())?,
                None => ZoneId::system_default(),
            };
            Ok(Box::new(Daily::with_zone(zone, times)?))
        },
    }
}

/// `-`: Java's `DisabledScheduleParser`.
pub(crate) fn disabled_schedule_parser() -> RegexBasedParser {
    RegexBasedParser {
        pattern: &DISABLED_PATTERN,
        examples: &["-"],
        matched: |_| Ok(Box::new(DisabledSchedule)),
    }
}

/// The first of several parsers that recognises the string: Java's `CompositeParser`. A parser
/// that fails stops the search, as in Java; the ones after a match are not asked.
pub(crate) struct CompositeParser {
    delegates: Vec<Box<dyn Parser>>,
}

impl CompositeParser {
    pub(crate) fn of(parsers: Vec<Box<dyn Parser>>) -> Result<CompositeParser, Error> {
        if parsers.is_empty() {
            return Err(Error::illegal_argument("Unable to create CompositeParser"));
        }
        Ok(CompositeParser { delegates: parsers })
    }
}

impl Parser for CompositeParser {
    fn parse(&self, schedule: &str) -> Result<Option<Box<dyn Schedule>>, Error> {
        for parser in &self.delegates {
            if let Some(found) = parser.parse(schedule)? {
                return Ok(Some(found));
            }
        }
        Ok(None)
    }

    fn examples(&self) -> Vec<String> {
        self.delegates.iter().flat_map(|p| p.examples()).collect()
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    // Java's DailyParserTest, FixedDelayParserTest and CompositeParserTest.

    fn hm(h: u32, m: u32) -> NaiveTime {
        NaiveTime::from_hms_opt(h, m, 0).unwrap()
    }

    fn rome() -> ZoneId {
        ZoneId::of("Europe/Rome").unwrap()
    }

    fn parsed<T: Schedule + Clone>(parser: &dyn Parser, text: &str) -> T {
        let found = parser
            .parse(text)
            .unwrap()
            .unwrap_or_else(|| panic!("{text} not parsed"));
        found
            .downcast_ref::<T>()
            .expect("another kind of schedule")
            .clone()
    }

    fn assert_not_present(parser: &dyn Parser, text: &str) {
        assert!(parser.parse(text).unwrap().is_none(), "{text} was parsed");
    }

    #[test]
    fn daily_returns_nothing_for_strings_that_are_not_its_kind() {
        let parser = daily_parser();
        for text in [
            "",
            "LALA|123s",
            "DAILY|",
            "DAILY|1200",
            "DAILY|12:00;13:00",
            "DAILY|12:00,13:00,",
            "DAILY|UTC|12:00,13:00",
            "DAILY|UTC",
            "DAILY|1200|UTC",
            "DAILY|12:00,13:00|",
            "DAILY|\u{0661}\u{0662}:00", // Arabic-Indic digits: Java's \d is ASCII only
            "DAILY|12:00\n",
        ] {
            assert_not_present(&parser, text);
        }
    }

    #[test]
    fn daily_fails_when_the_zone_cannot_be_read() {
        let error = daily_parser().parse("DAILY|12:00,13:00|WRONG").unwrap_err();
        assert_eq!(error.to_string(), "Unknown time-zone ID: WRONG");
    }

    #[test]
    fn daily_fails_on_a_time_that_does_not_exist() {
        assert!(daily_parser().parse("DAILY|24:00").is_err());
        assert!(daily_parser().parse("DAILY|12:60").is_err());
    }

    #[test]
    fn daily_without_a_zone() {
        let parser = daily_parser();
        let zone = ZoneId::system_default();
        let daily =
            |times: &[NaiveTime]| Daily::with_zone(zone.clone(), times.iter().copied()).unwrap();
        assert_eq!(parsed::<Daily>(&parser, "DAILY|09:30"), daily(&[hm(9, 30)]));
        assert_eq!(
            parsed::<Daily>(&parser, "DAILY|09:30,16:30"),
            daily(&[hm(9, 30), hm(16, 30)])
        );
        assert_eq!(
            parsed::<Daily>(&parser, "DAILY|09:30,16:30,18:30"),
            daily(&[hm(9, 30), hm(16, 30), hm(18, 30)])
        );
        assert_eq!(
            parsed::<Daily>(&parser, "DAILY|09:30,16:30,18:30,20:30"),
            daily(&[hm(9, 30), hm(16, 30), hm(18, 30), hm(20, 30)])
        );
    }

    #[test]
    fn daily_with_a_zone() {
        let parser = daily_parser();
        let daily = |times: &[NaiveTime]| Daily::with_zone(rome(), times.iter().copied()).unwrap();
        assert_eq!(
            parsed::<Daily>(&parser, "DAILY|09:30|Europe/Rome"),
            daily(&[hm(9, 30)])
        );
        assert_eq!(
            parsed::<Daily>(&parser, "DAILY|09:30,16:30|Europe/Rome"),
            daily(&[hm(9, 30), hm(16, 30)])
        );
        assert_eq!(
            parsed::<Daily>(&parser, "DAILY|09:30,16:30,18:30,20:30|Europe/Rome"),
            daily(&[hm(9, 30), hm(16, 30), hm(18, 30), hm(20, 30)])
        );
    }

    #[test]
    fn fixed_delay_returns_nothing_for_strings_that_are_not_its_kind() {
        let parser = fixed_delay_parser();
        for text in [
            "",
            "LALA|123s",
            "FIXED_DELAY|",
            "FIXED_DELAY|123",
            "FIXED_DELAY|s",
        ] {
            assert_not_present(&parser, text);
        }
    }

    #[test]
    fn fixed_delay_recognises_its_strings() {
        assert_eq!(
            parsed::<FixedDelay>(&fixed_delay_parser(), "FIXED_DELAY|10s"),
            FixedDelay::of_seconds(10).unwrap()
        );
    }

    #[test]
    fn fixed_delay_refuses_zero_and_numbers_java_cannot_hold() {
        let parser = fixed_delay_parser();
        assert_eq!(
            parser.parse("FIXED_DELAY|0s").unwrap_err().to_string(),
            "argument must be greater than 0"
        );
        assert!(parser.parse("FIXED_DELAY|99999999999s").is_err());
    }

    #[test]
    fn every_example_is_parsable() {
        for parser in [
            fixed_delay_parser(),
            daily_parser(),
            disabled_schedule_parser(),
        ] {
            for example in parser.examples() {
                assert!(parser.parse(&example).unwrap().is_some(), "{example}");
            }
        }
    }

    struct FakeParser {
        result: Result<Option<Daily>, ()>,
        example: &'static str,
        asked: Arc<AtomicUsize>,
    }

    impl FakeParser {
        fn matching(at: u32) -> Box<dyn Parser> {
            Self::boxed(Ok(Some(
                Daily::with_zone(ZoneId::utc(), [hm(at, 0)]).unwrap(),
            )))
        }

        fn non_matching() -> Box<dyn Parser> {
            Self::boxed(Ok(None))
        }

        fn throwing() -> Box<dyn Parser> {
            Self::boxed(Err(()))
        }

        fn boxed(result: Result<Option<Daily>, ()>) -> Box<dyn Parser> {
            Box::new(FakeParser {
                result,
                example: "TEST",
                asked: Arc::default(),
            })
        }
    }

    impl Parser for FakeParser {
        fn parse(&self, _: &str) -> Result<Option<Box<dyn Schedule>>, Error> {
            self.asked.fetch_add(1, Ordering::SeqCst);
            match &self.result {
                Ok(found) => Ok(found.clone().map(|d| Box::new(d) as Box<dyn Schedule>)),
                Err(()) => Err(Error::illegal_argument("Error!")),
            }
        }

        fn examples(&self) -> Vec<String> {
            vec![self.example.to_owned()]
        }
    }

    fn first_match(parsers: Vec<Box<dyn Parser>>) -> u32 {
        let composite = CompositeParser::of(parsers).unwrap();
        let found = composite.parse("ANY STRING").unwrap().unwrap();
        let daily = found.downcast_ref::<Daily>().unwrap();
        chrono::Timelike::hour(&daily.times()[0])
    }

    #[test]
    fn the_schedule_comes_from_the_first_parser_that_matches() {
        use FakeParser as P;
        assert_eq!(
            first_match(vec![P::matching(0), P::matching(12), P::non_matching()]),
            0
        );
        assert_eq!(
            first_match(vec![P::matching(0), P::non_matching(), P::matching(12)]),
            0
        );
        assert_eq!(
            first_match(vec![P::matching(0), P::throwing(), P::matching(12)]),
            0
        );
        assert_eq!(
            first_match(vec![P::non_matching(), P::matching(0), P::matching(12)]),
            0
        );
        assert_eq!(
            first_match(vec![P::non_matching(), P::matching(0), P::throwing()]),
            0
        );
        assert_eq!(
            first_match(vec![P::matching(12), P::matching(0), P::non_matching()]),
            12
        );
        assert_eq!(
            first_match(vec![P::non_matching(), P::matching(12), P::matching(0)]),
            12
        );
        assert_eq!(
            first_match(vec![P::matching(12), P::non_matching(), P::throwing()]),
            12
        );
    }

    #[test]
    fn nothing_when_no_parser_matches() {
        let composite =
            CompositeParser::of(vec![FakeParser::non_matching(), FakeParser::non_matching()])
                .unwrap();
        assert!(composite.parse("ANY STRING").unwrap().is_none());
    }

    #[test]
    fn a_failing_parser_before_any_match_fails_the_parse() {
        let composite = CompositeParser::of(vec![
            FakeParser::non_matching(),
            FakeParser::throwing(),
            FakeParser::matching(0),
        ])
        .unwrap();
        assert_eq!(
            composite.parse("ANY STRING").unwrap_err().to_string(),
            "Error!"
        );
    }

    #[test]
    fn a_composite_needs_at_least_one_parser() {
        let error = CompositeParser::of(vec![]).err().unwrap();
        assert!(
            error
                .to_string()
                .contains("Unable to create CompositeParser")
        );
    }

    #[test]
    fn the_examples_come_from_the_delegates() {
        let composite = CompositeParser::of(vec![
            Box::new(FakeParser {
                result: Ok(None),
                example: "PARSABLE 1",
                asked: Arc::default(),
            }),
            Box::new(FakeParser {
                result: Ok(None),
                example: "PARSABLE 2",
                asked: Arc::default(),
            }),
        ])
        .unwrap();
        assert_eq!(composite.examples(), ["PARSABLE 1", "PARSABLE 2"]);
        let real = CompositeParser::of(vec![
            Box::new(daily_parser()),
            Box::new(fixed_delay_parser()),
        ])
        .unwrap();
        for example in real.examples() {
            assert!(real.parse(&example).unwrap().is_some(), "{example}");
        }
    }

    #[test]
    fn parsers_after_a_match_are_not_asked() {
        let asked = Arc::new(AtomicUsize::new(0));
        let after = Box::new(FakeParser {
            result: Ok(None),
            example: "TEST",
            asked: asked.clone(),
        });
        let composite = CompositeParser::of(vec![FakeParser::matching(0), after]).unwrap();
        composite.parse("ANY STRING").unwrap();
        assert_eq!(asked.load(Ordering::SeqCst), 0);
    }
}
