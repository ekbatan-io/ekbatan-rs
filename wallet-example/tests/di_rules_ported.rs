//! Java's DI modules' configuration tests, ported where they check a rule Rust's config-file
//! reader has too: Spring's, Quarkus's and Micronaut's `EkbatanCoreConfigurationTest`, Quarkus's
//! `EkbatanPropertyNameInterceptorTest` and `EkbatanPropertiesTest`, Micronaut's
//! `EkbatanPropertiesTest`, and the key-spelling test of the Micronaut integration module
//! (`EkbatanMicronautKeySpellingTest`), and the starters' integration case of a time with an
//! offset reaching a handler. Each case keeps Java's name; a case the three modules share is one
//! function here.
//!
//! Java's DI modules read flat properties (`ekbatan.sharding.groups[0]...`) or YAML into the
//! same `ShardingConfig`; Rust reads a config file, or the JSON tree a file becomes, with
//! `EkbatanConfig`. Java's datasources name their URL `jdbcUrl` and hold a JDBC URL; Rust's are
//! `url` and `postgres://...`, so each tree here writes Rust's form. The rest of every tree is
//! Java's, values as text where Java's properties hold text.
//!
//! Where Rust reads the same input another way, the case pins what Rust does, and
//! docs/JAVA-TESTS-LEDGER.md (part di-streaming) gives Java's output beside it. No database:
//! every case reads a tree or a file; a registry built from a layout opens no connection.

use std::path::PathBuf;
use std::time::Duration;

use ekbatan::distributed_jobs::JobsConfig;
use ekbatan::local_event_handler::LocalEventHandlerConfig;
use ekbatan::{DatabaseRegistry, EkbatanConfig, ShardIdentifier, ShardingConfig};
use serde_json::{Value, json};

// ------------------------------------------------------------------------------------- helpers

/// The environment a tree is read with: only these variables are set.
fn env<'a>(vars: &'a [(&'a str, &'a str)]) -> impl Fn(&str) -> Option<String> + 'a {
    move |name| {
        vars.iter()
            .find(|(n, _)| *n == name)
            .map(|(_, v)| (*v).to_owned())
    }
}

fn read(tree: &Value) -> Result<EkbatanConfig, ekbatan::Error> {
    EkbatanConfig::from_tree_with_env(tree, &env(&[]))
}

fn refused(tree: &Value) -> String {
    match read(tree) {
        Ok(_) => panic!("read: {tree}"),
        Err(error) => error.to_string(),
    }
}

fn layout(tree: &Value) -> ShardingConfig {
    read(tree).unwrap().sharding.unwrap()
}

/// Java's one-shard fixture (`minimalCamelCase`), its datasource written Rust's way.
fn minimal() -> Value {
    json!({ "ekbatan": { "sharding": {
        "defaultShard": { "group": "0", "member": "0" },
        "groups": [{ "group": "0", "name": "default", "members": [{ "member": "0", "configs": {
            "primaryConfig": { "url": "postgres://h/db", "username": "u", "password": "p" }
        }}]}]
    }}})
}

/// The fixture's one datasource, as a JSON pointer.
const PRIMARY: &str = "/ekbatan/sharding/groups/0/members/0/configs/primaryConfig";

/// `minimal()` with `key` set to `value` in its datasource.
fn with_primary(key: &str, value: Value) -> Value {
    let mut tree = minimal();
    tree.pointer_mut(PRIMARY).unwrap()[key] = value;
    tree
}

/// `minimal()` with `key` set to `value` in its datasource's driver settings, the settings'
/// key written `container`.
fn with_driver_setting(container: &str, name: &str, value: &str) -> Value {
    with_primary(container, json!({ name: value }))
}

/// The `ekbatan` section `{ key: section }`, read as the app reads its local event handler.
fn handler_section(key: &str, section: Value) -> Result<LocalEventHandlerConfig, ekbatan::Error> {
    let mut tree = json!({ "ekbatan": {} });
    tree["ekbatan"][key] = section;
    let config = read(&tree)?;
    match config.local_event_handler {
        Some(section) => LocalEventHandlerConfig::from_value(&section),
        None => Ok(LocalEventHandlerConfig::default()),
    }
}

/// The `ekbatan.jobs` section, read as the app reads it.
fn jobs_section(section: Value) -> Result<JobsConfig, ekbatan::Error> {
    let config = read(&json!({ "ekbatan": { "jobs": section } }))?;
    JobsConfig::from_value(&config.jobs.unwrap())
}

fn message<T: std::fmt::Debug>(result: Result<T, ekbatan::Error>) -> String {
    result.unwrap_err().to_string()
}

const PATH: &str = "invalid configuration: ekbatan.sharding.groups[0].members[0].configs.\
                    primary_config";

/// A file holding `text`, removed when dropped.
struct TempFile(PathBuf);

