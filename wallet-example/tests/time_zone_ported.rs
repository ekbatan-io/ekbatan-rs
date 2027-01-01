//! Java's `PgTimeZoneIntegrationTest`, `MysqlTimeZoneIntegrationTest` and
//! `MariadbTimeZoneIntegrationTest`, and the two cases of `MysqlJobRegistryIntegrationTest` and
//! `MariadbJobRegistryIntegrationTest` that need a server outside UTC, ported case by case.
//!
//! As in Java, each server runs on Tehran time (`TZ=Asia/Tehran`, +03:30, no daylight saving),
//! and the written time is 2026-01-15T12:00:00.123456Z. Java also moves the JVM to Tokyo time.
//! Rust has no JVM zone: ekbatan's `Instant` is UTC, and every session ekbatan opens is set to
//! UTC (diesel-async runs `SET TIME ZONE 'UTC'` on PostgreSQL and `time_zone = '+00:00'` on MySQL
//! and MariaDB). So where Java's session follows the JVM (PostgreSQL) or the server (MySQL,
//! MariaDB), Rust's is UTC; those cases assert Rust's outcome and print both. The process's own
//! zone is read nowhere, which a run under `TZ=Asia/Tokyo` shows too.
//!
//! The Java settings `sessionVariables` and `serverTimezone` are Connector/J's; Rust refuses
//! them, and the cases show it. Rust's own setting for the session's zone is `timezone`.
//!
//! Minutes between the row's time and the database's clock are rounded, not cut, so a few
//! milliseconds between this machine's clock and the container's can't make 0 read -1.
//!
//! SQLite has no server zone and no session zone: it runs the storing case and the two jobs
//! cases. Java runs the jobs cases on MySQL and MariaDB only; here they run on all four.

mod common;

use std::any::Any;
use std::sync::Arc;
use std::time::Duration;

use chrono::NaiveDateTime;
use diesel::sql_types::Text;
use ekbatan::aio::{
    AsyncDatabaseRegistry, AsyncDistributedJob, AsyncRepository, AsyncTransactionManager,
};
use ekbatan::distributed_jobs::{
    ExecutionContext, FixedDelay, IntoSchedule, JobRegistry, Schedule, Schedules,
};
use ekbatan::migration::Migrator;
use ekbatan::{
    Clock, ConnectionProvider, DataSourceConfig, Dialect, Error, Instant, Model, Persistable,
    SystemClock,
};
use mysql_async::prelude::Queryable;
use rust_decimal::Decimal;
use testcontainers_modules::mariadb::Mariadb;
use testcontainers_modules::mysql::Mysql;
use testcontainers_modules::postgres::Postgres;
use testcontainers_modules::testcontainers::ImageExt;
use testcontainers_modules::testcontainers::runners::AsyncRunner;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, MYSQL_TAG};

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    let db = Tehran::start(Dialect::Postgres).await;
    let say = |case: &str| println!("[Postgres] {case}");
    ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones(&db).await;
    say("ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones");
    a_session_takes_the_jvms_zone_not_the_servers(&db).await;
    say("a_session_takes_the_jvms_zone_not_the_servers");
    with_the_jvm_in_utc_the_session_and_its_clock_are_utc(&db).await;
    say("with_the_jvm_in_utc_the_session_and_its_clock_are_utc");
    jobs(&db, say).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    let db = Tehran::start(Dialect::MySql).await;
    let say = |case: &str| println!("[MySql] {case}");
    ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones(&db).await;
    say("ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones");
    the_database_clock_is_the_servers_until_the_session_runs_in_utc(&db).await;
    say("the_database_clock_is_the_servers_until_the_session_runs_in_utc");
    server_timezone_stores_ekbatans_values_shifted_by_the_jvms_offset(&db).await;
    say("server_timezone_stores_ekbatans_values_shifted_by_the_jvms_offset");
    jobs(&db, say).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    let db = Tehran::start(Dialect::MariaDb).await;
    let say = |case: &str| println!("[MariaDb] {case}");
    ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones(&db).await;
    say("ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones");
    the_database_clock_is_the_servers_until_the_session_runs_in_utc(&db).await;
    say("the_database_clock_is_the_servers_until_the_session_runs_in_utc");
    server_timezone_changes_nothing(&db).await;
    say("server_timezone_changes_nothing");
    jobs(&db, say).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    let db = Tehran::start(Dialect::Sqlite).await;
    let say = |case: &str| println!("[Sqlite] {case}");
    ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones(&db).await;
    say("ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones");
    jobs(&db, say).await;
}

