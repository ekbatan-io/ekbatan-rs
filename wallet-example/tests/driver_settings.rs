//! The driver settings that make Rust's configs match Java's and Python's, on each database:
//! `options` (PostgreSQL), `init_command` (MySQL, MariaDB) and the pragmas (SQLite) reach the
//! app's sessions and the migrator's alike; `connect_timeout` gives up on a server that never
//! answers, for both (on SQLite, `busy_timeout` on a file another connection is writing, which
//! the app waits for and the migrator's lock waits past); with no username both log in as the
//! same user, the operating system's (SQLite has no login); and the session a migration runs in
//! is the app's own (time zone, character sets, SQL mode; on SQLite its pragmas and the
//! `decimal` collation), since the migrator connects with the app's connection code.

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
        // NORMAL is 1.
        Dialect::Sqlite => (
            "busy_timeout",
            "1234",
            "(SELECT timeout FROM pragma_busy_timeout) || ' ' || \
             (SELECT synchronous FROM pragma_synchronous)",
            "1234 1",
        ),
    };
    let mut config = cluster.config(GLOBAL);
    if dialect == Dialect::MariaDb {
        // MariaDB's own form in code: mysql_async reads `mysql://` alone, and both connect.
        config.url = config.url.replacen("mysql://", "mariadb://", 1);
        assert!(config.url.starts_with("mariadb://"), "a MariaDB URL");
    }
    config.data_source_properties = vec![
        (name.to_owned(), value.to_owned()),
        if dialect == Dialect::Sqlite {
            ("synchronous".to_owned(), "normal".to_owned())
        } else {
            ("connect_timeout".to_owned(), "10".to_owned())
        },
    ];
    let app = app_sees(&config, probe).await.unwrap();
    let migrator = migrator_saw(&config, probe, &format!("{dialect:?}")).await;
    assert_eq!((app.as_str(), migrator.as_str()), (expected, expected));
    say(&format!(
        "1. {name}: the app's session and the migrator's both say {app} (URL {}...)",
        &config.url[..config.url.find("://").unwrap() + 3]
    ));

    // 2. connect_timeout: a server that takes the connection and never answers is given up on
    //    after a second, by both. SQLite has no server: its wait is `busy_timeout`, for a file
    //    another connection is writing.
    if dialect == Dialect::Sqlite {
        sqlite_busy(&cluster).await;
        say(
            "2. busy_timeout=1000 on a file another connection is writing: the app gave up \
             after a second; the migrator waited for its lock, then migrated",
        );
    } else {
        server_never_answers(&cluster, dialect).await;
    }

    // 3. No username: both log in as the operating-system user (PGUSER first, on PostgreSQL), as
    //    libpq, PyMySQL and Java's drivers do. Before, the migrator logged in to MySQL and MariaDB
    //    as `root`. SQLite has no login.
    if dialect != Dialect::Sqlite {
        os_user(&cluster, dialect).await;
    }

    // 4. The session a migration runs in is the app's: what diesel-async sets up (UTC, UTF-8),
    //    and on MySQL and MariaDB the session settings ekbatan adds (SQL mode, names); on SQLite
    //    the pragmas and the collation ekbatan adds.
    let shard = cluster.shard(GLOBAL);
    let probe_config = if dialect == Dialect::Sqlite {
        shard.server.config("session_probe.db")
    } else {
        shard
            .server
            .run_sql(&shard.database, "CREATE DATABASE session_probe")
            .await;
        shard.server.config("session_probe")
    };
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
        Dialect::Sqlite => (
            "(SELECT journal_mode FROM pragma_journal_mode) || ' ' || \
             (SELECT foreign_keys FROM pragma_foreign_keys) || ' ' || \
             (SELECT timeout FROM pragma_busy_timeout) || ' ' || \
             ('9.5' < '10' COLLATE decimal)",
            "wal 1 5000 1",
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

/// SQLite's wait: with another connection writing the file, the app's write waits
/// `busy_timeout`, then gives up with SQLite's "database is locked"; the migrator, whose lock is
/// the file's write lock, waits as long as it takes (as for MySQL's named lock), then migrates.
/// The file is one ekbatan opened before, so already in WAL mode.
async fn sqlite_busy(cluster: &common::Cluster) {
    app_sees(&cluster.config(MEXICO), "'opened'").await.unwrap();
    let shard = cluster.shard(MEXICO);
    let writer = shard.server.session(&shard.database).await;
    // Not committed, so the others still see an empty file: the migrator gets as far as its
    // lock.
    writer
        .run("BEGIN IMMEDIATE; CREATE TABLE held (a INT);")
        .await;
    let mut config = cluster.config(MEXICO);
    config.data_source_properties = vec![("busy_timeout".to_owned(), "1000".to_owned())];
    let provider = ConnectionProvider::from_config(&config).unwrap();
    let started = Instant::now();
    let app = provider
        .db()
        .execute(diesel::sql_query("CREATE TABLE written_by_the_app (a INT)"))
        .await
        .unwrap_err()
        .to_string();
    let app_took = started.elapsed();
    provider.close().await;
    assert!(app.contains("database is locked"), "{app}");
    assert!(
        app_took >= Duration::from_millis(900) && app_took < Duration::from_secs(5),
        "{app_took:?}"
    );
    let migrator =
        tokio::spawn(async move { Migrator::migrate(&config, [cluster_migrations()]).await });
    tokio::time::sleep(Duration::from_millis(2500)).await;
    assert!(
        !migrator.is_finished(),
        "the migrator didn't wait for the lock"
    );
    writer.run("ROLLBACK").await;
    assert_eq!(migrator.await.unwrap().unwrap().migrations_executed, 4);
}

/// The wallet's migrations for SQLite.
fn cluster_migrations() -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("migrations/sqlite")
}

async fn server_never_answers(cluster: &common::Cluster, dialect: Dialect) {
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
        _ => "mysql",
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
    println!(
        "[{dialect:?}] 2. connect_timeout=1 on a server that never answers: the app gave up after \
         {:.1}s, the migrator after {:.1}s ({migrator})",
        app_took.as_secs_f32(),
        migrator_took.as_secs_f32()
    );
}

async fn os_user(cluster: &common::Cluster, dialect: Dialect) {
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
        _ => {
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
        _ => "CURRENT_USER()",
    };
    let app = app_sees(&nobody, probe).await.unwrap();
    let migrator = migrator_saw(&nobody, probe, &format!("{dialect:?}-os-user")).await;
    assert_eq!(app, migrator);
    assert!(app.starts_with(&os_user), "{app}");
    println!("[{dialect:?}] 3. no username: the app and the migrator both logged in as {app}");
}
