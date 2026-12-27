//! The jobs table, db-scheduler's `scheduled_tasks`, when two services share one database
//! (`jobs.schema`, docs/JOBS-SCHEMA-LEDGER.md), on real databases.
//!
//! Left out, both services use the one `scheduled_tasks` in the database's default place
//! (`public` on PostgreSQL, the database the connection names on MySQL and MariaDB):
//!
//! - Ekbatan's two event jobs have the same names in every service, so the two services share one
//!   row each. A service's event job holds its row for as long as the service runs, so the service
//!   that started second never runs its own: its events are never handled.
//! - Each service's scheduler meets the other's rows as tasks it doesn't know, and db-scheduler
//!   deletes those once it has seen them unknown for `delete_unresolved_after` (14 days by
//!   default, one second here). The other service's job then never runs again.
//!
//! Set, each service's rows are in a schema of its own and neither happens. The same scenarios as
//! Java's `BaseJobsSchemaIntegrationTest` and Python's `test_jobs_schema.py`; when
//! `JOBS_SCHEMA_TWINS_OUT` names a folder, each database's PROBE lines (the ledger's "Twin keys")
//! are written there as `rust.<db>.txt`.

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use ekbatan::action::ActionRegistry;
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncDistributedJob, AsyncEventHandler,
};
use ekbatan::distributed_jobs::{
    ExecutionContext, FixedDelay, IntoSchedule, JobRegistry, JobRegistryBuilder, JobsConfig,
};
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    ConnectionProvider, DataSourceConfig, Dialect, EkbatanConfig, Error, ShardingConfig,
    SystemClock,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::WalletCreatedEvent;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, Server, start_one};

const ORDERS_EVENTLOG: &str = "orders_eventlog";
const BILLING_EVENTLOG: &str = "billing_eventlog";
const ORDERS_JOBS: &str = "orders_jobs";
const BILLING_JOBS: &str = "billing_jobs";
const PAYMENTS_JOBS: &str = "payments_jobs";
/// A database with no `scheduled_tasks` in its default place: the table is only under
/// `payments_jobs`.
const PAYMENTS_APP: &str = "payments_app";

const EVENT_JOBS: &str = "ekbatan-event-fanout,ekbatan-event-handling";
const ORDERS_REPORT: &str = "orders-report";
const BILLING_REPORT: &str = "billing-report";

/// Long enough for one scheduler to see the other's rows, wait its one second and delete them.
const CLEANUP_WAIT: Duration = Duration::from_secs(30);

const RULE: &str = "1 to 63 lowercase letters, digits or underscores, not starting with a digit";

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    probe_lines("pg", run(Dialect::Postgres).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    probe_lines("mysql", run(Dialect::MySql).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    probe_lines("mariadb", run(Dialect::MariaDb).await);
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    probe_lines("sqlite", run_on_sqlite().await);
}

/// The PROBE lines of one database, in the ledger's order.
struct Probes {
    db: &'static str,
    lines: Vec<String>,
}

impl Probes {
    fn probe(&mut self, key: &str, value: impl std::fmt::Display) {
        let line = format!("PROBE {}.{key}: {value}", self.db);
        println!("{line}");
        self.lines.push(line);
    }
}

fn yes_no(value: bool) -> &'static str {
    if value { "yes" } else { "no" }
}

/// The services, their tables and the pools, on one database server.
struct Fixture {
    server: Server,
    /// The database both services share.
    database: &'static str,
    orders: AsyncDatabaseRegistry,
    billing: AsyncDatabaseRegistry,
    /// The shared database's unqualified `scheduled_tasks`, as a name a connection outside
    /// Ekbatan can read.
    default_jobs_table: String,
}

