//! Java's `DataSourceConfigValidationTest` (ekbatan-core), case for case.
//!
//! Java's builder takes the pool's numbers as `int` and `long` milliseconds; Rust's
//! `DataSourceConfig` holds `u32` and `Duration`, which can't be negative, so a negative number
//! can only come from a config file. Those cases are read from a config tree (what a YAML, TOML
//! or JSON file becomes), as an app's settings arrive. The rest build the config in code and
//! call `validate()`, as Java's builder checks in `build()`.
//!
//! Messages name Rust's settings (`pool_timeout`, Rust's default spelling since EKB-0162) where
//! Java's name its own (`poolTimeout`). HikariCP's floors (250 ms for the pool's wait, 30
//! seconds for a connection's age, 2 seconds for leak detection) are Java's alone: no HikariCP
//! runs here, and Rust takes any duration above zero. Those cases are "differs" in
//! docs/JAVA-TESTS-LEDGER.md and pinned here as Rust behaves.

use std::time::Duration;

use diesel::sql_types::Integer;
use ekbatan::aio::AsyncTransactionManager;
use ekbatan::{
    ConnectionProvider, DataSourceConfig, Dialect, EkbatanConfig, Error, ShardIdentifier,
};
use serde_json::{Map, Value, json};

/// Java's `valid()`: a PostgreSQL URL with a login, the rest left out.
fn valid() -> DataSourceConfig {
    let mut config = DataSourceConfig::new(Dialect::Postgres, "postgres://localhost:5432/db", 10);
    config.username = Some("app".to_owned());
    config.password = Some("secret".to_owned());
    config
}

/// `valid()` changed by `change`, then validated: the message it was refused with.
fn refused(change: impl FnOnce(&mut DataSourceConfig)) -> String {
    let mut config = valid();
    change(&mut config);
    match config.validate() {
        Err(Error::Config(message)) => message,
        other => panic!("expected Error::Config, got {other:?}"),
    }
}

fn accepted(change: impl FnOnce(&mut DataSourceConfig)) -> DataSourceConfig {
    let mut config = valid();
    change(&mut config);
    config.validate().unwrap();
    config
}

/// Where a datasource's keys are, as a refusal names them.
const AT: &str = "ekbatan.sharding.groups[0].members[0].configs.primary_config";

