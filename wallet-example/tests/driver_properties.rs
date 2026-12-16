//! `dataSourceProperties` go to the driver, as Java's and Python's do: each database's driver
//! reads the names it knows (tokio-postgres for PostgreSQL, mysql_async for MySQL and MariaDB,
//! SQLite's own PRAGMAs). Ekbatan refuses only what Java refuses: `user` and `password`, in any
//! letter case, and a blank name (the user's decision of 2026-12-13).
//!
//! Each database, from a YAML file and a TOML file: settings reach the app's sessions and the
//! migrator's alike (seen by the database where it shows them); Ekbatan's own names work as
//! before; the names Ekbatan refused until 2026-12-13 reach the driver, and what each does is
//! measured here (the docs' warnings come from these runs); a name no driver reads, a value it
//! can't read and `user` / `password` are refused; a value is never shown, even where the
//! driver's own message repeats it.

mod common;

use std::path::Path;

use std::collections::BTreeSet;
use std::time::Duration;

use diesel::IntoSql;
use diesel::sql_types::{Integer, Text};
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};

use common::{Cluster, GLOBAL, read_from_files, start};

/// A value that must never be shown, in any message.
const SECRET: &str = "Secret-Value-99";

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

/// What `sql` is in a session of the app's pool.
async fn app_sees(config: &DataSourceConfig, sql: &str) -> Result<String, ekbatan::Error> {
    let provider = ConnectionProvider::from_config(config)?;
    let value = provider
        .db()
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(sql)))
        .await;
    provider.close().await;
    value
}

/// Runs `SELECT 1`, `SELECT 1 + 1`, ... one statement per token given: each is a query type of
/// its own, which Diesel prepares once and keeps in its statement cache.
macro_rules! statements {
    ($db:expr, $expression:expr; ) => {};
    ($db:expr, $expression:expr; $head:tt $($tail:tt)*) => {
        let _: i32 = $db
            .get_result(diesel::select($expression))
            .await
            .expect("each statement runs");
        statements!($db, $expression + 1.into_sql::<Integer>(); $($tail)*);
    };
}

/// What `sql` is on a connection of `provider`'s pool.
async fn text(provider: &ConnectionProvider, sql: &str) -> String {
    provider
        .db()
        .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(sql)))
        .await
        .unwrap_or_else(|error| panic!("{sql}: {error}"))
}

/// What `sql` was in the migrator's own session: a migration records it, the app reads it back.
async fn migrator_saw(config: &DataSourceConfig, sql: &str, name: &str) -> String {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("driver-properties-{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(
        dir.join("V1__record_the_session.sql"),
        format!("CREATE TABLE seen_by_the_migrator AS SELECT {sql} AS seen;"),
    )
    .unwrap();
    Migrator::migrate(config, [dir]).await.unwrap();
    app_sees(config, "(SELECT seen FROM seen_by_the_migrator)")
        .await
        .unwrap()
}

/// A new, empty database on the first shard's server (a new file on SQLite), with the same
/// login: one per migrator run.
async fn fresh(cluster: &Cluster, name: &str) -> DataSourceConfig {
    let shard = cluster.shard(GLOBAL);
    if cluster.dialect == Dialect::Sqlite {
        return shard.server.config(&format!("{name}.db"));
    }
    shard
        .server
        .run_sql(&shard.database, &format!("CREATE DATABASE {name}"))
        .await;
    shard.server.config(name)
}

/// Each format's datasource from `properties`, read on `base`'s URL and login.
fn read(
    tag: &str,
    base: &DataSourceConfig,
    properties: &[(&str, &str)],
) -> Vec<(&'static str, DataSourceConfig)> {
    read_from_files(tag, base, properties)
        .into_iter()
        .map(|(format, config)| (format, config.unwrap_or_else(|e| panic!("{format}: {e}"))))
        .collect()
}

/// Each format's refusal of `properties`: the message, checked to show no value.
fn refused(tag: &str, base: &DataSourceConfig, properties: &[(&str, &str)]) -> Vec<String> {
    read_from_files(tag, base, properties)
        .into_iter()
        .map(|(format, config)| {
            let error = config.map(|_| ()).expect_err(format);
            for shown in [error.to_string(), format!("{error:?}")] {
                assert!(!shown.contains(SECRET), "{format}: {shown}");
            }
            error.to_string()
        })
        .collect()
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    match dialect {
        Dialect::Postgres => postgres(&cluster).await,
        Dialect::MySql | Dialect::MariaDb => mysql(&cluster, dialect).await,
        Dialect::Sqlite => sqlite(&cluster).await,
    }
    let say = |what: &str| println!("[{dialect:?}] {what}");

    // The login stays where Java keeps it, whatever the driver: `user` and `password` are refused
    // in any case, pointing to username and password.
    let base = cluster.config(GLOBAL);
    for (name, pointer) in [
        ("user", "set username instead"),
        ("PassWord", "set password instead"),
    ] {
        for m in refused("login", &base, &[(name, &format!("\"{SECRET}\""))]) {
            assert!(
                m.contains("does not belong in data_source_properties") && m.contains(pointer),
                "{m}"
            );
        }
    }
    say(
        "user and PassWord in dataSourceProperties: refused in both files, pointing to username and password",
    );
}