impl Fixture {
    async fn new(dialect: Dialect) -> Fixture {
        let server = start_one(dialect).await;
        let database = server.first_database;
        migrate(&server, database, &migrations(dialect)).await;
        let default_jobs_table = match dialect {
            Dialect::Postgres => "public.scheduled_tasks".to_owned(),
            Dialect::Sqlite => "scheduled_tasks".to_owned(),
            Dialect::MySql | Dialect::MariaDb => format!("{database}.scheduled_tasks"),
        };
        if dialect != Dialect::Sqlite {
            // billing's event tables beside orders', from the same files
            run_all(
                &server,
                database,
                &event_tables_in(dialect, BILLING_EVENTLOG),
            )
            .await;
            for schema in [ORDERS_JOBS, BILLING_JOBS] {
                run_all(&server, database, &jobs_table_in(dialect, schema)).await;
            }
            server
                .run_sql(database, &format!("CREATE DATABASE {PAYMENTS_APP}"))
                .await;
            run_all(
                &server,
                PAYMENTS_APP,
                &jobs_table_in(dialect, PAYMENTS_JOBS),
            )
            .await;
        }
        let orders = service_registry(&server, database, ORDERS_EVENTLOG);
        let billing = service_registry(&server, database, BILLING_EVENTLOG);
        Fixture {
            server,
            database,
            orders,
            billing,
            default_jobs_table,
        }
    }

    fn pool(&self) -> ConnectionProvider {
        ConnectionProvider::from_config(&self.server.config(self.database)).unwrap()
    }

    /// Java's `@BeforeEach`: every jobs table, both event logs and the wallets emptied.
    async fn empty_the_tables(&self) {
        let mut tables = vec![
            self.default_jobs_table.clone(),
            jobs_table(ORDERS_JOBS),
            jobs_table(BILLING_JOBS),
        ];
        for schema in [ORDERS_EVENTLOG, BILLING_EVENTLOG] {
            tables.push(format!("{schema}.event_notifications"));
            tables.push(format!("{schema}.events"));
        }
        tables.push("wallets".to_owned());
        for table in tables {
            self.server
                .run_sql(self.database, &format!("DELETE FROM {table}"))
                .await;
        }
    }

    /// The distinct task names in `table`, sorted and comma-separated; `-` for none.
    async fn task_names(&self, table: &str) -> String {
        let names = self
            .server
            .texts(
                self.database,
                &format!("SELECT DISTINCT task_name FROM {table} ORDER BY task_name"),
            )
            .await;
        if names.is_empty() {
            "-".to_owned()
        } else {
            names.join(",")
        }
    }

    async fn count(&self, sql: &str) -> i64 {
        self.server.numbers(self.database, sql).await[0]
    }

    async fn picked_count(&self, table: &str) -> i64 {
        self.count(&format!("SELECT COUNT(*) FROM {table} WHERE picked = TRUE"))
            .await
    }
}

fn jobs_table(schema: &str) -> String {
    format!("{schema}.scheduled_tasks")
}

fn dialect_folder(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "postgres",
        Dialect::MySql => "mysql",
        Dialect::MariaDb => "mariadb",
        Dialect::Sqlite => "sqlite",
    }
}

fn migration_file(dialect: Dialect, name: &str) -> String {
    std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("migrations")
            .join(dialect_folder(dialect))
            .join(name),
    )
    .unwrap()
}

/// The example's event-table files with the tables under `schema`.
fn renamed_event_tables(text: &str, schema: &str) -> String {
    text.replace("eventlog.", &format!("{schema}.")).replace(
        "IF NOT EXISTS eventlog;",
        &format!("IF NOT EXISTS {schema};"),
    )
}

/// The example's migrations for `dialect`, in a folder of the test's own, with the event tables
/// under `orders_eventlog`. SQLite's are kept as they are: its event tables are in the file.
fn migrations(dialect: Dialect) -> PathBuf {
    static FOLDERS: AtomicU64 = AtomicU64::new(0);
    let source = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("migrations")
        .join(dialect_folder(dialect));
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "jobs-schema-{dialect:?}-{}-{}",
        std::process::id(),
        FOLDERS.fetch_add(1, Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    for entry in std::fs::read_dir(&source).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_str().unwrap().to_owned();
        let mut text = std::fs::read_to_string(&path).unwrap();
        let event_tables = name.starts_with("V0000__") || name.starts_with("V0001__");
        if dialect != Dialect::Sqlite && event_tables {
            text = renamed_event_tables(&text, ORDERS_EVENTLOG);
        }
        std::fs::write(folder.join(&name), text).unwrap();
    }
    folder
}

