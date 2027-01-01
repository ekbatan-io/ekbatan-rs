//! Java's `JobsConfig`: the `ekbatan.jobs` section.

use std::time::Duration;

use serde_json::Value;

use crate::persistence::eventlog::is_schema_name;
use crate::{Error, canonical_key};

/// `ekbatan.jobs`: Java's `JobsConfig`. Durations are ISO-8601 text, as Java's
/// `Duration.parse` reads them (`PT10S`, `PT0.5S`, `PT1M`), exactly (`parse_iso_duration`); unset
/// ones keep the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobsConfig {
    pub polling_interval: Option<Duration>,
    pub heartbeat_interval: Option<Duration>,
    pub shutdown_max_wait: Option<Duration>,
    /// The schema the jobs table (`scheduled_tasks`) lives in, a database of its own on MySQL and
    /// MariaDB: `jobs.schema` in a config file. Left out, the table is named without one and
    /// lives where the jobs pool's connection points (PostgreSQL's `search_path`, normally
    /// `public`; the database in the URL on MySQL and MariaDB). Set it when several services share
    /// one database, so each one's jobs keep to a table of their own. 1 to 63 lowercase letters,
    /// digits or `_`, not starting with a digit. No effect on SQLite, where the table is in the
    /// app's file.
    pub schema: Option<String>,
}

impl JobsConfig {
    /// Reads the section as `EkbatanConfig::jobs` holds it. Keys are camelCase or kebab-case; a
    /// key set to null counts as unset, as in Java.
    pub fn from_value(value: &Value) -> Result<JobsConfig, Error> {
        let map = value
            .as_object()
            .ok_or_else(|| Error::Config("ekbatan.jobs must be a map".to_owned()))?;
        let mut config = JobsConfig::default();
        // One key in two spellings is refused, as everywhere in the file.
        let mut seen: Vec<(String, &str)> = Vec::new();
        for (key, value) in map {
            let name = canonical_key(key);
            if let Some((_, other)) = seen.iter().find(|(seen, _)| *seen == name) {
                return Err(Error::Config(format!(
                    "ekbatan.jobs: '{other}' and '{key}' are one key, written twice; keep one"
                )));
            }
            seen.push((name.clone(), key));
            if name == "schema" {
                config.schema = schema_from_value(value)?;
                continue;
            }
            let (slot, property, positive) = match name.as_str() {
                "pollingInterval" => (
                    &mut config.polling_interval,
                    "ekbatan.jobs.polling_interval",
                    true,
                ),
                "heartbeatInterval" => (
                    &mut config.heartbeat_interval,
                    "ekbatan.jobs.heartbeat_interval",
                    true,
                ),
                "shutdownMaxWait" => (
                    &mut config.shutdown_max_wait,
                    "ekbatan.jobs.shutdown_max_wait",
                    false,
                ),
                _ => {
                    return Err(Error::Config(format!(
                        "ekbatan.jobs.{key} means nothing here; known keys: polling_interval, \
                         heartbeat_interval, shutdown_max_wait, schema"
                    )));
                }
            };
            if value.is_null() {
                continue;
            }
            let Some(text) = value.as_str() else {
                return Err(Error::Config(format!(
                    "{property} must be an ISO-8601 duration such as PT10S (a bare number is \
                     refused: is it seconds or millis?), but was {value}"
                )));
            };
            let nanos = iso_nanos(text).ok_or_else(|| {
                Error::Config(format!(
                    "{property} must be an ISO-8601 duration such as PT10S or PT0.5S, but was \
                     '{text}'"
                ))
            })?;
            if positive && nanos <= 0 {
                return Err(Error::Config(format!(
                    "{property} must be positive, but was {text}. A zero or negative interval \
                     makes db-scheduler skip its wait entirely and poll in a tight loop."
                )));
            }
            if nanos < 0 {
                return Err(Error::Config(format!(
                    "{property} cannot be negative, but was {text}."
                )));
            }
            *slot = non_negative(nanos);
        }
        Ok(config)
    }
}

/// The name rule of `schema`, the same as the event tables' `eventlog_schema` and the same in Java
/// and Python: 1 to 63 lowercase letters, digits or `_`, not starting with a digit (63 is
/// PostgreSQL's limit; MySQL's is 64).
pub(crate) fn check_jobs_schema(name: &str) -> Result<(), Error> {
    if is_schema_name(name) {
        Ok(())
    } else {
        Err(Error::Config(format!(
            "schema must be {SCHEMA_RULE}; got '{name}'"
        )))
    }
}

const SCHEMA_RULE: &str =
    "1 to 63 lowercase letters, digits or underscores, not starting with a digit";