/// PostgreSQL: tokio-postgres's own names, as libpq writes them.
async fn postgres(cluster: &Cluster) {
    let say = |what: &str| println!("[Postgres] {what}");
    let base = cluster.config(GLOBAL);

    // 1. Settings Ekbatan refused before, with Ekbatan's own `application_name`: every
    //    connection, the app's and the migrator's, is made with them all. `keepalives: true` is
    //    written as libpq writes it, 1 (tokio-postgres refuses "true").
    let properties = [
        ("target_session_attrs", "\"read-write\""),
        ("keepalives", "true"),
        ("keepalives_idle", "30"),
        ("tcp_user_timeout", "20000"),
        ("load_balance_hosts", "\"random\""),
        ("application_name", "\"wallet-service\""),
    ];
    for (format, config) in read("pg-settings", &base, &properties) {
        assert!(
            config
                .data_source_properties
                .contains(&("keepalives".to_owned(), "1".to_owned())),
            "{format}: {:?}",
            config.data_source_properties
        );
        let database = fresh(cluster, &format!("pg_settings_{}", format.to_lowercase())).await;
        let config = DataSourceConfig {
            url: database.url,
            ..config
        };
        let probe = "current_setting('application_name')";
        let app = app_sees(&config, probe).await.unwrap();
        let migrator = migrator_saw(&config, probe, &format!("pg-{format}")).await;
        assert_eq!(
            (app.as_str(), migrator.as_str()),
            ("wallet-service", "wallet-service")
        );
        say(&format!(
            "1. {format}: target_session_attrs, keepalives (true as 1), keepalives_idle, tcp_user_timeout, load_balance_hosts: app and migrator connected with them; application_name as given in both"
        ));
    }

    // 2. target_session_attrs read-only: the server is a primary, so both refuse it, as libpq
    //    does - tokio-postgres read the setting for both.
    for (format, config) in read(
        "pg-read-only",
        &base,
        &[("target_session_attrs", "\"read-only\"")],
    ) {
        let app = app_sees(&config, "'x'").await.unwrap_err().to_string();
        let migrator = Migrator::migrate(&config, [cluster.migrations()])
            .await
            .unwrap_err()
            .to_string();
        for refused in [&app, &migrator] {
            assert!(
                refused.contains("database is not read only"),
                "{format}: {refused}"
            );
        }
        say(&format!(
            "2. {format}: target_session_attrs read-only on a primary: the app and the migrator both refused ({app})"
        ));
    }

    // 3. The names Ekbatan refused until 2026-12-13 go to tokio-postgres; each replaces the
    //    URL's setting of the same name, for the app and the migrator alike.
    //    a. `dbname`: the session is in the property's database, not the URL's.
    for format in ["YAML", "TOML"] {
        let database = format!("pg_dbname_{}", format.to_lowercase());
        fresh(cluster, &database).await;
        let config = read_one(
            format,
            "pg-dbname",
            &base,
            &[("dbname", &format!("\"{database}\""))],
        );
        let app = app_sees(&config, "current_database()").await.unwrap();
        let migrator =
            migrator_saw(&config, "current_database()", &format!("pg-db-{format}")).await;
        assert_eq!((app.as_str(), migrator.as_str()), (&*database, &*database));
        say(&format!(
            "3a. {format}: dbname over the URL's database: the app's session and the migrator's are in the property's"
        ));
    }
    //    b. `host`, `port`, `hostaddr`: the server is the property's. A URL naming a host that
    //       doesn't exist, or the wrong port, still reaches the server the property names.
    let port = port_of(&base.url);
    let elsewhere = format!("postgres://no-such-host.invalid:{port}");
    let named = format!("postgres://db.invalid:{port}");
    let cases = [
        (
            "port over the URL's wrong port",
            "postgres://127.0.0.1:1",
            vec![("port", port)],
        ),
        (
            "host over the URL's host that doesn't exist",
            &elsewhere as &str,
            vec![("host", "\"127.0.0.1\"")],
        ),
        (
            "host and port over the URL's",
            "postgres://no-such-host.invalid:1",
            vec![("host", "\"127.0.0.1\""), ("port", port)],
        ),
        (
            "hostaddr beside the URL's host, a name never looked up",
            &named,
            vec![("hostaddr", "\"127.0.0.1\"")],
        ),
        (
            "two hosts in host, the first one that doesn't exist: tried in turn, the second answers",
            "postgres://no-such-host.invalid:1",
            vec![
                ("host", "\"no-such-host.invalid,127.0.0.1\""),
                ("port", port),
            ],
        ),
    ];
    for (i, (case, url, properties)) in cases.iter().enumerate() {
        for format in ["YAML", "TOML"] {
            let database = format!("pg_server_{i}_{}", format.to_lowercase());
            fresh(cluster, &database).await;
            let config = read_one(
                format,
                "pg-server",
                &DataSourceConfig {
                    url: format!("{url}/{database}"),
                    ..base.clone()
                },
                properties,
            );
            let app = app_sees(&config, "current_database()").await.unwrap();
            let migrator = migrator_saw(
                &config,
                "current_database()",
                &format!("pg-server-{i}-{format}"),
            )
            .await;
            assert_eq!((app.as_str(), migrator.as_str()), (&*database, &*database));
        }
        say(&format!(
            "3b. {case}: the app and the migrator reached the server (both files)"
        ));
    }
    //    c. `channel_binding` on a server without TLS: `require` is refused by tokio-postgres as
    //       it logs in (no TLS, no binding), for the app and the migrator; `prefer` and
    //       `disable` log in.
    for (value, case) in [
        ("require", "a binding demanded"),
        ("prefer", "a binding preferred"),
        ("disable", "no binding"),
    ] {
        for (format, config) in read(
            "pg-channel-binding",
            &base,
            &[("channel_binding", &format!("\"{value}\""))],
        ) {
            let app = app_sees(&config, "current_database()").await;
            let migrator = Migrator::migrate(&config, [cluster.migrations()]).await;
            if value == "require" {
                let app = app.unwrap_err().to_string();
                let migrator = migrator.unwrap_err().to_string();
                for refused in [&app, &migrator] {
                    assert!(refused.contains("channel binding"), "{format}: {refused}");
                }
                say(&format!(
                    "3c. {format}: channel_binding, {case}, without TLS: the app and the migrator refused ({app}) ({migrator})"
                ));
            } else {
                app.unwrap();
                migrator.unwrap();
                say(&format!(
                    "3c. {format}: channel_binding, {case}, without TLS: the app and the migrator logged in"
                ));
            }
        }
    }

    // 4. Still refused, in both files, with a message that says what to do: a name
    //    tokio-postgres doesn't read, a value it can't read (the value not shown).
    for (properties, expected) in [
        (
            vec![("ApplicationName", "\"x\"")],
            "is not a setting read for PostgreSQL",
        ),
        (
            vec![("target_session_attrs", &format!("\"{SECRET}\"") as &str)],
            "'target_session_attrs' has a value tokio-postgres (the driver) can't read",
        ),
        (
            vec![("port", &format!("\"{SECRET}\"") as &str)],
            "'port' has a value tokio-postgres (the driver) can't read",
        ),
        (
            vec![("channel_binding", &format!("\"{SECRET}\"") as &str)],
            "'channel_binding' has a value",
        ),
    ] {
        for m in refused("pg-refused", &base, &properties) {
            assert!(m.contains(expected), "{m}");
        }
        say(&format!(
            "4. {}: refused in both files ({expected})",
            properties[0].0
        ));
    }
}

