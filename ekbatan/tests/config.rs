//! The `ekbatan:` section, read as Java reads it but for a datasource's URL, which is under `url`,
//! as in Python (the user's decision of 2026-12-13: "only url, like python"): Java's sharded
//! example config (as JSON), refused as it is and read once that key is renamed; the URL's key;
//! key spellings, environment variables, and errors that never show a value.

use std::collections::HashMap;

use ekbatan::migration::Migrator;
use ekbatan::{
    DataSourceConfig, DatabaseRegistry, Dialect, EkbatanConfig, ShardIdentifier, ShardMemberConfig,
    UnknownShardPolicy,
};
use serde_json::{Value, json};

const PASSWORD: &str = "Wallet-Secret-77";

/// Java's `spring-boot-wallet-rest-gradle-sharded-pg` application.yml, as JSON, with the
/// password from the environment and one pgjdbc-only property (`ApplicationName`) renamed to
/// the one tokio-postgres reads (`application_name`).
fn java_sharded_example() -> Value {
    let member = |name: &str, port: u16, db: &str| {
        json!({
            "member": 0,
            "name": name,
            "configs": {
                "primaryConfig": {
                    "dataSourceProperties": { "application_name": "wallet-service" },
                    "jdbcUrl": format!("jdbc:postgresql://localhost:{port}/{db}"),
                    "username": "wallet",
                    "password": "${DB_PASSWORD}",
                    "driverClassName": "org.postgresql.Driver",
                    "maximumPoolSize": 20
                },
                "jobsConfig": {
                    "jdbcUrl": format!("jdbc:postgresql://localhost:{port}/{db}"),
                    "username": "wallet",
                    "password": "${DB_PASSWORD}",
                    "maximumPoolSize": 5
                },
                "lockConfig": {
                    "jdbcUrl": format!("jdbc:postgresql://localhost:{port}/{db}"),
                    "username": "wallet",
                    "password": "${DB_PASSWORD}",
                    "maximumPoolSize": 30,
                    "leakDetectionThreshold": 0
                }
            }
        })
    };
    json!({
        "spring": { "application": { "name": "ignored" } },
        "ekbatan": {
            "namespace": "example.wallet",
            "sharding": {
                "defaultShard": { "group": 0, "member": 0 },
                "groups": [
                    { "group": 0, "name": "global", "members": [member("global", 5432, "wallet_global")] },
                    { "group": 1, "name": "mexico", "members": [member("mexico", 5433, "wallet_mexico")] }
                ]
            },
            "local-event-handler": { "handling": { "enabled": true } }
        }
    })
}

/// `tree` with Java's URL key, `jdbcUrl`, renamed `url` wherever it is: the one change a Java
/// file needs.
fn with_url_key(tree: &Value) -> Value {
    match tree {
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(key, value)| {
                    let key = if key == "jdbcUrl" { "url" } else { key };
                    (key.to_owned(), with_url_key(value))
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(with_url_key).collect()),
        other => other.clone(),
    }
}

/// Java's sharded example, its URL key renamed `url`.
fn sharded_example() -> Value {
    with_url_key(&java_sharded_example())
}

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |name| vars.get(name).cloned()
}

fn read(tree: &Value) -> Result<EkbatanConfig, ekbatan::Error> {
    EkbatanConfig::from_tree_with_env(tree, &env(&[("DB_PASSWORD", PASSWORD)]))
}

/// What a refused datasource key is told: the keys a datasource has, `url` first.
const DATASOURCE_KEYS: &str = "known keys: url, username, password, dataSourceProperties, \
     driverClassName, maximumPoolSize, minimumIdle, idleTimeout, connectionTimeout, \
     leakDetectionThreshold";

/// Java's file as it is is refused for its URL key, `jdbcUrl`; with only that key renamed `url`,
/// it reads as Java reads it.
#[tokio::test]
async fn javas_sharded_example_reads_as_java_reads_it_once_its_url_key_is_renamed() {
    let refused = read(&java_sharded_example()).unwrap_err().to_string();
    // The first datasource read is named: a member's configs come in the map's order.
    assert!(
        refused.contains("ekbatan.sharding.groups[0].members[0].configs.")
            && refused.ends_with(&format!(".jdbcUrl means nothing here; {DATASOURCE_KEYS}")),
        "{refused}"
    );
    assert!(!refused.contains(PASSWORD), "{refused}");

    let config = read(&sharded_example()).unwrap();
    assert_eq!(config.namespace.as_deref(), Some("example.wallet"));
    assert!(config.local_event_handler.is_some());
    let sharding = config.sharding.unwrap();
    assert_eq!(sharding.default_shard, ShardIdentifier::new(0, 0));
    assert_eq!(
        sharding.unknown_shard_policy,
        UnknownShardPolicy::UseDefaultShard
    );
    let mexico = sharding.member(ShardIdentifier::new(1, 0)).unwrap();
    let primary = mexico.primary_config();
    assert_eq!(primary.dialect, Dialect::Postgres);
    assert_eq!(primary.url, "postgres://localhost:5433/wallet_mexico");
    assert_eq!(primary.password.as_deref(), Some(PASSWORD));
    assert_eq!(primary.maximum_pool_size, 20);
    assert_eq!(
        mexico.config_for("lockConfig").unwrap().maximum_pool_size,
        30
    );
    assert!(mexico.secondary_config().is_none());

    // What an app builds from it: a registry, and migration targets named as Java names them.
    let registry = DatabaseRegistry::from_sharding_config(&sharding).unwrap();
    assert_eq!(registry.default_shard(), ShardIdentifier::new(0, 0));
    let names: Vec<String> = Migrator::targets(&sharding)
        .into_iter()
        .map(|t| t.name)
        .collect();
    assert_eq!(names, ["global/global", "mexico/mexico"]);

    // The password is nowhere in what can be printed.
    let shown = format!("{sharding:?}");
    assert!(!shown.contains(PASSWORD), "{shown}");
}

