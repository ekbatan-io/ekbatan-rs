//! The registry without a database: Java's `JobRegistryBuilderTest` and
//! `JobRegistryDialectPinningTest`, ekbatan-py's unit `test_jobs`, and the settings this port
//! adds. Every pool here points at a host that does not exist: building one opens no connection,
//! and building the registry must not need one either.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use super::*;
use crate::DataSourceConfig;
use crate::distributed_jobs::{DisabledSchedule, FixedDelay, Schedules};

const NOWHERE_POSTGRES: &str = "postgres://nowhere-9e3f:5432/db";
const NOWHERE_MYSQL: &str = "mysql://nowhere-9e3f:3306/db";
const NOWHERE_MARIADB: &str = "mariadb://nowhere-9e3f:3306/db";

fn nowhere_at(url: &str) -> ConnectionProvider {
    ConnectionProvider::from_config(&DataSourceConfig::from_url(url, 1).unwrap()).unwrap()
}

fn nowhere() -> ConnectionProvider {
    nowhere_at(NOWHERE_POSTGRES)
}

/// Java's `noopJob`: runs every 100 ms and does nothing.
struct Noop {
    name: String,
}

fn noop(name: &str) -> Noop {
    Noop {
        name: name.to_owned(),
    }
}

impl AsyncDistributedJob for Noop {
    fn name(&self) -> String {
        self.name.clone()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of_millis(100)?)
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        Ok(())
    }
}

/// A job that is switched off.
struct Dormant(&'static str);

impl AsyncDistributedJob for Dormant {
    fn name(&self) -> String {
        self.0.to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(DisabledSchedule)
    }

    async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
        Ok(())
    }
}

fn builder() -> JobRegistryBuilder {
    JobRegistry::builder().connection_provider(nowhere())
}

async fn refused(builder: JobRegistryBuilder) -> String {
    match builder.build().await.unwrap_err() {
        Error::Config(message) => message,
        other => panic!("not a config error: {other:?}"),
    }
}

/// What the registry put on db-scheduler's builder, as the builder prints it. Java reads the
/// builder's field by reflection; here its `Debug` shows it.
async fn handed_over(builder: JobRegistryBuilder) -> (String, JobRegistry) {
    let seen = Arc::new(Mutex::new(None));
    let sink = seen.clone();
    let registry = builder
        .customize_scheduler(move |builder| {
            *sink.lock().unwrap() = Some(format!("{builder:?}"));
            builder
        })
        .build()
        .await
        .unwrap();
    let seen = seen.lock().unwrap().take().expect("the customizer ran");
    (seen, registry)
}

// Java's JobRegistryBuilderTest

#[tokio::test]
async fn build_throws_when_the_connection_provider_is_missing() {
    let message = refused(JobRegistry::builder().with_job(noop("a"))).await;
    assert_eq!(message, "connectionProvider is required");
}

#[tokio::test]
async fn build_throws_when_no_jobs_are_registered() {
    let message = refused(builder()).await;
    assert_eq!(message, "at least one DistributedJob must be registered");
}

#[tokio::test]
async fn build_throws_when_job_names_are_duplicate() {
    let message = refused(
        builder()
            .with_job(noop("duplicate-name"))
            .with_job(noop("other"))
            .with_job(noop("duplicate-name")),
    )
    .await;
    assert_eq!(
        message,
        "DistributedJob names must be unique within a JobRegistry; got: [duplicate-name, other, \
         duplicate-name]"
    );
}

/// Java's `build_throws_whenAJobReturnsANullSchedule`. A Rust schedule cannot be null; what can
/// go wrong is a schedule that cannot be made, such as a cron pattern from a config that does
/// not parse. It fails here, naming the job, and not when the scheduler starts, where
/// db-scheduler would log it and carry on without the job.
#[tokio::test]
async fn build_throws_when_a_job_cannot_give_its_schedule() {
    struct BadCron;

    impl AsyncDistributedJob for BadCron {
        fn name(&self) -> String {
            "daily-report".to_owned()
        }

        fn schedule(&self) -> Result<impl IntoSchedule, Error> {
            Ok(Schedules::cron("every day at noon")?)
        }

        async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
            Ok(())
        }
    }

    let message = refused(builder().with_job(BadCron)).await;
    assert!(
        message.starts_with("DistributedJob 'daily-report' could not give its schedule(): "),
        "{message}"
    );
    assert!(message.contains("every day at noon"), "{message}");
}

