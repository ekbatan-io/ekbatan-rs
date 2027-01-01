//! Java's `PropertyKeyNormalizerTest`, `DataSourceConfigDialectTest`, `ShardingConfigYamlTest`
//! and `ShardingConfigJacksonBindingTest` (ekbatan-core), case for case.
//!
//! A config file here is YAML, TOML or JSON read by ekbatan itself (`EkbatanConfig::load`), under
//! `ekbatan:`, with the datasource's URL under `url` in Rust's forms (`postgres://...`, not
//! `jdbc:postgresql://...`): the user's decisions of 2026-12-13. Java's YAML cases are written
//! that way and read through the same loader an app uses. Messages name settings in Rust's
//! spelling (`primary_config` for `primaryConfig`).

use ekbatan::{Dialect, EkbatanConfig, Error, ShardIdentifier, UnknownShardPolicy};
use serde_json::json;

/// A YAML file of the test's own, read as an app reads its config, then deleted.
fn load_yaml(name: &str, text: &str) -> Result<EkbatanConfig, Error> {
    let path = std::env::temp_dir().join(format!(
        "ekbatan-sharding-ported-{name}-{}.yaml",
        std::process::id()
    ));
    std::fs::write(&path, text).unwrap();
    let config = EkbatanConfig::load_with_env(&path, &|_| None);
    std::fs::remove_file(&path).unwrap();
    config
}

fn refused_yaml(name: &str, text: &str) -> String {
    match load_yaml(name, text) {
        Err(Error::Config(message)) => message,
        other => panic!("expected Error::Config, got {other:?}"),
    }
}

mod property_key_normalizer_test {
    //! Java's `PropertyKeyNormalizer.kebabToCamel` is Rust's `canonical_key` (which folds
    //! snake_case too). Java's `toReaderKey(s)` cases are not here: they serve the flat
    //! properties path of Java's DI integrations, which Rust doesn't have.

    use super::*;
    use ekbatan::canonical_key;

    #[test]
    fn leaves_plain_camel_case_untouched() {
        assert_eq!(canonical_key("defaultShard"), "defaultShard");
        assert_eq!(canonical_key("jdbcUrl"), "jdbcUrl");
        assert_eq!(
            canonical_key("groups[0].members[0]"),
            "groups[0].members[0]"
        );
    }

    #[test]
    fn leaves_empty_and_single_segment_untouched() {
        assert_eq!(canonical_key(""), "");
        assert_eq!(canonical_key("group"), "group");
    }

    #[test]
    fn folds_single_hyphen() {
        assert_eq!(canonical_key("default-shard"), "defaultShard");
        assert_eq!(canonical_key("jdbc-url"), "jdbcUrl");
    }

    #[test]
    fn folds_multiple_hyphens_per_segment() {
        assert_eq!(
            canonical_key("handling-max-backoff-cap"),
            "handlingMaxBackoffCap"
        );
        assert_eq!(
            canonical_key("handling-retention-window"),
            "handlingRetentionWindow"
        );
        assert_eq!(
            canonical_key("handling-handler-timeout-enabled"),
            "handlingHandlerTimeoutEnabled"
        );
    }

    #[test]
    fn preserves_dot_separated_paths() {
        assert_eq!(canonical_key("default-shard.group"), "defaultShard.group");
        assert_eq!(
            canonical_key("groups[0].members[0].configs.primary-config.jdbc-url"),
            "groups[0].members[0].configs.primaryConfig.jdbcUrl"
        );
    }

    #[test]
    fn handles_mixed_kebab_and_camel_in_same_path() {
        assert_eq!(canonical_key("default-shard.member"), "defaultShard.member");
        assert_eq!(canonical_key("defaultShard.member"), "defaultShard.member");
        assert_eq!(
            canonical_key("configs.primary-config.jdbcUrl"),
            "configs.primaryConfig.jdbcUrl"
        );
        assert_eq!(
            canonical_key("configs.primaryConfig.jdbc-url"),
            "configs.primaryConfig.jdbcUrl"
        );
    }