/// `ekbatan.jobs.schema` as a config file gives it: text keeping the name rule, or null for unset.
fn schema_from_value(value: &Value) -> Result<Option<String>, Error> {
    match value {
        Value::Null => Ok(None),
        Value::String(name) if is_schema_name(name) => Ok(Some(name.clone())),
        Value::String(name) => Err(Error::Config(format!(
            "ekbatan.jobs.schema must be {SCHEMA_RULE}; got '{name}'"
        ))),
        other => Err(Error::Config(format!(
            "ekbatan.jobs.schema must be {SCHEMA_RULE}; got {other}"
        ))),
    }
}

/// An ISO-8601 duration, as every Ekbatan duration setting is written (`PT30S`, `PT10M`, `P7D`,
/// `PT0.5S`), read exactly as Java's `Duration.parse` reads it, the space around it stripped. A
/// negative duration is `None`: a `Duration` cannot be negative.
pub fn parse_iso_duration(text: &str) -> Option<Duration> {
    iso_nanos(text).and_then(non_negative)
}

/// `duration` as Java's `Duration.toString()` writes it: `PT24H`, `PT1.5S`, `PT0S`. Log lines
/// name durations this way, as Java's do and as the settings are written.
pub(crate) fn java_duration(duration: Duration) -> String {
    java_duration_text(i128::from(duration.as_secs()), duration.subsec_nanos())
}

/// Java's `Duration.toString()`, ported to the letter, for `seconds` rounded down and `nanos`
/// `0..1_000_000_000`, as a `Duration` holds them: `PT0S`, `PT1.5S`, `PT26H3M4.000005S`, and for a
/// negative one each part with the sign, `PT-0.5S`, `PT-1H-0.5S`. No days: hours, minutes and
/// seconds, the fraction with no trailing zeros.
pub(crate) fn java_duration_text(seconds: i128, nanos: u32) -> String {
    if seconds == 0 && nanos == 0 {
        return "PT0S".to_owned();
    }
    // A negative value with a fraction counts its whole seconds toward zero, and writes the
    // fraction that is left: -0.5 s is seconds -1 and 500,000,000 ns, `PT-0.5S`.
    let negative_fraction = seconds < 0 && nanos > 0;
    let whole = if negative_fraction {
        seconds + 1
    } else {
        seconds
    };
    let (hours, minutes, secs) = (whole / 3600, whole % 3600 / 60, whole % 60);
    let mut out = String::from("PT");
    if hours != 0 {
        out.push_str(&format!("{hours}H"));
    }
    if minutes != 0 {
        out.push_str(&format!("{minutes}M"));
    }
    if secs == 0 && nanos == 0 && out.len() > 2 {
        return out;
    }
    if negative_fraction && secs == 0 {
        out.push_str("-0");
    } else {
        out.push_str(&secs.to_string());
    }
    if nanos > 0 {
        let fraction = if seconds < 0 {
            2_000_000_000 - nanos
        } else {
            1_000_000_000 + nanos
        };
        out.push('.');
        out.push_str(fraction.to_string()[1..].trim_end_matches('0'));
    }
    out.push('S');
    out
}

/// An ISO-8601 duration setting in nanoseconds, negative ones too (`PT-1S`, `-PT1S`): Java's
/// `Duration.parse`, after the space around the text is stripped (a value filled in from an
/// environment variable can carry some).
pub(crate) fn iso_nanos(text: &str) -> Option<i128> {
    java_duration_parse(text.trim())
}

/// `nanos` as a `Duration`, which holds every non-negative one `iso_nanos` gives; `None` when
/// negative.
pub(crate) fn non_negative(nanos: i128) -> Option<Duration> {
    (nanos >= 0).then(|| {
        Duration::new(
            (nanos / NANOS_PER_SECOND) as u64,
            (nanos % NANOS_PER_SECOND) as u32,
        )
    })
}

const NANOS_PER_SECOND: i128 = 1_000_000_000;

/// What a Java `Duration` holds, in nanoseconds: `Long.MIN_VALUE` seconds to `Long.MAX_VALUE`
/// seconds and 999,999,999 nanoseconds.
pub(crate) const JAVA_DURATION_NANOS: std::ops::RangeInclusive<i128> = (i64::MIN as i128
    * NANOS_PER_SECOND)
    ..=(i64::MAX as i128 * NANOS_PER_SECOND + NANOS_PER_SECOND - 1);