impl TempFile {
    fn new(name: &str, text: &str) -> TempFile {
        let path = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("di-rules-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        TempFile(path)
    }

    fn load(&self) -> Result<EkbatanConfig, ekbatan::Error> {
        EkbatanConfig::load(&self.0)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Java's one-shard `application.yml` (Micronaut's `withPrimarySetting`), its datasource with
/// `setting` too, a line of YAML.
fn yaml_with_primary_setting(setting: &str) -> String {
    format!(
        "ekbatan:\n  sharding:\n    defaultShard:\n      group: 0\n      member: 0\n    groups:\n      \
         - group: 0\n        name: default\n        members:\n          - member: 0\n            \
         configs:\n              primaryConfig:\n                url: postgres://h/db\n                \
         {setting}\n"
    )
}

// ------------------------------------------------- Spring's top-level cases (and their twins)

/// A URL carrying a password is refused, the message naming the problem and never the value:
/// neither what it prints nor its debug form holds the password.
#[test]
fn a_url_carrying_a_password_fails_without_ever_printing_it() {
    let tree = with_primary(
        "url",
        json!("postgres://primary:5432/db?password=Zq7-secret-in-the-url"),
    );
    let error = read(&tree).unwrap_err();
    let (shown, debug) = (error.to_string(), format!("{error:?}"));
    assert!(shown.contains("carries the login password"), "{shown}");
    assert!(!shown.contains("Zq7-secret-in-the-url"), "{shown}");
    assert!(!debug.contains("Zq7-secret-in-the-url"), "{debug}");
    println!("a_url_carrying_a_password_fails_without_ever_printing_it: {shown}");
}

/// Spring's sharded layout: a group, a named member, its primary config's URL, login and pool.
#[test]
fn should_build_sharding_config_bean_from_properties() {
    let tree = json!({ "ekbatan": { "sharding": {
        "defaultShard": { "group": "0", "member": "0" },
        "groups": [{ "group": "0", "name": "global", "members": [{
            "member": "0", "name": "global-eu-1", "configs": { "primaryConfig": {
                "url": "postgres://primary:5432/db", "username": "app", "password": "secret",
                "maximumPoolSize": "20"
            }}
        }]}]
    }}});
    let layout = layout(&tree);
    assert_eq!(layout.groups.len(), 1);
    let member = &layout.groups[0].members[0];
    assert_eq!(member.name.as_deref(), Some("global-eu-1"));
    let primary = member.primary_config();
    assert_eq!(primary.url, "postgres://primary:5432/db");
    assert_eq!(primary.maximum_pool_size, 20);
    assert_eq!(primary.dialect, ekbatan::Dialect::Postgres);
}

/// Every key in kebab-case, the config's name too: it is held under `primaryConfig`.
#[test]
fn should_accept_all_kebab_case_sharding_keys() {
    let tree = json!({ "ekbatan": { "sharding": {
        "default-shard": { "group": "0", "member": "0" },
        "groups": [{ "group": "0", "name": "global", "members": [{
            "member": "0", "name": "global-eu-1", "configs": { "primary-config": {
                "url": "postgres://primary:5432/db", "username": "app", "password": "secret",
                "maximum-pool-size": "20"
            }}
        }]}]
    }}});
    let layout = layout(&tree);
    let names: Vec<&str> = layout.groups[0].members[0]
        .configs
        .iter()
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(names, ["primaryConfig"]);
    let primary = layout.groups[0].members[0].primary_config();
    assert_eq!(primary.url, "postgres://primary:5432/db");
    assert_eq!(primary.maximum_pool_size, 20);
}

/// Kebab-case beside camelCase in one tree: the same layout.
#[test]
fn should_accept_mixed_kebab_and_camel_case_sharding_keys() {
    let tree = json!({ "ekbatan": { "sharding": {
        "default-shard": { "group": "0", "member": "0" },
        "groups": [{ "group": "0", "name": "global", "members": [{
            "member": "0", "configs": { "primary-config": {
                "url": "postgres://primary:5432/db", "username": "app", "password": "secret",
                "maximum-pool-size": "20"
            }}
        }]}]
    }}});
    let layout = layout(&tree);
    assert_eq!(layout.groups[0].members[0].configs[0].0, "primaryConfig");
    let primary = layout.groups[0].members[0].primary_config();
    assert_eq!(primary.url, "postgres://primary:5432/db");
    assert_eq!(primary.maximum_pool_size, 20);
}

/// Java keeps pgjdbc's driver settings (`ApplicationName`, `ha.enableJMX`, `keyStorePassword`)
/// under `dataSourceProperties`. Rust's PostgreSQL driver is tokio-postgres, which reads libpq's
/// names: each of Java's is refused when the file is read, naming it. libpq's names are read
/// under the same key, as written.
#[test]
fn should_read_driver_settings_under_the_camel_case_key() {
    for name in ["ApplicationName", "ha.enableJMX", "keyStorePassword"] {
        let shown = refused(&with_driver_setting("dataSourceProperties", name, "x"));
        assert_eq!(
            shown,
            format!(
                "{PATH}: data_source_properties '{name}' is not a setting read for PostgreSQL: \
                 Ekbatan reads sslmode, sslrootcert, sslcert, sslkey, statement-cache-capacity, \
                 application_name, options, connect_timeout, and tokio-postgres (the driver) \
                 reads libpq's names, such as target_session_attrs and keepalives. Names are \
                 case-sensitive."
            ),
            "{name}"
        );
        println!("should_read_driver_settings_under_the_camel_case_key: {shown}");
    }
    let tree = with_primary(
        "dataSourceProperties",
        json!({ "application_name": "orders", "target_session_attrs": "read-write" }),
    );
    let primary = layout(&tree).groups[0].members[0].primary_config().clone();
    assert_eq!(
        primary.data_source_properties,
        [
            ("application_name".to_owned(), "orders".to_owned()),
            ("target_session_attrs".to_owned(), "read-write".to_owned()),
        ]
    );
}

/// The settings' key is read in any spelling; the names inside it are the driver's and are kept
/// exactly as written. Java's names are pgjdbc's, each refused here as above; Spring's placeholder
/// form (`${NAME:fallback}`) is refused, as everywhere, without showing the fallback. With names
/// Rust's drivers read (libpq's, Ekbatan's own kebab-case one, a SQLite PRAGMA in capitals),
/// nothing is renamed, and a shell-form placeholder fills a value.
#[test]
fn should_keep_driver_setting_names_exactly_as_written() {
    for name in [
        "keyStorePassword",
        "ApplicationName",
        "ha.enableJMX",
        "a",
        "a.b",
        "kms.region",
        "connectionAttributes",
        "sslpassword",
    ] {
        let shown = refused(&with_driver_setting("data-source-properties", name, "1"));
        assert!(
            shown.starts_with(&format!(
                "{PATH}: data_source_properties '{name}' is not a setting read for PostgreSQL"
            )),
            "{name}: {shown}"
        );
    }
    let spring = refused(&with_driver_setting(
        "data-source-properties",
        "application_name",
        "${EKBATAN_TEST_KEY_PASSWORD:k3y-from-default}",
    ));
    assert!(spring.contains("Spring's form"), "{spring}");
    assert!(!spring.contains("k3y-from-default"), "{spring}");
    println!("should_keep_driver_setting_names_exactly_as_written: {spring}");

    let mut tree = with_primary(
        "data-source-properties",
        json!({
            "application_name": "${APP_NAME:-orders}",
            "statement-cache-capacity": "50",
            "options": "-c statement_timeout=4321"
        }),
    );
    tree.pointer_mut(PRIMARY)
        .unwrap()
        .as_object_mut()
        .unwrap()
        .remove("password");
    let primary = layout(&tree).groups[0].members[0].primary_config().clone();
    let mut settings = primary.data_source_properties.clone();
    settings.sort();
    assert_eq!(
        settings,
        [
            ("application_name".to_owned(), "orders".to_owned()),
            ("options".to_owned(), "-c statement_timeout=4321".to_owned()),
            ("statement-cache-capacity".to_owned(), "50".to_owned()),
        ]
    );
    assert_eq!(primary.password, None);

    // SQLite reads a PRAGMA's name in any letter case; the name is kept as written. (SQLite has
    // no login: no username or password.)
    let mut sqlite = minimal();
    *sqlite.pointer_mut(PRIMARY).unwrap() = json!({
        "url": "sqlite:///tmp/di-rules.db",
        "data-source-properties": { "Cache_Size": "-2000" }
    });
    let primary = layout(&sqlite).groups[0].members[0]
        .primary_config()
        .clone();
    assert_eq!(
        primary.data_source_properties,
        [("Cache_Size".to_owned(), "-2000".to_owned())]
    );
}

/// Java's DI modules fail to start without `ekbatan.sharding`. Rust's reader wants the `ekbatan`
/// section; without `sharding` in it the config reads, with no layout, and the app decides.
#[test]
fn should_fail_fast_when_sharding_prefix_is_absent() {
    assert_eq!(
        refused(&json!({})),
        "invalid configuration: the config has no ekbatan section"
    );
    let config = read(&json!({ "ekbatan": { "namespace": "orders" } })).unwrap();
    assert!(config.sharding.is_none());
    println!("should_fail_fast_when_sharding_prefix_is_absent: sharding is None");
}

// ------------------------------------------------------------- Quarkus's and Micronaut's nests

mod casing {
    use super::*;

    #[test]
    fn binds_all_camel_case_keys() {
        let layout = layout(&minimal());
        let (name, primary) = &layout.groups[0].members[0].configs[0];
        assert_eq!(name, "primaryConfig");
        assert_eq!(primary.url, "postgres://h/db");
        assert_eq!(primary.username.as_deref(), Some("u"));
        assert_eq!(primary.password.as_deref(), Some("p"));
    }

    #[test]
    fn binds_all_kebab_case_keys() {
        let tree = json!({ "ekbatan": { "sharding": {
            "default-shard": { "group": "0", "member": "0" },
            "groups": [{ "group": "0", "name": "default", "members": [{ "member": "0",
                "configs": { "primary-config": {
                    "url": "postgres://h/db", "username": "u", "password": "p"
                }}
            }]}]
        }}});
        let layout = layout(&tree);
        let (name, primary) = &layout.groups[0].members[0].configs[0];
        assert_eq!(name, "primaryConfig");
        assert_eq!(primary.url, "postgres://h/db");
    }

    /// camelCase config name, kebab-case keys inside it.
    #[test]
    fn binds_mixed_camel_and_kebab_case_in_same_tree() {
        let tree = json!({ "ekbatan": { "sharding": {
            "defaultShard": { "group": "0", "member": "0" },
            "groups": [{ "group": "0", "name": "default", "members": [{ "member": "0",
                "configs": { "primaryConfig": {
                    "url": "postgres://h/db", "username": "u", "password": "p",
                    "maximum-pool-size": "3"
                }}
            }]}]
        }}});
        let layout = layout(&tree);
        let primary = layout.groups[0].members[0].primary_config();
        assert_eq!(primary.url, "postgres://h/db");
        assert_eq!(primary.maximum_pool_size, 3);
    }

    /// Micronaut: the groups as a YAML list of maps, driver settings inside. Java's pgjdbc names
    /// and Spring's placeholder form are refused here, as in
    /// `should_keep_driver_setting_names_exactly_as_written`; libpq's names in the same shape
    /// are kept as written.
    #[test]
    fn keeps_driver_settings_written_inside_a_yaml_list() {
        let tree = |settings: Value| {
            json!({ "ekbatan": { "sharding": {
                "defaultShard": { "group": "0", "member": "0" },
                "groups": [{ "group": 0, "name": "default", "members": [{ "member": 0,
                    "configs": { "primary-config": {
                        "url": "postgres://h/db", "username": "u",
                        "data-source-properties": settings
                    }}
                }]}]
            }}})
        };
        let shown = refused(&tree(json!({ "ApplicationName": "orders" })));
        assert!(
            shown.contains("data_source_properties 'ApplicationName' is not a setting read"),
            "{shown}"
        );
        let shown = refused(&tree(json!({
            "application_name": "${EKBATAN_TEST_KEY_PASSWORD:k3y-from-default}"
        })));
        assert!(shown.contains("Spring's form"), "{shown}");
        let layout = layout(&tree(json!({
            "application_name": "orders",
            "keepalives_idle": "30"
        })));
        assert_eq!(
            layout.groups[0].members[0]
                .primary_config()
                .data_source_properties,
            [
                ("application_name".to_owned(), "orders".to_owned()),
                ("keepalives_idle".to_owned(), "30".to_owned()),
            ]
        );
    }
}

mod snake_case {
    use super::*;

    /// The settings' key in each spelling; with names PostgreSQL's driver reads, each kept as
    /// written. Java's set (capitals, a dot, a dash, an underscore) is pgjdbc's: each name but
    /// `sslmode` is refused here, the first named.
    fn driver_settings_under_every_container_spelling() {
        let settings = json!({
            "application_name": "orders",
            "sslmode": "require",
            "statement-cache-capacity": "50",
            "target_session_attrs": "any"
        });
        for container in [
            "dataSourceProperties",
            "data-source-properties",
            "data_source_properties",
        ] {
            let layout = layout(&with_primary(container, settings.clone()));
            let mut read = layout.groups[0].members[0]
                .primary_config()
                .data_source_properties
                .clone();
            read.sort();
            assert_eq!(
                read,
                [
                    ("application_name".to_owned(), "orders".to_owned()),
                    ("sslmode".to_owned(), "require".to_owned()),
                    ("statement-cache-capacity".to_owned(), "50".to_owned()),
                    ("target_session_attrs".to_owned(), "any".to_owned()),
                ],
                "{container}"
            );
            let java = json!({
                "ApplicationName": "orders",
                "ha.enableJMX": "jmx",
                "some-kebab-name": "kebab",
                "some_snake_name": "snake",
                "UPPER_NAME": "upper",
                "sslmode": "require"
            });
            let shown = refused(&with_primary(container, java));
            assert!(
                shown.contains("data_source_properties 'ApplicationName' is not a setting read"),
                "{container}: {shown}"
            );
            for name in [
                "ha.enableJMX",
                "some-kebab-name",
                "some_snake_name",
                "UPPER_NAME",
            ] {
                let shown = refused(&with_driver_setting(container, name, "x"));
                assert!(
                    shown.contains(&format!("data_source_properties '{name}' is not a setting")),
                    "{container}, {name}: {shown}"
                );
            }
        }
    }

    #[test]
    fn reads_driver_settings_from_a_properties_file_under_every_container_spelling() {
        driver_settings_under_every_container_spelling();
    }

    #[test]
    fn reads_driver_settings_inside_a_yaml_list_under_every_container_spelling() {
        driver_settings_under_every_container_spelling();
    }

    /// Two configs named in snake_case, each with its own driver setting: each held under its
    /// camelCase name (pgjdbc's `ApplicationName` is libpq's `application_name` here).
    #[test]
    fn a_snake_case_config_name_reads_like_the_kebab_case_one() {
        for container in [
            "dataSourceProperties",
            "data-source-properties",
            "data_source_properties",
        ] {
            let mut tree = json!({ "ekbatan": { "sharding": {
                "default_shard": { "group": "0", "member": "0" },
                "groups": [{ "group": "0", "name": "default", "members": [{ "member": "0",
                    "configs": {
                        "primary_config": { "url": "postgres://h/db", "maximum_pool_size": 7 },
                        "jobs_config": { "url": "postgres://h/jobs" }
                    }
                }]}]
            }}});
            let configs = "/ekbatan/sharding/groups/0/members/0/configs";
            tree.pointer_mut(&format!("{configs}/primary_config"))
                .unwrap()[container] = json!({ "application_name": "orders" });
            tree.pointer_mut(&format!("{configs}/jobs_config")).unwrap()[container] =
                json!({ "application_name": "orders-jobs" });
            let layout = layout(&tree);
            let member = &layout.groups[0].members[0];
            let mut names: Vec<&str> = member.configs.iter().map(|(n, _)| n.as_str()).collect();
            names.sort();
            assert_eq!(names, ["jobsConfig", "primaryConfig"], "{container}");
            assert_eq!(member.primary_config().url, "postgres://h/db");
            assert_eq!(member.primary_config().maximum_pool_size, 7);
            assert_eq!(
                member.primary_config().data_source_properties,
                [("application_name".to_owned(), "orders".to_owned())]
            );
            let jobs = member.config_for("jobsConfig").unwrap();
            assert_eq!(jobs.url, "postgres://h/jobs");
            assert_eq!(
                jobs.data_source_properties,
                [("application_name".to_owned(), "orders-jobs".to_owned())]
            );
        }
    }
}

mod optional_fields {
    use super::*;

    /// Java's `driverClassName` has no twin: the URL's scheme picks the driver.
    #[test]
    fn optional_data_source_fields_are_empty_when_absent() {
        let layout = layout(&minimal());
        let primary = layout.groups[0].members[0].primary_config();
        assert_eq!(primary.minimum_idle, None);
        assert_eq!(primary.idle_timeout, None);
        assert_eq!(primary.leak_detection_threshold, None);
    }

    fn bound(keys: [&str; 3]) {
        let mut tree = minimal();
        let primary = tree.pointer_mut(PRIMARY).unwrap();
        primary[keys[0]] = json!("2");
        primary[keys[1]] = json!("PT10M");
        primary[keys[2]] = json!("PT1M");
        let layout = layout(&tree);
        let primary = layout.groups[0].members[0].primary_config();
        assert_eq!(primary.minimum_idle, Some(2));
        assert_eq!(primary.idle_timeout, Some(Duration::from_secs(600)));
        assert_eq!(
            primary.leak_detection_threshold,
            Some(Duration::from_secs(60))
        );
    }

    #[test]
    fn optional_data_source_fields_are_bound_when_present() {
        bound(["minimumIdle", "idleTimeout", "leakDetectionThreshold"]);
    }

    #[test]
    fn optional_data_source_fields_bind_under_kebab_case_keys() {
        bound(["minimum-idle", "idle-timeout", "leak-detection-threshold"]);
    }

    #[test]
    fn optional_member_name_is_empty_when_absent() {
        assert_eq!(layout(&minimal()).groups[0].members[0].name, None);
    }

    #[test]
    fn optional_member_name_is_bound_when_present() {
        let mut tree = minimal();
        tree["ekbatan"]["sharding"]["groups"][0]["members"][0]["name"] = json!("primary-eu-west-1");
        assert_eq!(
            layout(&tree).groups[0].members[0].name.as_deref(),
            Some("primary-eu-west-1")
        );
    }
}

mod topology {
    use super::*;

    #[test]
    fn binds_multiple_named_configs_for_one_member() {
        let mut tree = minimal();
        tree["ekbatan"]["sharding"]["groups"][0]["members"][0]["configs"]["jobsConfig"] =
            json!({ "url": "postgres://h/db_jobs", "username": "uj", "password": "pj" });
        let layout = layout(&tree);
        let member = &layout.groups[0].members[0];
        let mut names: Vec<&str> = member.configs.iter().map(|(n, _)| n.as_str()).collect();
        names.sort();
        assert_eq!(names, ["jobsConfig", "primaryConfig"]);
        assert_eq!(member.primary_config().url, "postgres://h/db");
        let jobs = member.config_for("jobsConfig").unwrap();
        assert_eq!(jobs.url, "postgres://h/db_jobs");
        assert_eq!(jobs.username.as_deref(), Some("uj"));
    }

    #[test]
    fn binds_multi_group_multi_member_topology() {
        let groups: Vec<Value> = (0..2)
            .map(|g| {
                let members: Vec<Value> = (0..2)
                    .map(|m| {
                        json!({ "member": m.to_string(), "configs": { "primaryConfig": {
                            "url": format!("postgres://h/g{g}m{m}"),
                            "username": "u", "password": "p"
                        }}})
                    })
                    .collect();
                json!({ "group": g.to_string(), "name": format!("g{g}"), "members": members })
            })
            .collect();
        let tree = json!({ "ekbatan": { "sharding": {
            "defaultShard": { "group": "1", "member": "0" },
            "groups": groups
        }}});
        let layout = layout(&tree);
        assert_eq!(layout.default_shard, ShardIdentifier::new(1, 0));
        assert_eq!(layout.groups.len(), 2);
        assert_eq!(layout.groups[0].members.len(), 2);
        assert_eq!(layout.groups[1].members.len(), 2);
        assert_eq!(
            layout.groups[0].members[0].primary_config().url,
            "postgres://h/g0m0"
        );
        assert_eq!(
            layout.groups[1].members[1].primary_config().url,
            "postgres://h/g1m1"
        );
    }

    #[test]
    fn binds_array_indices_beyond_zero() {
        let members: Vec<Value> = (0..3)
            .map(|m| {
                json!({ "member": m.to_string(), "configs": { "primaryConfig": {
                    "url": format!("postgres://h/m{m}"), "username": "u", "password": "p"
                }}})
            })
            .collect();
        let tree = json!({ "ekbatan": { "sharding": {
            "defaultShard": { "group": "0", "member": "2" },
            "groups": [{ "group": "0", "name": "default", "members": members }]
        }}});
        let layout = layout(&tree);
        assert_eq!(layout.groups[0].members.len(), 3);
        assert_eq!(layout.groups[0].members[2].member, 2);
        assert_eq!(
            layout.groups[0].members[2].primary_config().url,
            "postgres://h/m2"
        );
    }
}

mod local_event_handler_config_binding {
    use super::*;

    /// Left out, nothing is set and the handling job stays off.
    #[test]
    fn returns_defaults_when_subtree_absent() {
        let config = read(&minimal()).unwrap();
        assert!(config.local_event_handler.is_none());
        for cfg in [
            LocalEventHandlerConfig::default(),
            handler_section("local-event-handler", json!({})).unwrap(),
        ] {
            assert_eq!(cfg.fanout_poll_delay, None);
            assert_eq!(cfg.handling_handler_timeout, None);
            assert_eq!(cfg.handling_handler_timeout_enabled, None);
            assert!(!cfg.handling_enabled);
        }
    }

    #[test]
    fn binds_the_handler_time_limit_in_either_spelling() {
        let kebab = handler_section(
            "local-event-handler",
            json!({
                "handling-handler-timeout": "PT2M",
                "handling-handler-timeout-enabled": "false"
            }),
        )
        .unwrap();
        let camel = handler_section(
            "localEventHandler",
            json!({
                "handlingHandlerTimeout": "PT2M",
                "handlingHandlerTimeoutEnabled": "false"
            }),
        )
        .unwrap();
        for cfg in [kebab, camel] {
            assert_eq!(cfg.handling_handler_timeout, Some(Duration::from_secs(120)));
            assert_eq!(cfg.handling_handler_timeout_enabled, Some(false));
        }
    }

    /// The knobs Java's four binding cases write, under the section `parent`, their keys in the
    /// spelling each case writes.
    fn knobs(parent: &str, keys: [&str; 3]) {
        let mut section = json!({ "handling": { "enabled": "true" } });
        section[keys[0]] = json!("PT0.2S");
        section[keys[1]] = json!("100");
        section[keys[2]] = json!("PT0.15S");
        let cfg = handler_section(parent, section).unwrap();
        assert_eq!(cfg.fanout_poll_delay, Some(Duration::from_millis(200)));
        assert_eq!(cfg.fanout_batch_size, Some(100));
        assert_eq!(cfg.handling_poll_delay, Some(Duration::from_millis(150)));
        assert!(cfg.handling_enabled);
    }

    #[test]
    fn binds_flat_and_nested_knobs() {
        knobs(
            "local-event-handler",
            [
                "fanout-poll-delay",
                "fanout-batch-size",
                "handling-poll-delay",
            ],
        );
    }

    #[test]
    fn binds_camel_case_keys() {
        knobs(
            "local-event-handler",
            ["fanoutPollDelay", "fanoutBatchSize", "handlingPollDelay"],
        );
    }

    #[test]
    fn binds_camel_cased_parent_segment() {
        knobs(
            "localEventHandler",
            ["fanoutPollDelay", "fanoutBatchSize", "handlingPollDelay"],
        );
    }

    #[test]
    fn binds_camel_cased_parent_segment_with_kebab_leaves() {
        knobs(
            "localEventHandler",
            [
                "fanout-poll-delay",
                "fanout-batch-size",
                "handling-poll-delay",
            ],
        );
    }

    #[test]
    fn fails_on_unknown_property() {
        let shown = message(handler_section(
            "local-event-handler",
            json!({ "not-a-real-field": "x" }),
        ));
        assert!(
            shown.starts_with(
                "invalid configuration: ekbatan.local_event_handler.not_a_real_field means \
                 nothing here; known keys: fanout_poll_delay,"
            ),
            "{shown}"
        );
        println!("local_event_handler_config_binding::fails_on_unknown_property: {shown}");
    }
}

mod empty_values {
    use super::*;

    #[test]
    fn binds_an_empty_password_as_an_empty_string() {
        let tree = with_primary("password", json!(""));
        assert_eq!(
            layout(&tree).groups[0].members[0]
                .primary_config()
                .password
                .as_deref(),
            Some("")
        );
    }

    /// Rust takes a value from the environment where the file names the variable: an empty one
    /// is an empty password.
    #[test]
    fn binds_an_empty_password_supplied_by_an_environment_variable() {
        let tree = with_primary("password", json!("${DB_PASSWORD}"));
        let config = EkbatanConfig::from_tree_with_env(&tree, &env(&[("DB_PASSWORD", "")]));
        assert_eq!(
            config.unwrap().sharding.unwrap().groups[0].members[0]
                .primary_config()
                .password
                .as_deref(),
            Some("")
        );
    }

    #[test]
    fn an_empty_value_is_distinct_from_an_absent_one() {
        let mut tree = minimal();
        tree.pointer_mut(PRIMARY)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("password");
        assert_eq!(
            layout(&tree).groups[0].members[0].primary_config().password,
            None
        );
    }
}

mod durations_are_iso8601 {
    use super::*;

    /// Java gives the number written in its old unit for both: "600000 is PT10M". Rust's hint is
    /// a fixed example for each setting: the idle timeout's is the same words, the leak
    /// threshold's is "30000 is PT30S".
    #[test]
    fn a_bare_pool_timeout_is_refused_with_its_old_unit() {
        for written in [json!("600000"), json!(600000)] {
            assert_eq!(
                refused(&with_primary("idleTimeout", written.clone())),
                format!(
                    "{PATH}.idle_timeout must be an ISO-8601 duration such as PT10M; a bare \
                     number is refused (it used to mean milliseconds: 600000 is PT10M)"
                )
            );
            let leak = refused(&with_primary("leak-detection-threshold", written));
            assert_eq!(
                leak,
                format!(
                    "{PATH}.leak_detection_threshold must be an ISO-8601 duration such as PT30S, \
                     or PT0S for off; a bare number is refused (it used to mean milliseconds: \
                     30000 is PT30S)"
                )
            );
            println!("a_bare_pool_timeout_is_refused_with_its_old_unit: {leak}");
        }
    }

    /// Java: the pool timeout never took a bare number, so no old unit. Rust gives it one.
    #[test]
    fn a_bare_pool_timeout_is_refused_without_an_old_unit() {
        for written in [json!("30000"), json!(30000)] {
            let shown = refused(&with_primary("pool-timeout", written));
            assert_eq!(
                shown,
                format!(
                    "{PATH}.pool_timeout must be an ISO-8601 duration such as PT30S; a bare \
                     number is refused (it used to mean milliseconds: 30000 is PT30S)"
                )
            );
            println!("a_bare_pool_timeout_is_refused_without_an_old_unit: {shown}");
        }
    }

    /// Java refuses a lifetime under 30 seconds (HikariCP would turn it into 30 minutes); Rust
    /// has no HikariCP, and keeps it.
    #[test]
    fn a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes() {
        let layout = layout(&with_primary("max-lifetime", json!("PT10S")));
        assert_eq!(
            layout.groups[0].members[0].primary_config().max_lifetime,
            Some(Duration::from_secs(10))
        );
        println!(
            "a_max_lifetime_under_30_seconds_is_refused_rather_than_turned_into_30_minutes: \
             read as 10 s"
        );
    }

    /// Java shows the value: "idleTimeout must be an ISO-8601 duration such as PT10M, but was
    /// '5s'". Rust's message never shows a value.
    #[test]
    fn a_unit_suffix_is_refused_without_the_bare_number_hint() {
        let shown = refused(&with_primary("idle-timeout", json!("5s")));
        assert_eq!(
            shown,
            format!("{PATH}.idle_timeout must be an ISO-8601 duration such as PT10M")
        );
        println!("a_unit_suffix_is_refused_without_the_bare_number_hint: {shown}");
    }

    /// Java: every one of the seven, as text or a number, ends "a bare number is refused (it
    /// used to mean seconds: 10 is PT10S)". Rust's jobs section asks "seconds or millis?" of a
    /// number and shows the text it was given; the event handler's section asks for a positive
    /// duration.
    #[test]
    fn a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit() {
        for key in [
            "polling-interval",
            "heartbeat-interval",
            "shutdown-max-wait",
        ] {
            let snake = key.replace('-', "_");
            assert_eq!(
                message(jobs_section(json!({ key: "10" }))),
                format!(
                    "invalid configuration: ekbatan.jobs.{snake} must be an ISO-8601 duration \
                     such as PT10S or PT0.5S, but was '10'"
                )
            );
            assert_eq!(
                message(jobs_section(json!({ key: 10 }))),
                format!(
                    "invalid configuration: ekbatan.jobs.{snake} must be an ISO-8601 duration \
                     such as PT10S (a bare number is refused: is it seconds or millis?), but was \
                     10"
                )
            );
        }
        for key in [
            "fanout-poll-delay",
            "handling-poll-delay",
            "handling-max-backoff-cap",
            "handling-retention-window",
        ] {
            let snake = key.replace('-', "_");
            for written in [json!("10"), json!(10)] {
                assert_eq!(
                    message(handler_section(
                        "local-event-handler",
                        json!({ key: written })
                    )),
                    format!(
                        "invalid configuration: ekbatan.local_event_handler.{snake} must be a \
                         positive ISO-8601 duration such as PT1S"
                    )
                );
            }
        }
    }

    #[test]
    fn a_bare_jobs_duration_is_refused_with_its_old_unit() {
        a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit();
    }

    #[test]
    fn a_bare_local_event_handler_duration_is_refused_with_its_old_unit() {
        a_bare_jobs_or_local_event_handler_duration_is_refused_with_its_old_unit();
    }

    /// Java: "... must be an ISO-8601 duration such as PT1M; a bare number is refused". Rust
    /// gives the message it gives zero.
    #[test]
    fn a_bare_handler_timeout_is_refused_without_an_old_unit() {
        for written in [json!("60"), json!(60)] {
            let shown = message(handler_section(
                "local-event-handler",
                json!({ "handling-handler-timeout": written }),
            ));
            assert_eq!(
                shown,
                "invalid configuration: ekbatan.local_event_handler.handling_handler_timeout \
                 must be a positive ISO-8601 duration such as PT1M; to turn the limit off, set \
                 handling_handler_timeout_enabled to false"
            );
        }
    }

    /// Zero is refused even with the limit turned off: the switch is the way to turn it off.
    /// Java's job refuses it when built; Rust's reader refuses it when the file is read.
    #[test]
    fn a_zero_handler_timeout_stops_the_handling_job_even_with_the_limit_turned_off() {
        let shown = message(handler_section(
            "local-event-handler",
            json!({
                "handling-handler-timeout": "PT0S",
                "handling-handler-timeout-enabled": "false"
            }),
        ));
        assert_eq!(
            shown,
            "invalid configuration: ekbatan.local_event_handler.handling_handler_timeout must be \
             a positive ISO-8601 duration such as PT1M; to turn the limit off, set \
             handling_handler_timeout_enabled to false"
        );
    }

    #[test]
    fn the_local_event_handler_durations_read_iso_8601() {
        let cfg = handler_section(
            "local-event-handler",
            json!({
                "handling-max-backoff-cap": "PT5M",
                "handling-retention-window": "P7D",
                "handling-handler-timeout": "PT0.5S"
            }),
        )
        .unwrap();
        assert_eq!(cfg.handling_max_backoff_cap, Some(Duration::from_secs(300)));
        assert_eq!(
            cfg.handling_retention_window,
            Some(Duration::from_secs(7 * 24 * 3600))
        );
        assert_eq!(
            cfg.handling_handler_timeout,
            Some(Duration::from_millis(500))
        );
    }

    /// Micronaut's set, the largest: the pool's, the jobs' and the event handler's durations.
    #[test]
    fn every_duration_reads_iso_8601() {
        let mut tree = minimal();
        let primary = tree.pointer_mut(PRIMARY).unwrap();
        primary["idle-timeout"] = json!("PT30M");
        primary["leakDetectionThreshold"] = json!("PT0S");
        tree["ekbatan"]["jobs"] = json!({
            "polling-interval": "PT0.5S",
            "heartbeat-interval": "PT10S",
            "shutdown-max-wait": "PT30M"
        });
        tree["ekbatan"]["local-event-handler"] = json!({
            "fanout-poll-delay": "PT1S",
            "handling-poll-delay": "PT1S",
            "handling-max-backoff-cap": "PT5M",
            "handling-retention-window": "P7D",
            "handling-handler-timeout": "PT0.5S"
        });
        let config = read(&tree).unwrap();
        let sharding = config.sharding.as_ref().unwrap();
        let primary = sharding.groups[0].members[0].primary_config();
        assert_eq!(primary.idle_timeout, Some(Duration::from_secs(1800)));
        assert_eq!(primary.leak_detection_threshold, Some(Duration::ZERO));
        let jobs = JobsConfig::from_value(config.jobs.as_ref().unwrap()).unwrap();
        assert_eq!(jobs.polling_interval, Some(Duration::from_millis(500)));
        assert_eq!(jobs.heartbeat_interval, Some(Duration::from_secs(10)));
        assert_eq!(jobs.shutdown_max_wait, Some(Duration::from_secs(1800)));
        let handler =
            LocalEventHandlerConfig::from_value(config.local_event_handler.as_ref().unwrap())
                .unwrap();
        assert_eq!(handler.fanout_poll_delay, Some(Duration::from_secs(1)));
        assert_eq!(handler.handling_poll_delay, Some(Duration::from_secs(1)));
        assert_eq!(
            handler.handling_max_backoff_cap,
            Some(Duration::from_secs(300))
        );
        assert_eq!(
            handler.handling_retention_window,
            Some(Duration::from_secs(7 * 24 * 3600))
        );
        assert_eq!(
            handler.handling_handler_timeout,
            Some(Duration::from_millis(500))
        );
    }
}

mod eventlog_schema_setting {
    use super::*;

    /// Left out, the registry built from the layout names `eventlog`.
    #[test]
    fn the_registry_names_eventlog_when_the_key_is_left_out() {
        let registry = DatabaseRegistry::from_sharding_config(&layout(&minimal())).unwrap();
        assert_eq!(registry.eventlog_schema(), "eventlog");
    }

    /// Java's Spring and Quarkus modules refuse `eventlog_schema` (they read kebab-case and
    /// camelCase only). snake_case is Rust's own spelling: it reads.
    #[test]
    fn a_snake_case_key_is_refused_like_every_other_key() {
        let mut tree = minimal();
        tree["ekbatan"]["sharding"]["eventlog_schema"] = json!("orders_eventlog");
        let layout = layout(&tree);
        assert_eq!(layout.eventlog_schema, "orders_eventlog");
        let registry = DatabaseRegistry::from_sharding_config(&layout).unwrap();
        assert_eq!(registry.eventlog_schema(), "orders_eventlog");
        println!("a_snake_case_key_is_refused_like_every_other_key: read as orders_eventlog");
    }
}

// ---------------------------------------------------------- Quarkus's and Micronaut's properties

/// Java's DI modules default the namespace to "default". Rust's config holds none when the file
/// has none; the executor refuses to be built without one (ekbatan's unit test
/// `namespace_is_dot_separated_identifiers`).
#[test]
fn namespace_defaults_to_default() {
    assert_eq!(read(&minimal()).unwrap().namespace, None);
    let mut tree = minimal();
    tree["ekbatan"]["namespace"] = json!("orders.service");
    assert_eq!(
        read(&tree).unwrap().namespace.as_deref(),
        Some("orders.service")
    );
}

// --------------------------------------------- Quarkus's property-name interceptor, as spellings

mod property_names {
    use super::*;

    /// The switch Java's interceptor test reads, with the section's name in `spelling`.
    fn handling_enabled(spelling: &str) -> bool {
        handler_section(spelling, json!({ "handling": { "enabled": "true" } }))
            .unwrap()
            .handling_enabled
    }

    #[test]
    fn kebab_lookup_finds_camel_source() {
        assert!(handling_enabled("localEventHandler"));
    }

    #[test]
    fn kebab_lookup_finds_kebab_source() {
        assert!(handling_enabled("local-event-handler"));
    }

    #[test]
    fn camel_lookup_finds_kebab_source() {
        assert!(handling_enabled("local-event-handler"));
    }

    #[test]
    fn absent_property_stays_absent() {
        let config = read(&json!({ "ekbatan": { "namespace": "demo" } })).unwrap();
        assert!(config.local_event_handler.is_none());
    }

    /// Java reads each spelling's own value. Rust refuses the two spellings of one key.
    #[test]
    fn explicit_spelling_wins_over_alias() {
        let shown = refused(&json!({ "ekbatan": {
            "local-event-handler": { "handling": { "enabled": "false" } },
            "localEventHandler": { "handling": { "enabled": "true" } }
        }}));
        assert_eq!(
            shown,
            "invalid configuration: ekbatan: 'local-event-handler' and 'localEventHandler' are \
             one key, written twice; keep one"
        );
        println!("explicit_spelling_wins_over_alias: {shown}");
    }

    /// Only the `ekbatan` section is read: another section's keys are neither read nor refused.
    #[test]
    fn non_ekbatan_keys_are_untouched() {
        let mut tree = minimal();
        tree["quarkus"] = json!({ "someCamelKey": "x" });
        assert!(read(&tree).is_ok());
    }

    #[test]
    fn kebab_lookup_finds_a_mixed_spelling_source() {
        assert!(handling_enabled("local-eventHandler"));
    }

    #[test]
    fn kebab_lookup_finds_the_other_mixed_spelling_source() {
        assert!(handling_enabled("localEvent-handler"));
    }

    #[test]
    fn camel_lookup_finds_a_mixed_spelling_source() {
        assert!(handling_enabled("local-eventHandler"));
    }

    /// `handling.enabled` sets nothing else.
    #[test]
    fn a_different_key_is_not_matched_by_the_scan() {
        let cfg = handler_section(
            "local-event-handler",
            json!({ "handling": { "enabled": "true" } }),
        )
        .unwrap();
        assert_eq!(cfg.fanout_poll_delay, None);
        assert_eq!(cfg.fanout_batch_size, None);
    }
}

// ----------------------------------------- Micronaut's real application.yml, as a real YAML file

mod key_spelling_in_a_real_file {
    use super::*;

    /// Java's names are pgjdbc's and refused; libpq's are kept as written under each spelling of
    /// the settings' key.
    #[test]
    fn driver_settings_arrive_exactly_as_written_under_every_container_spelling() {
        for container in [
            "dataSourceProperties",
            "data-source-properties",
            "data_source_properties",
        ] {
            let file = TempFile::new(
                &format!("settings-{container}.yaml"),
                &yaml_with_primary_setting(&format!(
                    "{container}:\n                  application_name: orders\n                  \
                     sslmode: require\n                  statement-cache-capacity: 50"
                )),
            );
            let config = file.load().unwrap();
            let mut settings = config.sharding.unwrap().groups[0].members[0]
                .primary_config()
                .data_source_properties
                .clone();
            settings.sort();
            assert_eq!(
                settings,
                [
                    ("application_name".to_owned(), "orders".to_owned()),
                    ("sslmode".to_owned(), "require".to_owned()),
                    ("statement-cache-capacity".to_owned(), "50".to_owned()),
                ],
                "{container}"
            );
            let java = TempFile::new(
                &format!("java-settings-{container}.yaml"),
                &yaml_with_primary_setting(&format!(
                    "{container}:\n                  ApplicationName: orders"
                )),
            );
            let shown = java.load().unwrap_err().to_string();
            assert!(
                shown.contains("data_source_properties 'ApplicationName' is not a setting read"),
                "{shown}"
            );
        }
    }

    #[test]
    fn a_snake_case_config_name_reads_like_the_kebab_case_one() {
        let file = TempFile::new(
            "snake-configs.yaml",
            "ekbatan:\n  sharding:\n    default_shard:\n      group: 0\n      member: 0\n    \
             groups:\n      - group: 0\n        name: default\n        members:\n          - \
             member: 0\n            configs:\n              primary_config:\n                \
             url: postgres://h/db\n                maximum_pool_size: 7\n                \
             data_source_properties:\n                  application_name: orders\n              \
             jobs_config:\n                url: postgres://h/jobs\n                \
             data_source_properties:\n                  application_name: orders-jobs\n",
        );
        let layout = file.load().unwrap().sharding.unwrap();
        let member = &layout.groups[0].members[0];
        let mut names: Vec<&str> = member.configs.iter().map(|(n, _)| n.as_str()).collect();
        names.sort();
        assert_eq!(names, ["jobsConfig", "primaryConfig"]);
        assert_eq!(member.primary_config().url, "postgres://h/db");
        assert_eq!(member.primary_config().maximum_pool_size, 7);
        assert_eq!(
            member.primary_config().data_source_properties,
            [("application_name".to_owned(), "orders".to_owned())]
        );
        let jobs = member.config_for("jobsConfig").unwrap();
        assert_eq!(jobs.url, "postgres://h/jobs");
        assert_eq!(
            jobs.data_source_properties,
            [("application_name".to_owned(), "orders-jobs".to_owned())]
        );
    }

    #[test]
    fn the_jobs_and_local_event_handler_settings_read_in_snake_case() {
        let file = TempFile::new(
            "snake-jobs.yaml",
            "ekbatan:\n  jobs:\n    polling_interval: PT1S\n    heartbeat_interval: PT2S\n    \
             shutdown_max_wait: PT5S\n  local_event_handler:\n    fanout_poll_delay: PT0.2S\n    \
             fanout_batch_size: 100\n    handling_poll_delay: PT0.3S\n    \
             handling_handler_timeout: PT2S\n    handling_handler_timeout_enabled: false\n    \
             handling:\n      enabled: true\n",
        );
        let config = file.load().unwrap();
        let jobs = JobsConfig::from_value(config.jobs.as_ref().unwrap()).unwrap();
        assert_eq!(jobs.polling_interval, Some(Duration::from_secs(1)));
        assert_eq!(jobs.heartbeat_interval, Some(Duration::from_secs(2)));
        assert_eq!(jobs.shutdown_max_wait, Some(Duration::from_secs(5)));
        let handler =
            LocalEventHandlerConfig::from_value(config.local_event_handler.as_ref().unwrap())
                .unwrap();
        assert_eq!(handler.fanout_poll_delay, Some(Duration::from_millis(200)));
        assert_eq!(handler.fanout_batch_size, Some(100));
        assert_eq!(
            handler.handling_poll_delay,
            Some(Duration::from_millis(300))
        );
        assert_eq!(
            handler.handling_handler_timeout,
            Some(Duration::from_secs(2))
        );
        assert_eq!(handler.handling_handler_timeout_enabled, Some(false));
        assert!(handler.handling_enabled);
    }

    /// Java: the starter builds the job, which refuses zero. Rust: reading the file refuses it.
    #[test]
    fn a_zero_handler_time_limit_in_a_real_application_yml_stops_the_handling_job() {
        let file = TempFile::new(
            "zero-limit.yaml",
            "ekbatan:\n  local-event-handler:\n    handling-handler-timeout: PT0S\n    \
             handling-handler-timeout-enabled: false\n",
        );
        let config = file.load().unwrap();
        let shown = message(LocalEventHandlerConfig::from_value(
            config.local_event_handler.as_ref().unwrap(),
        ));
        assert_eq!(
            shown,
            "invalid configuration: ekbatan.local_event_handler.handling_handler_timeout must be \
             a positive ISO-8601 duration such as PT1M; to turn the limit off, set \
             handling_handler_timeout_enabled to false"
        );
    }

    /// Each duration written the one way it is read, beside a driver setting in the driver's own
    /// unit, kept as text (libpq's `connect_timeout`, seconds, for pgjdbc's `connectTimeout`).
    #[test]
    fn every_duration_in_a_real_application_yml_reads_iso_8601() {
        let file = TempFile::new(
            "every-duration.yaml",
            "ekbatan:\n  sharding:\n    defaultShard:\n      group: 0\n      member: 0\n    \
             groups:\n      - group: 0\n        name: default\n        members:\n          - \
             member: 0\n            configs:\n              primaryConfig:\n                \
             url: postgres://h/db\n                idle-timeout: PT10M\n                \
             leakDetectionThreshold: PT0S\n                dataSourceProperties:\n                  \
             connect_timeout: 10\n  jobs:\n    polling-interval: PT0.5S\n  \
             local-event-handler:\n    handling-retention-window: P7D\n",
        );
        let config = file.load().unwrap();
        let sharding = config.sharding.as_ref().unwrap();
        let primary = sharding.groups[0].members[0].primary_config();
        assert_eq!(primary.idle_timeout, Some(Duration::from_secs(600)));
        assert_eq!(primary.leak_detection_threshold, Some(Duration::ZERO));
        assert_eq!(
            primary.data_source_properties,
            [("connect_timeout".to_owned(), "10".to_owned())]
        );
        let jobs = JobsConfig::from_value(config.jobs.as_ref().unwrap()).unwrap();
        assert_eq!(jobs.polling_interval, Some(Duration::from_millis(500)));
        let handler =
            LocalEventHandlerConfig::from_value(config.local_event_handler.as_ref().unwrap())
                .unwrap();
        assert_eq!(
            handler.handling_retention_window,
            Some(Duration::from_secs(7 * 24 * 3600))
        );
    }

    /// Java: "idleTimeout must be ... (it used to mean milliseconds: 600000 is PT10M)" and
    /// "ekbatan.jobs.polling-interval must be ...; a bare number is refused (it used to mean
    /// seconds: 10 is PT10S)". Rust: the idle timeout the same after its path; the jobs' number
    /// asked "seconds or millis?".
    #[test]
    fn a_bare_number_in_a_real_application_yml_is_refused() {
        let idle = TempFile::new(
            "bare-idle.yaml",
            &yaml_with_primary_setting("idleTimeout: 600000"),
        );
        let shown = idle.load().unwrap_err().to_string();
        assert!(
            shown.ends_with(
                "ekbatan.sharding.groups[0].members[0].configs.primary_config.idle_timeout must \
                 be an ISO-8601 duration such as PT10M; a bare number is refused (it used to \
                 mean milliseconds: 600000 is PT10M)"
            ),
            "{shown}"
        );
        let polling = TempFile::new(
            "bare-polling.yaml",
            "ekbatan:\n  jobs:\n    polling-interval: 10\n",
        );
        let config = polling.load().unwrap();
        let shown = message(JobsConfig::from_value(config.jobs.as_ref().unwrap()));
        assert_eq!(
            shown,
            "invalid configuration: ekbatan.jobs.polling_interval must be an ISO-8601 duration \
             such as PT10S (a bare number is refused: is it seconds or millis?), but was 10"
        );
        println!("a_bare_number_in_a_real_application_yml_is_refused: {shown}");
    }

    /// Java: "poolTimeout must be an ISO-8601 duration such as PT30S; a bare number is refused".
    #[test]
    fn a_bare_pool_timeout_in_a_real_application_yml_is_refused_without_an_old_unit() {
        let file = TempFile::new(
            "bare-pool-timeout.yaml",
            &yaml_with_primary_setting("pool-timeout: 30000"),
        );
        let shown = file.load().unwrap_err().to_string();
        assert!(
            shown.ends_with(
                "ekbatan.sharding.groups[0].members[0].configs.primary_config.pool_timeout must \
                 be an ISO-8601 duration such as PT30S; a bare number is refused (it used to \
                 mean milliseconds: 30000 is PT30S)"
            ),
            "{shown}"
        );
        println!(
            "a_bare_pool_timeout_in_a_real_application_yml_is_refused_without_an_old_unit: \
             {shown}"
        );
    }
}

// ------------------------------------------------------------------- the starters' event handler

/// Java's `a_time_with_an_offset_reaches_the_handler_in_utc`, in the Spring, Quarkus and
/// Micronaut integration tests: a pickup at 2 pm on a clock 3:30 ahead of UTC reaches the
/// handler as 10:30 UTC, because the starter's own JSON mapper moves it to UTC. Rust has no mapper
/// of the app's: the outbox row holds the time as written (`event_payload`, the payload column's
/// text) and the handler reads it into its event type with serde, as the handling job does, so
/// the type decides: a `DateTime<FixedOffset>` keeps +03:30, a `DateTime<Utc>` gives Java's
/// moment.
mod offset {
    use chrono::{DateTime, FixedOffset, Utc};
    use ekbatan::action::{EmittedEvent, event_payload};
    use ekbatan::model_event;
    use wallet_example::model::Wallet;

    mod kept {
        use super::*;

        #[model_event(Wallet)]
        pub struct PickupBookedEvent {
            pub pickup_at: DateTime<FixedOffset>,
        }
    }

    mod in_utc {
        use super::*;

        #[model_event(Wallet)]
        pub struct PickupBookedEvent {
            pub pickup_at: DateTime<Utc>,
        }
    }

    #[test]
    fn a_time_with_an_offset_reaches_the_handler_in_utc() {
        // GIVEN - a pickup at 2 pm on a clock 3:30 ahead of UTC
        let pickup_at = DateTime::parse_from_rfc3339("2026-03-14T14:00:00+03:30").unwrap();

        // WHEN - the payload the outbox row holds, read back into each type
        let event = kept::PickupBookedEvent { pickup_at };
        let payload = event_payload(&EmittedEvent {
            model_id: "wallet-1",
            model_name: "Wallet",
            event: &event,
        })
        .unwrap();
        let kept: kept::PickupBookedEvent = serde_json::from_str(&payload).unwrap();
        let in_utc: in_utc::PickupBookedEvent = serde_json::from_str(&payload).unwrap();

        // THEN - the row keeps the offset; Java's handler gets 2026-03-14T10:30:00Z
        println!("payload: {payload}");
        println!(
            "kept: {}; in_utc: {}",
            kept.pickup_at.to_rfc3339(),
            in_utc.pickup_at.to_rfc3339()
        );
        assert_eq!(
            payload,
            r#"{"modelId":"wallet-1","modelName":"Wallet","pickupAt":"2026-03-14T14:00:00+03:30"}"#
        );
        assert_eq!(kept.pickup_at.to_rfc3339(), "2026-03-14T14:00:00+03:30");
        assert_eq!(in_utc.pickup_at.to_rfc3339(), "2026-03-14T10:30:00+00:00");
        assert_eq!(in_utc.pickup_at, kept.pickup_at);
    }
}

// ---------------------------------------------------------------------------------- Rust's own

/// One key written twice, in two spellings, inside the jobs or the event handler's section, is
/// refused when the app reads the section, as everywhere else in the file
/// (docs/reference/config-files.md, "Key spellings"), rather than one of the two winning without a
/// word. Found beside Java's `explicit_spelling_wins_over_alias`.
#[test]
fn a_jobs_or_event_handler_key_written_twice_is_refused() {
    let shown = message(jobs_section(
        json!({ "polling-interval": "PT1S", "pollingInterval": "PT9S" }),
    ));
    assert_eq!(
        shown,
        "invalid configuration: ekbatan.jobs: 'polling-interval' and 'pollingInterval' are one \
         key, written twice; keep one"
    );
    let shown = message(handler_section(
        "local-event-handler",
        json!({ "fanout_poll_delay": "PT1S", "fanoutPollDelay": "PT9S" }),
    ));
    assert_eq!(
        shown,
        "invalid configuration: ekbatan.local_event_handler: 'fanoutPollDelay' and \
         'fanout_poll_delay' are one key, written twice; keep one"
    );
}