#[test]
fn kebab_snake_and_camel_keys_are_one_key() {
    let tree = json!({ "ekbatan": { "sharding": {
        "default-shard": { "group": 0, "member": 0 },
        "unknown_shard_policy": "FAIL",
        "groups": [{ "group": 0, "name": "g", "members": [{ "configs": {
            "primary-config": { "url": "jdbc:mysql://db:3306/app", "maximum_pool_size": 3 }
        }}]}]
    }}});
    let sharding = read(&tree).unwrap().sharding.unwrap();
    assert_eq!(sharding.unknown_shard_policy, UnknownShardPolicy::Fail);
    // Java's UnknownShardPolicy.from: the value's case, '_' and '-' don't matter either.
    for (written, policy) in [
        ("fail", UnknownShardPolicy::Fail),
        ("useDefaultShard", UnknownShardPolicy::UseDefaultShard),
        ("use-default-shard", UnknownShardPolicy::UseDefaultShard),
    ] {
        let mut tree = tree.clone();
        tree["ekbatan"]["sharding"]["unknown_shard_policy"] = json!(written);
        let read_policy = read(&tree).unwrap().sharding.unwrap().unknown_shard_policy;
        assert_eq!(read_policy, policy, "{written}");
    }
    let mut wrong = tree.clone();
    wrong["ekbatan"]["sharding"]["unknown_shard_policy"] = json!("panic");
    assert!(read(&wrong).is_err());
    let primary = sharding
        .member(ShardIdentifier::DEFAULT)
        .unwrap()
        .primary_config();
    assert_eq!(
        (primary.dialect, primary.maximum_pool_size),
        (Dialect::MySql, 3)
    );
}

#[test]
fn environment_variables_fill_in_with_defaults_and_escapes() {
    let tree = json!({ "ekbatan": { "namespace": "${NS:fallback}", "sharding": {
        "defaultShard": { "group": 0, "member": 0 },
        "groups": [{ "name": "g", "members": [{ "configs": { "primaryConfig": {
            "url": "jdbc:postgresql://${HOST}:${PORT:5432}/db",
            "password": "$${not a variable}"
        }}}]}]
    }}});
    let config =
        EkbatanConfig::from_tree_with_env(&tree, &env(&[("HOST", "db.internal")])).unwrap();
    assert_eq!(config.namespace.as_deref(), Some("fallback"));
    let primary = config
        .sharding
        .unwrap()
        .member(ShardIdentifier::DEFAULT)
        .unwrap()
        .primary_config()
        .clone();
    assert_eq!(primary.url, "postgres://db.internal:5432/db");
    assert_eq!(primary.password.as_deref(), Some("${not a variable}"));

    let missing = EkbatanConfig::from_tree_with_env(&tree, &env(&[]))
        .unwrap_err()
        .to_string();
    assert!(
        missing.contains("configs.primaryConfig.url uses ${HOST}, which is not set"),
        "{missing}"
    );
}