/// A well-formed job still builds: the checks reject nothing legitimate.
#[tokio::test]
async fn build_succeeds_when_the_schedule_is_present() {
    let registry = builder()
        .with_job(noop("daily-report"))
        .build()
        .await
        .unwrap();
    assert_eq!(registry.job_names(), ["daily-report"]);
}

/// The name is what would say which job is wrong, and it is the broken thing: the type says it.
#[tokio::test]
async fn build_throws_when_a_jobs_name_is_blank() {
    for blank in ["", "   ", "\t"] {
        let message = refused(builder().with_job(noop(blank))).await;
        assert_eq!(
            message,
            "DistributedJob ekbatan::distributed_jobs::registry::tests::Noop returned a blank \
             name(); the name is the row's primary key in scheduled_tasks",
            "{blank:?}"
        );
    }
}

/// The name and the schedule are asked once each, and that name is used everywhere: a name
/// that answered differently each time could otherwise be registered under one value, checked
/// for uniqueness under another and logged as a third.
#[tokio::test]
async fn the_name_is_read_only_once_so_an_unstable_name_cannot_disagree_with_itself() {
    struct Unstable {
        names: Arc<AtomicU32>,
        schedules: Arc<AtomicU32>,
    }

    impl AsyncDistributedJob for Unstable {
        fn name(&self) -> String {
            format!("unstable-{}", self.names.fetch_add(1, Ordering::SeqCst) + 1)
        }

        fn schedule(&self) -> Result<impl IntoSchedule, Error> {
            self.schedules.fetch_add(1, Ordering::SeqCst);
            Ok(FixedDelay::of_millis(100)?)
        }

        async fn execute(&self, _: &ExecutionContext) -> Result<(), Error> {
            Ok(())
        }
    }

    let names = Arc::new(AtomicU32::new(0));
    let schedules = Arc::new(AtomicU32::new(0));
    let registry = builder()
        .with_job(Unstable {
            names: names.clone(),
            schedules: schedules.clone(),
        })
        .build()
        .await
        .unwrap();
    assert_eq!(names.load(Ordering::SeqCst), 1, "name() asked once");
    assert_eq!(schedules.load(Ordering::SeqCst), 1, "schedule() asked once");
    assert_eq!(registry.job_names(), ["unstable-1"]);
}

// Java's `withJob_rejectsNullAtTheCallSite`, `withJobs_rejectsANullElement` and
// `withJobs_stillRejectsANullCollection` have no counterpart: a Rust value cannot be null.

// Java's JobRegistryDialectPinningTest

/// Without the type pinned, db-scheduler asks the database when it is built, and an app whose
/// database is not up yet would fail to start. This is why the registry pins it: the same
/// pool, with nothing pinned, cannot build a scheduler. (Java's reason was another: its
/// fallback writes SQL MySQL and MariaDB cannot parse. This port has no fallback; every type
/// it knows writes `LIMIT`, which db-scheduler's own tests check.)
#[tokio::test]
async fn without_the_pin_building_the_scheduler_needs_the_database() {
    let mut config = DataSourceConfig::from_url(NOWHERE_POSTGRES, 1).unwrap();
    config.pool_timeout = Some(Duration::from_millis(500));
    let pool: Arc<dyn DataSource> = Arc::new(ConnectionProvider::from_config(&config).unwrap());
    let error = Scheduler::create(pool, Vec::new())
        .build()
        .await
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("could not open a database connection"),
        "{error}"
    );
}

#[tokio::test]
async fn the_customization_is_set_before_the_scheduler_is_created() {
    for (url, dialect, shown, java_name) in [
        (
            NOWHERE_POSTGRES,
            Dialect::Postgres,
            "jdbc_customization: Some(PostgreSql { use_generic_lock_and_fetch: false })",
            "PostgreSQL",
        ),
        (
            NOWHERE_MARIADB,
            Dialect::MariaDb,
            "jdbc_customization: Some(MariaDb)",
            "MariaDB",
        ),
        (
            NOWHERE_MYSQL,
            Dialect::MySql,
            "jdbc_customization: Some(MySql8)",
            "MySQL => v8",
        ),
    ] {
        let pool = nowhere_at(url);
        assert_eq!(pool.dialect(), dialect);
        let (seen, _) = handed_over(
            JobRegistry::builder()
                .connection_provider(pool)
                .with_job(noop("no-op")),
        )
        .await;
        assert!(seen.contains(shown), "{url}: {seen}");
        assert_eq!(customization_for(dialect).name(), java_name);
    }
}

