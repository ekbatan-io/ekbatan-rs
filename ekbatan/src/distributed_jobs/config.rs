//! Java's `JobsConfig`: the `ekbatan.jobs` section.

use std::time::Duration;

use serde_json::Value;

use crate::{Error, canonical_key};

/// `ekbatan.jobs`: Java's `JobsConfig`. Durations are ISO-8601 text, as Java's
/// `Duration.parse` reads them (`PT10S`, `PT0.5S`, `PT1M`); unset ones keep the defaults.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct JobsConfig {
    pub polling_interval: Option<Duration>,
    pub heartbeat_interval: Option<Duration>,
    pub shutdown_max_wait: Option<Duration>,
}

impl JobsConfig {
    /// Reads the section as `EkbatanConfig::jobs` holds it. Keys are camelCase or kebab-case; a
    /// key set to null counts as unset, as in Java.
    pub fn from_value(value: &Value) -> Result<JobsConfig, Error> {
        let map = value
            .as_object()
            .ok_or_else(|| Error::Config("ekbatan.jobs must be a map".to_owned()))?;
        let mut config = JobsConfig::default();
        for (key, value) in map {
            let name = canonical_key(key);
            let (slot, property, positive) = match name.as_str() {
                "pollingInterval" => (
                    &mut config.polling_interval,
                    "ekbatan.jobs.polling-interval",
                    true,
                ),
                "heartbeatInterval" => (
                    &mut config.heartbeat_interval,
                    "ekbatan.jobs.heartbeat-interval",
                    true,
                ),
                "shutdownMaxWait" => (
                    &mut config.shutdown_max_wait,
                    "ekbatan.jobs.shutdown-max-wait",
                    false,
                ),
                _ => {
                    return Err(Error::Config(format!(
                        "ekbatan.jobs.{key} means nothing here; known keys: pollingInterval, \
                         heartbeatInterval, shutdownMaxWait"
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
            let seconds = iso_seconds(text).ok_or_else(|| {
                Error::Config(format!(
                    "{property} must be an ISO-8601 duration such as PT10S or PT0.5S, but was \
                     '{text}'"
                ))
            })?;
            if positive && seconds <= 0.0 {
                return Err(Error::Config(format!(
                    "{property} must be positive, but was {text}. A zero or negative interval \
                     makes db-scheduler skip its wait entirely and poll in a tight loop."
                )));
            }
            if seconds < 0.0 {
                return Err(Error::Config(format!(
                    "{property} cannot be negative, but was {text}."
                )));
            }
            *slot = Some(Duration::from_secs_f64(seconds));
        }
        Ok(config)
    }
}

/// Java's `Duration.parse` for what configs use: `P[nD][T[nH][nM][n[.n]S]]`. A negative
/// duration is `None`: a `Duration` cannot be negative.
pub fn parse_iso_duration(text: &str) -> Option<Duration> {
    iso_seconds(text)
        .filter(|seconds| *seconds >= 0.0)
        .map(Duration::from_secs_f64)
}

/// The seconds an ISO-8601 duration stands for, negative ones too (`PT-1S`, as Java reads it).
fn iso_seconds(text: &str) -> Option<f64> {
    let upper = text.trim().to_ascii_uppercase();
    let rest = upper.strip_prefix('P')?;
    let (days, time) = match rest.split_once('T') {
        Some((days, time)) => (days, Some(time)),
        None => (rest, None),
    };
    let mut total = 0f64;
    let mut any = false;
    if !days.is_empty() {
        total += days.strip_suffix('D')?.parse::<f64>().ok()? * 86_400.0;
        any = true;
    }
    if let Some(mut time) = time {
        if time.is_empty() {
            return None;
        }
        for (unit, seconds) in [('H', 3600.0), ('M', 60.0), ('S', 1.0)] {
            if let Some(at) = time.find(unit) {
                let number: f64 = time[..at].parse().ok()?;
                total += number * seconds;
                time = &time[at + 1..];
                any = true;
            }
        }
        if !time.is_empty() {
            return None;
        }
    }
    (any && total.is_finite()).then_some(total)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn read(section: Value) -> Result<JobsConfig, String> {
        JobsConfig::from_value(&section).map_err(|e| e.to_string())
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
            assert!(error.contains("ekbatan.jobs.polling-interval"), "{error}");
            assert!(error.contains("tight loop"), "{error}");
        }
    }

    #[test]
    fn a_non_positive_heartbeat_interval_is_rejected() {
        for value in ["PT0S", "PT-1S"] {
            let error = read(json!({"heartbeatInterval": value})).unwrap_err();
            assert!(error.contains("ekbatan.jobs.heartbeat-interval"), "{error}");
        }
    }

    #[test]
    fn a_zero_shutdown_wait_is_allowed_but_a_negative_one_is_not() {
        let config = read(json!({"shutdownMaxWait": "PT0S"})).unwrap();
        assert_eq!(config.shutdown_max_wait, Some(Duration::ZERO));
        let error = read(json!({"shutdownMaxWait": "PT-1S"})).unwrap_err();
        assert!(error.contains("ekbatan.jobs.shutdown-max-wait"), "{error}");
        assert!(error.contains("cannot be negative"), "{error}");
    }

    #[test]
    fn the_error_names_the_property_and_the_offending_value() {
        let error = read(json!({"pollingInterval": "PT0S"})).unwrap_err();
        assert!(error.contains("ekbatan.jobs.polling-interval"), "{error}");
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
    fn spring_style_duration_shorthand_is_rejected() {
        let error = read(json!({"pollingInterval": "10s"})).unwrap_err();
        assert!(error.contains("10s"), "{error}");
    }
}
