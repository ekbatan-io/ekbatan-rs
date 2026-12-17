//! An app started from a config file, in each format `EkbatanConfig::load` reads by the
//! extension - YAML, TOML and JSON: the `ekbatan:` section in Java's layout; migrations and the
//! registry built from it, its pools' timeouts written in ISO-8601; driver settings from
//! `dataSourceProperties` seen by the database itself. The three files read the same, and a wrong
//! password in any of them is refused by the database without being shown (on SQLite, which has
//! no login, any password is refused before a file is opened, and not shown either).

mod common;

use ekbatan::aio::{AsyncDatabaseRegistry, AsyncRepository};
use ekbatan::migration::Migrator;
use ekbatan::{Dialect, EkbatanConfig, ShardIdentifier};
use serde_json::json;
use std::time::Duration;
use wallet_example::repository::WalletRepository;

use common::{Cluster, start};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

const WRONG_PASSWORD: &str = "Not-The-Password-58";

/// As a YAML file writes it: what both shards' pools share is written once, under an anchor,
/// and merged into each (`<<: *pool`), as Spring reads it.
const YAML: &str = "\
# The ekbatan section in YAML, laid out as Java's application.yml.
x-pool: &pool
  username: @USER@
@PASSWORD@  maximum-pool-size: 4
  idle-timeout: PT10M
  pool-timeout: PT20S
  max-lifetime: PT25M
  leak-detection-threshold: PT30S
  data-source-properties:
@PROPERTIES@
ekbatan:
  namespace: example.wallet
  sharding:
    default-shard:
      group: 0
      member: 0
    groups:
      - group: 0
        name: global
        members:
          - member: 0
            name: global
            configs:
              primary-config:
                <<: *pool
                url: @URL0@
      - group: 1
        name: mexico
        members:
          - member: 0
            name: mexico
            configs:
              primary-config:
                <<: *pool
                url: @URL1@
";

/// One group of one member, as a TOML file writes it.
const TOML_GROUP: &str = "\
[[ekbatan.sharding.groups]]
group = @GROUP@
name = \"@NAME@\"

[[ekbatan.sharding.groups.members]]
member = 0
name = \"@NAME@\"

[ekbatan.sharding.groups.members.configs.primary-config]
url = \"@URL@\"
username = \"@USER@\"
@PASSWORD@maximum-pool-size = 4
idle-timeout = \"PT10M\"
pool-timeout = \"PT20S\"
max-lifetime = \"PT25M\"
leak-detection-threshold = \"PT30S\"

[ekbatan.sharding.groups.members.configs.primary-config.data-source-properties]
@PROPERTIES@
";

/// The same settings in each format, for the cluster's two shards: `[(format, file)]`.
/// `password` says whether the login carries one (MySQL's and MariaDB's test login has none).
fn write_files(
    cluster: &Cluster,
    dialect: Dialect,
    password: bool,
    tag: &str,
) -> Vec<(&'static str, std::path::PathBuf)> {
    let url = |group: usize| {
        let shard = &cluster.shards[group];
        if dialect == Dialect::Sqlite {
            // A file's full path: `sqlite:///tmp/.../shard_0_0.db`.
            return format!("sqlite://{}", shard.server.url(&shard.database));
        }
        let scheme = match dialect {
            Dialect::Postgres => "postgres",
            Dialect::MySql => "mysql",
            _ => "mariadb",
        };
        let address = shard.server.host.split_once("://").unwrap().1;
        format!("{scheme}://{address}/{}", shard.database)
    };
    let urls = [url(0), url(1)];
    let user = cluster.shards[0].server.username;
    files(dialect, &urls, user, password, tag)
}