async fn migrate(server: &Server, database: &str, folder: &Path) {
    Migrator::builder()
        .with_targets([Migrator::target(GLOBAL, server.config(database))])
        .locations([folder.to_str().unwrap().to_owned()])
        .migrate()
        .await
        .expect("migrations apply");
}

/// The event tables under `schema`, from the example's own files.
fn event_tables_in(dialect: Dialect, schema: &str) -> Vec<String> {
    let mut statements = Vec::new();
    if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
        statements.extend(statements_of(&renamed_event_tables(
            &migration_file(dialect, "V0000__create_eventlog_database.sql"),
            schema,
        )));
    }
    statements.extend(statements_of(&renamed_event_tables(
        &migration_file(dialect, "V0001__eventlog.sql"),
        schema,
    )));
    statements
}

/// An app's own migration for a jobs table under `schema`: the schema (a database on MySQL and
/// MariaDB), then the example's `scheduled_tasks` file with the table named in it.
fn jobs_table_in(dialect: Dialect, schema: &str) -> Vec<String> {
    let text = migration_file(dialect, "V0002__scheduled_tasks.sql").replace(
        " scheduled_tasks (",
        &format!(" {schema}.scheduled_tasks ("),
    );
    let mut statements = vec![match dialect {
        Dialect::Postgres => format!("CREATE SCHEMA IF NOT EXISTS {schema}"),
        _ => format!("CREATE DATABASE IF NOT EXISTS {schema}"),
    }];
    statements.extend(statements_of(&text));
    statements
}

/// The statements of a script: split at `;`, `--` comment lines left out.
fn statements_of(script: &str) -> Vec<String> {
    let without_comments: String = script
        .lines()
        .filter(|line| !line.trim_start().starts_with("--"))
        .collect::<Vec<_>>()
        .join("\n");
    without_comments
        .split(';')
        .map(str::trim)
        .filter(|statement| !statement.is_empty())
        .map(str::to_owned)
        .collect()
}

async fn run_all(server: &Server, database: &str, statements: &[String]) {
    for statement in statements {
        server.run_sql(database, statement).await;
    }
}

/// A service's database registry: its event tables under `eventlog_schema`.
fn service_registry(
    server: &Server,
    database: &str,
    eventlog_schema: &str,
) -> AsyncDatabaseRegistry {
    let layout = ShardingConfig {
        eventlog_schema: eventlog_schema.to_owned(),
        ..ShardingConfig::single(server.config(database))
    };
    AsyncDatabaseRegistry::from_sharding_config(&layout).unwrap()
}

/// A service's action: its event goes to the service's own event tables.
async fn create_wallet(service: &AsyncDatabaseRegistry) {
    AsyncActionExecutor::builder()
        .namespace("test.jobs_schema")
        .database_registry(service.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(Arc::new(WalletRepository::new(service.clone())))
                .build(),
        )
        .build()
        .unwrap()
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await
        .unwrap();
}

/// Counts the `WalletCreatedEvent`s it is given.
#[derive(Clone)]
struct Created {
    seen: Arc<AtomicUsize>,
}

impl Created {
    fn new() -> Created {
        Created {
            seen: Arc::new(AtomicUsize::new(0)),
        }
    }

    fn calls(&self) -> usize {
        self.seen.load(Ordering::SeqCst)
    }
}

impl AsyncEventHandler for Created {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "created-counter".to_owned()
    }

    async fn handle(&self, _envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.seen.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// A service's two event jobs, on `pool`.
fn event_jobs(
    pool: ConnectionProvider,
    service: &AsyncDatabaseRegistry,
    handler: &Created,
) -> JobRegistryBuilder {
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(handler.clone())
            .build()
            .unwrap()
    };
    JobRegistry::builder()
        .connection_provider(pool)
        .with_job(
            EventFanoutJob::new(service.clone(), handlers()).poll_delay(Duration::from_millis(200)),
        )
        .with_job(
            EventHandlingJob::new(service.clone(), handlers())
                .poll_delay(Duration::from_millis(200)),
        )
        .poll_interval(Duration::from_millis(200))
        .shutdown_max_wait(Duration::from_secs(2))
}

/// A job that only counts its runs, every 200 ms.
struct CountingJob {
    name: &'static str,
    runs: Arc<AtomicUsize>,
}