async fn jobs(db: &Tehran, say: impl Fn(&str)) {
    a_runs_times_are_saved_as_utc_whatever_the_jvm_zone(db).await;
    say("a_runs_times_are_saved_as_utc_whatever_the_jvm_zone");
    a_cron_pattern_with_no_next_time_still_gets_its_row(db).await;
    say("a_cron_pattern_with_no_next_time_still_gets_its_row");
}

/// Java's `WRITTEN`.
fn written() -> Instant {
    "2026-01-15T12:00:00.123456Z".parse().unwrap()
}

/// A database server on Tehran time, migrated with the example's migrations. On SQLite, a file.
struct Tehran {
    dialect: Dialect,
    /// The URL without the login, as an app's config holds it.
    url: String,
    /// The URL with the login, for a plain connection of the test's own.
    login_url: String,
    username: Option<&'static str>,
    password: Option<&'static str>,
    _held: Box<dyn Any + Send + Sync>,
}

/// SQLite's folder, deleted when dropped.
struct Folder(std::path::PathBuf);

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

impl Tehran {
    async fn start(dialect: Dialect) -> Tehran {
        let db = match dialect {
            Dialect::Postgres => {
                let container = Postgres::default()
                    .with_tag("17-alpine")
                    .with_env_var("TZ", "Asia/Tehran")
                    .start()
                    .await
                    .expect("PostgreSQL starts");
                let port = container.get_host_port_ipv4(5432).await.unwrap();
                Tehran {
                    dialect,
                    url: format!("postgres://127.0.0.1:{port}/postgres"),
                    login_url: format!("postgres://postgres:postgres@127.0.0.1:{port}/postgres"),
                    username: Some("postgres"),
                    password: Some("postgres"),
                    _held: Box::new(container),
                }
            }
            Dialect::MySql | Dialect::MariaDb => {
                let (container, port): (Box<dyn Any + Send + Sync>, u16) =
                    if dialect == Dialect::MySql {
                        let c = Mysql::default()
                            .with_tag(MYSQL_TAG)
                            .with_env_var("TZ", "Asia/Tehran")
                            .start()
                            .await
                            .expect("MySQL starts");
                        let port = c.get_host_port_ipv4(3306).await.unwrap();
                        (Box::new(c), port)
                    } else {
                        let c = Mariadb::default()
                            .with_tag("11.8")
                            .with_env_var("TZ", "Asia/Tehran")
                            .start()
                            .await
                            .expect("MariaDB starts");
                        let port = c.get_host_port_ipv4(3306).await.unwrap();
                        (Box::new(c), port)
                    };
                Tehran {
                    dialect,
                    url: format!("mysql://127.0.0.1:{port}/test"),
                    login_url: format!("mysql://root@127.0.0.1:{port}/test"),
                    username: Some("root"),
                    password: None,
                    _held: container,
                }
            }
            Dialect::Sqlite => {
                let nanos = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos();
                let folder = std::env::temp_dir()
                    .join(format!("time-zone-ported-{}-{nanos}", std::process::id()));
                std::fs::create_dir_all(&folder).unwrap();
                let file = folder.join("zones.db").display().to_string();
                Tehran {
                    dialect,
                    url: format!("sqlite://{file}"),
                    login_url: file,
                    username: None,
                    password: None,
                    _held: Box::new(Folder(folder)),
                }
            }
        };
        let folder = match dialect {
            Dialect::Postgres => "postgres",
            Dialect::MySql => "mysql",
            Dialect::MariaDb => "mariadb",
            Dialect::Sqlite => "sqlite",
        };
        Migrator::builder()
            .with_targets([Migrator::target(GLOBAL, db.config(&[]))])
            .locations([format!(
                "{}/migrations/{folder}",
                env!("CARGO_MANIFEST_DIR")
            )])
            .migrate()
            .await
            .expect("migrations apply");
        db
    }

    fn config(&self, settings: &[(&str, &str)]) -> DataSourceConfig {
        DataSourceConfig {
            username: self.username.map(str::to_owned),
            password: self.password.map(str::to_owned),
            data_source_properties: settings
                .iter()
                .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
                .collect(),
            ..DataSourceConfig::new(self.dialect, self.url.clone(), 4)
        }
    }