/// The settings `write_files` writes, with `urls` the two shards' URLs as written.
fn files(
    dialect: Dialect,
    urls: &[String; 2],
    user: &str,
    password: bool,
    tag: &str,
) -> Vec<(&'static str, std::path::PathBuf)> {
    let url = |group: usize| urls[group].clone();
    // SQLite has no login: no username line (a password, when given, is refused).
    let sqlite = dialect == Dialect::Sqlite;
    // Driver settings as each file writes them: a number stays a number where it can.
    let (yaml_properties, toml_properties, json_properties) = match dialect {
        Dialect::Postgres => (
            "    application_name: wallet-service\n    \
             options: -c statement_timeout=${STATEMENT_TIMEOUT:-1234}\n    connect_timeout: 10",
            "application_name = \"wallet-service\"\n\
             options = \"-c statement_timeout=${STATEMENT_TIMEOUT:-1234}\"\nconnect_timeout = 10",
            json!({
                "application_name": "wallet-service",
                "options": "-c statement_timeout=${STATEMENT_TIMEOUT:-1234}",
                "connect_timeout": 10
            }),
        ),
        Dialect::MySql | Dialect::MariaDb => (
            "    timezone: +05:30\n    init_command: SET SESSION wait_timeout = 1234\n    \
             connect_timeout: 10",
            "timezone = \"+05:30\"\ninit_command = \"SET SESSION wait_timeout = 1234\"\n\
             connect_timeout = 10",
            json!({
                "timezone": "+05:30",
                "init_command": "SET SESSION wait_timeout = 1234",
                "connect_timeout": 10
            }),
        ),
        Dialect::Sqlite => (
            "    busy_timeout: 1234\n    synchronous: normal",
            "busy_timeout = 1234\nsynchronous = \"normal\"",
            json!({ "busy_timeout": 1234, "synchronous": "normal" }),
        ),
    };
    let yaml = YAML
        .replace(
            "  username: @USER@\n",
            &if sqlite {
                String::new()
            } else {
                format!("  username: {user}\n")
            },
        )
        .replace(
            "@PASSWORD@",
            if password {
                "  password: ${TEST_DB_PASSWORD}\n"
            } else {
                ""
            },
        )
        .replace("@PROPERTIES@", yaml_properties)
        .replace("@URL0@", &url(0))
        .replace("@URL1@", &url(1));
    let mut toml = "# The ekbatan section in TOML.\n[ekbatan]\nnamespace = \"example.wallet\"\n\n\
                    [ekbatan.sharding.default-shard]\ngroup = 0\nmember = 0\n\n"
        .to_owned();
    for (group, name) in [(0, "global"), (1, "mexico")] {
        toml += &TOML_GROUP
            .replace("@GROUP@", &group.to_string())
            .replace("@NAME@", name)
            .replace("@URL@", &url(group))
            .replace(
                "username = \"@USER@\"\n",
                &if sqlite {
                    String::new()
                } else {
                    format!("username = \"{user}\"\n")
                },
            )
            .replace(
                "@PASSWORD@",
                if password {
                    "password = \"${TEST_DB_PASSWORD}\"\n"
                } else {
                    ""
                },
            )
            .replace("@PROPERTIES@", toml_properties);
        toml.push('\n');
    }
    let members = |group: usize| {
        let mut primary = json!({
            "url": url(group),
            "username": user,
            "data-source-properties": json_properties,
            "maximum-pool-size": 4,
            "idle-timeout": "PT10M",
            "pool-timeout": "PT20S",
            "max-lifetime": "PT25M",
            "leak-detection-threshold": "PT30S"
        });
        if password {
            primary["password"] = json!("${TEST_DB_PASSWORD}");
        }
        if sqlite {
            primary.as_object_mut().unwrap().remove("username");
        }
        json!([{
            "member": 0,
            "name": if group == 0 { "global" } else { "mexico" },
            "configs": { "primary-config": primary }
        }])
    };
    let json = json!({ "ekbatan": {
        "namespace": "example.wallet",
        "sharding": {
            "default-shard": { "group": 0, "member": 0 },
            "groups": [
                { "group": 0, "name": "global", "members": members(0) },
                { "group": 1, "name": "mexico", "members": members(1) }
            ]
        }
    }});
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    [
        ("YAML", "yaml", yaml),
        ("TOML", "toml", toml),
        ("JSON", "json", serde_json::to_string_pretty(&json).unwrap()),
    ]
    .into_iter()
    .map(|(format, extension, text)| {
        let path = dir.join(format!("ekbatan-{dialect:?}-{tag}.{extension}"));
        std::fs::write(&path, text).unwrap();
        (format, path)
    })
    .collect()
}