impl AsyncDistributedJob for CountingJob {
    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(FixedDelay::of(Duration::from_millis(200))?)
    }

    async fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// One job of a service's own, on `pool`. `quick_cleanup`: db-scheduler's unknown-task cleanup
/// shortened from 14 days to one second, with a one-second heartbeat so it looks every two
/// seconds.
fn report_job(
    pool: ConnectionProvider,
    name: &'static str,
    runs: &Arc<AtomicUsize>,
    quick_cleanup: bool,
) -> JobRegistryBuilder {
    let builder = JobRegistry::builder()
        .connection_provider(pool)
        .with_job(CountingJob {
            name,
            runs: runs.clone(),
        })
        .poll_interval(Duration::from_millis(200))
        .shutdown_max_wait(Duration::from_secs(2));
    if quick_cleanup {
        builder
            .heartbeat_interval(Duration::from_secs(1))
            .customize_scheduler(|scheduler| {
                scheduler.delete_unresolved_after(Duration::from_secs(1))
            })
    } else {
        builder
    }
}

/// The orders service's `ekbatan.jobs` section, read from a config file as an app reads it: its
/// jobs table under `orders_jobs`.
fn orders_jobs_config() -> JobsConfig {
    static FILES: AtomicU64 = AtomicU64::new(0);
    let path = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!(
        "jobs-schema-orders-{}-{}.toml",
        std::process::id(),
        FILES.fetch_add(1, Ordering::Relaxed)
    ));
    std::fs::write(
        &path,
        format!(
            "[ekbatan]\nnamespace = \"test.jobs_schema\"\n\n[ekbatan.jobs]\n\
             schema = \"{ORDERS_JOBS}\"\n"
        ),
    )
    .unwrap();
    let config = EkbatanConfig::load(&path).expect("the config file reads");
    let _ = std::fs::remove_file(&path);
    JobsConfig::from_value(config.jobs.as_ref().expect("a jobs section")).unwrap()
}

async fn started(builder: JobRegistryBuilder) -> JobRegistry {
    let registry = builder.build().await.unwrap();
    registry.start().await.unwrap();
    registry
}

