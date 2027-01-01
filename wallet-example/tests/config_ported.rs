//! Java's config-reading tests that Rust's own tests did not cover case for case, ported through
//! Rust's config-file reader: `LocalEventHandlerConfigJacksonBindingTest`, the newer cases of
//! `JobsConfigJacksonBindingTest`, `JobsConfigSchemaTest`, `ConfigDurationsTest` and the name
//! lists of `EventlogSchemaTest`.
//!
//! Java binds a map with Jackson; here each setting is written into a real YAML file and a real
//! TOML file, read with `EkbatanConfig::load`, and its section read as an app reads it
//! (`LocalEventHandlerConfig::from_value`, `JobsConfig::from_value`, the datasource's fields).
//! Both formats must give the same outcome. Java's `ConfigDurations` is a helper every duration
//! setting goes through; Rust has no such helper, so its cases run through the reader of a
//! setting of the same family: the jobs' (seconds), a datasource's `idle_timeout` and
//! `pool_timeout` (milliseconds), the handler time limit (new).
//!
//! Key spellings: Java's kebab keys are written; Rust's messages name them in snake_case, which
//! counts as the same. Where Rust says something else, the case asserts Rust's words and the
//! ledger gives both. No database.

use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use ekbatan::aio::{AsyncDatabaseRegistry, AsyncDistributedJob, AsyncTransactionManager};
use ekbatan::distributed_jobs::{
    ExecutionContext, FixedDelay, IntoSchedule, JobRegistry, JobsConfig, parse_iso_duration,
};
use ekbatan::local_event_handler::LocalEventHandlerConfig;
use ekbatan::{
    ConnectionProvider, DataSourceConfig, Dialect, EkbatanConfig, Error, ShardIdentifier,
};

// ------------------------------------------------------------------ reading files

/// `text` written to a file of its own with `extension`, and read back as an app reads it.
fn load(extension: &str, text: &str) -> Result<EkbatanConfig, String> {
    static FILES: AtomicU64 = AtomicU64::new(0);
    let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "config-ported-{}-{}.{extension}",
        std::process::id(),
        FILES.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(&path, text).unwrap();
    let read = EkbatanConfig::load_with_env(&path, &|_| None);
    let _ = std::fs::remove_file(&path);
    // A file's errors start with its path: that part is this test's, not the rule's.
    read.map_err(|e| {
        let message = e.to_string();
        let path = path.display().to_string();
        message.replace(&format!("{path}: "), "")
    })
}

