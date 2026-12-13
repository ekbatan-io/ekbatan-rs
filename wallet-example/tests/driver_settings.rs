//! The driver settings that make Rust's configs match Java's and Python's, on each database:
//! `options` (PostgreSQL) and `init_command` (MySQL, MariaDB) reach the app's sessions and the
//! migrator's alike; `connect_timeout` gives up on a server that never answers, for both; with
//! no username both log in as the same user, the operating system's; and the session a
//! migration runs in is the app's own (time zone, character sets, SQL mode), since the migrator
//! connects with the app's connection code.

mod common;

use std::path::Path;
use std::time::{Duration, Instant};

use common::{GLOBAL, MEXICO, start};
use diesel::sql_types::Text;
use ekbatan::migration::Migrator;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect};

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
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("driver-settings-{name}"));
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

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let say = |what: &str| println!("[{dialect:?}] {what}");

    // 1. The new settings reach both sessions; `connect_timeout` set too, as it would be.
    let (name, value, probe, expected) = match dialect {
        Dialect::Postgres => (
            "options",
            "-c statement_timeout=1234 -c lock_timeout=4321",
            "current_setting('statement_timeout') || ' ' || current_setting('lock_timeout')",
            "1234ms 4321ms",
        ),
        Dialect::MySql | Dialect::MariaDb => (
            "init_command",
            "SET SESSION wait_timeout = 1234, SESSION lock_wait_timeout = 4321",
            "CONCAT(@@session.wait_timeout, ' ', @@session.lock_wait_timeout)",
            "1234 4321",
        ),
    };
    let mut config = cluster.config(GLOBAL);
    config.data_source_properties = vec![
        (name.to_owned(), value.to_owned()),
        ("connect_timeout".to_owned(), "10".to_owned()),
    ];
    let app = app_sees(&config, probe).await.unwrap();
    let migrator = migrator_saw(&config, probe, &format!("{dialect:?}")).await;
    assert_eq!((app.as_str(), migrator.as_str()), (expected, expected));
    say(&format!(
        "1. {name}: the app's session and the migrator's both say {app}"
    ));

    // 2. connect_timeout: a server that takes the connection and never answers is given up on
    //    after a second, by both.
    let silent = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = silent.local_addr().unwrap().port();
    let holder = tokio::spawn(async move {
        let mut held = Vec::new();
        while let Ok((socket, _)) = silent.accept().await {
            held.push(socket);
        }
    });
    let scheme = match dialect {
        Dialect::Postgres => "postgres",
        Dialect::MySql | Dialect::MariaDb => "mysql",
    };
    let mut hung = DataSourceConfig::new(dialect, format!("{scheme}://127.0.0.1:{port}/x"), 1);
    hung.username = Some("app".to_owned());
    hung.connection_timeout = Some(Duration::from_secs(20));
    hung.data_source_properties = vec![("connect_timeout".to_owned(), "1".to_owned())];
    let started = Instant::now();
    let app = app_sees(&hung, "'x'").await.unwrap_err().to_string();
    let app_took = started.elapsed();
    let started = Instant::now();
    let migrator = Migrator::migrate(&hung, [cluster.migrations()])
        .await
        .unwrap_err()
        .to_string();
    let migrator_took = started.elapsed();
    holder.abort();
    assert!(
        app.contains("timed out after 1s (connect_timeout)"),
        "{app}"
    );
    assert!(
        migrator.contains("timed out after 1s (connect_timeout)"),
        "{migrator}"
    );
    assert!(app_took < Duration::from_secs(5) && migrator_took < Duration::from_secs(5));
    say(&format!(
        "2. connect_timeout=1 on a server that never answers: the app gave up after {:.1}s, the \
         migrator after {:.1}s ({migrator})",
        app_took.as_secs_f32(),
        migrator_took.as_secs_f32()
    ));

    // 3. No username: both log in as the operating-system user (PGUSER first, on PostgreSQL), as
    //    libpq, PyMySQL and Java's drivers do. Before, the migrator logged in to MySQL and MariaDB
    //    as `root`.
    let os_user = std::env::var("PGUSER")
        .ok()
        .filter(|_| dialect == Dialect::Postgres)
        .unwrap_or_else(|| whoami::username().unwrap());
    match dialect {
        Dialect::Postgres => {
            cluster
                .run_sql(
                    MEXICO,
                    &format!("CREATE ROLE \"{os_user}\" LOGIN PASSWORD 'Os-User-Secret-31'"),
                )
                .await;
            cluster
                .run_sql(
                    MEXICO,
                    &format!("GRANT ALL ON SCHEMA public TO \"{os_user}\""),
                )
                .await;
        }
        Dialect::MySql | Dialect::MariaDb => {
            cluster
                .run_sql(
                    MEXICO,
                    &format!("CREATE USER '{os_user}'@'%' IDENTIFIED BY 'Os-User-Secret-31'"),
                )
                .await;
            cluster
                .run_sql(MEXICO, &format!("GRANT ALL ON *.* TO '{os_user}'@'%'"))
                .await;
        }
    }
    let mut nobody = cluster.config(MEXICO);
    nobody.username = None;
    nobody.password = Some("Os-User-Secret-31".to_owned());
    let probe = match dialect {
        Dialect::Postgres => "current_user::text",
        Dialect::MySql | Dialect::MariaDb => "CURRENT_USER()",
    };
    let app = app_sees(&nobody, probe).await.unwrap();
    let migrator = migrator_saw(&nobody, probe, &format!("{dialect:?}-os-user")).await;
    assert_eq!(app, migrator);
    assert!(app.starts_with(&os_user), "{app}");
    say(&format!(
        "3. no username: the app and the migrator both logged in as {app}"
    ));

    // 4. The session a migration runs in is the app's: what diesel-async sets up (UTC, UTF-8),
    //    and on MySQL and MariaDB the session settings ekbatan adds (SQL mode, names).
    let shard = cluster.shard(GLOBAL);
    shard
        .server
        .run_sql(&shard.database, "CREATE DATABASE session_probe")
        .await;
    let probe_config = shard.server.config("session_probe");
    let (probe, zone) = match dialect {
        Dialect::Postgres => (
            "current_setting('TimeZone') || ' ' || current_setting('client_encoding') || ' ' || \
             current_setting('DateStyle') || ' ' || current_setting('IntervalStyle') || ' ' || \
             current_setting('standard_conforming_strings') || ' ' || \
             current_setting('application_name') || ' ' || current_setting('extra_float_digits')",
            "UTC ",
        ),
        Dialect::MySql | Dialect::MariaDb => (
            "CONCAT_WS(' ', @@session.time_zone, @@session.character_set_client, \
             @@session.character_set_connection, @@session.character_set_results, \
             @@session.collation_connection, @@session.sql_mode)",
            "+00:00 ",
        ),
    };
    let app = app_sees(&probe_config, probe).await.unwrap();
    let migrator = migrator_saw(&probe_config, probe, &format!("{dialect:?}-session")).await;
    assert_eq!(app, migrator);
    assert!(app.starts_with(zone), "{app}");
    say(&format!(
        "4. the session a migration runs in is the app's: {migrator}"
    ));
}
