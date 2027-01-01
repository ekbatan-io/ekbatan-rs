//! Java's `DataSourceConfigDurationBindingTest` (ekbatan-core), case for case: a datasource's
//! four durations read from a config, as Java binds them with Jackson. Here the config is a tree
//! (what a YAML, TOML or JSON file becomes), read by `EkbatanConfig::from_tree_with_env`, with a
//! YAML file where Java uses YAML.
//!
//! Rust holds a `Duration`, to the nanosecond, where Java holds whole milliseconds; a message
//! names the key by its path, in Rust's spelling, and never repeats the value written. HikariCP's
//! floors are Java's alone. Where Rust differs, the test pins what Rust does and
//! docs/JAVA-TESTS-LEDGER.md gives both.

use std::time::Duration;

use ekbatan::{
    ConnectionProvider, DataSourceConfig, Dialect, EkbatanConfig, Error, ShardIdentifier,
};
use serde_json::{Value, json};

const AT: &str = "ekbatan.sharding.groups[0].members[0].configs.primary_config";

/// Java's `bind(setting, value)`: one datasource with the setting, read as a config is.
fn bind(setting: &str, value: Value) -> Result<DataSourceConfig, Error> {
    let tree = json!({ "ekbatan": { "sharding": {
        "default-shard": { "group": 0, "member": 0 },
        "groups": [{ "group": 0, "name": "g", "members": [{ "member": 0, "configs": {
            "primary-config": {
                "url": "postgres://localhost:5432/db",
                "username": "app",
                setting: value
            }
        }}]}]
    }}});
    EkbatanConfig::from_tree_with_env(&tree, &|_| None).map(|config| {
        config
            .sharding
            .unwrap()
            .member(ShardIdentifier::DEFAULT)
            .unwrap()
            .primary_config()
            .clone()
    })
}

fn bound(setting: &str, value: &str) -> DataSourceConfig {
    bind(setting, json!(value)).unwrap_or_else(|e| panic!("{setting}={value}: {e}"))
}