/// The manual registry pins it too: it builds with no database anywhere.
#[tokio::test]
async fn the_manual_registry_needs_no_database_to_be_built_either() {
    for url in [NOWHERE_POSTGRES, NOWHERE_MYSQL, NOWHERE_MARIADB] {
        JobRegistry::builder()
            .connection_provider(nowhere_at(url))
            .with_job(noop("no-op"))
            .build_manual(Arc::new(SettableClock::new()))
            .await
            .unwrap();
    }
}

// ekbatan-py's unit test_jobs, and this port's settings

/// ekbatan-py's `test_an_interval_that_would_spin_is_refused`. A `Duration` cannot be
/// negative, so zero is the one value to refuse.
#[tokio::test]
async fn an_interval_that_would_spin_is_refused() {
    let message = refused(builder().with_job(noop("a")).poll_interval(Duration::ZERO)).await;
    assert_eq!(
        message,
        "pollInterval must be positive: zero polls in a tight loop"
    );
    let message = refused(
        builder()
            .with_job(noop("a"))
            .heartbeat_interval(Duration::ZERO),
    )
    .await;
    assert_eq!(
        message,
        "heartbeat_interval must be positive: db-scheduler derives its dead-execution window \
         from it"
    );
}

#[tokio::test]
async fn what_db_scheduler_refuses_comes_back_as_a_scheduler_error() {
    let error = builder()
        .with_job(noop("a"))
        .customize_scheduler(|b| b.missed_heartbeats_limit(3))
        .build()
        .await
        .unwrap_err();
    assert!(
        matches!(&error, Error::Scheduler(e) if e.to_string().contains("Heartbeat-limit must be at least 4")),
        "{error:?}"
    );
}

#[tokio::test]
async fn the_defaults_are_ekbatans() {
    let (seen, _) = handed_over(builder().with_job(noop("a"))).await;
    for expected in [
        "polling_interval: \"PT10S\"",
        // Java's EKBATAN_HEARTBEAT_INTERVAL, not db-scheduler's 5 minutes.
        "heartbeat_interval: \"PT10S\"",
        "missed_heartbeats_limit: 6",
        "shutdown_max_wait: \"PT30M\"",
        "threads: 1",
    ] {
        assert!(seen.contains(expected), "{expected}: {seen}");
    }
}

#[tokio::test]
async fn each_setting_reaches_the_scheduler() {
    let (seen, _) = handed_over(
        builder()
            .with_job(noop("a"))
            .poll_interval(Duration::from_secs(1))
            .heartbeat_interval(Duration::from_secs(2))
            .shutdown_max_wait(Duration::from_secs(3)),
    )
    .await;
    for expected in [
        "polling_interval: \"PT1S\"",
        "heartbeat_interval: \"PT2S\"",
        "shutdown_max_wait: \"PT3S\"",
    ] {
        assert!(seen.contains(expected), "{expected}: {seen}");
    }
}

/// `ekbatan.jobs` sets what it has and leaves the rest as it was.
#[tokio::test]
async fn the_jobs_config_applies_only_what_is_set() {
    let config = JobsConfig {
        heartbeat_interval: Some(Duration::from_secs(3)),
        ..JobsConfig::default()
    };
    let (seen, _) = handed_over(
        builder()
            .with_job(noop("a"))
            .poll_interval(Duration::from_secs(7))
            .jobs_config(&config),
    )
    .await;
    for expected in [
        "polling_interval: \"PT7S\"",
        "heartbeat_interval: \"PT3S\"",
        "shutdown_max_wait: \"PT30M\"",
    ] {
        assert!(seen.contains(expected), "{expected}: {seen}");
    }
    let config = JobsConfig {
        polling_interval: Some(Duration::from_millis(500)),
        heartbeat_interval: None,
        shutdown_max_wait: Some(Duration::ZERO),
        schema: None,
    };
    let (seen, _) = handed_over(builder().with_job(noop("a")).jobs_config(&config)).await;
    for expected in [
        "polling_interval: \"PT0.5S\"",
        "heartbeat_interval: \"PT10S\"",
        "shutdown_max_wait: \"PT0S\"",
    ] {
        assert!(seen.contains(expected), "{expected}: {seen}");
    }
}