/// Java's JDBC URLs, which these files held until the URL's forms became Rust's alone (the
/// user's decision of 2026-12-13), are refused in each format as the Java port's form, naming the
/// form read here, and showing nothing of the URL past its scheme. The file is refused as it is
/// read: no database is needed.
#[test]
fn javas_jdbc_urls_are_refused_in_each_format() {
    for (dialect, scheme, form) in [
        (
            Dialect::Postgres,
            "jdbc:postgresql://",
            "Here a PostgreSQL URL is written postgres://host:5432/db, with the login in \
             username and password.",
        ),
        (
            Dialect::MySql,
            "jdbc:mysql://",
            "Here a MySQL URL is written mysql://host:3306/db, with the login in username and \
             password.",
        ),
        (
            Dialect::MariaDb,
            "jdbc:mariadb://",
            "Here a MariaDB URL is written mariadb://host:3306/db, with the login in username \
             and password.",
        ),
        (
            Dialect::Sqlite,
            "jdbc:sqlite:",
            "Here a SQLite URL is written sqlite://<path to the file>: sqlite://wallet.db in the \
             working directory, sqlite:///var/data/wallet.db in full.",
        ),
    ] {
        let place = if dialect == Dialect::Sqlite {
            "/var/db.internal"
        } else {
            "db.internal:4000"
        };
        let urls = [0, 1].map(|group| format!("{scheme}{place}/wallet_shard_{group}"));
        let user = if dialect == Dialect::Sqlite {
            ""
        } else {
            "wallet"
        };
        for (format, path) in files(dialect, &urls, user, false, "java") {
            let refused = EkbatanConfig::load(&path).unwrap_err();
            for shown in [refused.to_string(), format!("{refused:?}")] {
                for hidden in ["db.internal", "wallet_shard"] {
                    assert!(!shown.contains(hidden), "[{dialect:?}] {format}: {shown}");
                }
            }
            let refused = refused.to_string();
            assert!(
                refused.contains(&format!(
                    "ekbatan.sharding.groups[0].members[0].configs.primary_config.url: The URL \
                     is a JDBC URL ({scheme}...), which is the Java port's form. {form}"
                )),
                "[{dialect:?}] {format}: {refused}"
            );
            println!("[{dialect:?}] {format} file with Java's {scheme} URL: refused ({refused})");
        }
    }
}