/// The port of a `scheme://host:port/...` URL.
fn port_of(url: &str) -> &str {
    let after = url.split_once("://").map_or(url, |(_, after)| after);
    let address = after.split('/').next().unwrap_or(after);
    address.rsplit_once(':').map_or("", |(_, port)| port)
}

/// `format`'s datasource from `properties`, read on `base`'s URL and login.
fn read_one(
    format: &str,
    tag: &str,
    base: &DataSourceConfig,
    properties: &[(&str, &str)],
) -> DataSourceConfig {
    read(&format!("{tag}-{format}"), base, properties)
        .into_iter()
        .find(|(read, _)| *read == format)
        .map(|(_, config)| config)
        .expect("each format is read")
}

/// MySQL and MariaDB: mysql_async's URL parameters.
async fn mysql(cluster: &Cluster, dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let base = cluster.config(GLOBAL);
    let compression = if dialect == Dialect::MySql {
        "(SELECT VARIABLE_VALUE FROM performance_schema.session_status WHERE VARIABLE_NAME = 'Compression')"
    } else {
        "(SELECT VARIABLE_VALUE FROM information_schema.SESSION_STATUS WHERE VARIABLE_NAME = 'COMPRESSION')"
    };

    // 1. Settings Ekbatan refused before, with Ekbatan's own `init_command`: compression is on
    //    in the app's session and the migrator's.
    let properties = [
        ("compression", "true"),
        ("tcp_keepalive", "10000"),
        ("tcp_nodelay", "true"),
        ("prefer_socket", "false"),
        (
            "init_command",
            "\"SET SESSION innodb_lock_wait_timeout = 10\"",
        ),
    ];
    let plain = app_sees(&base, compression).await.unwrap();
    assert_eq!(plain, "OFF");
    for (format, config) in read("mysql-settings", &base, &properties) {
        let database = fresh(
            cluster,
            &format!("mysql_settings_{}", format.to_lowercase()),
        )
        .await;
        let config = DataSourceConfig {
            url: database.url,
            ..config
        };
        let probe = format!("CONCAT({compression}, ' ', @@session.innodb_lock_wait_timeout)");
        let app = app_sees(&config, &probe).await.unwrap();
        let migrator = migrator_saw(&config, &probe, &format!("{dialect:?}-{format}")).await;
        assert_eq!((app.as_str(), migrator.as_str()), ("ON 10", "ON 10"));
        say(&format!(
            "1. {format}: compression, tcp_keepalive, tcp_nodelay, prefer_socket taken; Compression on and innodb_lock_wait_timeout as given in the app's session and the migrator's (Compression OFF without)"
        ));
    }

    // 2. client_found_rows false: an UPDATE that writes the value already there counts no row
    //    (Ekbatan's default counts the row it found, as the jobs need). The config wins, as
    //    Python's client_flag does.
    let database = fresh(cluster, "found_rows").await;
    let counted = |config: DataSourceConfig| async move {
        let provider = ConnectionProvider::from_config(&config).unwrap();
        let mut db = provider.db();
        db.execute(diesel::sql_query(
            "CREATE TABLE IF NOT EXISTS counted (id INT PRIMARY KEY, v INT)",
        ))
        .await
        .unwrap();
        db.execute(diesel::sql_query("REPLACE INTO counted VALUES (1, 5)"))
            .await
            .unwrap();
        let rows = db
            .execute(diesel::sql_query("UPDATE counted SET v = 5 WHERE id = 1"))
            .await
            .unwrap();
        provider.close().await;
        rows
    };
    assert_eq!(counted(database.clone()).await, 1);
    for (format, config) in read(
        "mysql-found-rows",
        &database,
        &[("client_found_rows", "false")],
    ) {
        assert_eq!(counted(config).await, 0, "{format}");
        say(&format!(
            "2. {format}: client_found_rows false: an UPDATE writing the same value counted 0 rows (1 by default)"
        ));
    }

    // 3. The names Ekbatan refused until 2026-12-13 go to mysql_async. What each does here:
    //    a. `pool_min` / `pool_max`: mysql_async reads them against each other (10 and 100
    //       unless set), so `pool_max` 5 alone is refused, as mysql_async refuses it. A pair it
    //       takes changes nothing: they size mysql_async's own pool, and Ekbatan's pool (here 3
    //       connections) is not that one.
    for m in refused("mysql-pool-max", &base, &[("pool_max", "5")]) {
        assert!(
            m.contains("mysql_async (the driver) refuses its pool_min above its pool_max"),
            "{m}"
        );
        assert!(!m.contains("(5)"), "{m}");
    }
    for (format, mut config) in read("mysql-pool", &base, &[("pool_min", "0"), ("pool_max", "1")]) {
        config.maximum_pool_size = 3;
        let provider = ConnectionProvider::from_config(&config).unwrap();
        let mut held = Vec::new();
        for _ in 0..3 {
            held.push(provider.acquire().await.unwrap());
        }
        let mut ids = BTreeSet::new();
        for connection in &mut held {
            ids.insert(
                connection
                    .db()
                    .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(
                        "CAST(CONNECTION_ID() AS CHAR)",
                    )))
                    .await
                    .unwrap(),
            );
        }
        assert_eq!(ids.len(), 3, "{format}");
        drop(held);
        provider.close().await;
        say(&format!(
            "3a. {format}: pool_max alone, below mysql_async's own pool_min: refused (mysql_async's rule); a pair it takes, smaller than Ekbatan's pool: 3 connections held at once, Ekbatan's pool decides"
        ));
    }

    //    b. mysql_async's own pool's timers and reset do nothing either: a connection idle past
    //       all of them is the same connection, still holding its session variable.
    let timers = [
        ("conn_ttl", "1"),
        ("abs_conn_ttl", "1"),
        ("abs_conn_ttl_jitter", "1"),
        ("inactive_connection_ttl", "1"),
        ("ttl_check_interval", "1"),
        ("wait_timeout", "1"),
        ("reset_connection", "true"),
    ];
    for (format, mut config) in read("mysql-timers", &base, &timers) {
        config.maximum_pool_size = 1;
        let provider = ConnectionProvider::from_config(&config).unwrap();
        let id = "CAST(CONNECTION_ID() AS CHAR)";
        let before = text(&provider, id).await;
        provider
            .db()
            .execute(diesel::sql_query("SET @kept = 'still here'"))
            .await
            .unwrap();
        tokio::time::sleep(Duration::from_millis(2500)).await;
        let after = text(&provider, id).await;
        let kept = text(&provider, "CAST(@kept AS CHAR)").await;
        assert_eq!(
            (after.as_str(), kept.as_str()),
            (before.as_str(), "still here"),
            "{format}"
        );
        provider.close().await;
        say(&format!(
            "3b. {format}: conn_ttl, abs_conn_ttl, abs_conn_ttl_jitter, inactive_connection_ttl, ttl_check_interval, wait_timeout and reset_connection: idle past them all, the same connection, its session variable kept"
        ));
    }

    //    c. `wait_timeout` doesn't reach the server: the session's stays the server's 28800, in
    //       the app's session and the migrator's. `init_command` sets the server's.
    for (format, config) in read("mysql-wait-timeout", &base, &[("wait_timeout", "600")]) {
        let database = fresh(cluster, &format!("wait_timeout_{}", format.to_lowercase())).await;
        let config = DataSourceConfig {
            url: database.url,
            ..config
        };
        let probe = "CAST(@@session.wait_timeout AS CHAR)";
        let app = app_sees(&config, probe).await.unwrap();
        let migrator = migrator_saw(&config, probe, &format!("{dialect:?}-wait-{format}")).await;
        assert_eq!((app.as_str(), migrator.as_str()), ("28800", "28800"));
        let set = DataSourceConfig {
            data_source_properties: vec![(
                "init_command".to_owned(),
                "SET SESSION wait_timeout = 600".to_owned(),
            )],
            ..config.clone()
        };
        assert_eq!(app_sees(&set, probe).await.unwrap(), "600");
        say(&format!(
            "3c. {format}: wait_timeout: the server's session value stays its own (app {app}, migrator {migrator}); init_command's SET SESSION wait_timeout changes it"
        ));
    }

    //    d. `stmt_cache_size` wins over Ekbatan's 0, and brings back the failure Ekbatan's 0
    //       avoids: mysql_async closes the statements past its cache while Diesel still holds
    //       them, so the first statement fails once a connection has run 3 with a cache of 2.
    for (format, mut config) in read("mysql-stmt-cache", &base, &[("stmt_cache_size", "2")]) {
        config.maximum_pool_size = 1;
        let provider = ConnectionProvider::from_config(&config).unwrap();
        statements!(provider.db(), 1.into_sql::<Integer>(); x x x);
        let first = provider
            .db()
            .get_result::<i32, _>(diesel::select(1.into_sql::<Integer>()))
            .await
            .unwrap_err()
            .to_string();
        assert!(
            first.contains("Unknown prepared statement handler"),
            "{format}: {first}"
        );
        provider.close().await;
        say(&format!(
            "3d. {format}: stmt_cache_size smaller than the statements a connection runs: the first statement failed when run again ({first})"
        ));
    }

    // 4. Still refused, in both files, with a message that says what to do: a name mysql_async
    //    doesn't read, a value it can't read (the value not shown).
    for (properties, expected) in [
        (
            vec![("sessionVariables", "\"x=1\"")],
            "is not a setting read for MySQL and MariaDB",
        ),
        (
            vec![("compression", &format!("\"{SECRET}\"") as &str)],
            "'compression' has a value mysql_async (the driver) can't read",
        ),
        (
            vec![("wait_timeout", &format!("\"{SECRET}\"") as &str)],
            "'wait_timeout' has a value mysql_async (the driver) can't read",
        ),
    ] {
        for m in refused("mysql-refused", &base, &properties) {
            assert!(m.contains(expected), "{m}");
        }
        say(&format!(
            "4. {}: refused in both files ({expected})",
            properties[0].0
        ));
    }
}