/// Java's `Duration.parse`, ported to the letter: `[-+]P[nD][T[nH][nM][n[.f]S]]` in any letter
/// case, each `n` a whole number with an optional sign, and the seconds alone taking a fraction of
/// up to nine digits after `.` or `,`. Days, hours and minutes take no fraction, and there are no
/// weeks, months or years. Each number, each product and each sum must fit Java's `long`, and the
/// total a Java `Duration`, as Java checks them. The result is in nanoseconds; `None` for anything
/// Java refuses. Whole numbers only, never floating point: `PT0.1S` is 100,000,000 ns exactly.
pub(crate) fn java_duration_parse(text: &str) -> Option<i128> {
    let mut text = Cursor { text, at: 0 };
    let negate = text.sign() == Some('-');
    if !text.letter('P') {
        return None;
    }
    let days = if text.done() || text.is_letter('T') {
        None
    } else {
        let days = text.number()?;
        if !text.letter('D') {
            return None;
        }
        Some(days)
    };
    let (mut hours, mut minutes, mut seconds, mut fraction) = (None, None, None, None);
    // Java refuses a `T` with no time after it only when it is a capital: its check compares with
    // 'T' alone, so `P9Dt` is 9 days there (found by the twin run, ISO-DURATIONS-LEDGER.md T1).
    let capital_t = text.peek() == Some(b'T');
    if text.letter('T') {
        // Hours, minutes and seconds, each at most once, in that order.
        let mut next = 0;
        while !text.done() {
            let number = text.number()?;
            if next < 1 && text.letter('H') {
                (hours, next) = (Some(number), 1);
            } else if next < 2 && text.letter('M') {
                (minutes, next) = (Some(number), 2);
            } else if next < 3 {
                if text.decimal_point() {
                    fraction = Some(text.digits(9));
                }
                if !text.letter('S') {
                    return None;
                }
                (seconds, next) = (Some(number), 3);
            } else {
                return None;
            }
        }
        if next == 0 && capital_t {
            return None;
        }
    }
    if !text.done() || (days.is_none() && hours.is_none() && minutes.is_none() && seconds.is_none())
    {
        return None;
    }
    let whole = |number: Option<&str>, unit: i64| match number {
        Some(number) => number.parse::<i64>().ok()?.checked_mul(unit),
        None => Some(0),
    };
    let (days, hours, minutes, whole_seconds) = (
        whole(days, 86_400)?,
        whole(hours, 3_600)?,
        whole(minutes, 60)?,
        whole(seconds, 1)?,
    );
    let nanos = match fraction {
        Some(digits) if !digits.is_empty() => {
            let nanos = digits.parse::<i64>().ok()? * 10i64.pow(9 - digits.len() as u32);
            // `PT-1.5S` is minus 1.5 seconds: the fraction takes the seconds' sign.
            if seconds.is_some_and(|s| s.starts_with('-')) {
                -nanos
            } else {
                nanos
            }
        }
        _ => 0,
    };
    let seconds = days.checked_add(hours.checked_add(minutes.checked_add(whole_seconds)?)?)?;
    let total = i128::from(seconds) * NANOS_PER_SECOND + i128::from(nanos);
    if !JAVA_DURATION_NANOS.contains(&total) {
        return None;
    }
    // Java checks the total again once the sign is applied: `-PT-9223372036854775808S` is more
    // than a `Duration` holds.
    let total = if negate { -total } else { total };
    JAVA_DURATION_NANOS.contains(&total).then_some(total)
}

