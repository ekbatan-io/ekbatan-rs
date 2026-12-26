//! The `ekbatan:` section, read as Java reads it but for a datasource's URL, which is under `url`
//! and in Rust's forms, as in Python (the user's decisions of 2026-12-13), and Java's
//! `driverClassName`, which means nothing here: Java's sharded example config (as JSON), refused as
//! it is and read once its datasources are written Rust's way; the URL's key and forms; key
//! spellings, environment variables, and errors that never show a value.

use std::collections::HashMap;
use std::time::Duration;

use ekbatan::migration::Migrator;
use ekbatan::{
    DataSourceConfig, DatabaseRegistry, Dialect, EkbatanConfig, ShardIdentifier, ShardMemberConfig,
    ShardingConfig, UnknownShardPolicy,
};
use serde_json::{Value, json};

const PASSWORD: &str = "Wallet-Secret-77";

/// Java's `spring-boot-wallet-rest-gradle-sharded-pg` application.yml, as JSON, with the
/// password from the environment and one pgjdbc-only property (`ApplicationName`) renamed to
/// the one tokio-postgres reads (`application_name`). Its one duration is ISO-8601, as every
/// Ekbatan duration is in every port since 2026-12-15.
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
                    "leakDetectionThreshold": "PT0S"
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

/// `tree` with its datasources written Rust's way, the changes a Java file needs: Java's URL key,
/// `jdbcUrl`, renamed `url`; each URL in Rust's form (`jdbc:postgresql://` is `postgres://`); and
/// Java's `driverClassName` dropped.
fn in_rusts_form(tree: &Value) -> Value {
    match tree {
        Value::Object(map) => Value::Object(
            map.iter()
                .filter(|(key, _)| *key != "driverClassName")
                .map(|(key, value)| match (key.as_str(), value) {
                    ("jdbcUrl", Value::String(url)) => (
                        "url".to_owned(),
                        json!(url.replace("jdbc:postgresql://", "postgres://")),
                    ),
                    _ => (key.clone(), in_rusts_form(value)),
                })
                .collect(),
        ),
        Value::Array(items) => Value::Array(items.iter().map(in_rusts_form).collect()),
        other => other.clone(),
    }
}

/// Java's sharded example, its datasources written Rust's way.
fn sharded_example() -> Value {
    in_rusts_form(&java_sharded_example())
}

fn env(vars: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
    let vars: HashMap<String, String> = vars
        .iter()
        .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
        .collect();
    move |name| vars.get(name).cloned()
}

/// A key as Ekbatan names it in a message, in snake_case: `idleTimeout` is `idle_timeout`.
fn snake(key: &str) -> String {
    let mut out = String::new();
    for c in key.chars() {
        if c.is_uppercase() {
            out.push('_');
        }
        out.push(c.to_ascii_lowercase());
    }
    out
}

fn read(tree: &Value) -> Result<EkbatanConfig, ekbatan::Error> {
    EkbatanConfig::from_tree_with_env(tree, &env(&[("DB_PASSWORD", PASSWORD)]))
}

/// What a refused datasource key is told: the keys a datasource has, `url` first.
const DATASOURCE_KEYS: &str = "known keys: url, username, password, data_source_properties, \
     maximum_pool_size, minimum_idle, idle_timeout, pool_timeout, max_lifetime, \
     leak_detection_threshold";