    #[test]
    fn uppercases_only_the_character_after_the_hyphen() {
        assert_eq!(canonical_key("a-bc"), "aBc");
        assert_eq!(canonical_key("foo-barBaz"), "fooBarBaz");
    }

    #[test]
    fn leaves_numeric_segments_alone() {
        assert_eq!(canonical_key("primary-eu-west-1"), "primaryEuWest1");
    }

    /// Rust reads a tree, so there is no path to fold: the `data-source-properties` key is folded
    /// as any key, and the names inside it reach the driver's check exactly as written, which
    /// names them so: Java's three names are not PostgreSQL's, and each is refused by its own
    /// name, capitals, dot and hyphens kept. A name the driver reads is kept as written too.
    #[test]
    fn leaves_driver_setting_names_inside_data_source_properties_exactly_as_written() {
        let read = |name: &str| {
            let tree = json!({ "ekbatan": { "sharding": {
                "default-shard": { "group": 0, "member": 0 },
                "groups": [{ "group": 0, "name": "g", "members": [{ "member": 0, "configs": {
                    "primary-config": {
                        "url": "postgres://h:5432/db",
                        "data-source-properties": { name: "x" }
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
                    .data_source_properties
                    .clone()
            })
        };
        for name in ["keyStorePassword", "ha.enableJMX", "some-driver-setting"] {
            let message = read(name).unwrap_err().to_string();
            assert!(
                message.contains(&format!(
                    "data_source_properties '{name}' is not a setting read for PostgreSQL"
                )),
                "{message}"
            );
        }
        assert_eq!(
            read("application_name").unwrap(),
            [("application_name".to_owned(), "x".to_owned())]
        );
    }
}

mod data_source_config_dialect_test {
    //! Java's URLs are JDBC URLs; Rust's forms are `postgres://` (or `postgresql://`),
    //! `mysql://`, `mariadb://` and `sqlite://`. Each of Java's cases is written in Rust's form.

    use super::*;
    use ekbatan::DataSourceConfig;

    fn dialect_of(url: &str) -> Dialect {
        DataSourceConfig::from_url(url, 10).unwrap().dialect
    }

    fn refused(url: &str) -> String {
        match DataSourceConfig::from_url(url, 10) {
            Err(Error::Config(message)) => message,
            other => panic!("{url}: expected Error::Config, got {other:?}"),
        }
    }

    /// Java's twelve URLs in Rust's forms; Java's `jdbc:mysql:aurora://` is plain `mysql://`.
    #[test]
    fn resolves_the_dialect_from_the_scheme_not_from_the_rest_of_the_url() {
        for (url, expected) in [
            ("postgres://localhost:5432/db", Dialect::Postgres),
            ("mysql://localhost:3306/db", Dialect::MySql),
            ("mariadb://localhost:3306/db", Dialect::MariaDb),
            ("mariadb://mysql-01.prod.internal/app", Dialect::MariaDb),
            (
                "mariadb://mysql.default.svc.cluster.local/db",
                Dialect::MariaDb,
            ),
            ("mysql://mariadb-host/db", Dialect::MySql),
            ("postgres://mysql-proxy/db", Dialect::Postgres),
            ("mariadb://host/mysql_compat", Dialect::MariaDb),
            ("mysql://h1:3306,h2:3306/db", Dialect::MySql),
            ("mariadb://h1,h2/db", Dialect::MariaDb),
            ("mysql://cluster.rds.amazonaws.com/db", Dialect::MySql),
            (
                "postgres://h/db?sslmode=require&application_name=x",
                Dialect::Postgres,
            ),
        ] {
            assert_eq!(dialect_of(url), expected, "{url}");
        }
    }

    /// Java: "Cannot determine the database dialect..."; Rust says the URL has no scheme and
    /// lists the forms it reads.
    #[test]
    fn rejects_a_url_it_cannot_recognise() {
        assert_eq!(
            refused("not-a-jdbc-url"),
            "The URL starts with no scheme (such as postgres://) to tell the database by. A URL \
             is written postgres://host:5432/db (or postgresql://), mysql://host:3306/db, \
             mariadb://host:3306/db or sqlite://<path to the file>, with the login in username \
             and password."
        );
    }

    /// Java: "...does not support H2..., PostgreSQL, MySQL, MariaDB". Rust tells a JDBC URL by
    /// its `jdbc:` and says it is the Java port's form; a scheme of another database is "not
    /// read here". Both list the forms read.
    #[test]
    fn rejects_a_recognised_but_unsupported_database_with_a_distinct_message() {
        assert_eq!(
            refused("jdbc:h2:mem:test"),
            "The URL is a JDBC URL (jdbc:h2:...), which is the Java port's form. Here a URL is \
             written postgres://host:5432/db (or postgresql://), mysql://host:3306/db, \
             mariadb://host:3306/db or sqlite://<path to the file>, with the login in username \
             and password."
        );
        assert_eq!(
            refused("sqlserver://db1/orders"),
            "The URL starts 'sqlserver://', which is not read here. A URL is written \
             postgres://host:5432/db (or postgresql://), mysql://host:3306/db, \
             mariadb://host:3306/db or sqlite://<path to the file>, with the login in username \
             and password."
        );
    }

    /// Java's five URLs as they are: none of their messages shows the password.
    #[test]
    fn never_repeats_a_refused_url_since_it_can_carry_the_password() {
        for url in [
            "not-a-jdbc-url?user=app&password=Zq7-s3cret",
            "app:Zq7-s3cret@db1/orders",
            "jdbc:h2:mem:test;USER=app;PASSWORD=Zq7-s3cret",
            "jdbc:oracle:thin:app/Zq7-s3cret@db1:1521/orders",
            "jdbc:sqlserver://db1;user=app;password=Zq7-s3cret",
        ] {
            let message = refused(url);
            assert!(!message.contains("Zq7-s3cret"), "{url}: {message}");
        }
    }

    /// Java names the database, "H2"; Rust names the scheme as written, `jdbc:h2:`.
    #[test]
    fn still_names_the_scheme_of_a_refused_url() {
        let message = refused("jdbc:h2:mem:test;PASSWORD=Zq7-s3cret");
        assert!(message.contains("(jdbc:h2:...)"), "{message}");
        assert!(!message.contains("Zq7-s3cret"), "{message}");
    }
}

mod sharding_config_yaml_test {
    //! Also Java's `ShardingConfigJacksonBindingTest` cases 1 to 3, the same YAML read by
    //! Jackson there.

    use super::*;

    const FULL: &str = "
ekbatan:
  sharding:
    defaultShard:
      group: 0
      member: 0
    groups:
      - group: 0
        name: global
        members:
          - member: 0
            name: global-eu-1
            configs:
              primaryConfig:
                url: postgres://primary-eu-1:5432/db
                username: app
                password: secret
                maximumPoolSize: 20
                minimumIdle: 5
                dataSourceProperties:
                  application_name: orders-service
                  keepalives: true
                  connect_timeout: 10
              secondaryConfig:
                url: postgres://replica-eu-1:5432/db
                username: app
                password: secret
                maximumPoolSize: 10
              lockConfig:
                url: postgres://locks-eu-1:5432/db
                username: app
                password: secret
                maximumPoolSize: 50
                leakDetectionThreshold: PT0S
      - group: 1
        name: mexico
        members:
          - member: 0
            configs:
              primaryConfig:
                url: postgres://primary-mx-1:5432/db
                username: app
                password: secret
                maximumPoolSize: 8
";

    /// Java's file with Rust's URLs and PostgreSQL names tokio-postgres reads. Names are kept as
    /// written and values become text, but a boolean: on PostgreSQL it is written as
    /// tokio-postgres reads a switch, `1` (Java keeps `true`).
    #[test]
    fn should_deserialize_full_sharding_config_from_yaml() {
        let config = load_yaml("full", FULL).unwrap().sharding.unwrap();

        assert_eq!(config.default_shard, ShardIdentifier::new(0, 0));
        assert_eq!(config.groups.len(), 2);

        let global = &config.groups[0];
        assert_eq!(global.group, 0);
        assert_eq!(global.name, "global");
        assert_eq!(global.members.len(), 1);
        let member = &global.members[0];
        assert_eq!(member.member, 0);
        assert_eq!(member.name.as_deref(), Some("global-eu-1"));
        let primary = member.primary_config();
        assert_eq!(primary.url, "postgres://primary-eu-1:5432/db");
        assert_eq!(primary.username.as_deref(), Some("app"));
        assert_eq!(primary.password.as_deref(), Some("secret"));
        assert_eq!(primary.maximum_pool_size, 20);
        assert_eq!(primary.minimum_idle, Some(5));
        assert_eq!(primary.dialect, Dialect::Postgres);
        let owned = |pairs: &[(&str, &str)]| -> Vec<(String, String)> {
            pairs
                .iter()
                .map(|(n, v)| ((*n).to_owned(), (*v).to_owned()))
                .collect()
        };
        // In any order, as Java's `containsOnly`: a file's names come sorted (see the ledger).
        let mut properties = primary.data_source_properties.clone();
        properties.sort();
        assert_eq!(
            properties,
            owned(&[
                ("application_name", "orders-service"),
                ("connect_timeout", "10"),
                ("keepalives", "1"),
            ])
        );
        let secondary = member.secondary_config().unwrap();
        assert_eq!(secondary.url, "postgres://replica-eu-1:5432/db");
        assert!(secondary.data_source_properties.is_empty());
        let lock = member.config_for("lockConfig").unwrap();
        assert_eq!(lock.maximum_pool_size, 50);
        assert_eq!(
            lock.leak_detection_threshold,
            Some(std::time::Duration::ZERO)
        );

        let mexico = &config.groups[1];
        assert_eq!(mexico.group, 1);
        assert_eq!(mexico.name, "mexico");
        assert_eq!(mexico.members.len(), 1);
        let member = &mexico.members[0];
        assert_eq!(member.name, None);
        assert_eq!(
            member.primary_config().url,
            "postgres://primary-mx-1:5432/db"
        );
        assert!(member.secondary_config().is_none());
        assert!(member.config_for("lockConfig").is_none());
    }

    #[test]
    fn should_handle_member_with_only_primary_config() {
        let config = load_yaml(
            "solo",
            "
ekbatan:
  sharding:
    defaultShard: { group: 0, member: 0 }
    groups:
      - group: 0
        name: solo
        members:
          - member: 0
            configs:
              primaryConfig:
                url: postgres://only:5432/db
                username: app
                password: secret
",
        )
        .unwrap()
        .sharding
        .unwrap();

        let member = &config.groups[0].members[0];
        assert_eq!(member.primary_config().url, "postgres://only:5432/db");
        assert_eq!(member.primary_config().maximum_pool_size, 10);
        assert!(member.secondary_config().is_none());
        assert!(member.config_for("anything").is_none());
    }

    #[test]
    fn should_throw_clear_error_when_member_omits_primary_config() {
        let message = refused_yaml(
            "broken",
            "
ekbatan:
  sharding:
    defaultShard: { group: 0, member: 0 }
    groups:
      - group: 0
        name: broken
        members:
          - member: 0
            configs:
              secondaryConfig:
                url: postgres://only-secondary:5432/db
                username: app
                password: secret
",
        );

        assert!(
            message.ends_with(
                "ekbatan.sharding.groups[0].members[0]: configs.primary_config is required"
            ),
            "{message}"
        );
    }
}

mod sharding_config_jackson_binding_test {
    //! Cases 1 to 3 are `sharding_config_yaml_test`'s.

    use super::*;
    use ekbatan::{DataSourceConfig, ShardGroupConfig, ShardMemberConfig, ShardingConfig};

    fn minimal_yaml(extra: &str) -> String {
        format!(
            "
ekbatan:
  sharding:
    defaultShard: {{ group: 0, member: 0 }}
{extra}    groups:
      - group: 0
        name: global
        members:
          - member: 0
            configs:
              primaryConfig:
                url: postgres://primary:5432/db
"
        )
    }

    fn sharding(name: &str, extra: &str) -> ShardingConfig {
        load_yaml(name, &minimal_yaml(extra))
            .unwrap()
            .sharding
            .unwrap()
    }

    #[test]
    fn should_fail_fast_on_unknown_property() {
        let message = refused_yaml(
            "typo",
            "
ekbatan:
  sharding:
    defaultShard: { group: 0, member: 0 }
    groups:
      - group: 0
        name: typo
        memmbers:
          - member: 0
",
        );

        assert!(
            message.ends_with(
                "ekbatan.sharding.groups[0].memmbers means nothing here; known keys: group, name, \
                 members"
            ),
            "{message}"
        );
    }

    #[test]
    fn should_bind_unknown_shard_policy_from_yaml_whatever_the_spelling() {
        for written in ["fail", "FAIL", "Fail"] {
            let config = sharding("policy", &format!("    unknownShardPolicy: {written}\n"));
            assert_eq!(
                config.unknown_shard_policy,
                UnknownShardPolicy::Fail,
                "{written}"
            );
        }
        for written in ["useDefaultShard", "use_default_shard", "USE-DEFAULT-SHARD"] {
            let config = sharding("policy", &format!("    unknownShardPolicy: {written}\n"));
            assert_eq!(
                config.unknown_shard_policy,
                UnknownShardPolicy::UseDefaultShard,
                "{written}"
            );
        }
    }

    #[test]
    fn should_use_default_shard_when_yaml_omits_the_policy() {
        assert_eq!(
            sharding("no-policy", "").unknown_shard_policy,
            UnknownShardPolicy::UseDefaultShard
        );
    }

    /// Java: "unknownShardPolicy must be 'useDefaultShard' or 'fail'". Rust names the values as
    /// `USE_DEFAULT_SHARD` and `FAIL`.
    #[test]
    fn should_refuse_a_policy_value_that_names_neither() {
        let message = refused_yaml("shrug", &minimal_yaml("    unknownShardPolicy: shrug\n"));

        assert!(
            message.ends_with(
                "ekbatan.sharding.unknown_shard_policy must be USE_DEFAULT_SHARD or FAIL"
            ),
            "{message}"
        );
    }

    #[test]
    fn should_name_the_event_tables_schema_eventlog_when_yaml_omits_it() {
        assert_eq!(sharding("no-schema", "").eventlog_schema, "eventlog");
    }

    #[test]
    fn should_bind_the_event_tables_schema_from_yaml() {
        assert_eq!(
            sharding("schema", "    eventlogSchema: orders_eventlog\n").eventlog_schema,
            "orders_eventlog"
        );
    }

    /// Java's message whole, the setting in Rust's spelling.
    #[test]
    fn should_refuse_an_event_tables_schema_the_migrations_and_the_queries_would_not_agree_on() {
        let message = refused_yaml("bad-schema", &minimal_yaml("    eventlogSchema: Orders\n"));

        assert!(
            message.ends_with(
                "ekbatan.sharding: eventlog_schema must be 1 to 63 lowercase letters, digits or \
                 underscores, not starting with a digit; got 'Orders'"
            ),
            "{message}"
        );
    }

    #[test]
    fn should_keep_the_event_tables_schema_set_in_code() {
        let config = ShardingConfig {
            default_shard: ShardIdentifier::DEFAULT,
            groups: vec![ShardGroupConfig {
                group: 0,
                name: "global".to_owned(),
                members: vec![ShardMemberConfig {
                    member: 0,
                    name: None,
                    configs: vec![(
                        ShardMemberConfig::PRIMARY_CONFIG.to_owned(),
                        DataSourceConfig::from_url("postgres://primary:5432/db", 10).unwrap(),
                    )],
                }],
            }],
            unknown_shard_policy: UnknownShardPolicy::UseDefaultShard,
            eventlog_schema: "orders_eventlog".to_owned(),
        };
        config.validate().unwrap();

        assert_eq!(config.eventlog_schema, "orders_eventlog");
    }
}