    /// Java's `Ekbatan.with(settings)`: ekbatan's repository over its own pool.
    fn ekbatan(&self, settings: &[(&str, &str)]) -> Result<Ekbatan, Error> {
        let pool = ConnectionProvider::from_config(&self.config(settings))?;
        let registry = AsyncDatabaseRegistry::new(
            GLOBAL,
            [AsyncTransactionManager::new(GLOBAL, pool.clone(), None)],
        )?;
        Ok(Ekbatan {
            dialect: self.dialect,
            repository: WalletRepository::new(registry),
            pool,
        })
    }

    /// The first value of `sql` on a plain connection of the test's own, outside ekbatan: the
    /// session the server gives when nothing sets its zone.
    async fn plain(&self, sql: &str) -> String {
        match self.dialect {
            Dialect::Postgres => {
                let (client, connection) =
                    tokio_postgres::connect(&self.login_url, tokio_postgres::NoTls)
                        .await
                        .unwrap();
                tokio::spawn(connection);
                let rows = client.simple_query(sql).await.unwrap();
                rows.into_iter()
                    .find_map(|message| match message {
                        tokio_postgres::SimpleQueryMessage::Row(row) => {
                            row.get(0).map(str::to_owned)
                        }
                        _ => None,
                    })
                    .expect("a value")
            }
            Dialect::MySql | Dialect::MariaDb => {
                let mut conn = mysql_async::Conn::from_url(self.login_url.as_str())
                    .await
                    .unwrap();
                let value: Option<String> = conn.query_first(sql).await.unwrap();
                conn.disconnect().await.unwrap();
                value.expect("a value")
            }
            Dialect::Sqlite => unreachable!("SQLite has no server session"),
        }
    }
}

/// Java's `Ekbatan` record: a pool, and the wallet repository over it.
struct Ekbatan {
    dialect: Dialect,
    pool: ConnectionProvider,
    repository: WalletRepository,
}

impl Ekbatan {
    /// The first value of `sql`, as text, on a connection of ekbatan's pool.
    async fn text(&self, sql: &str) -> String {
        self.pool
            .db()
            .get_result::<String, _>(diesel::select(diesel::dsl::sql::<Text>(sql)))
            .await
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
    }

    /// Java's `storedCreatedDate(dummy)`: the created date exactly as the server holds it.
    async fn stored_created_date(&self, wallet: &Wallet) -> String {
        let id = wallet.id().uuid();
        let sql = match self.dialect {
            Dialect::Postgres => {
                format!("(SELECT CAST(created_date AS TEXT) FROM wallets WHERE id = '{id}')")
            }
            Dialect::MySql | Dialect::MariaDb => {
                format!("(SELECT CAST(created_date AS CHAR) FROM wallets WHERE id = '{id}')")
            }
            Dialect::Sqlite => format!("(SELECT created_date FROM wallets WHERE id = '{id}')"),
        };
        self.text(&sql).await
    }

    /// Java's `minutesTo(clock, dummy)`: whole minutes from the created date to `clock`, on
    /// ekbatan's session. Rounded (see the file's comment).
    async fn minutes_to(&self, clock: &str, wallet: &Wallet) -> i64 {
        let id = wallet.id().uuid();
        let sql = match self.dialect {
            Dialect::Postgres => format!(
                "(SELECT CAST(round(EXTRACT(EPOCH FROM ({clock} - created_date)) / 60) AS TEXT) \
                 FROM wallets WHERE id = '{id}')"
            ),
            _ => format!(
                "(SELECT CAST(ROUND(TIMESTAMPDIFF(SECOND, created_date, {clock}) / 60) AS CHAR) \
                 FROM wallets WHERE id = '{id}')"
            ),
        };
        self.text(&sql).await.parse().unwrap()
    }

    async fn close(self) {
        self.pool.close().await;
    }
}

fn wallet_at(created: Instant) -> Wallet {
    Wallet::create_wallet(GLOBAL, Uuid::new_v4(), "EUR", Decimal::TEN, created)
        .build()
        .unwrap()
}

/// Minutes from the row's time to `clock` on a plain MySQL or MariaDB session, rounded.
async fn plain_minutes_to(db: &Tehran, clock: &str, wallet: &Wallet) -> i64 {
    let id = wallet.id().uuid();
    db.plain(&format!(
        "SELECT CAST(ROUND(TIMESTAMPDIFF(SECOND, created_date, {clock}) / 60) AS CHAR) \
         FROM wallets WHERE id = '{id}'"
    ))
    .await
    .parse()
    .unwrap()
}

// ------------------------------------------------------------------ every database