async fn wait_until(limit: Duration, mut done: impl AsyncFnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + limit;
    loop {
        if done().await {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Every scenario on one database; returns the PROBE lines.
async fn run(dialect: Dialect) -> Vec<String> {
    let fx = Fixture::new(dialect).await;
    let mut probes = Probes {
        db: match dialect {
            Dialect::Postgres => "pg",
            Dialect::MySql => "mysql",
            Dialect::MariaDb => "mariadb",
            Dialect::Sqlite => unreachable!("SQLite has its own run"),
        },
        lines: Vec::new(),
    };
    without_the_setting_the_second_services_event_jobs_never_run(&fx, &mut probes).await;
    with_the_setting_each_service_runs_its_own_event_jobs(&fx, &mut probes).await;
    without_the_setting_one_service_deletes_the_other_services_job(&fx, &mut probes).await;
    with_the_setting_no_service_deletes_the_other_services_job(&fx, &mut probes).await;
    a_table_only_under_a_named_schema_needs_the_setting(&fx, &mut probes).await;
    a_name_that_breaks_the_rule_is_refused(&fx, &mut probes).await;
    if dialect != Dialect::Postgres {
        a_login_with_the_docs_grant_runs_the_jobs(&fx).await;
    }
    // last: it moves the shared database's own table away
    moving_an_existing_table_keeps_its_rows(&fx, dialect).await;
    probes.lines
}

/// Step 0, the problem: the second service's event jobs never run, so its events wait forever.
async fn without_the_setting_the_second_services_event_jobs_never_run(
    fx: &Fixture,
    probes: &mut Probes,
) {
    fx.empty_the_tables().await;
    // orders starts first and its event jobs take the shared rows
    let orders_handler = Created::new();
    let billing_handler = Created::new();
    let orders = started(event_jobs(fx.pool(), &fx.orders, &orders_handler)).await;
    assert!(
        wait_until(Duration::from_secs(10), async || {
            fx.picked_count(&fx.default_jobs_table).await == 2
        })
        .await
    );
    // billing starts on the same table, and each writes an event
    let billing = started(event_jobs(fx.pool(), &fx.billing, &billing_handler)).await;
    let shared = fx.task_names(&fx.default_jobs_table).await;
    create_wallet(&fx.orders).await;
    create_wallet(&fx.billing).await;
    // one row per event job for both services, and only orders' event is handled
    assert!(
        wait_until(Duration::from_secs(10), async || orders_handler.calls()
            == 1)
        .await
    );
    tokio::time::sleep(Duration::from_secs(3)).await;
    probes.probe("without.rows_in_default", &shared);
    probes.probe(
        "without.orders_event_handled",
        yes_no(orders_handler.calls() == 1),
    );
    probes.probe(
        "without.billing_event_handled",
        yes_no(billing_handler.calls() > 0),
    );
    let undelivered = fx
        .count(&format!(
            "SELECT COUNT(*) FROM {BILLING_EVENTLOG}.events WHERE delivered = FALSE"
        ))
        .await;
    orders.stop().await;
    billing.stop().await;
    assert_eq!(shared, EVENT_JOBS);
    assert_eq!(billing_handler.calls(), 0);
    assert_eq!(undelivered, 1);
}

/// Set, each service runs its own event jobs: orders reads `orders_jobs` from its config file,
/// billing sets `billing_jobs` in code.
async fn with_the_setting_each_service_runs_its_own_event_jobs(fx: &Fixture, probes: &mut Probes) {
    fx.empty_the_tables().await;
    let orders_handler = Created::new();
    let billing_handler = Created::new();
    let config = orders_jobs_config();
    assert_eq!(config.schema.as_deref(), Some(ORDERS_JOBS));
    let orders =
        started(event_jobs(fx.pool(), &fx.orders, &orders_handler).jobs_config(&config)).await;
    assert!(
        wait_until(Duration::from_secs(10), async || {
            fx.picked_count(&jobs_table(ORDERS_JOBS)).await == 2
        })
        .await
    );
    let billing =
        started(event_jobs(fx.pool(), &fx.billing, &billing_handler).schema(BILLING_JOBS)).await;
    create_wallet(&fx.orders).await;
    create_wallet(&fx.billing).await;
    // each service's event jobs are in its own schema, and both events are handled
    let both = wait_until(Duration::from_secs(10), async || {
        orders_handler.calls() == 1 && billing_handler.calls() == 1
    })
    .await;
    let in_default = fx.task_names(&fx.default_jobs_table).await;
    let in_orders = fx.task_names(&jobs_table(ORDERS_JOBS)).await;
    let in_billing = fx.task_names(&jobs_table(BILLING_JOBS)).await;
    probes.probe("with.rows_in_default", &in_default);
    probes.probe("with.rows_in_orders_jobs", &in_orders);
    probes.probe("with.rows_in_billing_jobs", &in_billing);
    probes.probe(
        "with.orders_event_handled",
        yes_no(orders_handler.calls() == 1),
    );
    probes.probe(
        "with.billing_event_handled",
        yes_no(billing_handler.calls() == 1),
    );
    orders.stop().await;
    billing.stop().await;
    assert!(both);
    assert_eq!(in_default, "-");
    assert_eq!(in_orders, EVENT_JOBS);
    assert_eq!(in_billing, EVENT_JOBS);
}

/// Step 0, the problem: billing's scheduler deletes the orders job it doesn't know, and that job
/// never runs again.
async fn without_the_setting_one_service_deletes_the_other_services_job(
    fx: &Fixture,
    probes: &mut Probes,
) {
    fx.empty_the_tables().await;
    let orders_runs = Arc::new(AtomicUsize::new(0));
    let orders = started(report_job(fx.pool(), ORDERS_REPORT, &orders_runs, false)).await;
    let billing = started(report_job(
        fx.pool(),
        BILLING_REPORT,
        &Arc::new(AtomicUsize::new(0)),
        true,
    ))
    .await;
    assert!(
        wait_until(Duration::from_secs(10), async || {
            orders_runs.load(Ordering::SeqCst) > 0
        })
        .await
    );
    // billing has seen orders-report unknown for longer than its limit
    let gone = wait_until(CLEANUP_WAIT, async || {
        fx.task_names(&fx.default_jobs_table).await == BILLING_REPORT
    })
    .await;
    // orders-report's row is gone and it stops running
    let runs_at_deletion = orders_runs.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(3)).await;
    let deleted = gone && orders_runs.load(Ordering::SeqCst) <= runs_at_deletion + 1;
    probes.probe("without.orders_report_deleted_by_billing", yes_no(deleted));
    orders.stop().await;
    billing.stop().await;
    assert!(deleted);
}

async fn with_the_setting_no_service_deletes_the_other_services_job(
    fx: &Fixture,
    probes: &mut Probes,
) {
    fx.empty_the_tables().await;
    let orders_runs = Arc::new(AtomicUsize::new(0));
    let orders =
        started(report_job(fx.pool(), ORDERS_REPORT, &orders_runs, false).schema(ORDERS_JOBS))
            .await;
    let billing = started(
        report_job(
            fx.pool(),
            BILLING_REPORT,
            &Arc::new(AtomicUsize::new(0)),
            true,
        )
        .schema(BILLING_JOBS),
    )
    .await;
    // longer than billing took to delete it without the setting
    tokio::time::sleep(Duration::from_secs(8)).await;
    let runs_before = orders_runs.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_secs(2)).await;
    // orders-report's row is still there and it keeps running
    let kept = fx.task_names(&jobs_table(ORDERS_JOBS)).await == ORDERS_REPORT
        && orders_runs.load(Ordering::SeqCst) > runs_before;
    probes.probe("with.orders_report_kept", yes_no(kept));
    let in_billing = fx.task_names(&jobs_table(BILLING_JOBS)).await;
    let in_default = fx.task_names(&fx.default_jobs_table).await;
    orders.stop().await;
    billing.stop().await;
    assert!(kept);
    assert_eq!(in_billing, BILLING_REPORT);
    assert_eq!(in_default, "-");
}

/// The table only under a schema the connection doesn't look in by default, as an app's own
/// migration leaves it when it creates the table in the app's schema.
async fn a_table_only_under_a_named_schema_needs_the_setting(fx: &Fixture, probes: &mut Probes) {
    let payments_pool =
        || ConnectionProvider::from_config(&fx.server.config(PAYMENTS_APP)).unwrap();
    // left out
    let without = report_job(
        payments_pool(),
        "payments-report",
        &Arc::new(AtomicUsize::new(0)),
        false,
    )
    .build()
    .await
    .unwrap();
    let without_result = without.start().await;
    without.stop().await;
    // set
    let with_runs = Arc::new(AtomicUsize::new(0));
    let with = started(
        report_job(payments_pool(), "payments-report", &with_runs, false).schema(PAYMENTS_JOBS),
    )
    .await;
    let ran = wait_until(Duration::from_secs(10), async || {
        with_runs.load(Ordering::SeqCst) > 0
    })
    .await;
    with.stop().await;
    probes.probe(
        "only_named.start_without_setting",
        if without_result.is_ok() {
            "ok"
        } else {
            "fails"
        },
    );
    probes.probe(
        "only_named.start_with_setting",
        if ran { "ok" } else { "fails" },
    );
    assert!(
        matches!(&without_result, Err(Error::Unexpected(m))
            if m.contains("were registered in scheduled_tasks.")),
        "{without_result:?}"
    );
    assert!(ran);
    // the start-failure message names the table it looked in
    let missing = report_job(
        payments_pool(),
        "payments-report",
        &Arc::new(AtomicUsize::new(0)),
        false,
    )
    .schema("nowhere_jobs")
    .build()
    .await
    .unwrap();
    let missing_result = missing.start().await;
    missing.stop().await;
    assert!(
        matches!(&missing_result, Err(Error::Unexpected(m))
            if m.contains("were registered in nowhere_jobs.scheduled_tasks.")),
        "{missing_result:?}"
    );
}

async fn a_name_that_breaks_the_rule_is_refused(fx: &Fixture, probes: &mut Probes) {
    let refused = report_job(fx.pool(), "x", &Arc::new(AtomicUsize::new(0)), false)
        .schema("Orders")
        .build()
        .await;
    let message = match refused {
        Err(Error::Config(message)) => message,
        other => panic!("'Orders' is refused: {:?}", other.err()),
    };
    assert_eq!(message, format!("schema must be {RULE}; got 'Orders'"));
    probes.probe("rule.message", &message);
}

/// MySQL and MariaDB: the docs' grant is what the jobs pool's login needs. A login with its own
/// database only can't start the jobs in `orders_jobs`; given `orders_jobs.*` as the docs say, it
/// can.
async fn a_login_with_the_docs_grant_runs_the_jobs(fx: &Fixture) {
    let db = fx.database;
    for statement in [
        "CREATE USER 'orders'@'%' IDENTIFIED BY 'orders-pw'".to_owned(),
        format!("GRANT ALL PRIVILEGES ON {db}.* TO 'orders'@'%'"),
    ] {
        fx.server.run_sql(db, &statement).await;
    }
    let orders_login = || {
        ConnectionProvider::from_config(&DataSourceConfig {
            username: Some("orders".to_owned()),
            password: Some("orders-pw".to_owned()),
            ..fx.server.config(db)
        })
        .unwrap()
    };
    let start = async || {
        fx.empty_the_tables().await;
        let runs = Arc::new(AtomicUsize::new(0));
        let jobs = report_job(orders_login(), ORDERS_REPORT, &runs, false)
            .schema(ORDERS_JOBS)
            .build()
            .await
            .unwrap();
        let started = jobs.start().await;
        let ran = started.is_ok()
            && wait_until(Duration::from_secs(10), async || {
                runs.load(Ordering::SeqCst) > 0
            })
            .await;
        jobs.stop().await;
        ran
    };
    let without_grant = start().await;
    fx.server
        .run_sql(
            db,
            &format!("GRANT ALL PRIVILEGES ON {ORDERS_JOBS}.* TO 'orders'@'%'"),
        )
        .await;
    let with_grant = start().await;
    println!("login without the grant runs: {without_grant}; with it: {with_grant}");
    assert!(!without_grant);
    assert!(with_grant);
}

/// The docs' "Moving an existing table": a service that used the plain table moves it into a
/// schema with the docs' SQL, starts with the setting, and its job's row is the same row (its
/// version goes on from where it was), and the job runs on.
async fn moving_an_existing_table_keeps_its_rows(fx: &Fixture, dialect: Dialect) {
    fx.empty_the_tables().await;
    let runs = Arc::new(AtomicUsize::new(0));
    let before = started(report_job(fx.pool(), ORDERS_REPORT, &runs, false)).await;
    assert!(
        wait_until(Duration::from_secs(10), async || {
            runs.load(Ordering::SeqCst) > 2
        })
        .await
    );
    before.stop().await;
    let version = |table: String| async move {
        fx.count(&format!(
            "SELECT version FROM {table} WHERE task_name = '{ORDERS_REPORT}'"
        ))
        .await
    };
    let version_before = version(fx.default_jobs_table.clone()).await;
    let moved = "moved_jobs";
    let statements = match dialect {
        Dialect::Postgres => [
            format!("CREATE SCHEMA IF NOT EXISTS {moved}"),
            format!("ALTER TABLE scheduled_tasks SET SCHEMA {moved}"),
        ],
        _ => [
            format!("CREATE DATABASE IF NOT EXISTS {moved}"),
            format!("RENAME TABLE scheduled_tasks TO {moved}.scheduled_tasks"),
        ],
    };
    run_all(&fx.server, fx.database, &statements).await;
    let runs_at_move = runs.load(Ordering::SeqCst);
    let after = started(report_job(fx.pool(), ORDERS_REPORT, &runs, false).schema(moved)).await;
    let ran_on = wait_until(Duration::from_secs(10), async || {
        runs.load(Ordering::SeqCst) > runs_at_move + 1
    })
    .await;
    after.stop().await;
    let version_after = version(jobs_table(moved)).await;
    println!("[{dialect:?}] moved: version {version_before} -> {version_after}, ran on: {ran_on}");
    assert!(ran_on);
    assert!(
        version_after > version_before,
        "{version_before} -> {version_after}"
    );
    assert_eq!(fx.task_names(&jobs_table(moved)).await, ORDERS_REPORT);
}

/// SQLite: the setting has no effect. Orders runs its event jobs with `orders_jobs` read from its
/// config file; its rows are in the app's file's plain `scheduled_tasks`, and its event is
/// handled.
async fn run_on_sqlite() -> Vec<String> {
    let fx = Fixture::new(Dialect::Sqlite).await;
    let mut probes = Probes {
        db: "sqlite",
        lines: Vec::new(),
    };
    let handler = Created::new();
    let jobs =
        started(event_jobs(fx.pool(), &fx.orders, &handler).jobs_config(&orders_jobs_config()))
            .await;
    let rows = fx.task_names(&fx.default_jobs_table).await;
    create_wallet(&fx.orders).await;
    let handled = wait_until(Duration::from_secs(10), async || handler.calls() == 1).await;
    jobs.stop().await;
    probes.probe("with.rows_in_default", &rows);
    probes.probe("with.orders_event_handled", yes_no(handled));
    assert_eq!(rows, EVENT_JOBS);
    assert!(handled);
    probes.lines
}

/// The setting from real TOML and YAML files, in each spelling a key can have, and the rule's
/// message for a config value and for code, without a database.
#[tokio::test]
async fn the_setting_from_config_files_and_the_rule_without_a_database() {
    for (name, text) in [
        (
            "jobs-schema.toml",
            "[ekbatan]\nnamespace = \"x\"\n[ekbatan.jobs]\nschema = \"orders_jobs\"\n\
             polling_interval = \"PT1S\"\n",
        ),
        (
            "jobs-schema.yaml",
            "ekbatan:\n  namespace: x\n  jobs:\n    schema: orders_jobs\n    \
             polling-interval: PT1S\n",
        ),
        (
            "jobs-schema-camel.yaml",
            "ekbatan:\n  namespace: x\n  jobs:\n    schema: orders_jobs\n    \
             pollingInterval: PT1S\n",
        ),
    ] {
        let path =
            Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{}-{name}", std::process::id()));
        std::fs::write(&path, text).unwrap();
        let config = EkbatanConfig::load(&path).unwrap();
        let _ = std::fs::remove_file(&path);
        let jobs = JobsConfig::from_value(config.jobs.as_ref().unwrap()).unwrap();
        assert_eq!(jobs.schema.as_deref(), Some("orders_jobs"), "{name}");
        assert_eq!(
            jobs.polling_interval,
            Some(Duration::from_secs(1)),
            "{name}"
        );
    }
    // a bad value in a file names the key
    let path = Path::new(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("{}-jobs-schema-bad.toml", std::process::id()));
    std::fs::write(
        &path,
        "[ekbatan]\nnamespace = \"x\"\n[ekbatan.jobs]\nschema = \"Orders\"\n",
    )
    .unwrap();
    let config = EkbatanConfig::load(&path).unwrap();
    let _ = std::fs::remove_file(&path);
    assert_eq!(
        JobsConfig::from_value(config.jobs.as_ref().unwrap())
            .unwrap_err()
            .to_string(),
        format!("invalid configuration: ekbatan.jobs.schema must be {RULE}; got 'Orders'")
    );
    // and in code, without the key
    let pool = ConnectionProvider::from_config(
        &DataSourceConfig::from_url("postgres://nowhere-9e3f:5432/db", 1).unwrap(),
    )
    .unwrap();
    let refused = report_job(pool, "x", &Arc::new(AtomicUsize::new(0)), false)
        .schema("1orders")
        .build()
        .await;
    assert!(
        matches!(&refused, Err(Error::Config(m)) if *m == format!("schema must be {RULE}; got '1orders'")),
        "{:?}",
        refused.err()
    );
}

/// Writes `lines` to `$JOBS_SCHEMA_TWINS_OUT/rust.<db>.txt` when the folder is named.
fn probe_lines(db: &str, lines: Vec<String>) {
    if let Some(folder) = std::env::var_os("JOBS_SCHEMA_TWINS_OUT") {
        let path = Path::new(&folder).join(format!("rust.{db}.txt"));
        std::fs::write(path, lines.join("\n") + "\n").unwrap();
    }
}