/// Each mistake is refused with its path, and no message shows the password.
#[test]
fn mistakes_are_named_by_path_never_by_value() {
    let with = |change: &dyn Fn(&mut Value)| {
        let mut tree = sharded_example();
        change(&mut tree);
        let message = read(&tree).unwrap_err().to_string();
        assert!(!message.contains(PASSWORD), "{message}");
        message
    };
    let primary = "/ekbatan/sharding/groups/1/members/0/configs/primaryConfig";
    let m = with(&|t| {
        *t.pointer_mut(&format!("{primary}/maximumPoolSize"))
            .unwrap() = json!(0)
    });
    assert!(
        m.contains("groups[1].members[0].configs.primaryConfig") && m.contains("maximumPoolSize"),
        "{m}"
    );
    let m = with(&|t| {
        t.pointer_mut(primary).unwrap()["url"] =
            json!(format!("jdbc:postgresql://wallet:{PASSWORD}@h/db"))
    });
    assert!(m.contains("carries a user name and a password"), "{m}");
    let m = with(&|t| {
        t.pointer_mut(primary).unwrap()["dataSourceProperties"] = json!({"PASSWORD": PASSWORD})
    });
    assert!(m.contains("set password instead"), "{m}");
    let m = with(&|t| {
        t.pointer_mut(primary).unwrap()["dataSourceProperties"] = json!({"ApplicationName": "x"})
    });
    assert!(m.contains("application_name"), "{m}");
    let m = with(&|t| t.pointer_mut(primary).unwrap()["poolSize"] = json!(3));
    assert!(
        m.contains("primaryConfig.poolSize means nothing here"),
        "{m}"
    );
    let m = with(&|t| {
        t.pointer_mut("/ekbatan/sharding/groups/1/members/0/configs")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("primaryConfig");
    });
    assert!(m.contains("primaryConfig is required"), "{m}");
    let m = with(&|t| t["ekbatan"]["sharding"]["defaultShard"]["group"] = json!(7));
    assert!(
        m.contains("defaultShard 7/0 is not one of the configured shards"),
        "{m}"
    );
    let m = with(&|t| t["ekbatan"]["sharding"]["groups"][1]["group"] = json!(0));
    assert!(m.contains("group 0 appears twice"), "{m}");
    let m = with(&|t| t["ekbatan"]["shardng"] = json!({}));
    assert!(m.contains("ekbatan.shardng means nothing here"), "{m}");
}

#[test]
fn a_json_file_is_read() {
    let path = std::env::temp_dir().join(format!("ekbatan-config-{}.json", std::process::id()));
    std::fs::write(&path, sharded_example().to_string()).unwrap();
    // SAFETY: this test binary sets no other variable, and no test reads DB_PASSWORD meanwhile
    // other than through this file.
    unsafe { std::env::set_var("DB_PASSWORD", PASSWORD) };
    let config = EkbatanConfig::load_json(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(config.namespace.as_deref(), Some("example.wallet"));
    std::fs::write(
        &path,
        format!("{{\"ekbatan\": {{\"namespace\": \"{PASSWORD}\",,}}}}"),
    )
    .unwrap();
    let broken = EkbatanConfig::load_json(&path).unwrap_err().to_string();
    std::fs::remove_file(&path).unwrap();
    assert!(
        !broken.contains(PASSWORD) && broken.contains("line 1"),
        "{broken}"
    );
}

/// One key written in two spellings, or two names for one config, is refused rather than one of
/// them winning silently (it was the first in byte order); a blank config name too.
#[test]
fn a_key_or_a_config_given_twice_is_refused() {
    let with = |change: &dyn Fn(&mut Value)| {
        let mut tree = sharded_example();
        change(&mut tree);
        read(&tree).unwrap_err().to_string()
    };
    let m = with(&|t| t["ekbatan"]["sharding"]["default-shard"] = json!({"group": 1, "member": 0}));
    assert!(
        m.contains(
            "ekbatan.sharding: 'default-shard' and 'defaultShard' are one key, written twice"
        ),
        "{m}"
    );
    let configs = "/ekbatan/sharding/groups/0/members/0/configs";
    let m = with(&|t| {
        let primary = t
            .pointer(&format!("{configs}/primaryConfig"))
            .unwrap()
            .clone();
        t.pointer_mut(configs).unwrap()["primary-config"] = primary;
    });
    assert!(
        m.contains("configs: 'primary-config' and 'primaryConfig' name one config"),
        "{m}"
    );
    let m = with(&|t| {
        let primary = t
            .pointer(&format!("{configs}/primaryConfig"))
            .unwrap()
            .clone();
        t.pointer_mut(configs).unwrap()[" "] = primary;
    });
    assert!(m.contains("configs: a config name cannot be blank"), "{m}");
}

/// Placeholders are filled in everywhere under `ekbatan`, as in Java and Python: in `jobs` and
/// `local-event-handler` too, where a number or a flag may then arrive as text.
#[test]
fn placeholders_fill_in_jobs_and_the_event_handler_too() {
    let mut tree = sharded_example();
    tree["ekbatan"]["jobs"] = json!({ "pollingInterval": "${POLL:PT5S}" });
    tree["ekbatan"]["local-event-handler"] = json!({
        "handling": { "enabled": "${HANDLING:false}" },
        "fanoutBatchSize": "${FANOUT:50}"
    });
    let vars = env(&[("DB_PASSWORD", PASSWORD), ("HANDLING", "true")]);
    let config = EkbatanConfig::from_tree_with_env(&tree, &vars).unwrap();
    let jobs = ekbatan::distributed_jobs::JobsConfig::from_value(&config.jobs.unwrap()).unwrap();
    assert_eq!(
        jobs.polling_interval,
        Some(std::time::Duration::from_secs(5))
    );
    let events = ekbatan::local_event_handler::LocalEventHandlerConfig::from_value(
        &config.local_event_handler.unwrap(),
    )
    .unwrap();
    assert!(events.handling_enabled);
    assert_eq!(events.fanout_batch_size, Some(50));

    tree["ekbatan"]["jobs"] = json!({ "pollingInterval": "${POLL}" });
    let missing = EkbatanConfig::from_tree_with_env(&tree, &vars)
        .unwrap_err()
        .to_string();
    assert!(
        missing.contains("ekbatan.jobs.pollingInterval uses ${POLL}, which is not set"),
        "{missing}"
    );
}

/// A file's errors name the file.
#[test]
fn a_files_errors_name_the_file() {
    let path = std::env::temp_dir().join(format!("ekbatan-named-{}.json", std::process::id()));
    let mut tree = sharded_example();
    tree["ekbatan"]["shardng"] = json!({});
    std::fs::write(&path, tree.to_string()).unwrap();
    let message = EkbatanConfig::load_json(&path).unwrap_err().to_string();
    std::fs::remove_file(&path).unwrap();
    assert!(
        message.contains(&format!(
            "{}: ekbatan.shardng means nothing here",
            path.display()
        )),
        "{message}"
    );
}

/// The same name checks for a member built in code.
#[test]
fn a_member_built_in_code_gets_the_same_name_checks() {
    let config = || DataSourceConfig::new(Dialect::Postgres, "postgres://db:5432/wallet", 5);
    let member = |names: &[&str]| ShardMemberConfig {
        member: 0,
        name: None,
        configs: names.iter().map(|n| ((*n).to_owned(), config())).collect(),
    };
    assert!(member(&["primaryConfig", "lockConfig"]).validate().is_ok());
    let twice = member(&["primaryConfig", "lockConfig", "lockConfig"])
        .validate()
        .unwrap_err()
        .to_string();
    assert!(
        twice.contains("configs.lockConfig is given twice"),
        "{twice}"
    );
    let blank = member(&["primaryConfig", " "])
        .validate()
        .unwrap_err()
        .to_string();
    assert!(blank.contains("a config name cannot be blank"), "{blank}");
}

/// Everything a config holds, the secrets the Debug output hides included: to compare two reads.
fn everything(config: &EkbatanConfig) -> String {
    let mut out = format!("{config:?}");
    for group in config.sharding.iter().flat_map(|s| &s.groups) {
        for member in &group.members {
            for (name, data_source) in &member.configs {
                out += &format!(
                    "|{name}: {:?} {:?}",
                    data_source.password, data_source.data_source_properties
                );
            }
        }
    }
    out
}

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name)
}