/// The pools' timeouts in milliseconds, as these files wrote them until every Ekbatan duration
/// became ISO-8601 text (the user's decision of 2026-12-15), are refused in each format, saying
/// what the number used to mean. The file is refused as it is read: no database is needed.
#[test]
fn millisecond_pool_timeouts_are_refused_in_each_format() {
    let urls = [0, 1].map(|group| format!("postgres://db.internal:5432/wallet_shard_{group}"));
    for (kebab, iso, millis, snake, such_as, old) in [
        (
            "idle-timeout",
            "PT10M",
            "600000",
            "idle_timeout",
            "PT10M",
            "600000 is PT10M",
        ),
        (
            "pool-timeout",
            "PT20S",
            "20000",
            "pool_timeout",
            "PT30S",
            "30000 is PT30S",
        ),
        (
            "leak-detection-threshold",
            "PT30S",
            "30000",
            "leak_detection_threshold",
            "PT30S, or PT0S for off",
            "30000 is PT30S",
        ),
    ] {
        let tag = format!("millis-{kebab}");
        for (format, path) in files(Dialect::Postgres, &urls, "wallet", false, &tag) {
            let text = std::fs::read_to_string(&path).unwrap();
            let in_millis = text
                .replace(&format!("{kebab}: {iso}"), &format!("{kebab}: {millis}"))
                .replace(
                    &format!("{kebab} = \"{iso}\""),
                    &format!("{kebab} = {millis}"),
                )
                .replace(
                    &format!("\"{kebab}\": \"{iso}\""),
                    &format!("\"{kebab}\": {millis}"),
                );
            assert_ne!(in_millis, text, "{format}: {kebab}");
            std::fs::write(&path, in_millis).unwrap();
            let refused = EkbatanConfig::load(&path).unwrap_err().to_string();
            assert!(
                refused.contains(&format!(
                    "ekbatan.sharding.groups[0].members[0].configs.primary_config.{snake} must be an \
                     ISO-8601 duration such as {such_as}; a bare number is refused (it used to \
                     mean milliseconds: {old})"
                )),
                "{format}: {refused}"
            );
            println!("{format} file with {kebab} {millis}: refused ({refused})");
        }
    }
}

/// The pool's wait, `connection-timeout` in these files until 2026-12-16, is `pool-timeout`
/// (`pool_timeout`), as in Python. A file still naming it the old way, in any spelling
/// (HikariCP's `connectionTimeout` among them), is refused in each format, naming `pool_timeout`:
/// never read, never ignored. The file is refused as it is read: no database is needed.
#[test]
fn the_old_pool_wait_key_is_refused_in_each_format() {
    let urls = [0, 1].map(|group| format!("postgres://db.internal:5432/wallet_shard_{group}"));
    for old in [
        "connection-timeout",
        "connectionTimeout",
        "connection_timeout",
    ] {
        let tag = format!("old-{old}");
        for (format, path) in files(Dialect::Postgres, &urls, "wallet", false, &tag) {
            let text = std::fs::read_to_string(&path).unwrap();
            let renamed = text
                .replace("pool-timeout: PT20S", &format!("{old}: PT20S"))
                .replace("pool-timeout = \"PT20S\"", &format!("{old} = \"PT20S\""))
                .replace(
                    "\"pool-timeout\": \"PT20S\"",
                    &format!("\"{old}\": \"PT20S\""),
                );
            assert_ne!(renamed, text, "{format}: {old}");
            std::fs::write(&path, renamed).unwrap();
            let refused = EkbatanConfig::load(&path).unwrap_err().to_string();
            assert!(
                refused.ends_with(&format!(
                    "ekbatan.sharding.groups[0].members[0].configs.primary_config.{old} means \
                     nothing here; rename it to pool_timeout, the wait for a connection from the \
                     pool"
                )),
                "{format}: {refused}"
            );
            println!("{format} file with {old}: refused ({refused})");
        }
    }
}