/// The text `java_duration_parse` reads, and how far it has read.
struct Cursor<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Cursor<'a> {
    fn done(&self) -> bool {
        self.at == self.text.len()
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// A `+` or `-`, taken when it is next.
    fn sign(&mut self) -> Option<char> {
        let sign = self.peek().filter(|b| matches!(b, b'+' | b'-'))? as char;
        self.at += 1;
        Some(sign)
    }

    /// Whether `letter`, in either case, is next.
    fn is_letter(&self, letter: char) -> bool {
        self.peek()
            .is_some_and(|b| b.eq_ignore_ascii_case(&(letter as u8)))
    }

    /// `letter`, in either case, taken when it is next.
    fn letter(&mut self, letter: char) -> bool {
        let next = self.is_letter(letter);
        self.at += usize::from(next);
        next
    }

    /// `.` or `,`, taken when it is next.
    fn decimal_point(&mut self) -> bool {
        let next = matches!(self.peek(), Some(b'.' | b','));
        self.at += usize::from(next);
        next
    }

    /// Up to `most` digits, maybe none.
    fn digits(&mut self, most: usize) -> &'a str {
        let start = self.at;
        while self.at - start < most && self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.at += 1;
        }
        &self.text[start..self.at]
    }

    /// A whole number with an optional sign, `[-+]?[0-9]+`, as written.
    fn number(&mut self) -> Option<&'a str> {
        let start = self.at;
        self.sign();
        if self.digits(usize::MAX).is_empty() {
            return None;
        }
        Some(&self.text[start..self.at])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(section: Value) -> Result<JobsConfig, String> {
        JobsConfig::from_value(&section).map_err(|e| e.to_string())
    }

    #[test]
    fn durations_written_as_java_writes_them() {
        for (duration, written) in [
            (Duration::ZERO, "PT0S"),
            (Duration::from_millis(1_500), "PT1.5S"),
            (Duration::from_secs(30), "PT30S"),
            (Duration::from_secs(360), "PT6M"),
            (Duration::from_secs(24 * 3600), "PT24H"),
            (Duration::from_secs(7 * 24 * 3600), "PT168H"),
            (Duration::from_secs(3661), "PT1H1M1S"),
            (Duration::from_nanos(1), "PT0.000000001S"),
        ] {
            assert_eq!(java_duration(duration), written);
            assert_eq!(parse_iso_duration(written), Some(duration), "{written}");
        }
    }

    #[test]
    fn iso_durations_as_java_reads_them() {
        assert_eq!(parse_iso_duration("PT10S"), Some(Duration::from_secs(10)));
        assert_eq!(
            parse_iso_duration("PT0.5S"),
            Some(Duration::from_millis(500))
        );
        assert_eq!(parse_iso_duration("PT1M30S"), Some(Duration::from_secs(90)));
        assert_eq!(
            parse_iso_duration("P1DT1H"),
            Some(Duration::from_secs(90_000))
        );
        for bad in ["10s", "10", "PT", "P", "PTS", "PT10X", "PT-1S"] {
            assert_eq!(parse_iso_duration(bad), None, "{bad}");
        }
    }

    #[test]
    fn the_section_reads_with_kebab_keys_and_refuses_bare_numbers() {
        let config = read(json!({"polling-interval": "PT1S", "shutdownMaxWait": "PT0S"})).unwrap();
        assert_eq!(config.polling_interval, Some(Duration::from_secs(1)));
        assert_eq!(config.shutdown_max_wait, Some(Duration::ZERO));
        assert!(read(json!({"pollingInterval": 10})).is_err());
        assert!(read(json!({"pollingInterval": "PT0S"})).is_err());
        assert!(read(json!({"threads": "PT1S"})).is_err());
    }

    // Java's JobsConfigDurationValidationTest

    #[test]
    fn a_non_positive_polling_interval_is_rejected() {
        for value in ["PT0S", "PT-1S", "PT-10M"] {
            let error = read(json!({"pollingInterval": value})).unwrap_err();
            assert!(error.contains("ekbatan.jobs.polling_interval"), "{error}");
            assert!(error.contains("tight loop"), "{error}");
        }
    }

    #[test]
    fn a_non_positive_heartbeat_interval_is_rejected() {
        for value in ["PT0S", "PT-1S"] {
            let error = read(json!({"heartbeatInterval": value})).unwrap_err();
            assert!(error.contains("ekbatan.jobs.heartbeat_interval"), "{error}");
        }
    }

    #[test]
    fn a_zero_shutdown_wait_is_allowed_but_a_negative_one_is_not() {
        let config = read(json!({"shutdownMaxWait": "PT0S"})).unwrap();
        assert_eq!(config.shutdown_max_wait, Some(Duration::ZERO));
        let error = read(json!({"shutdownMaxWait": "PT-1S"})).unwrap_err();
        assert!(error.contains("ekbatan.jobs.shutdown_max_wait"), "{error}");
        assert!(error.contains("cannot be negative"), "{error}");
    }

    #[test]
    fn the_error_names_the_property_and_the_offending_value() {
        let error = read(json!({"pollingInterval": "PT0S"})).unwrap_err();
        assert!(error.contains("ekbatan.jobs.polling_interval"), "{error}");
        assert!(error.contains("PT0S"), "{error}");
    }

    #[test]
    fn ordinary_values_are_accepted() {
        let config = read(json!({
            "pollingInterval": "PT10S",
            "heartbeatInterval": "PT5M",
            "shutdownMaxWait": "PT30S",
        }))
        .unwrap();
        assert_eq!(config.polling_interval, Some(Duration::from_secs(10)));
        assert_eq!(config.heartbeat_interval, Some(Duration::from_secs(300)));
        assert_eq!(config.shutdown_max_wait, Some(Duration::from_secs(30)));
    }

    #[test]
    fn unset_knobs_remain_empty() {
        assert_eq!(read(json!({})).unwrap(), JobsConfig::default());
    }

    #[test]
    fn a_sub_millisecond_interval_is_accepted() {
        let config = read(json!({"pollingInterval": "PT0.0005S"})).unwrap();
        assert_eq!(config.polling_interval, Some(Duration::from_micros(500)));
    }

    // Java's JobsConfigJacksonBindingTest

    #[test]
    fn defaults_return_nothing() {
        let config = JobsConfig::default();
        assert_eq!(
            (
                config.polling_interval,
                config.heartbeat_interval,
                config.shutdown_max_wait
            ),
            (None, None, None)
        );
    }

    #[test]
    fn a_null_is_absent() {
        let config = read(json!({"pollingInterval": null, "heartbeatInterval": "PT3S"})).unwrap();
        assert_eq!(config.polling_interval, None);
        assert_eq!(config.heartbeat_interval, Some(Duration::from_secs(3)));
    }

    #[test]
    fn camel_case_keys_bind() {
        let config = read(json!({
            "pollingInterval": "PT5S",
            "heartbeatInterval": "PT3S",
            "shutdownMaxWait": "PT30S",
        }))
        .unwrap();
        assert_eq!(config.polling_interval, Some(Duration::from_secs(5)));
        assert_eq!(config.heartbeat_interval, Some(Duration::from_secs(3)));
        assert_eq!(config.shutdown_max_wait, Some(Duration::from_secs(30)));
    }

    #[test]
    fn kebab_case_keys_bind() {
        let config = read(json!({
            "polling-interval": "PT5S",
            "heartbeat-interval": "PT3S",
            "shutdown-max-wait": "PT30S",
        }))
        .unwrap();
        assert_eq!(config.polling_interval, Some(Duration::from_secs(5)));
        assert_eq!(config.heartbeat_interval, Some(Duration::from_secs(3)));
        assert_eq!(config.shutdown_max_wait, Some(Duration::from_secs(30)));
    }

    #[test]
    fn unset_knobs_stay_empty() {
        let config = read(json!({"pollingInterval": "PT5S"})).unwrap();
        assert_eq!(config.polling_interval, Some(Duration::from_secs(5)));
        assert_eq!(config.heartbeat_interval, None);
        assert_eq!(config.shutdown_max_wait, None);
    }

    #[test]
    fn an_unknown_property_fails_fast() {
        let error = read(json!({"pollingInterval": "PT5S", "notARealField": "x"})).unwrap_err();
        assert!(error.contains("notARealField"), "{error}");
    }

    #[test]
    fn the_schema_reads_beside_the_other_keys_and_null_is_unset() {
        // one word, so its snake, kebab and camel spellings are the same
        let config = read(json!({"schema": "orders_jobs", "polling-interval": "PT5S"})).unwrap();
        assert_eq!(config.schema.as_deref(), Some("orders_jobs"));
        assert_eq!(config.polling_interval, Some(Duration::from_secs(5)));
        assert_eq!(read(json!({"schema": null})).unwrap().schema, None);
        assert_eq!(read(json!({})).unwrap().schema, None);
    }

    #[test]
    fn a_schema_outside_the_rule_is_refused_naming_the_key() {
        let rule = "1 to 63 lowercase letters, digits or underscores, not starting with a digit";
        for bad in [
            "Orders",
            "orders-jobs",
            "1x",
            "",
            "orders.jobs",
            &"a".repeat(64),
        ] {
            assert_eq!(
                read(json!({ "schema": bad })).unwrap_err(),
                format!("invalid configuration: ekbatan.jobs.schema must be {rule}; got '{bad}'")
            );
        }
        assert_eq!(
            read(json!({"schema": 5})).unwrap_err(),
            format!("invalid configuration: ekbatan.jobs.schema must be {rule}; got 5")
        );
        for good in ["orders_jobs", "_jobs", "j1", &"a".repeat(63)] {
            assert_eq!(
                read(json!({ "schema": good })).unwrap().schema.as_deref(),
                Some(good)
            );
        }
    }

    #[test]
    fn the_code_path_message_has_no_key() {
        assert_eq!(
            check_jobs_schema("Orders").unwrap_err().to_string(),
            "invalid configuration: schema must be 1 to 63 lowercase letters, digits or \
             underscores, not starting with a digit; got 'Orders'"
        );
        check_jobs_schema("orders_jobs").unwrap();
    }

    #[test]
    fn spring_style_duration_shorthand_is_rejected() {
        let error = read(json!({"pollingInterval": "10s"})).unwrap_err();
        assert!(error.contains("10s"), "{error}");
    }

    // Java's TCKDuration, its `Duration.parse` tests. Each result is as Java shows a `Duration`:
    // `(getSeconds(), getNano())`, the seconds rounded down and the nanoseconds 0 to 999,999,999,
    // so -1.1 s is `(-2, 900_000_000)`. The same inputs, run through Java 25's `Duration.parse`
    // on 2026-12-15, gave the same results (ISO-DURATIONS-LEDGER.md T1).

    /// What the reader makes of `text`, as Java shows a `Duration`.
    fn java(text: &str) -> Option<(i64, u32)> {
        java_duration_parse(text).map(|nanos| {
            (
                nanos.div_euclid(NANOS_PER_SECOND) as i64,
                nanos.rem_euclid(NANOS_PER_SECOND) as u32,
            )
        })
    }

    /// TCKDuration's `data_parseSuccess`.
    const PARSE_SUCCESS: &[(&str, i64, u32)] = &[
        ("PT0S", 0, 0),
        ("PT1S", 1, 0),
        ("PT12S", 12, 0),
        ("PT123456789S", 123_456_789, 0),
        ("PT9223372036854775807S", i64::MAX, 0),
        ("PT+1S", 1, 0),
        ("PT+12S", 12, 0),
        ("PT+123456789S", 123_456_789, 0),
        ("PT+9223372036854775807S", i64::MAX, 0),
        ("PT-1S", -1, 0),
        ("PT-12S", -12, 0),
        ("PT-123456789S", -123_456_789, 0),
        ("PT-9223372036854775808S", i64::MIN, 0),
        ("PT1.1S", 1, 100_000_000),
        ("PT1.12S", 1, 120_000_000),
        ("PT1.123S", 1, 123_000_000),
        ("PT1.1234S", 1, 123_400_000),
        ("PT1.12345S", 1, 123_450_000),
        ("PT1.123456S", 1, 123_456_000),
        ("PT1.1234567S", 1, 123_456_700),
        ("PT1.12345678S", 1, 123_456_780),
        ("PT1.123456789S", 1, 123_456_789),
        ("PT-1.1S", -2, 900_000_000),
        ("PT-1.12S", -2, 880_000_000),
        ("PT-1.123S", -2, 877_000_000),
        ("PT-1.1234S", -2, 876_600_000),
        ("PT-1.12345S", -2, 876_550_000),
        ("PT-1.123456S", -2, 876_544_000),
        ("PT-1.1234567S", -2, 876_543_300),
        ("PT-1.12345678S", -2, 876_543_220),
        ("PT-1.123456789S", -2, 876_543_211),
        ("PT9223372036854775807.123456789S", i64::MAX, 123_456_789),
        ("PT-9223372036854775808.000000000S", i64::MIN, 0),
        ("PT01S", 1, 0),
        ("PT001S", 1, 0),
        ("PT000S", 0, 0),
        ("PT+01S", 1, 0),
        ("PT-01S", -1, 0),
        ("PT1.S", 1, 0),
        ("PT+1.S", 1, 0),
        ("PT-1.S", -1, 0),
        ("P0D", 0, 0),
        ("P0DT0H", 0, 0),
        ("P0DT0M", 0, 0),
        ("P0DT0S", 0, 0),
        ("P0DT0H0S", 0, 0),
        ("P0DT0M0S", 0, 0),
        ("P0DT0H0M0S", 0, 0),
        ("P1D", 86_400, 0),
        ("P1DT0H", 86_400, 0),
        ("P1DT0M", 86_400, 0),
        ("P1DT0S", 86_400, 0),
        ("P1DT0H0S", 86_400, 0),
        ("P1DT0M0S", 86_400, 0),
        ("P1DT0H0M0S", 86_400, 0),
        ("P3D", 259_200, 0),
        ("P3DT2H", 266_400, 0),
        ("P3DT2M", 259_320, 0),
        ("P3DT2S", 259_202, 0),
        ("P3DT2H1S", 266_401, 0),
        ("P3DT2M1S", 259_321, 0),
        ("P3DT2H1M1S", 266_461, 0),
        ("P-3D", -259_200, 0),
        ("P-3DT2H", -252_000, 0),
        ("P-3DT2M", -259_080, 0),
        ("P-3DT2S", -259_198, 0),
        ("P-3DT2H1S", -251_999, 0),
        ("P-3DT2M1S", -259_079, 0),
        ("P-3DT2H1M1S", -251_939, 0),
        ("P-3DT-2H", -266_400, 0),
        ("P-3DT-2M", -259_320, 0),
        ("P-3DT-2S", -259_202, 0),
        ("P-3DT-2H1S", -266_399, 0),
        ("P-3DT-2M1S", -259_319, 0),
        ("P-3DT-2H1M1S", -266_339, 0),
        ("PT0H", 0, 0),
        ("PT0H0M", 0, 0),
        ("PT0H0S", 0, 0),
        ("PT0H0M0S", 0, 0),
        ("PT1H", 3_600, 0),
        ("PT3H", 10_800, 0),
        ("PT-1H", -3_600, 0),
        ("PT-3H", -10_800, 0),
        ("PT2H5M", 7_500, 0),
        ("PT2H5S", 7_205, 0),
        ("PT2H5M8S", 7_508, 0),
        ("PT-2H5M", -6_900, 0),
        ("PT-2H5S", -7_195, 0),
        ("PT-2H5M8S", -6_892, 0),
        ("PT-2H-5M", -7_500, 0),
        ("PT-2H-5S", -7_205, 0),
        ("PT-2H-5M8S", -7_492, 0),
        ("PT-2H-5M-8S", -7_508, 0),
        ("PT0M", 0, 0),
        ("PT1M", 60, 0),
        ("PT3M", 180, 0),
        ("PT-1M", -60, 0),
        ("PT-3M", -180, 0),
        ("P0DT3M", 180, 0),
        ("P0DT-3M", -180, 0),
    ];

    /// TCKDuration's `data_parseFailure`.
    const PARSE_FAILURE: &[&str] = &[
        "",
        "ABCDEF",
        " PT0S",
        "PT0S ",
        "PTS",
        "AT0S",
        "PA0S",
        "PT0A",
        "P0Y",
        "P1Y",
        "P-2Y",
        "P0M",
        "P1M",
        "P-2M",
        "P3Y2D",
        "P3M2D",
        "P3W",
        "P-3W",
        "P2YT30S",
        "P2MT30S",
        "P1DT",
        "PT+S",
        "PT-S",
        "PT.S",
        "PTAS",
        "PT-.S",
        "PT+.S",
        "PT1ABC2S",
        "PT1.1ABC2S",
        "PT123456789123456789123456789S",
        "PT0.1234567891S",
        "PT2.-3",
        "PT-2.-3",
        "PT2.+3",
        "PT-2.+3",
    ];

    /// `(seconds, nanos)` negated, as Java's `Duration.negated()` gives it.
    fn negated((seconds, nanos): (i64, u32)) -> (i64, u32) {
        if nanos == 0 {
            (-seconds, 0)
        } else {
            (-seconds - 1, 1_000_000_000 - nanos)
        }
    }

    #[test]
    fn factory_parse() {
        for &(text, seconds, nanos) in PARSE_SUCCESS {
            assert_eq!(java(text), Some((seconds, nanos)), "{text}");
        }
    }

    #[test]
    fn factory_parse_plus() {
        for &(text, seconds, nanos) in PARSE_SUCCESS {
            let text = format!("+{text}");
            assert_eq!(java(&text), Some((seconds, nanos)), "{text}");
        }
    }

    #[test]
    fn factory_parse_minus() {
        for &(text, seconds, nanos) in PARSE_SUCCESS {
            let text = format!("-{text}");
            // Long.MIN_VALUE seconds, negated, is more than a Java Duration holds.
            let expected = (seconds != i64::MIN).then(|| negated((seconds, nanos)));
            assert_eq!(java(&text), expected, "{text}");
        }
    }

    #[test]
    fn factory_parse_comma() {
        for &(text, seconds, nanos) in PARSE_SUCCESS {
            let text = text.replace('.', ",");
            assert_eq!(java(&text), Some((seconds, nanos)), "{text}");
        }
    }

    #[test]
    fn factory_parse_lower_case() {
        for &(text, seconds, nanos) in PARSE_SUCCESS {
            let text = text.to_lowercase();
            assert_eq!(java(&text), Some((seconds, nanos)), "{text}");
        }
    }

    #[test]
    fn factory_parse_failures() {
        for text in PARSE_FAILURE {
            assert_eq!(java(text), None, "{text:?}");
            let text = text.replace('.', ",");
            assert_eq!(java(&text), None, "{text:?}");
        }
    }

    #[test]
    fn factory_parse_too_big_and_too_small() {
        for text in [
            format!("PT{}1S", i64::MAX),
            format!("PT{}1.1S", i64::MAX),
            format!("PT{}1S", i64::MIN),
            format!("PT{}.1S", i64::MIN),
        ] {
            assert_eq!(java(&text), None, "{text}");
        }
    }

    /// Ekbatan's own: what floating point read wrongly, and the space around a value, which the
    /// config readers strip as the old reader did (Java's config reader strips it too).
    #[test]
    fn whole_numbers_but_the_seconds_and_no_floating_point() {
        for text in [
            "P1.5D", "PT1.5H", "PT1.5M", "PT1e3S", "PT1E3S", "PTinfS", "PTNaNS",
        ] {
            assert_eq!(java(text), None, "{text}");
        }
        assert_eq!(java("PT0.1S"), Some((0, 100_000_000)));
        assert_eq!(java("PT0.000000001S"), Some((0, 1)));
        assert_eq!(
            java("P106751991167300DT15H30M7.999999999S"),
            Some((i64::MAX, 999_999_999))
        );
        assert_eq!(java("P106751991167301D"), None);
        // Java's quirk, kept: a `t` with no time after it is read, a `T` refused.
        assert_eq!(java("P9Dt"), Some((777_600, 0)));
        assert_eq!(java("P9DT"), None);
        assert_eq!(java("Pt"), None);
        assert_eq!(
            parse_iso_duration("PT0.123456789S"),
            Some(Duration::new(0, 123_456_789))
        );
        assert_eq!(
            parse_iso_duration(" PT10M "),
            Some(Duration::from_secs(600))
        );
        assert_eq!(parse_iso_duration("-PT0S"), Some(Duration::ZERO));
        assert_eq!(parse_iso_duration("-PT1S"), None);
    }

    /// The twin run's inputs, with what this reader makes of each: Java's own cases above with
    /// their variants, and seeded random ones, some of any characters the grammar uses, most built
    /// part by part (signs, big numbers, fractions of every length, either case). Written for
    /// `scripts/duration-twins/run.sh`, which reads the same inputs with Java's `Duration.parse`
    /// and compares the two.
    #[test]
    #[ignore = "the twin run against Java: scripts/duration-twins/run.sh"]
    fn twin_inputs_and_results() {
        let dir =
            std::env::var("DURATION_TWINS_DIR").expect("run by scripts/duration-twins/run.sh");
        let mut inputs: Vec<String> = Vec::new();
        for &(text, _, _) in PARSE_SUCCESS {
            inputs.push(text.to_owned());
            inputs.push(format!("+{text}"));
            inputs.push(format!("-{text}"));
            inputs.push(text.replace('.', ","));
            inputs.push(text.to_lowercase());
        }
        for text in PARSE_FAILURE {
            inputs.push((*text).to_owned());
            inputs.push(text.replace('.', ","));
        }
        inputs.extend([
            format!("PT{}1S", i64::MAX),
            format!("PT{}1.1S", i64::MAX),
            format!("PT{}1S", i64::MIN),
            format!("PT{}.1S", i64::MIN),
        ]);
        inputs.extend(
            [
                "-PT-9223372036854775808S",
                "-PT9223372036854775807.999999999S",
                "PT-9223372036854775808.5S",
                "P106751991167300DT15H30M7.999999999S",
                "P106751991167301D",
                "P-106751991167300DT-15H-30M-8S",
                "P-106751991167300DT-15H-30M-8.000000001S",
                "P1.5D",
                "PT1.5H",
                "PT1.5M",
                "PT1e3S",
                "P9Dt",
                "P9DT",
            ]
            .map(str::to_owned),
        );
        let mut seed: u64 = 20_261_215;
        let mut next = |n: u64| {
            seed = seed
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let anything = b"PTDHMSptdhms.,+- 01234567890123456789";
        for _ in 0..200_000 {
            let length = 1 + next(12);
            inputs.push(
                (0..length)
                    .map(|_| anything[next(anything.len() as u64) as usize] as char)
                    .collect(),
            );
        }
        let numbers = [
            "0",
            "1",
            "7",
            "59",
            "3600",
            "86400",
            "999999999",
            "0000012",
            "106751991167300",
            "9223372036854775807",
            "9223372036854775808",
        ];
        let sign = |n: u64| ["", "", "+", "-"][n as usize];
        for _ in 0..200_000 {
            let mut text = sign(next(4)).to_owned();
            text.push(if next(2) == 0 { 'P' } else { 'p' });
            let mut parts = vec!['D'];
            if next(5) != 0 {
                parts.extend(['T', 'H', 'M', 'S']);
            }
            for unit in parts {
                if unit == 'T' {
                    text.push(if next(2) == 0 { 'T' } else { 't' });
                    continue;
                }
                if next(2) == 0 {
                    continue;
                }
                text += sign(next(4));
                text += numbers[next(numbers.len() as u64) as usize];
                if unit == 'S' && next(2) == 0 {
                    text.push(if next(2) == 0 { '.' } else { ',' });
                    for _ in 0..next(11) {
                        text.push((b'0' + next(10) as u8) as char);
                    }
                }
                text.push(if next(2) == 0 {
                    unit
                } else {
                    unit.to_ascii_lowercase()
                });
            }
            inputs.push(text);
        }
        let mut written = String::new();
        let mut results = String::new();
        for text in &inputs {
            written += &format!("{text}\n");
            let result = match java(text) {
                Some((seconds, nanos)) => format!("{seconds} {nanos}"),
                None => "refused".to_owned(),
            };
            results += &format!("{text}\t{result}\n");
        }
        std::fs::write(format!("{dir}/inputs.txt"), written).unwrap();
        std::fs::write(format!("{dir}/rust.txt"), results).unwrap();
    }
}