/// A file of this test's own, in the temp directory, removed when dropped.
struct TempFile(std::path::PathBuf);

impl TempFile {
    fn new(name: &str, text: &str) -> TempFile {
        let path = std::env::temp_dir().join(format!("ekbatan-{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        TempFile(path)
    }
}

impl Drop for TempFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// Java's sharded example file, in YAML (Java's own file), TOML and JSON, is refused as it is, for
/// its URL key (`jdbcUrl`). With only that key renamed `url`, each reads the same, by the
/// extension, and the same as the tree it is built from in code.
#[test]
fn javas_sharded_file_reads_the_same_in_yaml_toml_and_json_once_its_url_key_is_renamed() {
    let vars = env(&[("DB_PASSWORD", PASSWORD)]);
    let from_tree = everything(&read(&sharded_example()).unwrap());
    let json = TempFile::new("java_sharded.json", &java_sharded_example().to_string());
    for java in [
        fixture("java_sharded.yml"),
        fixture("java_sharded.toml"),
        json.0.clone(),
    ] {
        let shown = java.display();
        let refused = EkbatanConfig::load_with_env(&java, &vars)
            .unwrap_err()
            .to_string();
        assert!(
            refused.contains(&format!(
                "{shown}: ekbatan.sharding.groups[0].members[0].configs."
            )) && refused.ends_with(&format!(".jdbcUrl means nothing here; {DATASOURCE_KEYS}")),
            "{refused}"
        );
        assert!(
            !refused.contains(PASSWORD),
            "{shown}: the password is shown"
        );

        // Only the URL key renamed: once in each of the six datasources.
        let text = std::fs::read_to_string(&java).unwrap();
        assert_eq!(text.matches("jdbcUrl").count(), 6, "{shown}");
        let extension = java.extension().unwrap().to_str().unwrap();
        let renamed = TempFile::new(
            &format!("java-renamed.{extension}"),
            &text.replace("jdbcUrl", "url"),
        );
        let config = EkbatanConfig::load_with_env(&renamed.0, &vars).unwrap();
        assert_eq!(everything(&config), from_tree, "{shown}");
        let events = ekbatan::local_event_handler::LocalEventHandlerConfig::from_value(
            config.local_event_handler.as_ref().unwrap(),
        )
        .unwrap();
        assert!(events.handling_enabled, "{shown}");
    }
    // `load_json` reads JSON whatever the file's name, as before; `load` goes by the name.
    let renamed = TempFile::new("settings.conf", r#"{ "ekbatan": { "namespace": "x" } }"#);
    let config = EkbatanConfig::load_json(&renamed.0).unwrap();
    assert_eq!(config.namespace.as_deref(), Some("x"));
    assert!(EkbatanConfig::load(&renamed.0).is_err());
}

/// YAML as Spring reads it where that matters: merge keys apply, a key given twice is refused;
/// and text that only looks like a number or a boolean stays text.
#[test]
fn yaml_merges_refuses_a_key_twice_and_keeps_text_as_text() {
    let file = TempFile::new(
        "merge.yaml",
        r#"
x-datasource: &datasource
  username: wallet
  password: 000123
  maximum-pool-size: 7
  data-source-properties:
    application_name: yes
ekbatan:
  sharding:
    default-shard: { group: 0, member: 0 }
    groups:
      - group: 0
        name: global
        members:
          - member: 0
            configs:
              primary-config:
                <<: *datasource
                url: jdbc:postgresql://db:5432/wallet
              lock-config:
                <<: *datasource
                url: jdbc:postgresql://db:5432/wallet
                maximum-pool-size: 30
  local-event-handler:
    handling:
      enabled: yes
"#,
    );
    let config = EkbatanConfig::load_with_env(&file.0, &env(&[])).unwrap();
    let member = config
        .sharding
        .as_ref()
        .unwrap()
        .member(ShardIdentifier::DEFAULT)
        .unwrap();
    let primary = member.primary_config();
    assert_eq!(primary.username.as_deref(), Some("wallet"));
    assert_eq!(primary.password.as_deref(), Some("000123"));
    assert_eq!(primary.maximum_pool_size, 7);
    assert_eq!(
        primary.data_source_properties,
        [("application_name".to_owned(), "yes".to_owned())]
    );
    assert_eq!(
        member.config_for("lockConfig").unwrap().maximum_pool_size,
        30
    );
    // `yes` is not a boolean: the switch says what it takes.
    let refused = ekbatan::local_event_handler::LocalEventHandlerConfig::from_value(
        config.local_event_handler.as_ref().unwrap(),
    )
    .unwrap_err()
    .to_string();
    assert!(
        refused.contains("enabled must be true or false"),
        "{refused}"
    );

    let twice = TempFile::new("twice.yml", "ekbatan:\n  namespace: a\n  namespace: b\n");
    let message = EkbatanConfig::load_with_env(&twice.0, &env(&[]))
        .unwrap_err()
        .to_string();
    assert!(
        message.ends_with("twice.yml is not valid YAML (line 3, column 3)"),
        "{message}"
    );
    let two = TempFile::new("two.yaml", "ekbatan:\n  namespace: a\n---\nother: 1\n");
    let message = EkbatanConfig::load_with_env(&two.0, &env(&[]))
        .unwrap_err()
        .to_string();
    assert!(
        message.contains("two.yaml holds 2 YAML documents"),
        "{message}"
    );
    for (name, text) in [("empty.yaml", ""), ("comments.yml", "# nothing yet\n")] {
        let empty = TempFile::new(name, text);
        let message = EkbatanConfig::load_with_env(&empty.0, &env(&[]))
            .unwrap_err()
            .to_string();
        assert!(
            message.contains("the config has no ekbatan section"),
            "{message}"
        );
    }
}

/// TOML: a placeholder must be in a quoted string; a date is read as its text.
#[test]
fn toml_needs_quoted_placeholders_and_reads_dates_as_text() {
    let unquoted = TempFile::new("unquoted.toml", "[ekbatan]\nnamespace = ${NAMESPACE}\n");
    let message = EkbatanConfig::load_with_env(&unquoted.0, &env(&[]))
        .unwrap_err()
        .to_string();
    assert!(
        message.ends_with("unquoted.toml is not valid TOML (line 2, column 14)"),
        "{message}"
    );
    let quoted = TempFile::new(
        "quoted.toml",
        "[ekbatan]\nnamespace = \"${NAMESPACE:example.wallet}\"\n",
    );
    let config = EkbatanConfig::load_with_env(&quoted.0, &env(&[])).unwrap();
    assert_eq!(config.namespace.as_deref(), Some("example.wallet"));
    let dated = TempFile::new("dated.toml", "[ekbatan]\nnamespace = 2026-12-12\n");
    let config = EkbatanConfig::load_with_env(&dated.0, &env(&[])).unwrap();
    assert_eq!(config.namespace.as_deref(), Some("2026-12-12"));
}

#[test]
fn a_file_whose_extension_names_no_format_is_refused() {
    let file = TempFile::new("app.ini", "[ekbatan]\n");
    let message = EkbatanConfig::load(&file.0).unwrap_err().to_string();
    assert!(
        message.contains(
            "app.ini: cannot tell the format from the extension; use .yaml, .yml, \
                          .toml or .json"
        ),
        "{message}"
    );
    let upper = TempFile::new("APP.YML", "ekbatan:\n  namespace: x\n");
    assert_eq!(
        EkbatanConfig::load(&upper.0).unwrap().namespace.as_deref(),
        Some("x")
    );
}

/// No error shows the password, in any format: not a reader's own message about a broken line
/// that holds it, nor a check on a key beside it, nor a URL that carries it.
#[test]
fn no_error_shows_the_password_in_any_format() {
    let cases: [(&str, String, &str); 12] = [
        (
            "broken-quote.yaml",
            format!("ekbatan:\n  password: \"{PASSWORD}\n  x: 1\n"),
            "is not valid YAML (line 2, column 13)",
        ),
        (
            "broken-colon.yml",
            format!("ekbatan:\n  password: {PASSWORD}: more\n"),
            // At the ':' after the password.
            &format!("is not valid YAML (line 2, column {})", 13 + PASSWORD.len()),
        ),
        (
            "broken-key.yaml",
            format!("ekbatan:\n  {PASSWORD}: 1\n  - x\n"),
            "is not valid YAML (line 3, column",
        ),
        (
            "broken-quote.toml",
            format!("[ekbatan]\npassword = \"{PASSWORD}\n"),
            // At the end of the line, where the closing quote is missing.
            &format!("is not valid TOML (line 2, column {})", 13 + PASSWORD.len()),
        ),
        (
            "broken-bare.toml",
            format!("[ekbatan]\npassword = {PASSWORD}\n"),
            "is not valid TOML (line 2, column 12)",
        ),
        (
            "twice.toml",
            format!("[ekbatan]\npassword = \"{PASSWORD}\"\npassword = \"{PASSWORD}\"\n"),
            "is not valid TOML (line 3, column 1)",
        ),
        (
            "broken.json",
            format!("{{\"ekbatan\": {{\"password\": \"{PASSWORD}\"\n"),
            "is not valid JSON (line 2, column 0)",
        ),
        (
            "unknown-key.yaml",
            format!("ekbatan:\n  password: {PASSWORD}\n"),
            "ekbatan.password means nothing here",
        ),
        (
            "pool.toml",
            format!(
                "[ekbatan.sharding.defaultShard]\ngroup = 0\nmember = 0\n[[ekbatan.sharding.groups]]\ngroup = 0\nname = \"g\"\n[[ekbatan.sharding.groups.members]]\n[ekbatan.sharding.groups.members.configs.primaryConfig]\nurl = \"jdbc:postgresql://db/x\"\npassword = \"{PASSWORD}\"\nmaximumPoolSize = 0\n"
            ),
            "maximumPoolSize must be at least 1",
        ),
        (
            "url.yaml",
            format!(
                "ekbatan:\n  sharding:\n    default-shard: {{ group: 0, member: 0 }}\n    groups:\n      - group: 0\n        name: g\n        members:\n          - configs:\n              primary-config:\n                url: jdbc:postgresql://app:{PASSWORD}@db/x\n"
            ),
            "The URL carries a user name and a password before an '@'",
        ),
        (
            "url-query.toml",
            format!(
                "[ekbatan.sharding.defaultShard]\ngroup = 0\nmember = 0\n[[ekbatan.sharding.groups]]\ngroup = 0\nname = \"g\"\n[[ekbatan.sharding.groups.members]]\n[ekbatan.sharding.groups.members.configs.primaryConfig]\nurl = \"jdbc:mysql://db/x?password={PASSWORD}\"\n"
            ),
            "the login password (its 'password' setting)",
        ),
        (
            "property.json",
            json!({ "ekbatan": { "sharding": {
                "defaultShard": { "group": 0, "member": 0 },
                "groups": [{ "group": 0, "name": "g", "members": [{ "configs": {
                    "primaryConfig": {
                        "url": "jdbc:postgresql://db/x",
                        "dataSourceProperties": { "sslpassword": PASSWORD }
                    }
                }}]}]
            }}})
            .to_string(),
            "dataSourceProperties 'sslpassword' is not a setting read for PostgreSQL",
        ),
    ];
    for (name, text, expected) in cases {
        let file = TempFile::new(name, &text);
        let error = EkbatanConfig::load_with_env(&file.0, &env(&[])).unwrap_err();
        let (shown, debug) = (error.to_string(), format!("{error:?}"));
        assert!(
            shown.contains(name),
            "{name}: the file is not named: {shown}"
        );
        assert!(shown.contains(expected), "{name}: {shown}");
        assert!(
            !shown.contains(PASSWORD) && !debug.contains(PASSWORD),
            "{name}: the password is shown: {shown}"
        );
    }
}

/// In TOML a placeholder is a quoted string, also where a number or a flag is wanted: the
/// filled-in text is read as the key's type, and text that is not one is refused by the key's
/// path, without the value.
#[test]
fn toml_placeholders_fill_numbers_and_flags_as_their_type() {
    let file = TempFile::new(
        "typed.toml",
        r#"[ekbatan]
namespace = "example.wallet"

[ekbatan.sharding.defaultShard]
group = "${GROUP:0}"
member = 0

[[ekbatan.sharding.groups]]
group = "${GROUP:0}"
name = "global"

[[ekbatan.sharding.groups.members]]
member = 0
name = "global"

[ekbatan.sharding.groups.members.configs.primaryConfig]
url = "jdbc:postgresql://db:5432/wallet"
maximumPoolSize = "${POOL:20}"
connectionTimeout = "${POOL_TIMEOUT:5000}"
leakDetectionThreshold = "${LEAK:0}"

[ekbatan.local-event-handler]
handlingBatchSize = "${BATCH:100}"

[ekbatan.local-event-handler.handling]
enabled = "${HANDLING:true}"
"#,
    );
    let read = |vars: &[(&str, &str)]| EkbatanConfig::load_with_env(&file.0, &env(vars));
    let events = |config: &EkbatanConfig| {
        ekbatan::local_event_handler::LocalEventHandlerConfig::from_value(
            config.local_event_handler.as_ref().unwrap(),
        )
    };
    let primary = |config: &EkbatanConfig| {
        config
            .sharding
            .as_ref()
            .unwrap()
            .member(ShardIdentifier::DEFAULT)
            .unwrap()
            .primary_config()
            .clone()
    };

    // The defaults, read as numbers and a flag.
    let config = read(&[]).unwrap();
    let pool = primary(&config);
    assert_eq!(pool.maximum_pool_size, 20);
    assert_eq!(
        pool.connection_timeout,
        Some(std::time::Duration::from_secs(5))
    );
    assert_eq!(
        pool.leak_detection_threshold,
        Some(std::time::Duration::ZERO)
    );
    let handler = events(&config).unwrap();
    assert!(handler.handling_enabled);
    assert_eq!(handler.handling_batch_size, Some(100));

    // The variables' values, the same way.
    let config = read(&[
        ("GROUP", "0"),
        ("POOL", "7"),
        ("POOL_TIMEOUT", "250"),
        ("LEAK", "2000"),
        ("BATCH", "3"),
        ("HANDLING", "false"),
    ])
    .unwrap();
    let pool = primary(&config);
    assert_eq!(pool.maximum_pool_size, 7);
    assert_eq!(
        pool.connection_timeout,
        Some(std::time::Duration::from_millis(250))
    );
    assert_eq!(
        pool.leak_detection_threshold,
        Some(std::time::Duration::from_secs(2))
    );
    let handler = events(&config).unwrap();
    assert!(!handler.handling_enabled);
    assert_eq!(handler.handling_batch_size, Some(3));

    // A value that is not of the key's type: refused by the key's path, the value not shown.
    for (name, value, expected) in [
        (
            "POOL",
            "twenty",
            "ekbatan.sharding.groups[0].members[0].configs.primaryConfig.maximumPoolSize must be \
             a whole number",
        ),
        (
            "POOL_TIMEOUT",
            "5s",
            "ekbatan.sharding.groups[0].members[0].configs.primaryConfig.connectionTimeout must \
             be a whole number",
        ),
        (
            "GROUP",
            "first",
            "ekbatan.sharding.defaultShard.group must be a whole number",
        ),
    ] {
        let message = read(&[(name, value)]).unwrap_err().to_string();
        assert!(message.contains(expected), "{name}={value}: {message}");
        assert!(message.contains("typed.toml"), "{message}");
        assert!(!message.contains(value), "{name}={value}: {message}");
    }
    for (name, value, expected) in [
        ("HANDLING", "yes", "handling.enabled must be true or false"),
        ("BATCH", "lots", "handlingBatchSize"),
    ] {
        let config = read(&[(name, value)]).unwrap();
        let message = events(&config).unwrap_err().to_string();
        assert!(message.contains(expected), "{name}={value}: {message}");
        assert!(!message.contains(value), "{name}={value}: {message}");
    }
}

/// A file of one datasource, `fields` its keys and text values, as `extension`'s format writes it.
fn one_datasource(extension: &str, fields: &[(&str, &str)]) -> String {
    match extension {
        "yaml" => {
            let mut text = String::from(
                "ekbatan:
  sharding:
    default-shard: { group: 0, member: 0 }
    groups:
      - name: g
        members:
          - configs:
              primary-config:
",
            );
            for (key, value) in fields {
                text += &format!("                {key}: \"{value}\"\n");
            }
            text
        }
        "toml" => {
            let mut text = String::from(
                r#"[ekbatan.sharding.default-shard]
group = 0
member = 0

[[ekbatan.sharding.groups]]
name = "g"

[[ekbatan.sharding.groups.members]]

[ekbatan.sharding.groups.members.configs.primary-config]
"#,
            );
            for (key, value) in fields {
                text += &format!("{key} = \"{value}\"\n");
            }
            text
        }
        _ => {
            let datasource: serde_json::Map<String, Value> = fields
                .iter()
                .map(|(key, value)| ((*key).to_owned(), json!(value)))
                .collect();
            json!({ "ekbatan": { "sharding": {
                "defaultShard": { "group": 0, "member": 0 },
                "groups": [{ "name": "g", "members": [{ "configs": { "primaryConfig": datasource } }] }]
            }}})
            .to_string()
        }
    }
}

/// The datasource read from a file of one (`one_datasource`), or why the file was refused.
fn load_one(
    name: &str,
    extension: &str,
    fields: &[(&str, &str)],
) -> Result<DataSourceConfig, ekbatan::Error> {
    let file = TempFile::new(
        &format!("{name}.{extension}"),
        &one_datasource(extension, fields),
    );
    EkbatanConfig::load_with_env(&file.0, &env(&[])).map(|config| {
        config
            .sharding
            .unwrap()
            .member(ShardIdentifier::DEFAULT)
            .unwrap()
            .primary_config()
            .clone()
    })
}

/// A datasource's URL is read from `url`, as in Python (the user's decision of 2026-12-13: "only
/// url, like python"), in YAML, TOML and JSON. Every form of URL read before is read there, Rust's
/// own and Java's.
#[test]
fn a_datasources_url_is_read_from_url_in_every_format() {
    // What each is read as: the dialect, and the URL kept.
    let postgres = (Dialect::Postgres, "postgres://db:5432/wallet");
    let mysql = (Dialect::MySql, "mysql://db:3306/wallet");
    let mariadb = (Dialect::MariaDb, "mysql://db:3306/wallet");
    let sqlite = (Dialect::Sqlite, "jdbc:sqlite:wallet.db");
    for extension in ["yaml", "toml", "json"] {
        for (url, read) in [
            ("postgres://db:5432/wallet", postgres),
            ("postgresql://db:5432/wallet", postgres),
            ("jdbc:postgresql://db:5432/wallet", postgres),
            ("mysql://db:3306/wallet", mysql),
            ("jdbc:mysql://db:3306/wallet", mysql),
            ("mariadb://db:3306/wallet", mariadb),
            ("jdbc:mariadb://db:3306/wallet", mariadb),
            ("jdbc:sqlite:wallet.db", sqlite),
        ] {
            let config = load_one("url-key-read", extension, &[("url", url)])
                .unwrap_or_else(|e| panic!("{extension}, {url}: {e}"));
            assert_eq!(
                (config.dialect, config.url.as_str()),
                read,
                "{extension}, {url}"
            );
        }
    }
}

/// Java's URL key, `jdbcUrl`, means nothing here in any spelling: refused by name, as any unknown
/// key is, the message listing `url` among the keys, in YAML, TOML and JSON alike. The password
/// beside it never shows.
#[test]
fn javas_jdbc_url_key_is_refused_in_every_spelling_and_format() {
    for extension in ["yaml", "toml", "json"] {
        for key in ["jdbcUrl", "jdbc-url", "jdbc_url"] {
            let message = load_one(
                "url-key-refused",
                extension,
                &[(key, "jdbc:mysql://db:3306/wallet"), ("password", PASSWORD)],
            )
            .unwrap_err()
            .to_string();
            assert!(
                message.ends_with(&format!(
                    "ekbatan.sharding.groups[0].members[0].configs.primaryConfig.{key} means \
                     nothing here; {DATASOURCE_KEYS}"
                )),
                "{extension}, {key}: {message}"
            );
            assert!(
                !message.contains(PASSWORD),
                "{extension}, {key}: the password is shown"
            );
        }
    }
}

/// A datasource with no URL is refused, naming `url`.
#[test]
fn a_datasource_without_a_url_is_refused_naming_url() {
    for extension in ["yaml", "toml", "json"] {
        let message = load_one("url-key-missing", extension, &[("username", "wallet")])
            .unwrap_err()
            .to_string();
        assert!(
            message.ends_with(
                "ekbatan.sharding.groups[0].members[0].configs.primaryConfig.url is required"
            ),
            "{extension}: {message}"
        );
    }
}