/// Everything a config holds, the secrets its Debug output hides included: to compare reads.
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

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let password = cluster.shards[0].server.password.is_some();
    let files = write_files(&cluster, dialect, password, "app");
    // SAFETY: set before any thread reads the environment in this test binary's other tests;
    // each test sets the same value.
    unsafe { std::env::set_var("TEST_DB_PASSWORD", "postgres") };

    // The three files read the same.
    let configs: Vec<EkbatanConfig> = files
        .iter()
        .map(|(_, path)| EkbatanConfig::load(path).unwrap())
        .collect();
    for config in &configs[1..] {
        assert_eq!(everything(config), everything(&configs[0]));
    }
    // The pools' durations, ISO-8601 in each file, as durations (the pools built below use them).
    for ((format, _), config) in files.iter().zip(&configs) {
        for group in &config.sharding.as_ref().unwrap().groups {
            for member in &group.members {
                let pool = member.primary_config();
                assert_eq!(
                    (
                        pool.idle_timeout,
                        pool.pool_timeout,
                        pool.max_lifetime,
                        pool.leak_detection_threshold
                    ),
                    (
                        Some(Duration::from_secs(600)),
                        Some(Duration::from_secs(20)),
                        Some(Duration::from_secs(1_500)),
                        Some(Duration::from_secs(30))
                    ),
                    "{format}"
                );
            }
        }
    }

    // Each one runs the app: migrations, the registry, the driver settings in the session.
    for ((format, _), config) in files.iter().zip(&configs) {
        let sharding = config.sharding.as_ref().unwrap();
        Migrator::builder()
            .with_sharding_config(sharding)
            .locations([cluster.migrations()])
            .migrate()
            .await
            .unwrap();
        let registry = AsyncDatabaseRegistry::from_sharding_config(sharding).unwrap();
        let wallets = WalletRepository::new(registry.clone());
        assert_eq!(wallets.count().await.unwrap(), 0);

        let mut db = registry.primary(ShardIdentifier::new(1, 0)).unwrap();
        let (settings, expected) = match dialect {
            Dialect::Postgres => (
                "current_setting('application_name') || ' ' || \
                 current_setting('statement_timeout')",
                "wallet-service 1234ms",
            ),
            Dialect::MySql | Dialect::MariaDb => (
                "CONCAT(@@session.time_zone, ' ', @@session.wait_timeout)",
                "+05:30 1234",
            ),
            // NORMAL is 1.
            Dialect::Sqlite => (
                "(SELECT timeout FROM pragma_busy_timeout) || ' ' || \
                 (SELECT synchronous FROM pragma_synchronous)",
                "1234 1",
            ),
        };
        let seen: String = db
            .get_result(diesel::select(diesel::dsl::sql::<diesel::sql_types::Text>(
                settings,
            )))
            .await
            .unwrap();
        assert_eq!(seen, expected, "{format}");
        registry.close().await;
        println!(
            "[{dialect:?}] {format} file: migrated both shards, registry built, settings seen: \
             {seen}"
        );
    }

    // A wrong password, in each format: the database refuses it, and no error shows it.
    let wrong = |name: &str| (name == "TEST_DB_PASSWORD").then(|| WRONG_PASSWORD.to_owned());
    for (format, path) in write_files(&cluster, dialect, true, "wrong") {
        let loaded = EkbatanConfig::load_with_env(&path, &wrong);
        if dialect == Dialect::Sqlite {
            // No login to get wrong: the file is refused as it is read.
            let refused = loaded.unwrap_err();
            for error in [refused.to_string(), format!("{refused:?}")] {
                assert!(!error.contains(WRONG_PASSWORD), "{format}: {error}");
            }
            let refused = refused.to_string();
            assert!(
                refused.contains("SQLite has no login"),
                "{format}: {refused}"
            );
            println!("[{dialect:?}] {format} file with a password: refused, not shown ({refused})");
            continue;
        }
        let config = loaded.unwrap();
        let sharding = config.sharding.as_ref().unwrap();
        let migration = Migrator::builder()
            .with_sharding_config(sharding)
            .locations([cluster.migrations()])
            .migrate()
            .await
            .unwrap_err();
        let registry = AsyncDatabaseRegistry::from_sharding_config(sharding).unwrap();
        let query = WalletRepository::new(registry.clone())
            .count()
            .await
            .unwrap_err();
        registry.close().await;
        for error in [
            migration.to_string(),
            query.to_string(),
            format!("{migration:?}"),
            format!("{query:?}"),
        ] {
            assert!(!error.contains(WRONG_PASSWORD), "{format}: {error}");
        }
        let refused = query.to_string();
        assert!(
            refused.contains("password authentication failed")
                || refused.contains("Access denied")
                || refused.contains("SQLite has no login"),
            "{format}: {refused}"
        );
        println!("[{dialect:?}] {format} file, wrong password: refused, not shown ({refused})");
    }
}