/// A config file's one datasource, `fields` beside its URL, as the reader gets it.
fn from_file(fields: Value) -> Result<DataSourceConfig, Error> {
    let mut datasource: Map<String, Value> = fields.as_object().unwrap().clone();
    datasource.insert("url".to_owned(), json!("postgres://localhost:5432/db"));
    let tree = json!({ "ekbatan": { "sharding": {
        "defaultShard": { "group": 0, "member": 0 },
        "groups": [{ "name": "g", "members": [{ "configs": { "primaryConfig": datasource } }] }]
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

fn refused_in_file(fields: Value) -> String {
    match from_file(fields) {
        Err(Error::Config(message)) => message,
        other => panic!("expected Error::Config, got {other:?}"),
    }
}

fn ms(millis: u64) -> Duration {
    Duration::from_millis(millis)
}

#[test]
fn should_reject_a_pool_that_can_never_serve_a_connection() {
    assert_eq!(
        refused(|c| c.maximum_pool_size = 0),
        "maximum_pool_size must be at least 1"
    );
}

/// In code a `u32` can't be negative; from a file, -1 is refused naming the key, in other words
/// than Java's "maximumPoolSize must be at least 1".
#[test]
fn should_reject_a_negative_pool_size() {
    assert_eq!(
        refused_in_file(json!({ "maximumPoolSize": -1 })),
        format!("{AT}.maximum_pool_size must be a whole number")
    );
}

#[test]
fn should_reject_a_minimum_idle_above_the_maximum() {
    assert_eq!(
        refused(|c| {
            c.maximum_pool_size = 5;
            c.minimum_idle = Some(10);
        }),
        "minimum_idle cannot exceed maximum_pool_size (5)"
    );
}

/// From a file only, as the pool size; Java says "minimumIdle cannot be negative".
#[test]
fn should_reject_a_negative_minimum_idle() {
    assert_eq!(
        refused_in_file(json!({ "minimumIdle": -1 })),
        format!("{AT}.minimum_idle must be a whole number")
    );
}

/// From a file only: a negative ISO-8601 duration. Java says "idleTimeout cannot be negative".
#[test]
fn should_reject_a_negative_idle_timeout() {
    assert_eq!(
        refused_in_file(json!({ "idleTimeout": "PT-0.001S" })),
        format!("{AT}.idle_timeout cannot be negative")
    );
}

/// Java's three values: 0 in code, the negative two from a file.
#[test]
fn should_reject_a_pool_timeout_that_is_not_more_than_zero() {
    assert_eq!(
        refused(|c| c.pool_timeout = Some(Duration::ZERO)),
        "pool_timeout must be more than zero (left out, it is 30 seconds)"
    );
    for negative in ["PT-0.001S", "PT-30S"] {
        assert_eq!(
            refused_in_file(json!({ "poolTimeout": negative })),
            format!("{AT}.pool_timeout cannot be negative"),
            "{negative}"
        );
    }
}

/// Differs: Java refuses 1, 100 and 249 ms, HikariCP's floor being 250 ms; Rust takes them.
#[test]
fn should_reject_a_pool_timeout_below_hikaris_floor() {
    for millis in [1, 100, 249] {
        let config = accepted(|c| c.pool_timeout = Some(ms(millis)));
        assert_eq!(config.pool_timeout, Some(ms(millis)));
    }
}

#[test]
fn should_accept_a_pool_timeout_from_hikaris_floor_up() {
    for millis in [250, 1_000, 30_000] {
        let config = accepted(|c| c.pool_timeout = Some(ms(millis)));
        assert_eq!(config.pool_timeout, Some(ms(millis)));
    }
}

/// Differs in where the default lives: Java's config holds 30000 ms when left out; Rust's holds
/// none, and the pool waits 30 seconds: a SQLite pool of one, its connection held by a
/// transaction, fails the next statement after 30 seconds, naming the setting.
#[tokio::test(flavor = "multi_thread")]
async fn a_pool_timeout_left_out_is_ekbatans_own_30_seconds() {
    assert_eq!(valid().pool_timeout, None);
    assert_eq!(from_file(json!({})).unwrap().pool_timeout, None);

    let file = std::env::temp_dir().join(format!(
        "ekbatan-pool-timeout-{}-{}.db",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    let config = DataSourceConfig::new(Dialect::Sqlite, format!("sqlite://{}", file.display()), 1);
    assert_eq!(config.pool_timeout, None);
    let provider = ConnectionProvider::from_config(&config).unwrap();
    let manager = AsyncTransactionManager::new(ShardIdentifier::DEFAULT, provider.clone(), None);
    let held = manager.begin().await.unwrap();
    let started = std::time::Instant::now();
    let starved = provider
        .db()
        .get_result::<i32, _>(diesel::select(diesel::dsl::sql::<Integer>("1")))
        .await;
    let waited = started.elapsed();
    drop(held);
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", file.display()));
    }
    let message = starved.unwrap_err().to_string();
    assert!(
        message
            .ends_with("timed out waiting for a connection from the pool after 30s (pool_timeout)"),
        "{message}"
    );
    assert!(
        waited >= Duration::from_secs(29) && waited < Duration::from_secs(40),
        "{waited:?}"
    );
}

/// Java's three values: 0 in code, the negative two from a file. Java's message ends "write a
/// long duration such as P30D"; Rust's "write a long one, such as P30D".
#[test]
fn should_reject_a_max_lifetime_that_is_not_more_than_zero() {
    assert_eq!(
        refused(|c| c.max_lifetime = Some(Duration::ZERO)),
        "max_lifetime must be more than zero (left out, it is 30 minutes); for practically no \
         limit, write a long one, such as P30D"
    );
    for negative in ["PT-0.001S", "PT-30M"] {
        assert_eq!(
            refused_in_file(json!({ "maxLifetime": negative })),
            format!("{AT}.max_lifetime cannot be negative"),
            "{negative}"
        );
    }
}

/// Differs: Java refuses 1 ms, 10 s and 29.999 s, HikariCP's floor being 30 seconds; Rust takes
/// them.
#[test]
fn should_reject_a_max_lifetime_below_hikaris_floor() {
    for millis in [1, 10_000, 29_999] {
        let config = accepted(|c| c.max_lifetime = Some(ms(millis)));
        assert_eq!(config.max_lifetime, Some(ms(millis)));
    }
}

#[test]
fn should_accept_a_max_lifetime_from_hikaris_floor_up() {
    for millis in [30_000, 600_000, 1_800_000, 2_592_000_000] {
        let config = accepted(|c| c.max_lifetime = Some(ms(millis)));
        assert_eq!(config.max_lifetime, Some(ms(millis)));
    }
}

/// Differs in where the default lives, as the pool timeout's: none in the config, 30 minutes
/// applied by the pool.
#[test]
fn a_max_lifetime_left_out_is_30_minutes() {
    assert_eq!(valid().max_lifetime, None);
    assert_eq!(from_file(json!({})).unwrap().max_lifetime, None);
}

#[test]
fn should_accept_zero_as_leak_detection_disabled() {
    let config = accepted(|c| c.leak_detection_threshold = Some(Duration::ZERO));

    assert_eq!(config.leak_detection_threshold, Some(Duration::ZERO));
}

#[test]
fn should_accept_a_leak_detection_threshold_hikari_will_honour() {
    accepted(|c| c.leak_detection_threshold = Some(ms(2_000)));
}

/// Differs: Java refuses 1000 ms, Hikari turning detection off below 2 seconds; Rust takes it,
/// and warns about a connection held longer (`persistence/connect.rs`, `LeakWatch`).
#[test]
fn should_reject_a_leak_detection_threshold_hikari_would_silently_disable() {
    let config = accepted(|c| c.leak_detection_threshold = Some(ms(1_000)));

    assert_eq!(config.leak_detection_threshold, Some(ms(1_000)));
}

/// From a file only; Java says "leakDetectionThreshold must be 0 (disabled) or at least 2000 ms;
/// Hikari disables anything smaller".
#[test]
fn should_reject_a_negative_leak_detection_threshold() {
    assert_eq!(
        refused_in_file(json!({ "leakDetectionThreshold": "PT-1S" })),
        format!("{AT}.leak_detection_threshold cannot be negative")
    );
}

/// Java's defaults, as a config file with only a URL gives them: a pool of 10, nothing else set.
#[test]
fn should_still_build_with_defaults_untouched() {
    let config = from_file(json!({})).unwrap();

    assert_eq!(config.maximum_pool_size, 10);
    assert_eq!(config.minimum_idle, None);
    assert_eq!(config.idle_timeout, None);
    assert_eq!(config.pool_timeout, None);
    assert_eq!(config.max_lifetime, None);
    assert_eq!(config.leak_detection_threshold, None);
}

// ---- found on the way

/// A pool size or idle minimum past `u32` in a config file was cut to its low 32 bits:
/// 4294967297 read as a pool of 1, 4294967306 as 10, and 4294967296 was refused for being under
/// 1. Java's Jackson refuses a number past an `int`. Now refused, naming the key and the range.
#[test]
fn a_pool_size_past_32_bits_is_refused_not_cut_down() {
    for size in [4_294_967_296u64, 4_294_967_297, 4_294_967_306] {
        assert_eq!(
            refused_in_file(json!({ "maximumPoolSize": size })),
            format!("{AT}.maximum_pool_size must be between 0 and 4294967295"),
            "{size}"
        );
        assert_eq!(
            refused_in_file(json!({ "minimumIdle": size })),
            format!("{AT}.minimum_idle must be between 0 and 4294967295"),
            "{size}"
        );
    }
    let largest = from_file(json!({ "maximumPoolSize": 4_294_967_295u64 })).unwrap();
    assert_eq!(largest.maximum_pool_size, u32::MAX);
}