async fn ekbatan_stores_utc_and_reads_back_what_it_wrote_whatever_the_zones(db: &Tehran) {
    let ekbatan = db.ekbatan(&[]).unwrap();
    // GIVEN - the server's own zone Tehran (no server on SQLite)
    match db.dialect {
        Dialect::Postgres => {
            assert_eq!(
                ekbatan.text("current_setting('log_timezone')").await,
                "Asia/Tehran"
            );
        }
        Dialect::MySql | Dialect::MariaDb => {
            // Java reads 210 on its own pool; ekbatan's Rust sessions are UTC (0), so the
            // server's clock is read on a plain session.
            assert_eq!(
                db.plain("SELECT CAST(TIMESTAMPDIFF(MINUTE, UTC_TIMESTAMP(), NOW()) AS CHAR)")
                    .await,
                "210"
            );
        }
        Dialect::Sqlite => {}
    }
    let single = wallet_at(written());
    let batch = vec![wallet_at(written()), wallet_at(written())];

    // WHEN - written alone and in a batch, then updated both ways
    ekbatan.repository.add(None, &single).await.unwrap();
    ekbatan.repository.add_all(None, &batch).await.unwrap();
    ekbatan
        .repository
        .update(None, &single.deposit(Decimal::ONE).unwrap())
        .await
        .unwrap();
    let deposited: Vec<Wallet> = batch
        .iter()
        .map(|w| w.deposit(Decimal::ONE).unwrap())
        .collect();
    ekbatan
        .repository
        .update_all(None, &deposited)
        .await
        .unwrap();

    // THEN - every row holds the UTC wall time, and reads back as written
    for wallet in [&single, &batch[0], &batch[1]] {
        assert_eq!(
            ekbatan.stored_created_date(wallet).await,
            "2026-01-15 12:00:00.123456"
        );
        assert_eq!(
            ekbatan
                .repository
                .get_by_id(wallet.id())
                .await
                .unwrap()
                .created_date(),
            written()
        );
    }
    ekbatan.close().await;
}

// ------------------------------------------------------------------ PostgreSQL

async fn a_session_takes_the_jvms_zone_not_the_servers(db: &Tehran) {
    let plain = db.ekbatan(&[]).unwrap();
    let with_options = db.ekbatan(&[("options", "-c TimeZone=UTC")]).unwrap();
    let with_tokyo = db
        .ekbatan(&[("options", "-c TimeZone=Asia/Tokyo")])
        .unwrap();
    // GIVEN - a row written now
    let now = wallet_at(SystemClock.instant());
    plain.repository.add(None, &now).await.unwrap();

    // WHEN / THEN - the session is UTC: not the server's zone (Java: the JVM's, Asia/Tokyo)
    let zone = plain.text("current_setting('TimeZone')").await;
    let server_default = db.plain("SELECT current_setting('TimeZone')").await;
    println!(
        "  ekbatan's session zone {zone} (Java: Asia/Tokyo); a plain session's {server_default}"
    );
    assert_eq!(zone, "UTC");
    assert_eq!(server_default, "Asia/Tehran");
    // AND - so the database's local clock agrees with ekbatan's value, and so does NOW()
    // (Java: 540, 540 and 0)
    let local = plain.minutes_to("LOCALTIMESTAMP", &now).await;
    let now_minutes = plain.minutes_to("NOW()", &now).await;
    let utc = plain.minutes_to("(NOW() AT TIME ZONE 'UTC')", &now).await;
    println!("  minutes to LOCALTIMESTAMP {local}, NOW() {now_minutes}, NOW() in UTC {utc}");
    assert_eq!((local, now_minutes, utc), (0, 0, 0));
    // AND - options=-c TimeZone=... does not change it: ekbatan's UTC wins (Java: the JVM's)
    let with_utc_option = with_options.text("current_setting('TimeZone')").await;
    let with_tokyo_option = with_tokyo.text("current_setting('TimeZone')").await;
    println!(
        "  with options -c TimeZone=UTC: {with_utc_option} (Java: Asia/Tokyo); with -c \
         TimeZone=Asia/Tokyo: {with_tokyo_option}"
    );
    assert_eq!(with_utc_option, "UTC");
    assert_eq!(with_tokyo_option, "UTC");
    plain.close().await;
    with_options.close().await;
    with_tokyo.close().await;
}