/// SQLite: its PRAGMAs, each run on every new connection.
async fn sqlite(cluster: &Cluster) {
    let say = |what: &str| println!("[Sqlite] {what}");
    let base = cluster.config(GLOBAL);

    // 1. PRAGMAs Ekbatan refused before, with Ekbatan's own `synchronous`: the app's session and
    //    the migrator's both have them. The file's own (page_size, auto_vacuum) take, since they
    //    run before Ekbatan turns the new file to WAL.
    let properties = [
        ("temp_store", "\"memory\""),
        ("trusted_schema", "false"),
        ("journal_size_limit", "1048576"),
        ("page_size", "8192"),
        ("auto_vacuum", "\"incremental\""),
        ("synchronous", "\"normal\""),
    ];
    for (format, config) in read("sqlite-settings", &base, &properties) {
        let database = fresh(
            cluster,
            &format!("sqlite_settings_{}", format.to_lowercase()),
        )
        .await;
        let config = DataSourceConfig {
            url: database.url,
            ..config
        };
        let probe = "(SELECT temp_store FROM pragma_temp_store) || ' ' || \
                     (SELECT trusted_schema FROM pragma_trusted_schema) || ' ' || \
                     (SELECT journal_size_limit FROM pragma_journal_size_limit) || ' ' || \
                     (SELECT synchronous FROM pragma_synchronous)";
        let migrator = migrator_saw(&config, probe, &format!("sqlite-{format}")).await;
        let app = app_sees(&config, probe).await.unwrap();
        // MEMORY is 2, NORMAL is 1.
        assert_eq!(
            (app.as_str(), migrator.as_str()),
            ("2 0 1048576 1", "2 0 1048576 1")
        );
        let file = app_sees(
            &config,
            "(SELECT page_size FROM pragma_page_size) || ' ' || \
             (SELECT auto_vacuum FROM pragma_auto_vacuum) || ' ' || \
             (SELECT journal_mode FROM pragma_journal_mode)",
        )
        .await
        .unwrap();
        assert_eq!(file, "8192 2 wal");
        say(&format!(
            "1. {format}: temp_store, trusted_schema, journal_size_limit, synchronous as given in the app's session and the migrator's; the new file: page_size and auto_vacuum as given, journal mode WAL"
        ));
    }

    // 2. A value SQLite refuses as the connection opens, with a message of its own that repeats
    //    it: the app and the migrator both refuse, naming the PRAGMA only.
    for (format, config) in read(
        "sqlite-bad-value",
        &base,
        &[("encoding", &format!("\"{SECRET}\""))],
    ) {
        let config = DataSourceConfig {
            url: fresh(cluster, &format!("sqlite_bad_{}", format.to_lowercase()))
                .await
                .url,
            ..config
        };
        let app = app_sees(&config, "'x'").await.unwrap_err();
        let migrator = Migrator::migrate(&config, [cluster.migrations()])
            .await
            .unwrap_err();
        for shown in [
            app.to_string(),
            format!("{app:?}"),
            migrator.to_string(),
            format!("{migrator:?}"),
        ] {
            assert!(!shown.contains(SECRET), "{format}: {shown}");
            assert!(shown.contains("PRAGMA encoding"), "{format}: {shown}");
        }
        say(&format!(
            "2. {format}: encoding with a value SQLite refuses: app and migrator refused, the value not shown ({app})"
        ));
    }

    // 3. A PRAGMA's name in any letter case, as SQLite reads it: Ekbatan's own names too, the
    //    value given winning over Ekbatan's default (WAL), for the app and the migrator.
    for (format, config) in read(
        "sqlite-letter-case",
        &base,
        &[
            ("Cache_Size", "77"),
            ("Journal_Mode", "\"delete\""),
            ("SYNCHRONOUS", "\"full\""),
        ],
    ) {
        let config = DataSourceConfig {
            url: fresh(cluster, &format!("sqlite_case_{}", format.to_lowercase()))
                .await
                .url,
            ..config
        };
        let probe = "(SELECT cache_size FROM pragma_cache_size) || ' ' || \
                     (SELECT journal_mode FROM pragma_journal_mode) || ' ' || \
                     (SELECT synchronous FROM pragma_synchronous)";
        let migrator = migrator_saw(&config, probe, &format!("sqlite-case-{format}")).await;
        let app = app_sees(&config, probe).await.unwrap();
        // FULL is 2.
        assert_eq!(
            (app.as_str(), migrator.as_str()),
            ("77 delete 2", "77 delete 2")
        );
        say(&format!(
            "3. {format}: Cache_Size, Journal_Mode, SYNCHRONOUS: the app's session and the migrator's have the values given"
        ));
    }

    // 4. The PRAGMAs Ekbatan refused until 2026-12-13 run as given. What each does here:
    let pragma = |name: &str| format!("(SELECT CAST({name} AS TEXT) FROM pragma_{name})");
    //    a. Flags of the connection: SQLite takes `read_uncommitted` and
    //       `empty_result_callbacks`, which change nothing here (no shared cache; Diesel runs no
    //       callbacks). `defer_foreign_keys` SQLite turns off at the end of every transaction,
    //       even the PRAGMA's own, so the connection has it off.
    for (format, config) in read(
        "sqlite-flags",
        &base,
        &[
            ("read_uncommitted", "true"),
            ("empty_result_callbacks", "true"),
            ("defer_foreign_keys", "true"),
        ],
    ) {
        let config = DataSourceConfig {
            url: fresh(cluster, &format!("sqlite_flags_{}", format.to_lowercase()))
                .await
                .url,
            ..config
        };
        let probe = format!(
            "{} || ' ' || {} || ' ' || {}",
            pragma("read_uncommitted"),
            pragma("empty_result_callbacks"),
            pragma("defer_foreign_keys")
        );
        let migrator = migrator_saw(&config, &probe, &format!("sqlite-flags-{format}")).await;
        let app = app_sees(&config, &probe).await.unwrap();
        assert_eq!((app.as_str(), migrator.as_str()), ("1 1 0", "1 1 0"));
        say(&format!(
            "4a. {format}: read_uncommitted and empty_result_callbacks on in the app's session and the migrator's; defer_foreign_keys off in both"
        ));
    }

    //    b. `full_column_names`: a result column is named `table.column`, so a row read by
    //       column name - as the jobs' own queries read them (`SELECT *`) - is not found. The
    //       migrator, which reads by position, runs.
    #[derive(diesel::QueryableByName)]
    struct Seen {
        #[diesel(sql_type = Text)]
        #[allow(dead_code)]
        seen: String,
    }
    for (format, config) in read("sqlite-full-names", &base, &[("full_column_names", "true")]) {
        let config = DataSourceConfig {
            url: fresh(cluster, &format!("sqlite_names_{}", format.to_lowercase()))
                .await
                .url,
            ..config
        };
        let migrator = migrator_saw(&config, "'ran'", &format!("sqlite-names-{format}")).await;
        assert_eq!(migrator, "ran");
        let provider = ConnectionProvider::from_config(&config).unwrap();
        let read_by_name = |sql: &'static str| {
            let provider = &provider;
            async move {
                provider
                    .db()
                    .load::<Seen, _>(diesel::sql_query(sql))
                    .await
                    .map(|_| ())
                    .map_err(|e| e.to_string())
            }
        };
        let star = read_by_name("SELECT * FROM seen_by_the_migrator").await;
        let aliased = read_by_name("SELECT seen AS seen FROM seen_by_the_migrator").await;
        let named = read_by_name("SELECT seen FROM seen_by_the_migrator").await;
        provider.close().await;
        assert_eq!((&star, &aliased), (&Ok(()), &Ok(())), "{format}");
        let named = named.unwrap_err();
        assert!(
            named.contains("Column `seen` was not present in query"),
            "{format}: {named}"
        );
        say(&format!(
            "4b. {format}: full_column_names: the migrator ran; read by column name, SELECT * and SELECT seen AS seen work, SELECT seen fails ({named})"
        ));
    }

    //    c. `schema_version`: SQLite writes it into the file's header; the file's own count of
    //       its schema changes is then the value given, on every new connection.
    for (format, config) in read("sqlite-schema-version", &base, &[("schema_version", "7")]) {
        let config = DataSourceConfig {
            url: fresh(
                cluster,
                &format!("sqlite_version_{}", format.to_lowercase()),
            )
            .await
            .url,
            ..config
        };
        let app = app_sees(&config, &pragma("schema_version")).await.unwrap();
        assert_eq!(app, "7", "{format}");
        say(&format!(
            "4c. {format}: schema_version: the file's header holds the value given"
        ));
    }

    //    d. `temp_store_directory`: SQLite takes a folder that exists, for the whole process;
    //       one that doesn't is refused as the connection opens, naming the PRAGMA only.
    let folder = std::env::temp_dir();
    let folder = folder.to_str().unwrap().trim_end_matches('/');
    for (format, config) in read(
        "sqlite-temp-dir",
        &base,
        &[("temp_store_directory", &format!("\"{folder}\""))],
    ) {
        let config = DataSourceConfig {
            url: fresh(cluster, &format!("sqlite_temp_{}", format.to_lowercase()))
                .await
                .url,
            ..config
        };
        // Read by the PRAGMA itself: it has no `pragma_temp_store_directory` table.
        #[derive(diesel::QueryableByName)]
        struct Folder {
            #[diesel(sql_type = Text)]
            temp_store_directory: String,
        }
        let provider = ConnectionProvider::from_config(&config).unwrap();
        let app = provider
            .db()
            .get_result::<Folder, _>(diesel::sql_query("PRAGMA temp_store_directory"))
            .await
            .unwrap()
            .temp_store_directory;
        provider.close().await;
        assert_eq!(app, folder, "{format}");
        say(&format!(
            "4d. {format}: temp_store_directory, a folder that exists: taken"
        ));
    }
    for (format, config) in read(
        "sqlite-temp-dir-missing",
        &base,
        &[("temp_store_directory", &format!("\"/{SECRET}\""))],
    ) {
        let config = DataSourceConfig {
            url: fresh(
                cluster,
                &format!("sqlite_temp_bad_{}", format.to_lowercase()),
            )
            .await
            .url,
            ..config
        };
        let app = app_sees(&config, "'x'").await.unwrap_err();
        for shown in [app.to_string(), format!("{app:?}")] {
            assert!(!shown.contains(SECRET), "{format}: {shown}");
            assert!(
                shown.contains("PRAGMA temp_store_directory"),
                "{format}: {shown}"
            );
        }
        say(&format!(
            "4d. {format}: temp_store_directory, a folder that doesn't exist: refused, the value not shown ({app})"
        ));
    }
    // Back to SQLite's default for the rest of this process.
    for (_, config) in read(
        "sqlite-temp-dir-reset",
        &base,
        &[("temp_store_directory", "\"\"")],
    ) {
        app_sees(&config, "'x'").await.unwrap();
    }

    //    e. PRAGMAs that only report: each runs on every new connection, its report unread.
    //       The value goes quoted, as every PRAGMA's does, and `integrity_check` reads a quoted
    //       value as a table's name: `1` is refused as the connection opens, a table is checked.
    for (format, config) in read(
        "sqlite-reports",
        &base,
        &[
            ("table_info", "\"seen_by_the_migrator\""),
            ("integrity_check", "\"sqlite_schema\""),
            ("pragma_list", "1"),
        ],
    ) {
        let config = DataSourceConfig {
            url: fresh(
                cluster,
                &format!("sqlite_reports_{}", format.to_lowercase()),
            )
            .await
            .url,
            ..config
        };
        let migrator = migrator_saw(&config, "'ran'", &format!("sqlite-reports-{format}")).await;
        assert_eq!(migrator, "ran");
        say(&format!(
            "4e. {format}: table_info, integrity_check of sqlite_schema, pragma_list: run on each new connection, the app and the migrator went on"
        ));
    }
    for (format, config) in read(
        "sqlite-integrity-number",
        &base,
        &[("integrity_check", "1")],
    ) {
        let config = DataSourceConfig {
            url: fresh(
                cluster,
                &format!("sqlite_integrity_{}", format.to_lowercase()),
            )
            .await
            .url,
            ..config
        };
        let app = app_sees(&config, "'x'").await.unwrap_err().to_string();
        assert!(app.contains("PRAGMA integrity_check"), "{format}: {app}");
        say(&format!(
            "4e. {format}: integrity_check with a number: SQLite reads the quoted value as a table's name and refuses it ({app})"
        ));
    }

    // 5. Still refused, in both files: a name SQLite doesn't know (it would skip it in silence).
    for m in refused("sqlite-refused", &base, &[("no_such_pragma", "1")]) {
        assert!(m.contains("is not a setting read for SQLite"), "{m}");
        assert!(m.contains("SQLite would skip one it doesn't know"), "{m}");
    }
    say("5. no_such_pragma: refused in both files");
}

/// One connection running more statements than mysql_async's own cache holds (32): Diesel keeps
/// every statement it prepared, so the first one must still run. With mysql_async's cache on (as
/// before), its 33rd statement closed the first on the server while Diesel still held it: "Unknown
/// prepared statement handler".
async fn more_statements_than_mysql_async_caches(dialect: Dialect) {
    let cluster = start(dialect).await;
    let mut config = cluster.config(GLOBAL);
    config.maximum_pool_size = 1;
    let provider = ConnectionProvider::from_config(&config).unwrap();
    statements!(provider.db(), 1.into_sql::<Integer>();
        x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x x);
    let first: i32 = provider
        .db()
        .get_result(diesel::select(1.into_sql::<Integer>()))
        .await
        .expect("the first statement still runs after 40 others on its connection");
    assert_eq!(first, 1);
    provider.close().await;
    println!("[{dialect:?}] 40 statements on one connection, then the first again: it ran");
}

#[tokio::test(flavor = "multi_thread")]
async fn mysql_runs_more_statements_than_mysql_async_caches() {
    more_statements_than_mysql_async_caches(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn mariadb_runs_more_statements_than_mysql_async_caches() {
    more_statements_than_mysql_async_caches(Dialect::MariaDb).await;
}