/// `jobs.schema`: the scheduler names the table `<schema>.scheduled_tasks` on PostgreSQL, MySQL
/// and MariaDB, and plain `scheduled_tasks` when it is left out.
#[tokio::test]
async fn the_schema_names_the_jobs_table() {
    let (seen, _) = handed_over(builder().with_job(noop("a"))).await;
    assert!(seen.contains("table_name: \"scheduled_tasks\""), "{seen}");
    for url in [NOWHERE_POSTGRES, NOWHERE_MYSQL, NOWHERE_MARIADB] {
        let (seen, _) = handed_over(
            JobRegistry::builder()
                .connection_provider(nowhere_at(url))
                .with_job(noop("a"))
                .schema("orders_jobs"),
        )
        .await;
        assert!(
            seen.contains("table_name: \"orders_jobs.scheduled_tasks\""),
            "{url}: {seen}"
        );
    }
}

/// From `ekbatan.jobs`, and, as for every jobs setting here, what the code sets after it wins.
#[tokio::test]
async fn the_jobs_config_sets_the_schema_and_code_after_it_wins() {
    let config = JobsConfig {
        schema: Some("orders_jobs".to_owned()),
        ..JobsConfig::default()
    };
    let (seen, _) = handed_over(builder().with_job(noop("a")).jobs_config(&config)).await;
    assert!(seen.contains("\"orders_jobs.scheduled_tasks\""), "{seen}");
    let (seen, _) = handed_over(
        builder()
            .with_job(noop("a"))
            .jobs_config(&config)
            .schema("billing_jobs"),
    )
    .await;
    assert!(seen.contains("\"billing_jobs.scheduled_tasks\""), "{seen}");
    // a config that leaves it out leaves the code's schema alone
    let (seen, _) = handed_over(
        builder()
            .with_job(noop("a"))
            .schema("billing_jobs")
            .jobs_config(&JobsConfig::default()),
    )
    .await;
    assert!(seen.contains("\"billing_jobs.scheduled_tasks\""), "{seen}");
}

/// On SQLite the table is in the app's file: the setting changes nothing.
#[tokio::test]
async fn the_schema_has_no_effect_on_sqlite() {
    let file = std::env::temp_dir().join(format!("jobs-schema-{}.db", std::process::id()));
    let provider = ConnectionProvider::from_config(
        &DataSourceConfig::from_url(&format!("sqlite://{}", file.display()), 1).unwrap(),
    )
    .unwrap();
    let (seen, _) = handed_over(
        JobRegistry::builder()
            .connection_provider(provider)
            .with_job(noop("a"))
            .schema("orders_jobs"),
    )
    .await;
    assert!(seen.contains("table_name: \"scheduled_tasks\""), "{seen}");
    let _ = std::fs::remove_file(file);
}

/// The name rule, checked when the registry is built, whether the schema came from the code or
/// from a `JobsConfig` made by hand: the same message as the event tables' `eventlog_schema`.
#[tokio::test]
async fn a_schema_outside_the_rule_is_refused_when_built() {
    for bad in [
        "Orders",
        "orders-jobs",
        "1x",
        "",
        "orders.jobs",
        &"a".repeat(64),
    ] {
        let expected = format!(
            "schema must be 1 to 63 lowercase letters, digits or underscores, not starting with \
             a digit; got '{bad}'"
        );
        assert_eq!(
            refused(builder().with_job(noop("a")).schema(bad)).await,
            expected
        );
        let config = JobsConfig {
            schema: Some(bad.to_owned()),
            ..JobsConfig::default()
        };
        assert_eq!(
            refused(builder().with_job(noop("a")).jobs_config(&config)).await,
            expected
        );
    }
    let manual = builder()
        .with_job(noop("a"))
        .schema("Orders")
        .build_manual(Arc::new(SettableClock::new()))
        .await;
    assert!(
        matches!(&manual, Err(Error::Config(m)) if m.ends_with("got 'Orders'")),
        "{:?}",
        manual.err()
    );
}

/// ekbatan-py's `test_the_default_is_one_worker_per_registered_job`: a recurring job is one
/// row, so it has at most one run at a time, and one thread per job is enough.
#[tokio::test]
async fn the_default_is_one_thread_per_registered_job() {
    let registry = builder()
        .with_jobs([noop("a"), noop("b"), noop("c")])
        .build()
        .await
        .unwrap();
    assert_eq!(
        format!("{:?}", registry.scheduler()),
        "Scheduler(threads=3, started=false, paused=false, shutting_down=false)"
    );
}