async fn with_the_jvm_in_utc_the_session_and_its_clock_are_utc(db: &Tehran) {
    // GIVEN - the server stays on Tehran time; Rust has no JVM zone to set
    let ekbatan = db.ekbatan(&[]).unwrap();
    let now = wallet_at(SystemClock.instant());

    // WHEN
    ekbatan.repository.add(None, &now).await.unwrap();

    // THEN - the session runs in UTC, and the database's local clock agrees with ekbatan
    assert_eq!(ekbatan.text("current_setting('TimeZone')").await, "UTC");
    assert_eq!(ekbatan.minutes_to("LOCALTIMESTAMP", &now).await, 0);
    ekbatan.close().await;
}

// ------------------------------------------------------------------ MySQL and MariaDB

async fn the_database_clock_is_the_servers_until_the_session_runs_in_utc(db: &Tehran) {
    let plain = db.ekbatan(&[]).unwrap();
    let utc = db.ekbatan(&[("timezone", "+00:00")]).unwrap();
    // GIVEN - a row written now
    let now = wallet_at(SystemClock.instant());
    plain.repository.add(None, &now).await.unwrap();

    // WHEN / THEN - ekbatan's session is UTC already: NOW() agrees (Java: 210, the server's)
    let ekbatan_minutes = plain.minutes_to("NOW(6)", &now).await;
    let ekbatan_zone = plain.text("@@session.time_zone").await;
    // A plain session, outside ekbatan, has the server's clock, as Java's pool does.
    let plain_minutes = plain_minutes_to(db, "NOW(6)", &now).await;
    let plain_zone = db.plain("SELECT @@session.time_zone").await;
    println!(
        "  ekbatan's session: {ekbatan_zone}, {ekbatan_minutes} minutes (Java: 210); a plain \
         session: {plain_zone}, {plain_minutes} minutes"
    );
    assert_eq!((ekbatan_zone.as_str(), ekbatan_minutes), ("+00:00", 0));
    assert_eq!((plain_zone.as_str(), plain_minutes), ("SYSTEM", 210));
    // AND - Java's setting, sessionVariables, is Connector/J's: refused
    let refused = db
        .ekbatan(&[("sessionVariables", "time_zone='+00:00'")])
        .err()
        .expect("refused")
        .to_string();
    println!("  sessionVariables: {refused}");
    assert!(
        refused.contains("'sessionVariables' is not a setting read for MySQL and MariaDB"),
        "{refused}"
    );
    // AND - Rust's own setting for the zone, timezone, gives what Java's did
    assert_eq!(utc.text("@@session.time_zone").await, "+00:00");
    assert_eq!(utc.minutes_to("NOW(6)", &now).await, 0);
    plain.close().await;
    utc.close().await;
}

/// Java's setting `serverTimezone` (Connector/J's) and what Rust does instead.
async fn server_timezone_is_refused_and_no_zone_shifts_the_stored_value(db: &Tehran) -> String {
    let refused = db
        .ekbatan(&[("serverTimezone", "UTC")])
        .err()
        .expect("refused")
        .to_string();
    assert!(
        refused.contains("'serverTimezone' is not a setting read for MySQL and MariaDB"),
        "{refused}"
    );
    // Rust's own zone setting, set to Tokyo's offset: the value is stored as written.
    let ekbatan = db.ekbatan(&[("timezone", "+09:00")]).unwrap();
    let wallet = wallet_at(written());
    ekbatan.repository.add(None, &wallet).await.unwrap();
    assert_eq!(
        ekbatan.stored_created_date(&wallet).await,
        "2026-01-15 12:00:00.123456"
    );
    assert_eq!(
        ekbatan
            .repository
            .get_by_id(wallet.id())
            .await
            .unwrap()
            .created_date(),
        written()
    );
    ekbatan.close().await;
    refused
}

async fn server_timezone_stores_ekbatans_values_shifted_by_the_jvms_offset(db: &Tehran) {
    // Java: stored "2026-01-15 03:00:00.123456" (nine hours early), read back as written.
    let refused = server_timezone_is_refused_and_no_zone_shifts_the_stored_value(db).await;
    println!(
        "  serverTimezone=UTC: {refused}; with timezone=+09:00 the value is stored as \
         2026-01-15 12:00:00.123456, unshifted"
    );
}

async fn server_timezone_changes_nothing(db: &Tehran) {
    // Java: accepted and ignored by MariaDB's driver: session SYSTEM, 210 minutes, stored as
    // with no setting.
    let refused = server_timezone_is_refused_and_no_zone_shifts_the_stored_value(db).await;
    println!(
        "  serverTimezone=UTC: {refused}; with timezone=+09:00 the value is stored as \
         2026-01-15 12:00:00.123456, unshifted"
    );
}

// ------------------------------------------------------------------ jobs