/// Java's file as it is is refused, for its URL key, `jdbcUrl`; with its datasources written
/// Rust's way (`in_rusts_form`), it reads as Java reads it.
#[tokio::test]
async fn javas_sharded_example_reads_as_java_reads_it_once_its_datasources_are_rusts() {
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
            "primary-config": { "url": "mysql://db:3306/app", "maximum_pool_size": 3 }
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
fn a_config_is_found_by_any_spelling_of_its_name() {
    let tree = json!({ "ekbatan": { "sharding": {
        "default_shard": { "group": 0, "member": 0 },
        "groups": [{ "group": 0, "name": "g", "members": [{ "configs": {
            "primary_config": { "url": "postgres://db:5432/app" },
            "lock_config": { "url": "postgres://locks:5432/app" }
        }}]}]
    }}});
    let sharding = read(&tree).unwrap().sharding.unwrap();
    let member = sharding.member(ShardIdentifier::DEFAULT).unwrap();
    for name in ["lock_config", "lock-config", "lockConfig"] {
        let found = member.config_for(name).map(|config| config.url.as_str());
        assert_eq!(found, Some("postgres://locks:5432/app"), "{name}");
    }
    // Built in code, the primary and the replica may be named in snake_case too.
    let config = DataSourceConfig::from_url("postgres://db:5432/app", 10).unwrap();
    let replica = DataSourceConfig::from_url("postgres://replica:5432/app", 10).unwrap();
    let in_code = ShardMemberConfig {
        member: 0,
        name: None,
        configs: vec![
            ("primary_config".to_owned(), config.clone()),
            ("secondary_config".to_owned(), replica),
        ],
    };
    assert!(in_code.validate().is_ok());
    assert_eq!(in_code.primary_config().url, "postgres://db:5432/app");
    assert_eq!(
        in_code.secondary_config().map(|c| c.url.as_str()),
        Some("postgres://replica:5432/app")
    );
    // Two spellings of one name are one config written twice.
    let twice = ShardMemberConfig {
        member: 0,
        name: None,
        configs: vec![
            ("primary_config".to_owned(), config.clone()),
            ("lock_config".to_owned(), config.clone()),
            ("lockConfig".to_owned(), config),
        ],
    };
    let refused = twice.validate().unwrap_err().to_string();
    assert!(refused.contains("given twice"), "{refused}");
}

#[test]
fn environment_variables_fill_in_with_defaults_and_escapes() {
    let tree = json!({ "ekbatan": { "namespace": "${NS:-fallback}", "sharding": {
        "defaultShard": { "group": 0, "member": 0 },
        "groups": [{ "name": "g", "members": [{ "configs": { "primaryConfig": {
            "url": "postgres://${HOST}:${PORT:-5432}/db",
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
        missing.contains("configs.primary_config.url uses ${HOST}, which is not set"),
        "{missing}"
    );
}

/// `${NAME:-fallback}` is read as the shell and Docker Compose read it: the fallback is used when
/// the variable is unset or empty. `${NAME}` alone keeps an empty value, as the shell does.
#[test]
fn a_fallback_is_used_when_the_variable_is_unset_or_empty() {
    let tree = json!({ "ekbatan": { "namespace": "${NS:-fallback}", "sharding": {
        "defaultShard": { "group": 0, "member": 0 },
        "groups": [{ "name": "g", "members": [{ "configs": { "primaryConfig": {
            "url": "postgres://db/wallet${SUFFIX}"
        }}}]}]
    }}});
    for (vars, namespace) in [
        (vec![("SUFFIX", "")], "fallback"),
        (vec![("SUFFIX", ""), ("NS", "")], "fallback"),
        (vec![("SUFFIX", ""), ("NS", "set")], "set"),
    ] {
        let config = EkbatanConfig::from_tree_with_env(&tree, &env(&vars)).unwrap();
        assert_eq!(config.namespace.as_deref(), Some(namespace), "{vars:?}");
        let primary = config
            .sharding
            .unwrap()
            .member(ShardIdentifier::DEFAULT)
            .unwrap()
            .primary_config()
            .clone();
        assert_eq!(
            primary.url, "postgres://db/wallet",
            "an empty ${{SUFFIX}} stays empty"
        );
    }
}

/// A placeholder inside a fallback, as the shell and Docker Compose read it (and Spring its own
/// form): `${A:-${B:-x}}` is A's value, else B's, else `x`. Never a stray `}` or an unfilled
/// `${B:-x}` with no error. The fallback is filled only when it is used, so an unset variable in
/// an unused one stops nothing.
#[test]
fn a_placeholder_inside_a_fallback_is_filled_when_the_fallback_is_used() {
    let namespace = |text: &str, vars: &[(&str, &str)]| {
        let mut tree = sharded_example();
        tree["ekbatan"]["namespace"] = json!(text);
        let mut vars = vars.to_vec();
        vars.push(("DB_PASSWORD", PASSWORD));
        EkbatanConfig::from_tree_with_env(&tree, &env(&vars))
            .map(|config| config.namespace.unwrap())
            .map_err(|e| e.to_string())
    };
    for (vars, filled) in [
        (vec![("A", "a")], "a"),
        (vec![("A", "a"), ("B", "b")], "a"),
        (vec![("B", "b")], "b"),
        (vec![("A", ""), ("B", "b")], "b"),
        (vec![], "x"),
        (vec![("A", ""), ("B", "")], "x"),
    ] {
        assert_eq!(
            namespace("${A:-${B:-x}}", &vars).unwrap(),
            filled,
            "{vars:?}"
        );
    }
    assert_eq!(
        namespace("pre-${A:-${B:-${C:-deep}}}-post", &[]).unwrap(),
        "pre-deep-post"
    );
    assert_eq!(
        namespace("pre-${A:-${B:-${C:-deep}}}-post", &[("C", "c")]).unwrap(),
        "pre-c-post"
    );
    assert_eq!(
        namespace("${A:-x}}", &[]).unwrap(),
        "x}",
        "a `}}` after one is text"
    );
    assert_eq!(
        namespace("${A:-$${B}}", &[]).unwrap(),
        "${B}",
        "`$$` is still one `$`"
    );
    assert_eq!(namespace("${A:-${UNSET}}", &[("A", "a")]).unwrap(), "a");
    let unset = namespace("${A:-${UNSET}}", &[]).unwrap_err();
    assert!(
        unset.contains("ekbatan.namespace uses ${UNSET}, which is not set"),
        "{unset}"
    );
    let unclosed = namespace("${A:-${B:-x}", &[]).unwrap_err();
    assert!(
        unclosed.contains("has a ${ with no closing }"),
        "{unclosed}"
    );
    let spring = namespace("${A:-${B:secret-fallback}}", &[]).unwrap_err();
    assert!(spring.contains("Spring's form"), "{spring}");
    assert!(!spring.contains("secret-fallback"), "{spring}");
}

/// A number or a flag written as text, as Helm and envsubst templates quote them: read as Java
/// reads it (Spring hands Ekbatan the text, Jackson reads `"20"` as 20 and `"true"`, `"True"` or
/// `"TRUE"` as true). Other words stay refused, loudly.
#[test]
fn a_quoted_number_or_flag_is_read_as_java_reads_it() {
    let mut tree = sharded_example();
    tree["ekbatan"]["sharding"]["groups"][0]["members"][0]["configs"]["primaryConfig"]["maximumPoolSize"] =
        json!("20");
    let config = read(&tree).unwrap();
    let primary = config
        .sharding
        .unwrap()
        .member(ShardIdentifier::DEFAULT)
        .unwrap()
        .primary_config()
        .clone();
    assert_eq!(primary.maximum_pool_size, 20);
    let enabled = |value: Value| {
        ekbatan::local_event_handler::LocalEventHandlerConfig::from_value(
            &json!({ "handling": { "enabled": value } }),
        )
        .map(|config| config.handling_enabled)
        .map_err(|e| e.to_string())
    };
    for (value, flag) in [
        (json!(true), true),
        (json!("true"), true),
        (json!("True"), true),
        (json!("TRUE"), true),
        (json!(false), false),
        (json!("false"), false),
        (json!("False"), false),
        (json!("FALSE"), false),
    ] {
        assert_eq!(enabled(value.clone()).unwrap(), flag, "{value}");
    }
    for value in [
        json!("yes"),
        json!("on"),
        json!("1"),
        json!(1),
        json!("tRuE"),
    ] {
        let refused = enabled(value.clone()).unwrap_err();
        assert!(
            refused.contains("must be true or false"),
            "{value}: {refused}"
        );
    }
}

/// `$$` is one literal `$`, as Docker Compose and OpenTelemetry's config files read it (the
/// cases are the OpenTelemetry spec's own, but for a fallback: it is filled as in Compose, not
/// kept as plain text); a filled-in value is never read again, so a `$$` in a variable's value
/// stays as it is.
#[test]
fn a_double_dollar_is_one_literal_dollar() {
    let filled = |password: &str| {
        let tree = json!({ "ekbatan": { "sharding": {
            "defaultShard": { "group": 0, "member": 0 },
            "groups": [{ "name": "g", "members": [{ "configs": { "primaryConfig": {
                "url": "postgres://db/wallet", "username": "wallet", "password": password
            }}}]}]
        }}});
        let config = EkbatanConfig::from_tree_with_env(
            &tree,
            &env(&[("VALUE", "value"), ("ESCAPED", "value$$")]),
        )
        .unwrap();
        let primary = config
            .sharding
            .unwrap()
            .member(ShardIdentifier::DEFAULT)
            .unwrap()
            .primary_config()
            .clone();
        primary.password.unwrap()
    };
    for (written, read) in [
        ("pa$$word", "pa$word"),
        ("a $$ b", "a $ b"),
        ("a $ b", "a $ b"),
        ("$${VALUE}", "${VALUE}"),
        ("$$${VALUE}", "$value"),
        ("$$$${VALUE}", "$${VALUE}"),
        ("${ESCAPED}", "value$$"),
        ("${UNSET:-fall$$back}", "fall$back"),
        ("${UNSET:-${VALUE}}", "value"),
        ("${UNSET:-$${VALUE}}", "${VALUE}"),
    ] {
        assert_eq!(filled(written), read, "{written}");
    }
}

/// Spring's `${NAME:fallback}`, the shell's other forms and a name that is not one are refused by
/// the key's path, naming the variable but never the fallback, which may be a secret.
#[test]
fn springs_form_and_the_other_forms_are_refused_without_showing_the_fallback() {
    let refused = |password: &str| {
        let tree = json!({ "ekbatan": { "sharding": {
            "defaultShard": { "group": 0, "member": 0 },
            "groups": [{ "name": "g", "members": [{ "configs": { "primaryConfig": {
                "url": "postgres://db/wallet", "username": "wallet", "password": password
            }}}]}]
        }}});
        EkbatanConfig::from_tree_with_env(&tree, &env(&[]))
            .unwrap_err()
            .to_string()
    };
    let spring = refused("${DB_PASSWORD:Fallback-Secret-1}");
    assert!(
        spring.contains(
            "configs.primary_config.password uses ${DB_PASSWORD:...}, Spring's form, which is not \
             read here: write ${DB_PASSWORD:-...}"
        ),
        "{spring}"
    );
    assert!(!spring.contains("Fallback-Secret-1"), "{spring}");
    for placeholder in [
        "${DB_PASSWORD-Fallback-Secret-1}",
        "${DB_PASSWORD:?Fallback-Secret-1}",
        "${DB_PASSWORD:+Fallback-Secret-1}",
        "${DB_PASSWORD:=Fallback-Secret-1}",
    ] {
        let error = refused(placeholder);
        assert!(
            error.contains("password uses ${DB_PASSWORD...}, a form not read here"),
            "{error}"
        );
        assert!(!error.contains("Fallback-Secret-1"), "{error}");
    }
    for placeholder in ["${1DB:-Fallback-Secret-1}", "${:-Fallback-Secret-1}", "${}"] {
        let error = refused(placeholder);
        assert!(
            error.contains("password has a placeholder whose name is not letters, digits and _"),
            "{error}"
        );
        assert!(!error.contains("Fallback-Secret-1"), "{error}");
    }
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
        m.contains("groups[1].members[0].configs.primary_config")
            && m.contains("maximum_pool_size"),
        "{m}"
    );
    let m = with(&|t| {
        t.pointer_mut(primary).unwrap()["url"] = json!(format!("postgres://wallet:{PASSWORD}@h/db"))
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
        m.contains("primary_config.poolSize means nothing here"),
        "{m}"
    );
    let m = with(&|t| {
        t.pointer_mut("/ekbatan/sharding/groups/1/members/0/configs")
            .unwrap()
            .as_object_mut()
            .unwrap()
            .remove("primaryConfig");
    });
    assert!(m.contains("primary_config is required"), "{m}");
    let m = with(&|t| t["ekbatan"]["sharding"]["defaultShard"]["group"] = json!(7));
    assert!(
        m.contains("default_shard 7/0 is not one of the configured shards"),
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
    tree["ekbatan"]["jobs"] = json!({ "pollingInterval": "${POLL:-PT5S}" });
    tree["ekbatan"]["local-event-handler"] = json!({
        "handling": { "enabled": "${HANDLING:-false}" },
        "fanoutBatchSize": "${FANOUT:-50}"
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
        missing.contains("ekbatan.jobs.polling_interval uses ${POLL}, which is not set"),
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
        twice.contains("configs.lock_config is given twice"),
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

/// Java's sharded example file, in YAML (Java's own file), TOML and JSON, is refused as it is:
/// three things in it mean nothing here, and each is refused on its own - its URL key (`jdbcUrl`),
/// its `driverClassName`, and its URLs, in Java's JDBC form. With the three changed, the rest of
/// Java's layout reads the same in each format, by the extension, and the same as the tree it is
/// built from in code.
#[test]
fn javas_sharded_file_reads_the_same_in_yaml_toml_and_json_once_its_datasources_are_rusts() {
    let vars = env(&[("DB_PASSWORD", PASSWORD)]);
    let from_tree = everything(&read(&sharded_example()).unwrap());
    // One key a line, so that a line can be dropped as from Java's YAML and TOML.
    let json = TempFile::new(
        "java_sharded.json",
        &serde_json::to_string_pretty(&java_sharded_example()).unwrap(),
    );
    let first = "ekbatan.sharding.groups[0].members[0].configs.";
    let without_driver = |text: &str| -> String {
        text.lines()
            .filter(|line| !line.contains("driverClassName"))
            .map(|line| format!("{line}\n"))
            .collect()
    };
    for java in [
        fixture("java_sharded.yml"),
        fixture("java_sharded.toml"),
        json.0.clone(),
    ] {
        let shown = java.display();
        let extension = java.extension().unwrap().to_str().unwrap();
        let load = |name: &str, text: &str| {
            let file = TempFile::new(&format!("{name}.{extension}"), text);
            EkbatanConfig::load_with_env(&file.0, &vars)
        };
        let refused = |name: &str, text: &str| {
            let message = load(name, text).unwrap_err().to_string();
            assert!(
                !message.contains(PASSWORD),
                "{shown}: the password is shown"
            );
            message
        };
        let text = std::fs::read_to_string(&java).unwrap();
        assert_eq!(text.matches("jdbcUrl").count(), 6, "{shown}");
        assert_eq!(text.matches("jdbc:postgresql://").count(), 6, "{shown}");
        assert!(text.contains("driverClassName"), "{shown}");

        // As it is: refused by the first datasource read for a key of Java's.
        let message = EkbatanConfig::load_with_env(&java, &vars)
            .unwrap_err()
            .to_string();
        assert!(
            message.contains(&format!("{shown}: {first}"))
                && (message.ends_with(&format!(".jdbcUrl means nothing here; {DATASOURCE_KEYS}"))
                    || message.ends_with(&format!(
                        ".driverClassName means nothing here; {DATASOURCE_KEYS}"
                    ))),
            "{message}"
        );
        assert!(
            !message.contains(PASSWORD),
            "{shown}: the password is shown"
        );

        // Each of the three is refused on its own: Java's URL key as any unknown key...
        let message = refused(
            "java-key",
            &without_driver(&text).replace("jdbc:postgresql://", "postgres://"),
        );
        assert!(
            message.contains(first)
                && message.ends_with(&format!(".jdbcUrl means nothing here; {DATASOURCE_KEYS}")),
            "{shown}: {message}"
        );
        // ... `driverClassName` the same way...
        let message = refused(
            "java-urls",
            &text
                .replace("jdbcUrl", "url")
                .replace("jdbc:postgresql://", "postgres://"),
        );
        assert!(
            message.contains(first)
                && message.ends_with(&format!(
                    ".driverClassName means nothing here; {DATASOURCE_KEYS}"
                )),
            "{shown}: {message}"
        );
        // ... and a JDBC URL as the Java port's form.
        let message = refused(
            "java-jdbc",
            &without_driver(&text).replace("jdbcUrl", "url"),
        );
        assert!(
            message.contains(first)
                && message.ends_with(
                    ".url: The URL is a JDBC URL (jdbc:postgresql://...), which is the Java \
                     port's form. Here a PostgreSQL URL is written postgres://host:5432/db, with \
                     the login in username and password."
                ),
            "{shown}: {message}"
        );

        // All three: it reads, and as the tree does.
        let rusts = without_driver(&text)
            .replace("jdbcUrl", "url")
            .replace("jdbc:postgresql://", "postgres://");
        let config = load("java-rusts", &rusts).unwrap();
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
                url: postgres://db:5432/wallet
              lock-config:
                <<: *datasource
                url: postgres://db:5432/wallet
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
        "[ekbatan]\nnamespace = \"${NAMESPACE:-example.wallet}\"\n",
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
    let cases: [(&str, String, &str); 14] = [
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
                "[ekbatan.sharding.defaultShard]\ngroup = 0\nmember = 0\n[[ekbatan.sharding.groups]]\ngroup = 0\nname = \"g\"\n[[ekbatan.sharding.groups.members]]\n[ekbatan.sharding.groups.members.configs.primaryConfig]\nurl = \"postgres://db/x\"\npassword = \"{PASSWORD}\"\nmaximumPoolSize = 0\n"
            ),
            "maximum_pool_size must be at least 1",
        ),
        (
            "url.yaml",
            format!(
                "ekbatan:\n  sharding:\n    default-shard: {{ group: 0, member: 0 }}\n    groups:\n      - group: 0\n        name: g\n        members:\n          - configs:\n              primary-config:\n                url: postgres://app:{PASSWORD}@db/x\n"
            ),
            "The URL carries a user name and a password before an '@'",
        ),
        (
            "jdbc-url.yaml",
            format!(
                "ekbatan:\n  sharding:\n    default-shard: {{ group: 0, member: 0 }}\n    groups:\n      - group: 0\n        name: g\n        members:\n          - configs:\n              primary-config:\n                url: jdbc:postgresql://app:{PASSWORD}@db/x?password={PASSWORD}\n"
            ),
            "The URL is a JDBC URL (jdbc:postgresql://...), which is the Java port's form.",
        ),
        (
            "other-url.toml",
            format!(
                "[ekbatan.sharding.defaultShard]\ngroup = 0\nmember = 0\n[[ekbatan.sharding.groups]]\ngroup = 0\nname = \"g\"\n[[ekbatan.sharding.groups.members]]\n[ekbatan.sharding.groups.members.configs.primaryConfig]\nurl = \"oracle://app:{PASSWORD}@db/x\"\n"
            ),
            "The URL starts 'oracle://', which is not read here.",
        ),
        (
            "url-query.toml",
            format!(
                "[ekbatan.sharding.defaultShard]\ngroup = 0\nmember = 0\n[[ekbatan.sharding.groups]]\ngroup = 0\nname = \"g\"\n[[ekbatan.sharding.groups.members]]\n[ekbatan.sharding.groups.members.configs.primaryConfig]\nurl = \"mysql://db/x?password={PASSWORD}\"\n"
            ),
            "the login password (its 'password' setting)",
        ),
        (
            "property.json",
            json!({ "ekbatan": { "sharding": {
                "defaultShard": { "group": 0, "member": 0 },
                "groups": [{ "group": 0, "name": "g", "members": [{ "configs": {
                    "primaryConfig": {
                        "url": "postgres://db/x",
                        "dataSourceProperties": { "sslpassword": PASSWORD }
                    }
                }}]}]
            }}})
            .to_string(),
            "data_source_properties 'sslpassword' is not a setting read for PostgreSQL",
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

/// In TOML a placeholder is a quoted string, also where a number, a flag or a duration is wanted:
/// the filled-in text is read as the key's type, and text that is not one is refused by the key's
/// path, without the value.
#[test]
fn toml_placeholders_fill_numbers_and_flags_as_their_type() {
    let file = TempFile::new(
        "typed.toml",
        r#"[ekbatan]
namespace = "example.wallet"

[ekbatan.sharding.defaultShard]
group = "${GROUP:-0}"
member = 0

[[ekbatan.sharding.groups]]
group = "${GROUP:-0}"
name = "global"

[[ekbatan.sharding.groups.members]]
member = 0
name = "global"

[ekbatan.sharding.groups.members.configs.primaryConfig]
url = "postgres://db:5432/wallet"
maximumPoolSize = "${POOL:-20}"
poolTimeout = "${POOL_TIMEOUT:-PT5S}"
leakDetectionThreshold = "${LEAK:-PT0S}"

[ekbatan.local-event-handler]
handlingBatchSize = "${BATCH:-100}"

[ekbatan.local-event-handler.handling]
enabled = "${HANDLING:-true}"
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

    // The defaults, read as numbers, durations and a flag.
    let config = read(&[]).unwrap();
    let pool = primary(&config);
    assert_eq!(pool.maximum_pool_size, 20);
    assert_eq!(pool.pool_timeout, Some(std::time::Duration::from_secs(5)));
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
        ("POOL_TIMEOUT", "PT0.25S"),
        ("LEAK", "PT2S"),
        ("BATCH", "3"),
        ("HANDLING", "false"),
    ])
    .unwrap();
    let pool = primary(&config);
    assert_eq!(pool.maximum_pool_size, 7);
    assert_eq!(
        pool.pool_timeout,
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
            "ekbatan.sharding.groups[0].members[0].configs.primary_config.maximum_pool_size must be \
             a whole number",
        ),
        (
            "POOL_TIMEOUT",
            "5s",
            "ekbatan.sharding.groups[0].members[0].configs.primary_config.pool_timeout must be \
             an ISO-8601 duration such as PT30S",
        ),
        (
            "POOL_TIMEOUT",
            "5000",
            "ekbatan.sharding.groups[0].members[0].configs.primary_config.pool_timeout must be \
             an ISO-8601 duration such as PT30S; a bare number is refused (it used to mean \
             milliseconds: 30000 is PT30S)",
        ),
        (
            "GROUP",
            "first",
            "ekbatan.sharding.default_shard.group must be a whole number",
        ),
    ] {
        let message = read(&[(name, value)]).unwrap_err().to_string();
        assert!(message.contains(expected), "{name}={value}: {message}");
        assert!(message.contains("typed.toml"), "{message}");
        assert!(!message.contains(value), "{name}={value}: {message}");
    }
    for (name, value, expected) in [
        ("HANDLING", "yes", "handling.enabled must be true or false"),
        ("BATCH", "lots", "handling_batch_size"),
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

/// Why a file of one datasource, its `key` written as `raw` (raw: `5000` is a number, `"5000"`
/// text), was refused.
fn refused_raw(extension: &str, key: &str, raw: &str, case: usize) -> String {
    let url = ("url", "postgres://db.internal:5432/wallet");
    let text = one_datasource(extension, &[url, (key, "@RAW@")]).replace("\"@RAW@\"", raw);
    let file = TempFile::new(&format!("raw-{key}-{case}.{extension}"), &text);
    match EkbatanConfig::load_with_env(&file.0, &env(&[])) {
        Ok(_) => panic!("{extension}: {key} = {raw} was read"),
        Err(error) => error.to_string(),
    }
}

/// Every Ekbatan duration is ISO-8601 text, the datasource's three too (the user's decision of
/// 2026-12-15): `idleTimeout`, `poolTimeout` and `leakDetectionThreshold` read Java's
/// `Duration.parse` forms in each format, exactly, to the nanosecond, the space around a value
/// stripped. The pool's wait is written in each of its spellings: one key.
#[test]
fn a_datasources_timeouts_are_iso_8601_durations_in_every_format() {
    let url = ("url", "postgres://db.internal:5432/wallet");
    let ms = Duration::from_millis;
    for extension in ["yaml", "toml", "json"] {
        for (case, (idle, wait, leak, expected)) in [
            ("PT10M", "PT30S", "PT0S", (ms(600_000), ms(30_000), ms(0))),
            (
                "P1DT2H",
                "PT0.25S",
                "PT2S",
                (ms(93_600_000), ms(250), ms(2_000)),
            ),
            (
                "pt1m30s",
                "PT0,5S",
                "PT1M",
                (ms(90_000), ms(500), ms(60_000)),
            ),
            (
                "+PT1H",
                "PT1.000000001S",
                " PT2.5S ",
                (ms(3_600_000), Duration::new(1, 1), ms(2_500)),
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let spelling = [
                "pool-timeout",
                "poolTimeout",
                "pool_timeout",
                "pool-timeout",
            ][case];
            let pool = load_one(
                &format!("iso-{case}"),
                extension,
                &[
                    url,
                    ("idleTimeout", idle),
                    (spelling, wait),
                    ("leakDetectionThreshold", leak),
                ],
            )
            .unwrap();
            assert_eq!(
                (
                    pool.idle_timeout.unwrap(),
                    pool.pool_timeout.unwrap(),
                    pool.leak_detection_threshold.unwrap()
                ),
                expected,
                "{extension}: {idle} {spelling} {wait} {leak}"
            );
        }
    }
}

/// A number, bare or quoted, is refused for each of the three, never read in some unit: the
/// message names the key, gives an ISO-8601 example, and says what a number used to mean, so an
/// old file converts. So is any other text, a negative duration, and one longer than Java's
/// `Duration` holds. No message shows the value.
#[test]
fn a_datasources_timeouts_refuse_numbers_saying_they_were_milliseconds() {
    let at = "ekbatan.sharding.groups[0].members[0].configs.primary_config";
    let mut case = 0;
    for extension in ["yaml", "toml", "json"] {
        for (key, such_as, old) in [
            ("idleTimeout", "PT10M", "600000 is PT10M"),
            ("poolTimeout", "PT30S", "30000 is PT30S"),
            (
                "leakDetectionThreshold",
                "PT30S, or PT0S for off",
                "30000 is PT30S",
            ),
        ] {
            let not_iso = format!(
                "{at}.{} must be an ISO-8601 duration such as {such_as}",
                snake(key)
            );
            // The old examples' values (`connectionTimeout = 5000`, the key `poolTimeout` since,
            // and `leakDetectionThreshold = 0`) and the other ways of writing a number: a number
            // of the format's own, or text of digits with a sign or a decimal point at most.
            for raw in [
                "600000",
                "5000",
                "0",
                "1.5",
                "-5",
                "\"600000\"",
                "\"0\"",
                "\" 5000 \"",
                "\"-5\"",
                "\"+5\"",
                "\"1.5\"",
                "\".5\"",
                "\"5.\"",
            ] {
                case += 1;
                let message = refused_raw(extension, key, raw, case);
                assert!(
                    message.contains(&format!(
                        "{not_iso}; a bare number is refused (it used to mean milliseconds: {old})"
                    )),
                    "{extension}: {key} = {raw}: {message}"
                );
            }
            // Text that is not a number gets no word about numbers: `5s` is what people will try.
            for raw in [
                "\"5s\"",
                "\"500ms\"",
                "\"10m\"",
                "\"abc\"",
                "\"1e3\"",
                "\"P1W\"",
                "\"PT1.5M\"",
                "\"P1.5D\"",
                "\"PT\"",
                "\"\"",
                "\"PT9223372036854775808S\"",
                "\"P106751991167301D\"",
                "true",
            ] {
                case += 1;
                let message = refused_raw(extension, key, raw, case);
                assert!(
                    message.contains(&not_iso) && !message.contains("bare number"),
                    "{extension}: {key} = {raw}: {message}"
                );
                let value = raw.trim_matches('"');
                if value.len() > 2 {
                    assert!(
                        !message.contains(value),
                        "{extension}: {key} = {raw}: {message}"
                    );
                }
            }
            for raw in ["\"-PT1S\"", "\"PT-1S\"", "\"-PT0.5S\"", "\"P-1DT1S\""] {
                case += 1;
                let message = refused_raw(extension, key, raw, case);
                assert!(
                    message.contains(&format!("{at}.{} cannot be negative", snake(key))),
                    "{extension}: {key} = {raw}: {message}"
                );
                assert!(!message.contains(raw.trim_matches('"')), "{message}");
            }
        }
    }
}

/// A zero wait for a connection, or zero for keeping an idle one, is refused by name: bb8, the
/// pool, panics on either. Leak detection takes any duration, zero for off: Hikari's 2-second
/// floor is not Rust's.
#[test]
fn zero_pool_timeouts_are_refused_and_leak_detection_takes_any_duration() {
    let url = ("url", "postgres://db.internal:5432/wallet");
    let at = "ekbatan.sharding.groups[0].members[0].configs.primary_config";
    for extension in ["yaml", "toml", "json"] {
        for (key, expected) in [
            (
                "idleTimeout",
                "idle_timeout must be more than zero (left out, it is 10 minutes)",
            ),
            (
                "poolTimeout",
                "pool_timeout must be more than zero (left out, it is 30 seconds)",
            ),
        ] {
            let message = load_one(&format!("zero-{key}"), extension, &[url, (key, "PT0S")])
                .unwrap_err()
                .to_string();
            assert!(
                message.contains(&format!("{at}: {expected}")),
                "{extension}: {key}: {message}"
            );
        }
        let pool = load_one(
            "leak-off",
            extension,
            &[url, ("leakDetectionThreshold", "PT0S")],
        )
        .unwrap();
        assert_eq!(pool.leak_detection_threshold, Some(Duration::ZERO));
        let pool = load_one(
            "leak-short",
            extension,
            &[url, ("leakDetectionThreshold", "PT0.5S")],
        )
        .unwrap();
        assert_eq!(
            pool.leak_detection_threshold,
            Some(Duration::from_millis(500))
        );
    }
}

/// A connection's age limit, `max_lifetime` (Java's `maxLifetime`), is read in each of its
/// spellings, one key, in YAML, TOML and JSON, as ISO-8601 text to the nanosecond, the space
/// around it stripped; left out, the config holds none (the pool then uses 30 minutes).
#[test]
fn a_datasources_max_lifetime_is_read_in_every_spelling_and_format() {
    let url = ("url", "postgres://db.internal:5432/wallet");
    for extension in ["yaml", "toml", "json"] {
        for (case, (spelling, written, expected)) in [
            ("max_lifetime", "PT30M", Duration::from_secs(1_800)),
            ("maxLifetime", "PT1S", Duration::from_secs(1)),
            ("max-lifetime", "P1DT2H", Duration::from_secs(93_600)),
            ("max_lifetime", " pt0.000000001s ", Duration::from_nanos(1)),
        ]
        .into_iter()
        .enumerate()
        {
            let pool = load_one(
                &format!("lifetime-{case}"),
                extension,
                &[url, (spelling, written)],
            )
            .unwrap();
            assert_eq!(
                pool.max_lifetime,
                Some(expected),
                "{extension}: {spelling} = {written}"
            );
        }
        let pool = load_one("lifetime-left-out", extension, &[url]).unwrap();
        assert_eq!(pool.max_lifetime, None, "{extension}");
        // Two spellings of the one key are refused, as for every key.
        let message = load_one(
            "lifetime-twice",
            extension,
            &[url, ("max_lifetime", "PT1M"), ("maxLifetime", "PT2M")],
        )
        .unwrap_err()
        .to_string();
        assert!(
            message.contains("are one key, written twice")
                && message.contains("'max_lifetime'")
                && message.contains("'maxLifetime'"),
            "{extension}: {message}"
        );
    }
}

/// A number, bare or quoted, is refused for `max_lifetime`, never read in some unit. The key is
/// newer than the change to ISO-8601, so a number never meant anything here and the message says
/// only that it is refused. Other text gets no word about numbers; a negative one is refused as
/// such; zero is refused saying how to write "no limit" (bb8 panics on it, and HikariCP and
/// SQLAlchemy read it two opposite ways). No message shows the value.
#[test]
fn a_max_lifetime_refuses_numbers_other_text_and_zero() {
    let at = "ekbatan.sharding.groups[0].members[0].configs.primary_config";
    let not_iso = format!("{at}.max_lifetime must be an ISO-8601 duration such as PT30M");
    let mut case = 0;
    for extension in ["yaml", "toml", "json"] {
        for raw in [
            "1800000",
            "1800",
            "0",
            "1.5",
            "-5",
            "\"1800000\"",
            "\" 1800 \"",
            "\"+5\"",
            "\".5\"",
        ] {
            case += 1;
            let message = refused_raw(extension, "maxLifetime", raw, case);
            assert!(
                message.ends_with(&format!("{not_iso}; a bare number is refused")),
                "{extension}: max_lifetime = {raw}: {message}"
            );
        }
        for raw in ["\"30m\"", "\"1h\"", "\"P1W\"", "\"PT\"", "\"\"", "true"] {
            case += 1;
            let message = refused_raw(extension, "maxLifetime", raw, case);
            assert!(
                message.contains(&not_iso) && !message.contains("bare number"),
                "{extension}: max_lifetime = {raw}: {message}"
            );
            let value = raw.trim_matches('"');
            if value.len() > 2 {
                assert!(!message.contains(value), "{extension}: {raw}: {message}");
            }
        }
        for raw in ["\"-PT1S\"", "\"PT-30M\""] {
            case += 1;
            let message = refused_raw(extension, "maxLifetime", raw, case);
            assert!(
                message.contains(&format!("{at}.max_lifetime cannot be negative")),
                "{extension}: max_lifetime = {raw}: {message}"
            );
        }
        for zero in ["PT0S", "P0D", "PT0.0S"] {
            let message = load_one(
                "lifetime-zero",
                extension,
                &[
                    ("url", "postgres://db.internal:5432/wallet"),
                    ("max_lifetime", zero),
                ],
            )
            .unwrap_err()
            .to_string();
            assert!(
                message.ends_with(&format!(
                    "{at}: max_lifetime must be more than zero (left out, it is 30 minutes); for \
                     practically no limit, write a long one, such as P30D"
                )),
                "{extension}: {zero}: {message}"
            );
        }
    }
}

/// The pool's wait was `connection_timeout` until 2026-12-16; it is `pool_timeout`, as in Python
/// (Java's `poolTimeout`). The old key, in every spelling (HikariCP's `connectionTimeout` among
/// them), is refused with a message naming `pool_timeout`, in YAML, TOML and JSON, also when
/// `pool_timeout` is written beside it: never ignored. The password beside it never shows.
#[test]
fn the_old_connection_timeout_key_is_refused_naming_pool_timeout() {
    for extension in ["yaml", "toml", "json"] {
        for key in [
            "connection_timeout",
            "connectionTimeout",
            "connection-timeout",
        ] {
            for beside in [None, Some(("pool_timeout", "PT5S"))] {
                let mut fields = vec![
                    ("url", "postgres://db:5432/wallet"),
                    (key, "PT5S"),
                    ("password", PASSWORD),
                ];
                fields.extend(beside);
                let message = match load_one("old-pool-wait-key", extension, &fields) {
                    Ok(_) => panic!("{extension}, {key}, {beside:?}: read"),
                    Err(error) => error.to_string(),
                };
                assert!(
                    message.ends_with(&format!(
                        "ekbatan.sharding.groups[0].members[0].configs.primary_config.{key} means \
                         nothing here; rename it to pool_timeout, the wait for a connection from \
                         the pool"
                    )),
                    "{extension}, {key}, {beside:?}: {message}"
                );
                assert!(
                    !message.contains(PASSWORD),
                    "{extension}, {key}: the password is shown"
                );
            }
        }
    }
}

/// A datasource's URL is read from `url`, as in Python (the user's decision of 2026-12-13: "only
/// url, like python"), in YAML, TOML and JSON, in each of Rust's forms, and in no other (the
/// user's decision of the same day).
#[test]
fn a_datasources_url_is_read_from_url_in_every_format() {
    // What each is read as: the dialect, and the URL kept.
    let postgres = (Dialect::Postgres, "postgres://db:5432/wallet");
    let mysql = (Dialect::MySql, "mysql://db:3306/wallet");
    let mariadb = (Dialect::MariaDb, "mysql://db:3306/wallet");
    for extension in ["yaml", "toml", "json"] {
        for (url, read) in [
            ("postgres://db:5432/wallet", postgres),
            ("postgresql://db:5432/wallet", postgres),
            ("mysql://db:3306/wallet", mysql),
            ("mariadb://db:3306/wallet", mariadb),
            (
                "sqlite://wallet.db",
                (Dialect::Sqlite, "sqlite://wallet.db"),
            ),
            (
                "sqlite:///var/data/wallet.db",
                (Dialect::Sqlite, "sqlite:///var/data/wallet.db"),
            ),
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

/// What the refusals below must not show of a URL: anything after its scheme.
fn url_rest() -> String {
    format!("app_user:{PASSWORD}@db.internal:4000/wallet_db?password={PASSWORD}")
}

/// A refusal of a file of one datasource: by the URL's path, and showing nothing of the URL but
/// its scheme.
fn url_refused(name: &str, extension: &str, url: &str) -> String {
    let message = load_one(name, extension, &[("url", url), ("password", PASSWORD)])
        .unwrap_err()
        .to_string();
    for hidden in [PASSWORD, "db.internal", "wallet_db", "app_user"] {
        assert!(
            !message.contains(hidden),
            "{extension}, '{hidden}' is shown: {message}"
        );
    }
    let at = "ekbatan.sharding.groups[0].members[0].configs.primary_config.url: ";
    let (_, said) = message
        .split_once(at)
        .unwrap_or_else(|| panic!("{extension}: not by the URL's path: {message}"));
    said.to_owned()
}

/// A JDBC URL - Java's form, in any of its spellings - is refused in a file, as Python refuses it:
/// "the Java port's form", naming the form read here for its database.
#[test]
fn a_jdbc_url_in_a_file_is_refused_naming_rusts_form() {
    for extension in ["yaml", "toml", "json"] {
        for (scheme, form) in [
            (
                "jdbc:postgresql://",
                "PostgreSQL URL is written postgres://host:5432/db",
            ),
            ("jdbc:mysql://", "MySQL URL is written mysql://host:3306/db"),
            (
                "jdbc:mariadb://",
                "MariaDB URL is written mariadb://host:3306/db",
            ),
            (
                "jdbc:mysql:aurora://",
                "MySQL URL is written mysql://host:3306/db",
            ),
            (
                "jdbc:mariadb:sequential://",
                "MariaDB URL is written mariadb://host:3306/db",
            ),
        ] {
            let said = url_refused("url-jdbc", extension, &format!("{scheme}{}", url_rest()));
            assert_eq!(
                said,
                format!(
                    "The URL is a JDBC URL ({scheme}...), which is the Java port's form. Here a \
                     {form}, with the login in username and password."
                ),
                "{extension}"
            );
        }
        let said = url_refused(
            "url-jdbc",
            extension,
            "jdbc:sqlite:/var/db.internal/wallet_db.db",
        );
        assert_eq!(
            said,
            "The URL is a JDBC URL (jdbc:sqlite:...), which is the Java port's form. Here a \
             SQLite URL is written sqlite://<path to the file>: sqlite://wallet.db in the \
             working directory, sqlite:///var/data/wallet.db in full.",
            "{extension}"
        );
    }
}

/// Any other URL is refused in a file, listing the forms read: a scheme not read here (another
/// database, a typo), sqlx's `sqlite:` without `//`, and a URL with no scheme - PostgreSQL's
/// `key=value` string among them: a file's URL names its database by its scheme.
#[test]
fn any_other_url_in_a_file_is_refused_listing_the_forms_read() {
    const FORMS: &str = "A URL is written postgres://host:5432/db (or postgresql://), \
                         mysql://host:3306/db, mariadb://host:3306/db or sqlite://<path to the \
                         file>, with the login in username and password.";
    for extension in ["yaml", "toml", "json"] {
        for (url, start) in [
            (
                format!("oracle://{}", url_rest()),
                "The URL starts 'oracle://', which is not read here.",
            ),
            (
                format!("http://{}", url_rest()),
                "The URL starts 'http://', which is not read here.",
            ),
            (
                format!("postgress://{}", url_rest()),
                "The URL starts 'postgress://', which is not read here.",
            ),
            (
                url_rest(),
                "The URL starts with no scheme (such as postgres://) to tell the database by.",
            ),
            (
                format!("host=db.internal dbname=wallet_db password={PASSWORD}"),
                "The URL starts with no scheme (such as postgres://) to tell the database by.",
            ),
        ] {
            let said = url_refused("url-other", extension, &url);
            assert_eq!(said, format!("{start} {FORMS}"), "{extension}");
        }
        let said = url_refused(
            "url-other",
            extension,
            "sqlite:/var/db.internal/wallet_db.db",
        );
        assert_eq!(
            said,
            "The URL starts 'sqlite:' without '//'. A SQLite URL is written sqlite://<path to \
             the file>: sqlite://wallet.db in the working directory, \
             sqlite:///var/data/wallet.db in full.",
            "{extension}"
        );
    }
}

/// Java's `driverClassName` means nothing here in any spelling, as in Python: the URL picks the
/// driver. A file that sets it is refused by the message any unknown key gets.
#[test]
fn javas_driver_class_name_is_refused_as_any_unknown_key() {
    for extension in ["yaml", "toml", "json"] {
        for key in ["driverClassName", "driver-class-name", "driver_class_name"] {
            let message = load_one(
                "driver-class-name",
                extension,
                &[
                    ("url", "postgres://db:5432/wallet"),
                    (key, "org.postgresql.Driver"),
                    ("password", PASSWORD),
                ],
            )
            .unwrap_err()
            .to_string();
            assert!(
                message.ends_with(&format!(
                    "ekbatan.sharding.groups[0].members[0].configs.primary_config.{key} means \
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
                    "ekbatan.sharding.groups[0].members[0].configs.primary_config.{key} means \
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
                "ekbatan.sharding.groups[0].members[0].configs.primary_config.url is required"
            ),
            "{extension}: {message}"
        );
    }
}

/// The handler time limit and its switch from real files, YAML with Java's kebab-case keys and
/// TOML with Rust's snake_case ones, a placeholder filling each; zero and a bare number refused,
/// zero saying how to turn the limit off. The handling job reads them through `handling_job`
/// (wallet-example's `handler_timeout` test runs jobs built that way).
#[test]
fn the_handler_time_limit_and_its_switch_read_from_files() {
    let yaml = TempFile::new(
        "limit.yaml",
        "ekbatan:\n  local-event-handler:\n    handling-handler-timeout: \"${LIMIT:-PT1M}\"\n    \
         handling-handler-timeout-enabled: \"${LIMITED:-true}\"\n",
    );
    let toml = TempFile::new(
        "limit.toml",
        "[ekbatan.local_event_handler]\nhandling_handler_timeout = \"${LIMIT:-PT1M}\"\n\
         handling_handler_timeout_enabled = \"${LIMITED:-true}\"\n",
    );
    for file in [&yaml, &toml] {
        let read = |vars: &[(&str, &str)]| {
            let config = EkbatanConfig::load_with_env(&file.0, &env(vars)).unwrap();
            ekbatan::local_event_handler::LocalEventHandlerConfig::from_value(
                config.local_event_handler.as_ref().unwrap(),
            )
        };
        let shown = file.0.display();
        let defaults = read(&[]).unwrap();
        assert_eq!(
            defaults.handling_handler_timeout,
            Some(Duration::from_secs(60)),
            "{shown}"
        );
        assert_eq!(
            defaults.handling_handler_timeout_enabled,
            Some(true),
            "{shown}"
        );
        let set = read(&[("LIMIT", "PT2.5S"), ("LIMITED", "false")]).unwrap();
        assert_eq!(
            set.handling_handler_timeout,
            Some(Duration::from_millis(2500)),
            "{shown}"
        );
        assert_eq!(set.handling_handler_timeout_enabled, Some(false), "{shown}");
        let zero = read(&[("LIMIT", "PT0S")]).unwrap_err().to_string();
        assert_eq!(
            zero,
            "invalid configuration: ekbatan.local_event_handler.handling_handler_timeout must \
             be a positive ISO-8601 duration such as PT1M; to turn the limit off, set \
             handling_handler_timeout_enabled to false",
            "{shown}"
        );
        let bare = read(&[("LIMIT", "60")]).unwrap_err().to_string();
        assert!(
            bare.contains("handling_handler_timeout must be a positive ISO-8601 duration"),
            "{shown}: {bare}"
        );
    }
}

/// `sharding.eventlog_schema`, the event tables' schema (docs/EVENTLOG-SCHEMA-LEDGER.md): every
/// spelling reads, in every format; a placeholder fills it; left out, it is `eventlog`; and code
/// that changes it after loading wins over the file, on the layout or on the registry.
#[test]
fn the_event_tables_schema_reads_in_every_spelling_format_and_placeholder() {
    let tree = |key: &str, value: &str| {
        let mut tree = json!({ "ekbatan": { "sharding": {
            "default_shard": { "group": 0, "member": 0 },
            "groups": [{ "group": 0, "name": "g", "members": [{ "configs": {
                "primary_config": { "url": "postgres://db:5432/app" }
            }}]}]
        }}});
        tree["ekbatan"]["sharding"][key] = json!(value);
        tree
    };
    let schema = |tree: &Value, vars: &[(&str, &str)]| {
        EkbatanConfig::from_tree_with_env(tree, &env(vars))
            .map(|c| c.sharding.unwrap().eventlog_schema)
    };
    for key in ["eventlog_schema", "eventlog-schema", "eventlogSchema"] {
        assert_eq!(
            schema(&tree(key, "orders_eventlog"), &[]).unwrap(),
            "orders_eventlog",
            "{key}"
        );
    }
    let mut left_out = tree("eventlog_schema", "x");
    left_out["ekbatan"]["sharding"]
        .as_object_mut()
        .unwrap()
        .remove("eventlog_schema");
    assert_eq!(schema(&left_out, &[]).unwrap(), "eventlog");
    assert_eq!(ShardingConfig::DEFAULT_EVENTLOG_SCHEMA, "eventlog");

    // Placeholders, as in every value.
    let placeholder = tree("eventlog_schema", "${EVENTLOG_SCHEMA}");
    assert_eq!(
        schema(&placeholder, &[("EVENTLOG_SCHEMA", "billing_eventlog")]).unwrap(),
        "billing_eventlog"
    );
    let unset = schema(&placeholder, &[]).unwrap_err().to_string();
    assert!(
        unset
            .contains("ekbatan.sharding.eventlog_schema uses ${EVENTLOG_SCHEMA}, which is not set"),
        "{unset}"
    );
    let fallback = tree("eventlog_schema", "${EVENTLOG_SCHEMA:-orders_eventlog}");
    assert_eq!(schema(&fallback, &[]).unwrap(), "orders_eventlog");
    let prefixed = tree("eventlog_schema", "${SERVICE:-wallet}_eventlog");
    assert_eq!(
        schema(&prefixed, &[("SERVICE", "orders")]).unwrap(),
        "orders_eventlog"
    );

    // The files: YAML in kebab-case, TOML in snake_case, JSON in camelCase.
    let yaml = TempFile::new(
        "eventlog-schema.yaml",
        "ekbatan:\n  sharding:\n    eventlog-schema: orders_eventlog\n    default-shard: {group: 0, \
         member: 0}\n    groups:\n      - group: 0\n        name: g\n        members:\n          \
         - configs:\n              primary-config:\n                url: \"postgres://db:5432/app\"\n",
    );
    let toml = TempFile::new(
        "eventlog-schema.toml",
        "[ekbatan.sharding]\neventlog_schema = \"orders_eventlog\"\n\n\
         [ekbatan.sharding.default_shard]\ngroup = 0\nmember = 0\n\n[[ekbatan.sharding.groups]]\n\
         group = 0\nname = \"g\"\n\n[[ekbatan.sharding.groups.members]]\n\n\
         [ekbatan.sharding.groups.members.configs.primary_config]\nurl = \"postgres://db:5432/app\"\n",
    );
    let json = TempFile::new(
        "eventlog-schema.json",
        &json!({ "ekbatan": { "sharding": {
            "eventlogSchema": "orders_eventlog",
            "defaultShard": { "group": 0, "member": 0 },
            "groups": [{ "group": 0, "name": "g", "members": [{ "configs": {
                "primaryConfig": { "url": "postgres://db:5432/app" }
            }}]}]
        }}})
        .to_string(),
    );
    for file in [&yaml, &toml, &json] {
        let layout = EkbatanConfig::load(&file.0).unwrap().sharding.unwrap();
        assert_eq!(layout.eventlog_schema, "orders_eventlog", "{:?}", file.0);
        // What the registry built from it carries.
        let registry = DatabaseRegistry::from_sharding_config(&layout).unwrap();
        assert_eq!(registry.eventlog_schema(), "orders_eventlog");
        // Code set after loading wins: on the layout, or on the registry.
        let mut changed = layout.clone();
        changed.eventlog_schema = "billing_eventlog".to_owned();
        assert_eq!(
            DatabaseRegistry::from_sharding_config(&changed)
                .unwrap()
                .eventlog_schema(),
            "billing_eventlog"
        );
        assert_eq!(
            registry
                .with_eventlog_schema("payments_eventlog")
                .unwrap()
                .eventlog_schema(),
            "payments_eventlog"
        );
    }
}

/// The name rule (1 to 63 lowercase letters, digits or underscores, not starting with a digit),
/// with the same message as Java's and Python's, after the key's path; a name written twice, and
/// a key that means nothing, are refused as for every key.
#[test]
fn the_event_tables_schema_is_refused_outside_the_name_rule() {
    let tree = |value: Value| {
        let mut tree = json!({ "ekbatan": { "sharding": {
            "default_shard": { "group": 0, "member": 0 },
            "groups": [{ "group": 0, "name": "g", "members": [{ "configs": {
                "primary_config": { "url": "postgres://db:5432/app" }
            }}]}]
        }}});
        tree["ekbatan"]["sharding"]["eventlog_schema"] = value;
        tree
    };
    let refused = |value: Value, vars: &[(&str, &str)]| {
        EkbatanConfig::from_tree_with_env(&tree(value), &env(vars))
            .unwrap_err()
            .to_string()
    };
    assert_eq!(
        refused(json!("Orders"), &[]),
        "invalid configuration: ekbatan.sharding: eventlog_schema must be 1 to 63 lowercase \
         letters, digits or underscores, not starting with a digit; got 'Orders'"
    );
    for name in [
        "orders-log",
        "1x",
        "",
        &"a".repeat(64),
        "orders eventlog",
        "eventlog;drop",
    ] {
        let message = refused(json!(name), &[]);
        assert!(message.ends_with(&format!("got '{name}'")), "{message}");
    }
    // A number reads as its text, as every text value, and starts with a digit.
    assert!(refused(json!(7), &[]).ends_with("got '7'"));
    assert!(refused(json!(["x"]), &[]).ends_with("eventlog_schema must be a text value"));
    // A placeholder's value is held to the rule too.
    let message = refused(
        json!("${EVENTLOG_SCHEMA}"),
        &[("EVENTLOG_SCHEMA", "Billing")],
    );
    assert!(message.ends_with("got 'Billing'"), "{message}");

    let mut twice = tree(json!("orders_eventlog"));
    twice["ekbatan"]["sharding"]["eventlog-schema"] = json!("billing_eventlog");
    let message = EkbatanConfig::from_tree_with_env(&twice, &env(&[]))
        .unwrap_err()
        .to_string();
    assert!(message.contains("are one key, written twice"), "{message}");

    let mut unknown = tree(json!("orders_eventlog"));
    unknown["ekbatan"]["sharding"]["eventlog_schemas"] = json!("x");
    let message = EkbatanConfig::from_tree_with_env(&unknown, &env(&[]))
        .unwrap_err()
        .to_string();
    assert!(
        message.ends_with(
            "ekbatan.sharding.eventlog_schemas means nothing here; known keys: default_shard, \
             groups, unknown_shard_policy, eventlog_schema"
        ),
        "{message}"
    );
}