/// Why the setting was refused, without the config's leading "invalid configuration: ".
fn refused(setting: &str, value: Value) -> String {
    match bind(setting, value.clone()) {
        Err(Error::Config(message)) => message,
        other => panic!("{setting}={value}: expected Error::Config, got {other:?}"),
    }
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

#[test]
fn idle_timeout_reads_an_iso_duration_as_milliseconds() {
    for (written, millis) in [
        ("PT10M", 600_000),
        ("pt10m", 600_000),
        ("PT0.5S", 500),
        ("PT0,25S", 250),
        ("PT1H30M", 5_400_000),
        ("P1D", 86_400_000),
        ("  PT10M ", 600_000),
    ] {
        assert_eq!(
            bound("idleTimeout", written).idle_timeout,
            Some(ms(millis)),
            "{written}"
        );
    }
    // Differs: Java takes PT0S (HikariCP then never closes an idle connection); bb8 panics on a
    // zero idle timeout, so Rust refuses it.
    assert_eq!(
        refused("idleTimeout", json!("PT0S")),
        format!(
            "{AT}: idle_timeout must be more than zero (left out, it is 10 minutes); to keep idle \
                 connections open, write a long one, such as P30D"
        )
    );
}

#[test]
fn leak_detection_threshold_reads_an_iso_duration_as_milliseconds() {
    for (written, millis) in [("PT0S", 0), ("PT2S", 2_000), ("PT1M", 60_000)] {
        assert_eq!(
            bound("leakDetectionThreshold", written).leak_detection_threshold,
            Some(ms(millis)),
            "{written}"
        );
    }
}

#[test]
fn pool_timeout_reads_an_iso_duration_as_milliseconds() {
    for (written, millis) in [
        ("PT30S", 30_000),
        ("pt5s", 5_000),
        ("PT0.25S", 250),
        ("PT1M", 60_000),
        ("  PT1S ", 1_000),
    ] {
        assert_eq!(
            bound("poolTimeout", written).pool_timeout,
            Some(ms(millis)),
            "{written}"
        );
    }
}

#[test]
fn max_lifetime_reads_an_iso_duration_as_milliseconds() {
    for (written, millis) in [
        ("PT30M", 1_800_000),
        ("pt5m", 300_000),
        ("PT30S", 30_000),
        ("PT1H", 3_600_000),
        ("  PT10M ", 600_000),
    ] {
        assert_eq!(
            bound("maxLifetime", written).max_lifetime,
            Some(ms(millis)),
            "{written}"
        );
    }
}

#[test]
fn all_four_read_from_yaml_too() {
    let path = std::env::temp_dir().join(format!(
        "ekbatan-durations-ported-{}.yaml",
        std::process::id()
    ));
    std::fs::write(
        &path,
        "
ekbatan:
  sharding:
    default-shard: { group: 0, member: 0 }
    groups:
      - group: 0
        name: g
        members:
          - member: 0
            configs:
              primary-config:
                url: postgres://localhost:5432/db
                username: app
                idleTimeout: PT10M
                poolTimeout: PT5S
                maxLifetime: PT20M
                leakDetectionThreshold: PT1M
",
    )
    .unwrap();
    let config = EkbatanConfig::load_with_env(&path, &|_| None);
    std::fs::remove_file(&path).unwrap();
    let sharding = config.unwrap().sharding.unwrap();
    let primary = sharding
        .member(ShardIdentifier::DEFAULT)
        .unwrap()
        .primary_config();

    assert_eq!(primary.idle_timeout, Some(ms(600_000)));
    assert_eq!(primary.pool_timeout, Some(ms(5_000)));
    assert_eq!(primary.max_lifetime, Some(ms(1_200_000)));
    assert_eq!(primary.leak_detection_threshold, Some(ms(60_000)));
}

/// Differs: Java's config holds 30000; Rust's holds none, and the pool waits 30 seconds
/// (`data_source_config_ported.rs` runs it).
#[test]
fn a_configuration_without_a_pool_timeout_gets_30_seconds() {
    assert_eq!(bound("idleTimeout", "PT10M").pool_timeout, None);
}

/// Differs: Java's config holds 1800000; Rust's holds none, and the pool applies 30 minutes.
#[test]
fn a_configuration_without_a_max_lifetime_gets_30_minutes() {
    assert_eq!(bound("idleTimeout", "PT10M").max_lifetime, None);
}

/// Differs: Java tells what the number written meant ("60000 is PT1M", "-5 is PT-0.005S");
/// Rust gives the same example, "600000 is PT10M", whatever the number, and reads `1e3` as
/// other text, without the hint.
#[test]
fn a_bare_number_is_refused_with_what_it_used_to_mean() {
    let hint = format!(
        "{AT}.idle_timeout must be an ISO-8601 duration such as PT10M; a bare number is refused \
         (it used to mean milliseconds: 600000 is PT10M)"
    );
    for written in ["600000", "60000", "0", "-5", "+5", "1.5"] {
        assert_eq!(refused("idleTimeout", json!(written)), hint, "{written}");
    }
    assert_eq!(
        refused("idleTimeout", json!("1e3")),
        format!("{AT}.idle_timeout must be an ISO-8601 duration such as PT10M")
    );
}

/// Differs: Java's poolTimeout never took a number, so its message has no old meaning; Rust's
/// pool wait was `connection_timeout`, in milliseconds, until 2026-12-16, and says so.
#[test]
fn a_bare_pool_timeout_is_refused_without_an_old_meaning() {
    for written in [
        json!("30000"),
        json!("30"),
        json!("0"),
        json!(30_000),
        json!(30),
    ] {
        assert_eq!(
            refused("poolTimeout", written.clone()),
            format!(
                "{AT}.pool_timeout must be an ISO-8601 duration such as PT30S; a bare number is \
                 refused (it used to mean milliseconds: 30000 is PT30S)"
            ),
            "{written}"
        );
    }
}

/// Java's words, the key by its path.
#[test]
fn a_bare_max_lifetime_is_refused_without_an_old_meaning() {
    for written in [json!("1800000"), json!("1800"), json!("0"), json!(1_800)] {
        assert_eq!(
            refused("maxLifetime", written.clone()),
            format!(
                "{AT}.max_lifetime must be an ISO-8601 duration such as PT30M; a bare number is \
                 refused"
            ),
            "{written}"
        );
    }
}

/// Differs: Java, "leakDetectionThreshold must be an ISO-8601 duration such as PT1M; a bare
/// number is refused (it used to mean milliseconds: 60000 is PT1M)".
#[test]
fn a_number_written_as_a_number_is_refused_too() {
    assert_eq!(
        refused("leakDetectionThreshold", json!(60_000)),
        format!(
            "{AT}.leak_detection_threshold must be an ISO-8601 duration such as PT30S, or PT0S \
             for off; a bare number is refused (it used to mean milliseconds: 30000 is PT30S)"
        )
    );
}

/// Differs: Java ends "..., but was '<the text>'"; no Rust message repeats a value.
#[test]
fn text_that_is_not_an_iso_duration_is_refused_without_the_bare_number_hint() {
    for written in ["5s", "10m", "abc", "10 minutes", "600000ms", "P1W", "PT"] {
        let message = refused("idleTimeout", json!(written));
        assert_eq!(
            message,
            format!("{AT}.idle_timeout must be an ISO-8601 duration such as PT10M"),
            "{written}"
        );
        assert!(!message.contains("bare number"), "{written}: {message}");
    }
}

/// Differs: Java refuses a duration that isn't whole milliseconds; Rust keeps it as written.
#[test]
fn a_fraction_of_a_millisecond_is_refused_not_rounded() {
    assert_eq!(
        bound("idleTimeout", "PT0.0005S").idle_timeout,
        Some(Duration::from_micros(500))
    );
    assert_eq!(
        bound("idleTimeout", "PT1.0000001S").idle_timeout,
        Some(Duration::new(1, 100))
    );
}

/// Differs: Java refuses a duration past a `long` of milliseconds; Rust's `Duration` holds it,
/// and a pool given it in every one of the four settings lends and takes back connections
/// (below, on SQLite).
#[test]
fn a_duration_too_long_for_milliseconds_is_refused() {
    assert_eq!(
        bound("idleTimeout", "PT10000000000000000S").idle_timeout,
        Some(Duration::from_secs(10_000_000_000_000_000))
    );
}

/// Differs: Java reads a blank value as left out; Rust refuses it, naming the key.
#[test]
fn a_blank_value_leaves_the_setting_unset() {
    for written in ["", "   "] {
        for (key, shown, example) in [
            ("idleTimeout", "idle_timeout", "PT10M"),
            ("poolTimeout", "pool_timeout", "PT30S"),
            ("maxLifetime", "max_lifetime", "PT30M"),
            (
                "leakDetectionThreshold",
                "leak_detection_threshold",
                "PT30S, or PT0S for off",
            ),
        ] {
            assert_eq!(
                refused(key, json!(written)),
                format!("{AT}.{shown} must be an ISO-8601 duration such as {example}"),
                "{key}={written:?}"
            );
        }
    }
}

/// A negative idle timeout: Java's words. Leak detection of one second: Java refuses it, below
/// Hikari's two seconds; Rust takes it (differs).
#[test]
fn the_range_rules_stay_as_they_were() {
    assert_eq!(
        refused("idleTimeout", json!("-PT1S")),
        format!("{AT}.idle_timeout cannot be negative")
    );
    assert_eq!(
        bound("leakDetectionThreshold", "PT1S").leak_detection_threshold,
        Some(ms(1_000))
    );
}

/// Zero: Java's words. 249 ms: Java refuses it, below HikariCP's floor; Rust takes it (differs).
#[test]
fn the_pool_timeout_range_holds_for_configuration_too() {
    assert_eq!(
        refused("poolTimeout", json!("PT0S")),
        format!("{AT}: pool_timeout must be more than zero (left out, it is 30 seconds)")
    );
    assert_eq!(bound("poolTimeout", "PT0.249S").pool_timeout, Some(ms(249)));
    assert_eq!(bound("poolTimeout", "PT0.25S").pool_timeout, Some(ms(250)));
}

/// Differs in three places: Java's zero message ends "write a long duration such as P30D", a
/// negative one gets the same, and 29.999 seconds is refused, below HikariCP's floor. Rust:
/// "write a long one, such as P30D", "cannot be negative", and 29.999 seconds taken.
#[test]
fn the_max_lifetime_range_holds_for_configuration_too() {
    assert_eq!(
        refused("maxLifetime", json!("PT0S")),
        format!(
            "{AT}: max_lifetime must be more than zero (left out, it is 30 minutes); for \
             practically no limit, write a long one, such as P30D"
        )
    );
    assert_eq!(
        refused("maxLifetime", json!("-PT30M")),
        format!("{AT}.max_lifetime cannot be negative")
    );
    assert_eq!(
        bound("maxLifetime", "PT29.999S").max_lifetime,
        Some(ms(29_999))
    );
    assert_eq!(bound("maxLifetime", "PT30S").max_lifetime, Some(ms(30_000)));
    assert_eq!(
        bound("maxLifetime", "P30D").max_lifetime,
        Some(ms(2_592_000_000))
    );
}

/// Differs in words: Java, "connectionTimeout is HikariCP's name for this setting; write
/// poolTimeout (pool-timeout) instead".
#[test]
fn hikaris_name_for_the_pool_timeout_is_refused_with_a_pointer_to_ekbatans() {
    for written in ["PT5S", "30000", ""] {
        assert_eq!(
            refused("connectionTimeout", json!(written)),
            format!(
                "{AT}.connectionTimeout means nothing here; rename it to pool_timeout, the wait \
                 for a connection from the pool"
            ),
            "{written}"
        );
    }
}

/// Found on the way: no duration is too long for the pool. Each of the four set to
/// 10000000000000000 seconds, a SQLite pool lends a connection, takes it back and lends again.
#[tokio::test(flavor = "multi_thread")]
async fn a_pool_takes_a_duration_of_any_length_in_each_setting() {
    let file = std::env::temp_dir().join(format!(
        "ekbatan-durations-ported-{}.db",
        std::process::id()
    ));
    let huge = Duration::from_secs(10_000_000_000_000_000);
    let mut config =
        DataSourceConfig::new(Dialect::Sqlite, format!("sqlite://{}", file.display()), 1);
    config.idle_timeout = Some(huge);
    config.pool_timeout = Some(huge);
    config.max_lifetime = Some(huge);
    config.leak_detection_threshold = Some(huge);
    config.validate().unwrap();
    let provider = ConnectionProvider::from_config(&config).unwrap();
    for _ in 0..2 {
        let connection = provider.acquire().await.unwrap();
        drop(connection);
    }
    provider.close().await;
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
}
