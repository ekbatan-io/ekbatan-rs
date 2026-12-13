//! `dataSourceProperties` go to the driver, as Java's and Python's do: each database's driver
//! reads the names it knows (tokio-postgres for PostgreSQL, mysql_async for MySQL and MariaDB,
//! SQLite's own PRAGMAs) and Ekbatan refuses the few that would do nothing or work against it.
//!
//! Each database, from a YAML file and a TOML file: settings Ekbatan didn't take before reach
//! the app's sessions and the migrator's alike (seen by the database where it shows them);
//! Ekbatan's own names work as before; a name no one reads, `user` / `password`, and the names
//! Ekbatan refuses are refused with a message saying what to set; a value is never shown, even
//! where the driver's own message repeats it.

mod common;

use std::path::Path;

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
                m.contains("does not belong in dataSourceProperties") && m.contains(pointer),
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
            "1. {format}: target_session_attrs, keepalives (true as 1), keepalives_idle, tcp_user_timeout, load_balance_hosts: app and migrator connected with them; application_name {app}"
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

    // 3. Refused, in both files, with a message that says what to do.
    for (properties, expected) in [
        (
            vec![("ApplicationName", "\"x\"")],
            "is not a setting read for PostgreSQL",
        ),
        (vec![("channel_binding", "\"require\"")], "verify-full"),
        (vec![("dbname", "\"other\"")], "put it in jdbcUrl"),
        (
            vec![("target_session_attrs", &format!("\"{SECRET}\"") as &str)],
            "'target_session_attrs' has a value tokio-postgres (the driver) can't read",
        ),
        (
            vec![("keepalives_idle", &format!("\"{SECRET}\"") as &str)],
            "'keepalives_idle' has a value",
        ),
    ] {
        for m in refused("pg-refused", &base, &properties) {
            assert!(m.contains(expected), "{m}");
        }
        say(&format!(
            "3. {}: refused in both files ({expected})",
            properties[0].0
        ));
    }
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
            "1. {format}: compression, tcp_keepalive, tcp_nodelay, prefer_socket taken; Compression and innodb_lock_wait_timeout in the app's session and the migrator's: {app} (OFF without)"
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

    // 3. Refused, in both files, with a message that says what to do.
    for (properties, expected) in [
        (
            vec![("sessionVariables", "\"x=1\"")],
            "is not a setting read for MySQL and MariaDB",
        ),
        (
            vec![("wait_timeout", "600")],
            "init_command: SET SESSION wait_timeout",
        ),
        (vec![("pool_max", "20")], "set maximumPoolSize"),
        (
            vec![("stmt_cache_size", "64")],
            "set statement-cache-capacity",
        ),
        (vec![("require_ssl", "true")], "TLS is set by sslmode"),
        (
            vec![("compression", &format!("\"{SECRET}\"") as &str)],
            "'compression' has a value mysql_async (the driver) can't read",
        ),
    ] {
        for m in refused("mysql-refused", &base, &properties) {
            assert!(m.contains(expected), "{m}");
        }
        say(&format!(
            "3. {}: refused in both files ({expected})",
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
            "1. {format}: temp_store, trusted_schema, journal_size_limit, synchronous in the app's session and the migrator's: {app}; the new file: page_size, auto_vacuum, journal mode {file}"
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

    // 3. Refused, in both files, with a message that says what to do.
    for (properties, expected) in [
        (
            vec![("no_such_pragma", "1")],
            "is not a setting read for SQLite",
        ),
        (vec![("Journal_Mode", "\"wal\"")], "('journal_mode' is one)"),
        (
            vec![("defer_foreign_keys", "true")],
            "DEFERRABLE INITIALLY DEFERRED",
        ),
        (vec![("table_info", "\"wallets\"")], "only reports"),
        (
            vec![("temp_store_directory", &format!("\"{SECRET}\"") as &str)],
            "SQLITE_TMPDIR",
        ),
    ] {
        for m in refused("sqlite-refused", &base, &properties) {
            assert!(m.contains(expected), "{m}");
        }
        say(&format!(
            "3. {}: refused in both files ({expected})",
            properties[0].0
        ));
    }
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