/// A section of `ekbatan`, with `entries` (a key and its value, as YAML and TOML both write it:
/// `"text"`, `10`, `true`) and one nested `table` of entries, as YAML and as TOML.
fn section_files(
    yaml_name: &str,
    toml_name: &str,
    entries: &[(&str, &str)],
    table: Option<(&str, &[(&str, &str)])>,
) -> [(&'static str, String); 2] {
    let mut yaml = format!("ekbatan:\n  {yaml_name}:");
    let mut toml = format!("[ekbatan.{toml_name}]\n");
    if entries.is_empty() && table.is_none() {
        yaml += " {}";
    }
    yaml += "\n";
    for (key, value) in entries {
        yaml += &format!("    {key}: {value}\n");
        toml += &format!("{key} = {value}\n");
    }
    if let Some((name, inner)) = table {
        yaml += &format!("    {name}:\n");
        toml += &format!("[ekbatan.{toml_name}.{name}]\n");
        for (key, value) in inner {
            yaml += &format!("      {key}: {value}\n");
            toml += &format!("{key} = {value}\n");
        }
    }
    [("yaml", yaml), ("toml", toml)]
}

/// Reads `files` with `read`; both formats must give the same outcome, which is returned.
fn same_in_both<T: std::fmt::Debug>(
    files: [(&'static str, String); 2],
    read: impl Fn(&EkbatanConfig) -> Result<T, Error>,
) -> Result<T, String> {
    let mut outcomes: Vec<Result<T, String>> = files
        .iter()
        .map(|(extension, text)| {
            let config = load(extension, text)?;
            read(&config).map_err(|e| e.to_string())
        })
        .collect();
    let toml = outcomes.pop().unwrap();
    let yaml = outcomes.pop().unwrap();
    assert_eq!(
        format!("{yaml:?}"),
        format!("{toml:?}"),
        "YAML and TOML differ"
    );
    yaml
}

/// `ekbatan.local-event-handler`, as an app reads it.
fn events(
    entries: &[(&str, &str)],
    handling: Option<&[(&str, &str)]>,
) -> Result<LocalEventHandlerConfig, String> {
    let files = section_files(
        "local-event-handler",
        "local-event-handler",
        entries,
        handling.map(|inner| ("handling", inner)),
    );
    same_in_both(files, |config| {
        LocalEventHandlerConfig::from_value(config.local_event_handler.as_ref().unwrap())
    })
}

/// `ekbatan.jobs`, as an app reads it.
fn jobs(entries: &[(&str, &str)]) -> Result<JobsConfig, String> {
    same_in_both(section_files("jobs", "jobs", entries, None), |config| {
        JobsConfig::from_value(config.jobs.as_ref().unwrap())
    })
}

/// `ekbatan.jobs` in YAML alone: TOML has no null.
fn jobs_yaml_only(entries: &[(&str, &str)]) -> Result<JobsConfig, String> {
    let [(extension, text), _] = section_files("jobs", "jobs", entries, None);
    let config = load(extension, &text)?;
    JobsConfig::from_value(config.jobs.as_ref().unwrap()).map_err(|e| e.to_string())
}

/// One datasource with `key` set to `value`, as YAML and TOML.
fn datasource(key: &str, value: &str) -> Result<DataSourceConfig, String> {
    let yaml = format!(
        "ekbatan:\n  sharding:\n    default-shard:\n      group: 0\n      member: 0\n    \
         groups:\n      - group: 0\n        name: g\n        members:\n          - member: 0\n    \
         \x20       configs:\n              primary-config:\n                url: \
         \"postgres://localhost:5432/db\"\n                username: \"app\"\n                \
         {key}: {value}\n"
    );
    let toml = format!(
        "[ekbatan.sharding.default-shard]\ngroup = 0\nmember = 0\n\n[[ekbatan.sharding.groups]]\n\
         group = 0\nname = \"g\"\n\n[[ekbatan.sharding.groups.members]]\nmember = 0\n\n\
         [ekbatan.sharding.groups.members.configs.primary-config]\nurl = \
         \"postgres://localhost:5432/db\"\nusername = \"app\"\n{key} = {value}\n"
    );
    same_in_both([("yaml", yaml), ("toml", toml)], |config| {
        Ok(config
            .sharding
            .as_ref()
            .unwrap()
            .member(ShardIdentifier::DEFAULT)
            .unwrap()
            .primary_config()
            .clone())
    })
}

const AT: &str = "ekbatan.sharding.groups[0].members[0].configs.primary_config";

fn config_error(message: &str) -> String {
    format!("invalid configuration: {message}")
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

// ------------------------------------------------------------------ LocalEventHandlerConfigJacksonBindingTest

#[test]
fn defaults_returns_empty_optionals_and_disabled_handling() {
    let defaults = LocalEventHandlerConfig::default();
    let empty = events(&[], None).unwrap();
    for config in [defaults, empty] {
        assert_eq!(config.fanout_poll_delay, None);
        assert_eq!(config.fanout_batch_size, None);
        assert_eq!(config.handling_poll_delay, None);
        assert_eq!(config.handling_batch_size, None);
        assert_eq!(config.handling_max_backoff_cap, None);
        assert_eq!(config.handling_retention_window, None);
        assert_eq!(config.handling_handler_timeout, None);
        assert_eq!(config.handling_handler_timeout_enabled, None);
        assert!(!config.handling_enabled);
    }
}

#[test]
fn jackson_binds_kebab_case_keys_to_camel_case_methods() {
    // Every value as text, as Java's tree has it.
    let config = events(
        &[
            ("fanout-poll-delay", "\"PT0.2S\""),
            ("fanout-batch-size", "\"100\""),
            ("handling-poll-delay", "\"PT0.15S\""),
            ("handling-batch-size", "\"50\""),
            ("handling-max-backoff-cap", "\"PT10S\""),
            ("handling-retention-window", "\"PT24H\""),
            ("handling-handler-timeout", "\"PT2M\""),
            ("handling-handler-timeout-enabled", "\"false\""),
        ],
        Some(&[("enabled", "\"true\"")]),
    )
    .unwrap();
    assert_eq!(config.fanout_poll_delay, Some(ms(200)));
    assert_eq!(config.fanout_batch_size, Some(100));
    assert_eq!(config.handling_poll_delay, Some(ms(150)));
    assert_eq!(config.handling_batch_size, Some(50));
    assert_eq!(
        config.handling_max_backoff_cap,
        Some(Duration::from_secs(10))
    );
    assert_eq!(
        config.handling_retention_window,
        Some(Duration::from_secs(24 * 3600))
    );
    assert_eq!(
        config.handling_handler_timeout,
        Some(Duration::from_secs(120))
    );
    assert_eq!(config.handling_handler_timeout_enabled, Some(false));
    assert!(config.handling_enabled);
}

#[test]
fn jackson_leaves_unset_fields_empty() {
    let config = events(&[("fanout-poll-delay", "\"PT0.2S\"")], None).unwrap();
    assert_eq!(config.fanout_poll_delay, Some(ms(200)));
    assert_eq!(config.fanout_batch_size, None);
    assert_eq!(config.handling_poll_delay, None);
    assert!(!config.handling_enabled);
}

/// Differs. Java: "ekbatan.local-event-handler.<key> must be an ISO-8601 duration such as
/// <example>; a bare number is refused (it used to mean seconds: 10 is PT10S)", the example per
/// key (PT1S, PT1S, PT5M, P7D). Rust: no old meaning, and PT1S for every key.
#[test]
fn a_bare_number_is_refused_with_what_it_used_to_mean() {
    for key in [
        "fanout-poll-delay",
        "handling-poll-delay",
        "handling-max-backoff-cap",
        "handling-retention-window",
    ] {
        let expected = config_error(&format!(
            "ekbatan.local_event_handler.{} must be a positive ISO-8601 duration such as PT1S",
            key.replace('-', "_")
        ));
        for written in ["10", "\"10\""] {
            assert_eq!(
                events(&[(key, written)], None).unwrap_err(),
                expected,
                "{key}={written}"
            );
        }
    }
}

/// Differs. Java: "... handling-handler-timeout must be an ISO-8601 duration such as PT1M; a bare
/// number is refused". Rust says how to turn the limit off instead.
#[test]
fn a_bare_number_for_the_handler_timeout_is_refused_without_an_old_meaning() {
    let expected = config_error(
        "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 \
         duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to \
         false",
    );
    for written in ["60", "\"60\""] {
        assert_eq!(
            events(&[("handling-handler-timeout", written)], None).unwrap_err(),
            expected,
            "{written}"
        );
    }
}

/// Differs in the message only: Java's names the value ("off"); Rust's never repeats a value.
#[test]
fn the_handler_timeout_switch_reads_only_true_or_false() {
    let on = events(&[("handling-handler-timeout-enabled", "\"true\"")], None).unwrap();
    assert_eq!(on.handling_handler_timeout_enabled, Some(true));
    let refused = events(&[("handling-handler-timeout-enabled", "\"off\"")], None).unwrap_err();
    assert_eq!(
        refused,
        config_error(
            "ekbatan.local_event_handler.handling_handler_timeout_enabled must be true or false"
        )
    );
    assert!(!refused.contains("off"));
}

#[test]
fn every_duration_reads_each_form_duration_parse_reads() {
    let config = events(
        &[
            ("fanout-poll-delay", "\"pt0.2s\""),
            ("handling-poll-delay", "\"PT0,15S\""),
            ("handling-max-backoff-cap", "\"PT5M\""),
            ("handling-retention-window", "\"P7D\""),
            ("handling-handler-timeout", "\"pt0.5s\""),
        ],
        None,
    )
    .unwrap();
    assert_eq!(config.fanout_poll_delay, Some(ms(200)));
    assert_eq!(config.handling_poll_delay, Some(ms(150)));
    assert_eq!(
        config.handling_max_backoff_cap,
        Some(Duration::from_secs(300))
    );
    assert_eq!(
        config.handling_retention_window,
        Some(Duration::from_secs(7 * 24 * 3600))
    );
    assert_eq!(config.handling_handler_timeout, Some(ms(500)));
}

/// Differs. Java: "... handling-retention-window must be an ISO-8601 duration such as P7D, but
/// was '7d'". Rust: PT1S as the example, and the value not repeated.
#[test]
fn text_that_is_not_an_iso_duration_names_the_setting() {
    assert_eq!(
        events(&[("handling-retention-window", "\"7d\"")], None).unwrap_err(),
        config_error(
            "ekbatan.local_event_handler.handling_retention_window must be a positive ISO-8601 \
             duration such as PT1S"
        )
    );
}

/// Java's message names `not-a-real-field`; Rust's names it in snake_case, with the keys it
/// knows.
#[test]
fn jackson_fails_fast_on_unknown_property() {
    let refused = events(
        &[
            ("fanout-poll-delay", "\"PT0.2S\""),
            ("not-a-real-field", "\"x\""),
        ],
        None,
    )
    .unwrap_err();
    assert!(
        refused.contains("ekbatan.local_event_handler.not_a_real_field means nothing here"),
        "{refused}"
    );
}

// ------------------------------------------------------------------ JobsConfigJacksonBindingTest

/// Differs. Java: "<setting> must be an ISO-8601 duration such as <example>; a bare number is
/// refused (it used to mean seconds: <old>)". Rust: "... such as PT10S or PT0.5S, but was
/// '<value>'".
#[test]
fn jobs_a_bare_number_is_refused_with_what_it_used_to_mean() {
    for (key, shown, written) in [
        ("polling-interval", "polling_interval", "10"),
        ("heartbeat-interval", "heartbeat_interval", "3"),
        ("shutdown-max-wait", "shutdown_max_wait", "0"),
        ("polling-interval", "polling_interval", "-5"),
        ("polling-interval", "polling_interval", "1.5"),
    ] {
        assert_eq!(
            jobs(&[(key, &format!("\"{written}\""))]).unwrap_err(),
            config_error(&format!(
                "ekbatan.jobs.{shown} must be an ISO-8601 duration such as PT10S or PT0.5S, but \
                 was '{written}'"
            )),
            "{key}={written}"
        );
        // Written as a number, not text: Rust asks which unit it meant.
        assert_eq!(
            jobs(&[(key, written)]).unwrap_err(),
            config_error(&format!(
                "ekbatan.jobs.{shown} must be an ISO-8601 duration such as PT10S (a bare number \
                 is refused: is it seconds or millis?), but was {written}"
            )),
            "{key}={written}"
        );
    }
}

#[test]
fn every_form_duration_parse_reads_is_accepted() {
    for (written, expected) in [
        ("pt5s", Duration::from_secs(5)),
        ("PT0.5S", ms(500)),
        ("PT0.0001S", Duration::from_micros(100)),
        ("P1D", Duration::from_secs(24 * 3600)),
        (" PT5S ", Duration::from_secs(5)),
    ] {
        let config = jobs(&[("polling-interval", &format!("\"{written}\""))]).unwrap();
        assert_eq!(config.polling_interval, Some(expected), "{written:?}");
    }
}

/// Differs: Java leaves a blank value unset; Rust refuses it.
#[test]
fn a_blank_value_leaves_the_setting_unset() {
    assert_eq!(
        jobs(&[("polling-interval", "\"\"")]).unwrap_err(),
        config_error(
            "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or PT0.5S, \
             but was ''"
        )
    );
}

/// Differs in the example only: Java's is PT30M, Rust's "PT10S or PT0.5S".
#[test]
fn jobs_text_that_is_not_an_iso_duration_names_the_setting() {
    assert_eq!(
        jobs(&[("shutdown-max-wait", "\"30 minutes\"")]).unwrap_err(),
        config_error(
            "ekbatan.jobs.shutdown_max_wait must be an ISO-8601 duration such as PT10S or \
             PT0.5S, but was '30 minutes'"
        )
    );
}

/// The first the same; the second differs in how the value is shown: Java "PT-1S" (its
/// `Duration`), Rust "-PT1S" (as written).
#[test]
fn the_range_rules_stay_as_they_were() {
    let zero = jobs(&[("polling-interval", "\"PT0S\"")]).unwrap_err();
    assert!(
        zero.starts_with(&config_error(
            "ekbatan.jobs.polling_interval must be positive, but was PT0S."
        )),
        "{zero}"
    );
    assert_eq!(
        jobs(&[("shutdown-max-wait", "\"-PT1S\"")]).unwrap_err(),
        config_error("ekbatan.jobs.shutdown_max_wait cannot be negative, but was -PT1S.")
    );
}

// ------------------------------------------------------------------ JobsConfigSchemaTest

const RULE: &str = "schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; \
     got '";

/// A pool that opens no connection until used: building a registry doesn't use it.
fn nowhere() -> ConnectionProvider {
    ConnectionProvider::from_config(&DataSourceConfig::new(
        Dialect::Postgres,
        "postgres://127.0.0.1:1/nowhere".to_owned(),
        1,
    ))
    .unwrap()
}

struct Noop;

impl AsyncDistributedJob for Noop {
    fn name(&self) -> String {
        "noop".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of_seconds(60)?)
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        Ok(())
    }
}

/// What building a registry with `schema` gives: Rust's counterpart of Java's
/// `JobsConfig.jobsConfig().schema(name).build()`.
async fn built_with_schema(schema: &str) -> Result<(), String> {
    JobRegistry::builder()
        .connection_provider(nowhere())
        .with_job(Noop)
        .schema(schema)
        .build()
        .await
        .map(|_| ())
        .map_err(|e| match e {
            Error::Config(message) => message,
            other => panic!("not a config error: {other:?}"),
        })
}

#[tokio::test]
async fn a_name_within_the_rule_is_kept() {
    for name in ["orders_jobs", "_jobs", "a", "j0bs_2"] {
        assert_eq!(built_with_schema(name).await, Ok(()), "{name}");
        let config = jobs(&[("schema", &format!("\"{name}\""))]).unwrap();
        assert_eq!(config.schema.as_deref(), Some(name));
    }
}

#[tokio::test]
async fn a_name_that_breaks_the_rule_is_refused() {
    for name in [
        "Orders",
        "",
        "1jobs",
        "orders-jobs",
        "orders.jobs",
        "orders jobs",
        "jobs;",
    ] {
        assert_eq!(
            built_with_schema(name).await,
            Err(format!("{RULE}{name}'")),
            "{name:?}"
        );
    }
}

/// Differs: Java's root cause is "schema must be ...; got 'Orders'"; Rust's reader names the
/// setting by its path.
#[test]
fn a_configured_name_that_breaks_the_rule_is_refused() {
    assert_eq!(
        jobs(&[("schema", "\"Orders\"")]).unwrap_err(),
        config_error(&format!("ekbatan.jobs.{RULE}Orders'"))
    );
}

// ------------------------------------------------------------------ EventlogSchemaTest

fn with_eventlog_schema(name: &str) -> Result<String, String> {
    let manager = AsyncTransactionManager::new(ShardIdentifier::DEFAULT, nowhere(), None);
    AsyncDatabaseRegistry::new(ShardIdentifier::DEFAULT, [manager])
        .unwrap()
        .with_eventlog_schema(name)
        .map(|registry| registry.eventlog_schema().to_owned())
        .map_err(|e| e.to_string())
}

#[tokio::test]
async fn keeps_a_name_that_follows_the_rule() {
    for name in ["eventlog", "orders_eventlog", "_x", "a", "wallet2_eventlog"] {
        assert_eq!(with_eventlog_schema(name), Ok(name.to_owned()));
    }
}

#[tokio::test]
async fn refuses_a_name_that_breaks_the_rule() {
    for name in [
        "Orders",
        "orders-log",
        "1x",
        "",
        "orders eventlog",
        "orders.eventlog",
        "\"orders\"",
    ] {
        let refused = with_eventlog_schema(name).unwrap_err();
        assert!(refused.ends_with(&format!("; got '{name}'")), "{refused}");
    }
}

// ------------------------------------------------------------------ ConfigDurationsTest

/// Through `parse_iso_duration`, the reading every Rust duration setting shares. Differs for
/// `-PT5S`: Java gives PT-5S; a Rust `Duration` can't be negative, so it is `None` (each reader
/// then refuses it).
#[test]
fn reads_what_duration_parse_reads() {
    for (written, expected) in [
        ("PT30S", Some(Duration::from_secs(30))),
        ("PT10M", Some(Duration::from_secs(600))),
        ("P7D", Some(Duration::from_secs(168 * 3600))),
        ("PT0.5S", Some(ms(500))),
        ("pt1h", Some(Duration::from_secs(3600))),
        ("-PT5S", None),
        ("+PT5S", Some(Duration::from_secs(5))),
        ("P1DT2H", Some(Duration::from_secs(26 * 3600))),
        ("PT0.0001S", Some(Duration::from_micros(100))),
    ] {
        assert_eq!(parse_iso_duration(written), expected, "{written}");
    }
}

/// Null is unset in both. Differs for blank text: Java leaves it unset; Rust refuses it, in the
/// jobs' reader and a datasource's.
#[test]
fn a_missing_or_blank_value_is_not_set() {
    assert_eq!(
        jobs_yaml_only(&[("polling-interval", "null")])
            .unwrap()
            .polling_interval,
        None
    );
    for written in ["", " ", "\t"] {
        let yaml_and_toml = format!("\"{}\"", written.replace('\t', "\\t"));
        assert_eq!(
            jobs(&[("polling-interval", &yaml_and_toml)]).unwrap_err(),
            config_error(&format!(
                "ekbatan.jobs.polling_interval must be an ISO-8601 duration such as PT10S or \
                 PT0.5S, but was '{written}'"
            )),
            "{written:?}"
        );
        assert_eq!(
            datasource("idle-timeout", &yaml_and_toml).unwrap_err(),
            config_error(&format!(
                "{AT}.idle_timeout must be an ISO-8601 duration such as PT10M"
            )),
            "{written:?}"
        );
    }
}

/// Differs: Rust's jobs reader shows the value and asks for ISO-8601, with no old meaning.
#[test]
fn a_bare_number_says_what_it_used_to_mean_in_seconds() {
    for written in [
        "30",
        "007",
        "-1",
        "86400",
        "2.5",
        ".5",
        "99999999999999999999",
    ] {
        assert_eq!(
            jobs(&[("shutdown-max-wait", &format!("\"{written}\""))]).unwrap_err(),
            config_error(&format!(
                "ekbatan.jobs.shutdown_max_wait must be an ISO-8601 duration such as PT10S or \
                 PT0.5S, but was '{written}'"
            )),
            "{written}"
        );
    }
}

/// Java's words; Rust names the setting by its path.
#[test]
fn a_bare_number_says_what_it_used_to_mean_in_milliseconds() {
    assert_eq!(
        datasource("idle-timeout", "\"600000\"").unwrap_err(),
        config_error(&format!(
            "{AT}.idle_timeout must be an ISO-8601 duration such as PT10M; a bare number is \
             refused (it used to mean milliseconds: 600000 is PT10M)"
        ))
    );
}

/// The jobs' reader shows the value with no bare-number hint, as Java does; its example is its
/// own ("PT10S or PT0.5S"). A datasource's doesn't repeat the value (see below).
#[test]
fn anything_else_is_refused_with_the_value_written_and_no_bare_number_hint() {
    for written in [
        "5s",
        "30s",
        "5m",
        "10m",
        "abc",
        "1h30m",
        "600000ms",
        "P1W",
        "P1M",
        "P1Y",
        "PT",
        "P",
        "PT10",
        "ten seconds",
        "PT10S PT5S",
    ] {
        let refused = jobs(&[("shutdown-max-wait", &format!("\"{written}\""))]).unwrap_err();
        assert_eq!(
            refused,
            config_error(&format!(
                "ekbatan.jobs.shutdown_max_wait must be an ISO-8601 duration such as PT10S or \
                 PT0.5S, but was '{written}'"
            )),
            "{written}"
        );
        assert!(!refused.contains("bare number"));
        let datasource_refused = datasource("idle-timeout", &format!("\"{written}\"")).unwrap_err();
        assert_eq!(
            datasource_refused,
            config_error(&format!(
                "{AT}.idle_timeout must be an ISO-8601 duration such as PT10M"
            )),
            "{written}"
        );
    }
}

/// Rust holds a `Duration`, not milliseconds: the same lengths. Differs for `-PT1S` (Java holds
/// -1000) and `PT0S` (Java holds 0): an idle timeout refuses both.
#[test]
fn millis_holds_whole_milliseconds_exactly() {
    for (written, expected) in [
        ("PT0.001S", ms(1)),
        ("PT10M", ms(600_000)),
        ("P1D", ms(86_400_000)),
    ] {
        let config = datasource("idle-timeout", &format!("\"{written}\"")).unwrap();
        assert_eq!(config.idle_timeout, Some(expected), "{written}");
    }
    assert_eq!(
        datasource("idle-timeout", "\"-PT1S\"").unwrap_err(),
        config_error(&format!("{AT}.idle_timeout cannot be negative"))
    );
    // Differs: Java's helper holds 0; Rust's idle_timeout refuses zero.
    assert_eq!(
        datasource("idle-timeout", "\"PT0S\"").unwrap_err(),
        config_error(&format!(
            "{AT}: idle_timeout must be more than zero (left out, it is 10 minutes); to keep idle \
             connections open, write a long one, such as P30D"
        ))
    );
}

/// Differs: Java refuses a fraction of a millisecond; Rust keeps it as written.
#[test]
fn millis_refuses_a_fraction_of_a_millisecond_rather_than_round_it() {
    for (written, expected) in [
        ("PT0.0001S", Duration::from_micros(100)),
        ("PT0.0015S", Duration::from_micros(1500)),
        ("PT1.000000001S", Duration::new(1, 1)),
    ] {
        let config = datasource("idle-timeout", &format!("\"{written}\"")).unwrap();
        assert_eq!(config.idle_timeout, Some(expected), "{written}");
    }
}

/// Differs: Java refuses a length past a `long` of milliseconds; a Rust `Duration` holds it.
#[test]
fn millis_refuses_a_duration_too_long_to_count() {
    let config = datasource("idle-timeout", "\"PT10000000000000000S\"").unwrap();
    assert_eq!(
        config.idle_timeout,
        Some(Duration::from_secs(10_000_000_000_000_000))
    );
}

/// Differs: Rust's pool wait was `connection_timeout`, in milliseconds, until 2026-12-16, so its
/// message gives that old meaning; Java's `poolTimeout` never took a number.
#[test]
fn new_millis_refuses_a_bare_number_without_an_old_meaning() {
    for written in ["30000", "30", "0", "-5", "1.5"] {
        assert_eq!(
            datasource("pool-timeout", &format!("\"{written}\"")).unwrap_err(),
            config_error(&format!(
                "{AT}.pool_timeout must be an ISO-8601 duration such as PT30S; a bare number is \
                 refused (it used to mean milliseconds: 30000 is PT30S)"
            )),
            "{written}"
        );
    }
}

/// Differs: the handler time limit's message says how to turn the limit off, not that a bare
/// number is refused.
#[test]
fn new_duration_refuses_a_bare_number_without_an_old_meaning() {
    for written in ["60", "0", "-5", "1.5"] {
        assert_eq!(
            events(
                &[("handling-handler-timeout", &format!("\"{written}\""))],
                None
            )
            .unwrap_err(),
            config_error(
                "ekbatan.local_event_handler.handling_handler_timeout must be a positive \
                 ISO-8601 duration such as PT1M; to turn the limit off, set \
                 handling_handler_timeout_enabled to false"
            ),
            "{written}"
        );
    }
}

/// The space around a value is stripped in both. Differs: Rust refuses a blank value (Java: unset)
/// and doesn't repeat the value written.
#[test]
fn new_duration_reads_and_refuses_everything_else_as_parse_does() {
    let limit = |written: &str| events(&[("handling-handler-timeout", written)], None);
    assert_eq!(
        limit("\" PT0.5S \"").unwrap().handling_handler_timeout,
        Some(ms(500))
    );
    let refused = config_error(
        "ekbatan.local_event_handler.handling_handler_timeout must be a positive ISO-8601 \
         duration such as PT1M; to turn the limit off, set handling_handler_timeout_enabled to \
         false",
    );
    assert_eq!(limit("\" \"").unwrap_err(), refused);
    assert_eq!(limit("\"1m\"").unwrap_err(), refused);
}

/// The space around a value is stripped in both. Differs: Rust refuses a blank value (Java:
/// unset), doesn't repeat the value written, and keeps a fraction of a millisecond.
#[test]
fn new_millis_reads_and_refuses_everything_else_as_millis_does() {
    assert_eq!(
        datasource("pool-timeout", "\" PT5S \"")
            .unwrap()
            .pool_timeout,
        Some(Duration::from_secs(5))
    );
    let not_iso = config_error(&format!(
        "{AT}.pool_timeout must be an ISO-8601 duration such as PT30S"
    ));
    assert_eq!(datasource("pool-timeout", "\" \"").unwrap_err(), not_iso);
    assert_eq!(datasource("pool-timeout", "\"5s\"").unwrap_err(), not_iso);
    assert_eq!(
        datasource("pool-timeout", "\"PT0.0005S\"")
            .unwrap()
            .pool_timeout,
        Some(Duration::from_micros(500))
    );
}