/// Java's `NoOpJob`.
struct NoOpJob {
    name: &'static str,
    schedule: Arc<dyn Schedule>,
}

impl AsyncDistributedJob for NoOpJob {
    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(self.schedule.clone())
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        Ok(())
    }
}

/// Java's `registry(job, clock)`: the system clock, as both Java cases here use.
async fn registry(db: &Tehran, job: NoOpJob) -> JobRegistry {
    JobRegistry::builder()
        .connection_provider(ConnectionProvider::from_config(&db.config(&[])).unwrap())
        .with_job(job)
        .poll_interval(Duration::from_millis(100))
        .shutdown_max_wait(Duration::from_secs(2))
        .build()
        .await
        .unwrap()
}

/// Java's `Row`: a job's times as the server holds them, read as UTC wall time.
#[derive(Debug)]
struct Row {
    execution_time: Instant,
    last_success: Option<Instant>,
}

async fn row(db: &Tehran, job_name: &str) -> Row {
    let ekbatan = db.ekbatan(&[]).unwrap();
    let column = |name: &str| match db.dialect {
        // timestamptz: its UTC wall time
        Dialect::Postgres => format!("CAST({name} AT TIME ZONE 'UTC' AS TEXT)"),
        Dialect::MySql | Dialect::MariaDb => format!("CAST({name} AS CHAR)"),
        Dialect::Sqlite => name.to_owned(),
    };
    let read = |name: &str| {
        format!(
            "(SELECT COALESCE({}, '') FROM scheduled_tasks WHERE task_name = '{job_name}')",
            column(name)
        )
    };
    let execution_time = ekbatan.text(&read("execution_time")).await;
    let last_success = ekbatan.text(&read("last_success")).await;
    ekbatan.close().await;
    Row {
        execution_time: as_utc(&execution_time).expect("an execution time"),
        last_success: as_utc(&last_success),
    }
}

/// Java's `asUtc(wallTime)`.
fn as_utc(wall_time: &str) -> Option<Instant> {
    if wall_time.is_empty() {
        return None;
    }
    let text = wall_time.replace('T', " ");
    let text = text.trim_end_matches('Z');
    Some(
        NaiveDateTime::parse_from_str(text, "%Y-%m-%d %H:%M:%S%.f")
            .unwrap_or_else(|e| panic!("{wall_time}: {e}"))
            .and_utc(),
    )
}

async fn empty_the_table(db: &Tehran) {
    let ekbatan = db.ekbatan(&[]).unwrap();
    ekbatan
        .pool
        .db()
        .execute(diesel::sql_query("DELETE FROM scheduled_tasks"))
        .await
        .unwrap();
    ekbatan.close().await;
}

async fn a_runs_times_are_saved_as_utc_whatever_the_jvm_zone(db: &Tehran) {
    empty_the_table(db).await;
    // GIVEN - a job due now (Java: the JVM on Tokyo time; Rust reads no process zone)
    let registry = registry(
        db,
        NoOpJob {
            name: "utc",
            schedule: FixedDelay::of_hours(1).unwrap().into_schedule(),
        },
    )
    .await;

    // WHEN - it runs once
    let before = SystemClock.instant();
    registry.start().await.unwrap();
    let deadline = std::time::Instant::now() + Duration::from_secs(15);
    while row(db, "utc").await.last_success.is_none() && std::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    registry.stop().await;
    let after = SystemClock.instant();

    // THEN - the server holds its finish as UTC wall time, and its next run an hour later to
    // the microsecond
    let row = row(db, "utc").await;
    let last_success = row.last_success.expect("the first run of utc");
    assert!(
        before <= last_success && last_success <= after,
        "{before} {row:?} {after}"
    );
    assert_eq!(
        row.execution_time - last_success,
        chrono::TimeDelta::hours(1),
        "{row:?}"
    );
}

async fn a_cron_pattern_with_no_next_time_still_gets_its_row(db: &Tehran) {
    empty_the_table(db).await;
    // GIVEN - the 30th of February, which never comes, so db-scheduler schedules it for its
    // "never": the year 2500
    let registry = registry(
        db,
        NoOpJob {
            name: "never",
            schedule: Schedules::cron("0 0 0 30 2 *").unwrap().into_schedule(),
        },
    )
    .await;

    // WHEN - start() checks that every job got its row
    let started = registry.start().await;
    registry.stop().await;
    started.unwrap();

    // THEN
    let never: Instant = "2500-01-01T12:00:00Z".parse().unwrap();
    assert_eq!(row(db, "never").await.execution_time, never);
}