/// ekbatan-py's `test_the_manual_builder_sizes_the_same_way`.
#[tokio::test]
async fn the_manual_builder_sizes_the_same_way() {
    let registry = builder()
        .with_jobs([noop("a"), noop("b"), noop("c")])
        .build_manual(Arc::new(SettableClock::new()))
        .await
        .unwrap();
    assert_eq!(
        format!("{:?}", **registry.scheduler()),
        "Scheduler(threads=3, started=false, paused=false, shutting_down=false)"
    );
}

/// Java's `customizeScheduler_runsLastAndCanOverrideEkbatanDefaults`, read off the built
/// scheduler (ekbatan-py's way) as well as by running it (the database tests): the customizer
/// sees what the registry set, and what it sets wins. ekbatan-py's `workers(n)` is this.
#[tokio::test]
async fn the_customizer_runs_last_and_its_override_wins() {
    let calls = Arc::new(AtomicU32::new(0));
    let seen = Arc::new(Mutex::new(String::new()));
    let (counted, sink) = (calls.clone(), seen.clone());
    let registry = builder()
        .with_job(noop("a"))
        .customize_scheduler(move |builder| {
            counted.fetch_add(1, Ordering::SeqCst);
            *sink.lock().unwrap() = format!("{builder:?}");
            builder.threads(12)
        })
        .build()
        .await
        .unwrap();
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert!(seen.lock().unwrap().contains("threads: 1"), "{seen:?}");
    assert!(
        format!("{:?}", registry.scheduler()).starts_with("Scheduler(threads=12,"),
        "{:?}",
        registry.scheduler()
    );
}

/// A disabled job is built and named like any other; it is only left out of the check that
/// every job got its row, since db-scheduler deliberately writes none for it.
#[tokio::test]
async fn a_disabled_job_is_not_expected_to_have_a_row() {
    let registry = builder()
        .with_job(Dormant("dormant"))
        .with_job(noop("live"))
        .build()
        .await
        .unwrap();
    assert_eq!(registry.job_names(), ["dormant", "live"]);
    assert_eq!(registry.names_requiring_registration, ["live"]);
    let manual = builder()
        .with_job(Dormant("dormant"))
        .build_manual(Arc::new(SettableClock::new()))
        .await
        .unwrap();
    assert_eq!(manual.job_names(), ["dormant"]);
    assert!(manual.names_requiring_registration.is_empty());
}

#[tokio::test]
async fn the_registries_say_what_they_hold() {
    let registry = builder()
        .with_jobs([noop("a"), noop("b")])
        .build()
        .await
        .unwrap();
    assert_eq!(
        format!("{registry:?}"),
        "JobRegistry { jobs: [\"a\", \"b\"], .. }"
    );
    let manual = builder()
        .with_job(noop("a"))
        .build_manual(Arc::new(SettableClock::new()))
        .await
        .unwrap();
    assert!(
        format!("{manual:?}").starts_with("ManualJobRegistry { jobs: [\"a\"], scheduler: "),
        "{manual:?}"
    );
}

/// The scheduler warns when the pool cannot outnumber the jobs that may run at once, so it has
/// to know the pool's size.
#[test]
fn the_pool_tells_the_scheduler_its_size() {
    let mut config = DataSourceConfig::from_url(NOWHERE_POSTGRES, 7).unwrap();
    config.minimum_idle = Some(0);
    let pool = ConnectionProvider::from_config(&config).unwrap();
    assert_eq!(pool.max_size(), 7);
    assert_eq!(DataSource::max_connections(&pool), Some(7));
}

#[test]
fn a_scheduler_error_shows_and_chains_its_cause() {
    use std::error::Error as _;

    let error = Error::from(db_scheduler::Error::illegal_argument(
        "Heartbeat-limit must be at least 4",
    ));
    assert!(matches!(error, Error::Scheduler(_)));
    assert!(
        error
            .to_string()
            .contains("Heartbeat-limit must be at least 4"),
        "{error}"
    );
    let cause = error.source().expect("the scheduler's error as the cause");
    assert!(
        cause
            .to_string()
            .contains("Heartbeat-limit must be at least 4")
    );
}

#[test]
fn a_panic_is_described_by_its_message() {
    let text: Box<dyn std::any::Any + Send> = Box::new("as text");
    let owned: Box<dyn std::any::Any + Send> = Box::new(String::from("as a string"));
    let other: Box<dyn std::any::Any + Send> = Box::new(42);
    assert_eq!(panic_message(&*text), "as text");
    assert_eq!(panic_message(&*owned), "as a string");
    assert_eq!(panic_message(&*other), "a panic with no message");
}
