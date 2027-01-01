//! The local event handler cases of Java's tests that Rust's own tests did not have, ported case
//! by case:
//!
//! - `EventHandlerRegistryBuilderTest`: a handler's own limit under its name and its aliases
//!   (Rust has no public `timeoutFor`, so a notification addressed to the alias shows which limit
//!   its call had), and a limit longer than the job's;
//! - `EventHandlingJobBuilderTest`: the job's limit checks, with no database;
//! - `BaseLocalEventHandlerIntegrationTest`: a time with an offset, and a stop that cuts a running
//!   handling or fan-out round short;
//! - `MysqlLocalEventHandlerIntegrationTest`: a notification whose payload is not JSON;
//! - `BaseEventlogSchemaIntegrationTest`: the failure and expiry updates under a configured name,
//!   and two apps with their own names (Rust's `eventlog_schema.rs` runs that one on MySQL and
//!   MariaDB only).
//!
//! The database cases run on PostgreSQL, MySQL, MariaDB and SQLite, each named after Java's case.
//! Where Rust differs, the case asserts what Rust does and prints both.
//!
//! A test binary of its own: it installs the process's `tracing` subscriber, to read the lines the
//! jobs log. Each run names its handlers and jobs after its database.

mod common;

use std::marker::PhantomData;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, Once};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, Utc};
use ekbatan::action::{ActionPlan, ActionRegistry};
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncEventHandler, AsyncRepository,
    AsyncTransactionManager,
};
use ekbatan::distributed_jobs::JobRegistry;
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository, EventNotificationState,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, ConnectionProvider, DataSourceConfig, Dialect, Error, Model, Persistable, ShardedId,
    SystemClock, action, action_params,
};
use rust_decimal::Decimal;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::{Wallet, WalletCreatedEvent};
use wallet_example::repository::WalletRepository;

use common::{Cluster, GLOBAL, Session, eventlog_table, start};

// ------------------------------------------------------------------ the log lines

static LINES: Mutex<Vec<(Level, String, String)>> = Mutex::new(Vec::new());

/// Keeps every line's level, target and message.
struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(self.next_span.fetch_add(1, Ordering::Relaxed) + 1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        struct Message(String);

        impl Visit for Message {
            fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
                if field.name() == "message" {
                    self.0 = format!("{value:?}");
                }
            }
        }

        let mut message = Message(String::new());
        event.record(&mut message);
        LINES.lock().unwrap().push((
            *event.metadata().level(),
            event.metadata().target().to_owned(),
            message.0,
        ));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn observe() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        tracing::subscriber::set_global_default(Capture {
            next_span: AtomicU64::new(0),
        })
        .expect("the only subscriber");
    });
}

/// The messages logged so far that contain `text`.
fn lines_with(text: &str) -> Vec<(Level, String)> {
    LINES
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, _, line)| line.contains(text))
        .map(|(level, _, line)| (*level, line.clone()))
        .collect()
}

// ------------------------------------------------------------------ no database

/// A registry whose pool opens no connection until used: nothing here uses it.
fn nowhere() -> AsyncDatabaseRegistry {
    let pool = ConnectionProvider::from_config(&DataSourceConfig::new(
        Dialect::Postgres,
        "postgres://127.0.0.1:1/nowhere".to_owned(),
        1,
    ))
    .unwrap();
    AsyncDatabaseRegistry::new(GLOBAL, [AsyncTransactionManager::new(GLOBAL, pool, None)]).unwrap()
}

/// Rust's words for Java's `NOT_MORE_THAN_ZERO`, with Rust's names.
const NOT_MORE_THAN_ZERO: &str = "handler_timeout must be more than zero (left out, it is 1 \
                                  minute); to turn the limit off, set handler_timeout_enabled to \
                                  false";

/// Java's `EventHandlerRegistryBuilderTest.withHandler_accepts_a_limit_longer_than_the_jobs`.
#[tokio::test]
async fn with_handler_accepts_a_limit_longer_than_the_jobs() {
    let registry = EventHandlerRegistry::builder()
        .with_handler(Sleepy::new(
            "alpha",
            &[],
            Some(Duration::from_secs(30 * 24 * 3600)),
        ))
        .build();
    assert!(registry.is_ok(), "{:?}", registry.err());
}

/// Java's `EventHandlingJobBuilderTest`: PT0S; a negative `Duration` can't be written in Rust.
#[tokio::test]
async fn a_handler_timeout_of_zero_or_less_is_refused_saying_how_to_turn_the_limit_off() {
    let refused = EventHandlingJob::new(nowhere(), handlers_of(Sleepy::new("a", &[], None)))
        .handler_timeout(Duration::ZERO)
        .err()
        .expect("refused");
    assert!(matches!(refused, Error::Invalid(_)), "{refused:?}");
    assert_eq!(refused.to_string(), NOT_MORE_THAN_ZERO);
}

#[tokio::test]
async fn zero_is_refused_even_with_the_limit_turned_off() {
    let refused = EventHandlingJob::new(nowhere(), handlers_of(Sleepy::new("a", &[], None)))
        .handler_timeout_enabled(false)
        .handler_timeout(Duration::ZERO)
        .err()
        .expect("refused");
    assert_eq!(refused.to_string(), NOT_MORE_THAN_ZERO);
}

/// Java's next check is "databaseRegistry is required"; in Rust the registry is an argument of
/// `new`, so the limit is simply taken.
#[tokio::test]
async fn a_valid_limit_passes_its_check_and_reaches_the_next_one() {
    let job = EventHandlingJob::new(nowhere(), handlers_of(Sleepy::new("a", &[], None)))
        .handler_timeout(Duration::from_secs(30 * 24 * 3600));
    assert!(job.is_ok());
}

fn handlers_of<H: AsyncEventHandler>(handler: H) -> EventHandlerRegistry {
    EventHandlerRegistry::builder()
        .with_handler(handler)
        .build()
        .unwrap()
}

// ------------------------------------------------------------------ handlers, events, actions

/// Takes five seconds, under a limit of its own or the job's.
struct Sleepy {
    name: String,
    aliases: Vec<String>,
    own: Option<Duration>,
}

impl Sleepy {
    fn new(name: &str, aliases: &[&str], own: Option<Duration>) -> Sleepy {
        Sleepy {
            name: name.to_owned(),
            aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
            own,
        }
    }
}

impl AsyncEventHandler for Sleepy {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    fn aliases(&self) -> Vec<String> {
        self.aliases.clone()
    }

    fn timeout(&self) -> Option<Duration> {
        self.own
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        tokio::time::sleep(Duration::from_secs(5)).await;
        Ok(())
    }
}

/// Java's `StuckWidgetCreatedHandler`: never returns; counts its calls.
struct Stuck {
    name: String,
    calls: Arc<AtomicU32>,
}

impl AsyncEventHandler for Stuck {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        std::future::pending::<()>().await;
        Ok(())
    }
}

/// Records the model id of each event it is given.
struct Recorder<E> {
    name: String,
    seen: Arc<Mutex<Vec<String>>>,
    event: PhantomData<fn() -> E>,
}

impl<E> Recorder<E> {
    fn new(name: &str) -> Recorder<E> {
        Recorder {
            name: name.to_owned(),
            seen: Arc::default(),
            event: PhantomData,
        }
    }

    fn seen(&self) -> Vec<String> {
        self.seen.lock().unwrap().clone()
    }
}

impl<E> Clone for Recorder<E> {
    fn clone(&self) -> Self {
        Recorder {
            name: self.name.clone(),
            seen: self.seen.clone(),
            event: PhantomData,
        }
    }
}

impl AsyncEventHandler for Recorder<WalletCreatedEvent> {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.seen
            .lock()
            .unwrap()
            .push(envelope.model_id.unwrap_or_default());
        Ok(())
    }
}

/// Java's `WidgetBookedEvent`, as written: the pickup time keeps its offset.
mod kept {
    use chrono::{DateTime, FixedOffset};
    use ekbatan::model_event;
    use wallet_example::model::Wallet;

    #[model_event(Wallet)]
    pub struct PickupBookedEvent {
        pub pickup_at: DateTime<FixedOffset>,
    }
}

/// The same event read as a UTC moment: what Java's default mapper hands over.
mod in_utc {
    use chrono::{DateTime, Utc};
    use ekbatan::model_event;
    use wallet_example::model::Wallet;

    #[model_event(Wallet)]
    pub struct PickupBookedEvent {
        pub pickup_at: DateTime<Utc>,
    }
}

/// Records the pickup time each event hands over, as RFC 3339 text.
struct PickupRecorder<E> {
    name: String,
    seen: Arc<Mutex<Vec<(String, String)>>>,
    event: PhantomData<fn() -> E>,
}

impl<E> PickupRecorder<E> {
    fn new(name: &str) -> PickupRecorder<E> {
        PickupRecorder {
            name: name.to_owned(),
            seen: Arc::default(),
            event: PhantomData,
        }
    }
}

impl AsyncEventHandler for PickupRecorder<kept::PickupBookedEvent> {
    type Event = kept::PickupBookedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    async fn handle(&self, envelope: EventEnvelope<kept::PickupBookedEvent>) -> Result<(), Error> {
        self.seen.lock().unwrap().push((
            envelope.model_id.unwrap_or_default(),
            envelope.event.pickup_at.to_rfc3339(),
        ));
        Ok(())
    }
}

impl AsyncEventHandler for PickupRecorder<in_utc::PickupBookedEvent> {
    type Event = in_utc::PickupBookedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    async fn handle(
        &self,
        envelope: EventEnvelope<in_utc::PickupBookedEvent>,
    ) -> Result<(), Error> {
        self.seen.lock().unwrap().push((
            envelope.model_id.unwrap_or_default(),
            envelope.event.pickup_at.to_rfc3339(),
        ));
        Ok(())
    }
}

/// Java's `WidgetBookAction.Params`.
#[action_params]
struct BookParams {
    wallet_id: ShardedId<Wallet>,
    pickup_at: DateTime<FixedOffset>,
}

/// Java's `WidgetBookAction`: the wallet, with a pickup booked.
struct BookPickup {
    wallets: Arc<WalletRepository>,
}

#[action]
impl BookPickup {
    async fn perform(&self, plan: &mut ActionPlan, params: &BookParams) -> Result<Wallet, Error> {
        let wallet = self.wallets.get_by_id(&params.wallet_id).await?;
        plan.update(
            wallet
                .copy()
                .with_event(kept::PickupBookedEvent {
                    pickup_at: params.pickup_at,
                })
                .build()?,
        )
    }
}

// ------------------------------------------------------------------ the fixture

struct Fixture {
    dialect: Dialect,
    cluster: Cluster,
    registry: AsyncDatabaseRegistry,
}

impl Fixture {
    fn named(&self, what: &str) -> String {
        format!("{what}-{:?}", self.dialect).to_lowercase()
    }

    fn executor(&self, registry: &AsyncDatabaseRegistry) -> AsyncActionExecutor {
        let wallets = Arc::new(WalletRepository::new(registry.clone()));
        AsyncActionExecutor::builder()
            .namespace("test.event_handling")
            .database_registry(registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(WalletCreateAction {
                        clock: Arc::new(SystemClock),
                    })
                    .with_action(BookPickup {
                        wallets: wallets.clone(),
                    })
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets)
                    .build(),
            )
            .build()
            .unwrap()
    }

    /// A wallet on the global shard, through `registry`'s executor.
    async fn create_on(&self, registry: &AsyncDatabaseRegistry) -> Wallet {
        self.executor(registry)
            .execute::<WalletCreateAction>(
                Some("tester"),
                wallet_create_action::Params {
                    country_code: None,
                    owner_id: Uuid::new_v4(),
                    currency: "EUR".to_owned(),
                    initial_balance: Decimal::ONE,
                },
            )
            .await
            .unwrap()
    }

    async fn create(&self) -> Wallet {
        self.create_on(&self.registry).await
    }

    async fn clean(&self) {
        for table in ["event_notifications", "events"] {
            for shard in [GLOBAL, common::MEXICO] {
                self.cluster
                    .run_sql(
                        shard,
                        &format!("DELETE FROM {}", eventlog_table(self.dialect, table)),
                    )
                    .await;
            }
        }
    }

    async fn texts(&self, sql: &str) -> Vec<String> {
        let s = self.cluster.shard(GLOBAL);
        s.server.texts(&s.database, sql).await
    }

    async fn number(&self, sql: &str) -> i64 {
        let s = self.cluster.shard(GLOBAL);
        s.server.numbers(&s.database, sql).await[0]
    }

    async fn session(&self) -> Session {
        let s = self.cluster.shard(GLOBAL);
        s.server.session(&s.database).await
    }

    /// The global shard alone, its event tables under `schema`.
    fn named_registry(&self, schema: &str) -> AsyncDatabaseRegistry {
        let manager = self.registry.transaction_manager(GLOBAL).unwrap();
        AsyncDatabaseRegistry::new(GLOBAL, [manager])
            .unwrap()
            .with_eventlog_schema(schema)
            .unwrap()
    }

    /// Makes `schema` with the event tables, copied from `eventlog`'s. SQLite has one set of
    /// event tables whatever the name, so nothing is made there.
    async fn event_tables_in(&self, schema: &str) {
        let sql = match self.dialect {
            Dialect::Postgres => format!(
                "CREATE SCHEMA IF NOT EXISTS {schema}; \
                 CREATE TABLE IF NOT EXISTS {schema}.events (LIKE eventlog.events INCLUDING ALL); \
                 CREATE TABLE IF NOT EXISTS {schema}.event_notifications \
                 (LIKE eventlog.event_notifications INCLUDING ALL);"
            ),
            Dialect::MySql | Dialect::MariaDb => format!(
                "CREATE DATABASE IF NOT EXISTS {schema}; \
                 CREATE TABLE IF NOT EXISTS {schema}.events LIKE eventlog.events; \
                 CREATE TABLE IF NOT EXISTS {schema}.event_notifications \
                 LIKE eventlog.event_notifications;"
            ),
            Dialect::Sqlite => return,
        };
        self.cluster.run_sql(GLOBAL, &sql).await;
        for table in ["event_notifications", "events"] {
            self.cluster
                .run_sql(GLOBAL, &format!("DELETE FROM {schema}.{table}"))
                .await;
        }
    }

    /// A table of the event log under `schema`, as raw SQL names it.
    fn table_in(&self, schema: &str, table: &str) -> String {
        if self.dialect == Dialect::Sqlite {
            table.to_owned()
        } else {
            format!("{schema}.{table}")
        }
    }

    /// A pool of its own for the jobs, as an app gives them one.
    fn jobs_pool(&self) -> ConnectionProvider {
        ConnectionProvider::from_config(&self.cluster.config(GLOBAL)).unwrap()
    }

    /// `picked`, and whether `picked_by` and `last_success` are set, for the job's row.
    async fn task_row(&self, job_name: &str) -> (String, String, String) {
        let s = self.cluster.shard(GLOBAL);
        let rows = s
            .server
            .rows(
                &s.database,
                &format!(
                    "SELECT CASE WHEN picked THEN 'true' ELSE 'false' END, \
                     CASE WHEN picked_by IS NULL THEN 'NULL' ELSE 'set' END, \
                     CASE WHEN last_success IS NULL THEN 'NULL' ELSE 'set' END \
                     FROM scheduled_tasks WHERE task_name = '{job_name}'"
                ),
            )
            .await;
        let row = &rows[0];
        let text = |i: usize| row[i].clone().unwrap_or_default();
        (text(0), text(1), text(2))
    }
}

async fn eventually(what: &str, mut done: impl AsyncFnMut() -> bool) {
    let deadline = std::time::Instant::now() + Duration::from_secs(10);
    while !done().await {
        assert!(
            std::time::Instant::now() < deadline,
            "timed out waiting until {what}"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

// ------------------------------------------------------------------ the database cases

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

async fn run(dialect: Dialect) {
    observe();
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let f = Fixture {
        dialect,
        cluster,
        registry,
    };
    let say = |case: &str| println!("[{dialect:?}] {case}");

    f.clean().await;
    timeout_for_gives_a_handlers_own_limit_under_its_name_and_aliases(&f).await;
    say("timeoutFor_gives_a_handlers_own_limit_under_its_name_and_aliases");
    f.clean().await;
    a_time_with_an_offset_is_handed_over_as_the_mapper_reads_it(&f).await;
    say("a_time_with_an_offset_is_handed_over_as_the_mapper_reads_it");
    f.clean().await;
    a_stop_that_interrupts_the_handling_job_still_releases_its_scheduled_task(&f).await;
    say("a_stop_that_interrupts_the_handling_job_still_releases_its_scheduled_task");
    f.clean().await;
    if dialect == Dialect::Sqlite {
        // SQLite locks the whole file, not rows: a lock that holds the fan-out back holds the
        // job registry's own writes back too, so the registry can't start.
        say("a_stop_that_interrupts_the_fanout_job_still_releases_its_scheduled_task: n/a");
    } else {
        a_stop_that_interrupts_the_fanout_job_still_releases_its_scheduled_task(&f).await;
        say("a_stop_that_interrupts_the_fanout_job_still_releases_its_scheduled_task");
    }
    f.clean().await;
    a_notification_payload_that_is_not_json_is_refused(&f).await;
    say("a_notification_payload_that_is_not_json_is_refused");
    f.clean().await;
    the_failure_and_expiry_updates_reach_the_configured_name(&f).await;
    say("the_failure_and_expiry_updates_reach_the_configured_name");
    if dialect != Dialect::Sqlite {
        two_apps_with_their_own_names_do_not_see_each_others_events(&f).await;
        say("two_apps_with_their_own_names_do_not_see_each_others_events");
    }
}

/// Java asks `timeoutFor(name)`; here the notification is addressed to the alias (as one made
/// before a rename is), and the line its timed-out call logs says which limit it had.
async fn timeout_for_gives_a_handlers_own_limit_under_its_name_and_aliases(f: &Fixture) {
    let alpha = f.named("alpha");
    let old_alpha = f.named("old-alpha");
    let beta = f.named("beta");
    let handlers = EventHandlerRegistry::builder()
        .with_handler(Sleepy::new(
            &alpha,
            &[&old_alpha],
            Some(Duration::from_millis(300)),
        ))
        .with_handler(Sleepy::new(&beta, &[], None))
        .build()
        .unwrap();
    let wallet = f.create().await;
    EventFanoutJob::new(f.registry.clone(), handlers.clone())
        .drain_one_round()
        .await
        .unwrap();
    let notifications = eventlog_table(f.dialect, "event_notifications");
    f.cluster
        .run_sql(
            GLOBAL,
            &format!(
                "UPDATE {notifications} SET handler_name = '{old_alpha}' \
                 WHERE handler_name = '{alpha}'"
            ),
        )
        .await;

    // The job's own limit is 1 s; alpha's is 300 ms, under its name and its alias.
    EventHandlingJob::new(f.registry.clone(), handlers)
        .handler_timeout(Duration::from_secs(1))
        .unwrap()
        .drain_one_round()
        .await
        .unwrap();

    let event_id = f
        .texts(&format!(
            "SELECT id FROM {} WHERE model_id = '{}'",
            eventlog_table(f.dialect, "events"),
            wallet.id()
        ))
        .await[0]
        .to_lowercase();
    let under_alias = lines_with(&format!("Handler '{old_alpha}' timed out"));
    let beta_lines = lines_with(&format!("Handler '{beta}' timed out"));
    assert_eq!(
        under_alias,
        [(
            Level::WARN,
            format!(
                "Handler '{old_alpha}' timed out after PT0.3S while processing event {event_id} \
                 (attempts=0)"
            )
        )]
    );
    // A handler with no limit of its own has the job's.
    assert_eq!(
        beta_lines,
        [(
            Level::WARN,
            format!(
                "Handler '{beta}' timed out after PT1S while processing event {event_id} \
                 (attempts=0)"
            )
        )]
    );
    let states = f
        .texts(&format!(
            "SELECT CONCAT(handler_name, ' ', state, ' ', attempts) FROM {notifications} \
             ORDER BY handler_name"
        ))
        .await;
    println!("  {states:?}");
}

async fn a_time_with_an_offset_is_handed_over_as_the_mapper_reads_it(f: &Fixture) {
    // GIVEN - a pickup at 2 pm on a clock 3:30 ahead of UTC
    let pickup_at = DateTime::parse_from_rfc3339("2026-03-14T14:00:00+03:30").unwrap();

    // WHEN - read as a UTC moment (Java's default mapper) and as written (the one that keeps
    // the offset): in Rust the handler's event type says which
    let from_utc = pickup_at_handed_over(
        f,
        pickup_at,
        PickupRecorder::<in_utc::PickupBookedEvent>::new(&f.named("pickup-utc")),
    )
    .await;
    let from_kept = pickup_at_handed_over(
        f,
        pickup_at,
        PickupRecorder::<kept::PickupBookedEvent>::new(&f.named("pickup-kept")),
    )
    .await;

    // THEN - the row keeps the offset; the UTC type gives the moment in UTC, the other as written
    println!(
        "  offset.default (DateTime<Utc>): {from_utc}; offset.kept (DateTime<FixedOffset>): {from_kept}"
    );
    assert_eq!(
        from_utc.parse::<DateTime<Utc>>().unwrap(),
        "2026-03-14T10:30:00Z".parse::<DateTime<Utc>>().unwrap()
    );
    assert_eq!(from_utc, "2026-03-14T10:30:00+00:00");
    assert_eq!(from_kept, "2026-03-14T14:00:00+03:30");
}

async fn pickup_at_handed_over<E>(
    f: &Fixture,
    pickup_at: DateTime<FixedOffset>,
    handler: PickupRecorder<E>,
) -> String
where
    PickupRecorder<E>: AsyncEventHandler,
{
    let seen = handler.seen.clone();
    let registry = EventHandlerRegistry::builder()
        .with_handler(handler)
        .build()
        .unwrap();
    let wallet = f.create().await;
    f.executor(&f.registry)
        .execute::<BookPickup>(
            Some("tester"),
            BookParams {
                wallet_id: *wallet.id(),
                pickup_at,
            },
        )
        .await
        .unwrap();
    EventFanoutJob::new(f.registry.clone(), registry.clone())
        .drain_one_round()
        .await
        .unwrap();
    let stored = f
        .texts(&format!(
            "SELECT payload FROM {} WHERE event_type = 'PickupBookedEvent' AND model_id = '{}'",
            eventlog_table(f.dialect, "events"),
            wallet.id()
        ))
        .await;
    println!("  offset.stored: {}", stored[0]);
    assert!(
        stored[0].contains("2026-03-14T14:00:00+03:30"),
        "{stored:?}"
    );
    EventHandlingJob::new(f.registry.clone(), registry)
        .drain_one_round()
        .await
        .unwrap();
    let seen = seen.lock().unwrap().clone();
    seen.into_iter()
        .find(|(model_id, _)| *model_id == wallet.id().to_string())
        .expect("the handler was given the event")
        .1
}

/// Java: the stop waits 2 s, interrupts, and the run still records its end (the row released,
/// `last_success` set). Rust's stop waits 2 s, then cancels the run (docs: "A cancelled job's row
/// stays claimed with a frozen heartbeat, and another instance revives it after the dead-run
/// window"), so the row stays claimed.
async fn a_stop_that_interrupts_the_handling_job_still_releases_its_scheduled_task(f: &Fixture) {
    // GIVEN - a handler stuck until the test ends, a 3 second limit on its call, and a stop
    // that waits 2 seconds, then cancels and waits 2 more
    let job_name = f.named("stop-interrupts-handling");
    let calls = Arc::new(AtomicU32::new(0));
    let handlers = EventHandlerRegistry::builder()
        .with_handler(Stuck {
            name: f.named("stuck-widget-created-handler"),
            calls: calls.clone(),
        })
        .build()
        .unwrap();
    let handling = EventHandlingJob::new(f.registry.clone(), handlers.clone())
        .handler_timeout(Duration::from_secs(3))
        .unwrap()
        .name(&job_name);
    f.cluster
        .run_sql(
            GLOBAL,
            &format!("DELETE FROM scheduled_tasks WHERE task_name = '{job_name}'"),
        )
        .await;
    f.create().await;
    EventFanoutJob::new(f.registry.clone(), handlers)
        .drain_one_round()
        .await
        .unwrap();
    let jobs = JobRegistry::builder()
        .connection_provider(f.jobs_pool())
        .with_job(handling)
        .poll_interval(Duration::from_millis(200))
        .shutdown_max_wait(Duration::from_secs(2))
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();
    eventually("the stuck handler is called", async || {
        calls.load(Ordering::SeqCst) == 1
    })
    .await;

    // WHEN - stopped while the round waits on the stuck call
    let started = std::time::Instant::now();
    tokio::time::timeout(Duration::from_secs(15), jobs.stop())
        .await
        .expect("stop returns");
    let took = started.elapsed();

    // THEN - the stop waited its first 2 seconds
    assert!(took >= Duration::from_secs(2), "{took:?}");
    let row = f.task_row(&job_name).await;
    let failed_to_complete = lines_with(&format!("Failed while completing execution {job_name}"));
    let interrupting = lines_with("Interrupting executor service threads for shutdown");
    println!(
        "  stop took {took:?}; the row: picked {}, picked_by {}, last_success {} (Java: false, \
         NULL, set); 'Failed while completing execution' lines: {}",
        row.0,
        row.1,
        row.2,
        failed_to_complete.len()
    );
    // AND - Rust: the run was cancelled, so its end was never recorded: the row stays claimed
    assert_eq!(row.0, "true");
    assert_eq!(row.1, "set");
    assert_eq!(row.2, "NULL");
    assert!(failed_to_complete.is_empty(), "{failed_to_complete:?}");
    assert!(!interrupting.is_empty());
    f.cluster
        .run_sql(
            GLOBAL,
            &format!("DELETE FROM scheduled_tasks WHERE task_name = '{job_name}'"),
        )
        .await;
}

/// As the handling case: Java's row is released and the round's work done; Rust's run is
/// cancelled with its transaction, and the row stays claimed.
async fn a_stop_that_interrupts_the_fanout_job_still_releases_its_scheduled_task(f: &Fixture) {
    // GIVEN - an undelivered event, locked by another transaction, so the fan-out round that
    // marks it delivered waits; and a stop that waits 2 seconds, then cancels and waits 2 more
    let job_name = f.named("stop-interrupts-fanout");
    let handlers = EventHandlerRegistry::builder()
        .with_handler(Recorder::<WalletCreatedEvent>::new(&f.named("email")))
        .build()
        .unwrap();
    let fanout = EventFanoutJob::new(f.registry.clone(), handlers).name(&job_name);
    f.cluster
        .run_sql(
            GLOBAL,
            &format!("DELETE FROM scheduled_tasks WHERE task_name = '{job_name}'"),
        )
        .await;
    f.create().await;
    let jobs = JobRegistry::builder()
        .connection_provider(f.jobs_pool())
        .with_job(fanout)
        .poll_interval(Duration::from_millis(200))
        .shutdown_max_wait(Duration::from_secs(2))
        .build()
        .await
        .unwrap();
    let blocker = Arc::new(f.session().await);
    let events = eventlog_table(f.dialect, "events");
    blocker.run("BEGIN").await;
    blocker
        .run(&format!(
            "SELECT id FROM {events} WHERE delivered = FALSE FOR UPDATE"
        ))
        .await;
    jobs.start().await.unwrap();
    eventually("the fan-out run is picked", async || {
        f.task_row(&job_name).await.0 == "true"
    })
    .await;
    tokio::time::sleep(Duration::from_millis(500)).await;

    // WHEN - stopped while the round waits on the lock, which is let go after 3 seconds
    let started = std::time::Instant::now();
    let releaser = {
        let blocker = blocker.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(3)).await;
            blocker.run("ROLLBACK").await;
        })
    };
    tokio::time::timeout(Duration::from_secs(15), jobs.stop())
        .await
        .expect("stop returns");
    let took = started.elapsed();
    releaser.await.unwrap();

    // THEN - the stop waited its first 2 seconds
    assert!(took >= Duration::from_secs(2), "{took:?}");
    let row = f.task_row(&job_name).await;
    let delivered = f
        .number(&format!(
            "SELECT COUNT(*) FROM {events} WHERE delivered = TRUE"
        ))
        .await;
    let failed_to_complete = lines_with(&format!("Failed while completing execution {job_name}"));
    println!(
        "  stop took {took:?}; the row: picked {}, picked_by {}, last_success {} (Java: false, \
         NULL, set); events delivered {delivered} (Java: 1); 'Failed while completing \
         execution' lines: {}",
        row.0,
        row.1,
        row.2,
        failed_to_complete.len()
    );
    // AND - Rust: cancelled, the run's end never recorded, its transaction never committed
    assert_eq!(row.0, "true");
    assert_eq!(row.1, "set");
    assert_eq!(row.2, "NULL");
    assert_eq!(delivered, 0);
    assert!(failed_to_complete.is_empty(), "{failed_to_complete:?}");
    f.cluster
        .run_sql(
            GLOBAL,
            &format!("DELETE FROM scheduled_tasks WHERE task_name = '{job_name}'"),
        )
        .await;
}

/// Java's `MysqlLocalEventHandlerIntegrationTest` case: MySQL's text column keeps the check its
/// JSON type made. Here on every database: PostgreSQL's `JSONB` and MariaDB's `JSON` refuse it
/// too; SQLite's `TEXT` has no check.
async fn a_notification_payload_that_is_not_json_is_refused(f: &Fixture) {
    let now = match f.dialect {
        Dialect::Postgres => "now()",
        Dialect::MySql | Dialect::MariaDb => "now(6)",
        Dialect::Sqlite => "'2026-12-21 10:00:00'",
    };
    let sql = format!(
        "INSERT INTO {} (id, event_id, handler_name, namespace, action_id, action_name, \
         action_params, started_date, completion_date, event_type, payload, event_date, state, \
         attempts, next_retry_at, created_date, updated_date) VALUES ('{}', '{}', 'h', 'n', '{}', \
         'a', '{{}}', {now}, {now}, 'E', 'not json', {now}, 'PENDING', 0, {now}, {now}, {now})",
        eventlog_table(f.dialect, "event_notifications"),
        Uuid::new_v4(),
        Uuid::new_v4(),
        Uuid::new_v4()
    );
    let session = f.session().await;
    let refused = match &session {
        Session::Postgres(client) => client.batch_execute(&sql).await.err().map(|e| {
            e.as_db_error()
                .map_or_else(|| e.to_string(), |db| db.message().to_owned())
        }),
        Session::MySql(conn) => {
            use mysql_async::prelude::Queryable;
            conn.lock()
                .await
                .query_drop(&sql)
                .await
                .err()
                .map(|e| e.to_string())
        }
        Session::Sqlite(_) => {
            session.run(&sql).await;
            None
        }
    };
    println!("  a notification payload that is not JSON: {refused:?}");
    match f.dialect {
        Dialect::MySql => assert!(
            refused
                .as_deref()
                .is_some_and(|m| m.contains("Check constraint")),
            "{refused:?}"
        ),
        Dialect::MariaDb => assert!(
            refused.as_deref().is_some_and(|m| m.contains("CONSTRAINT")),
            "{refused:?}"
        ),
        Dialect::Postgres => assert!(
            refused
                .as_deref()
                .is_some_and(|m| m.contains("invalid input syntax for type json")),
            "{refused:?}"
        ),
        Dialect::Sqlite => assert_eq!(refused, None),
    }
}

async fn the_failure_and_expiry_updates_reach_the_configured_name(f: &Fixture) {
    // GIVEN - one notification, through the fan-out, under orders_eventlog
    let schema = "orders_eventlog";
    f.event_tables_in(schema).await;
    let orders = f.named_registry(schema);
    let handler = Recorder::<WalletCreatedEvent>::new(&f.named("orders-email"));
    let handlers = EventHandlerRegistry::builder()
        .with_handler(handler.clone())
        .build()
        .unwrap();
    f.create_on(&orders).await;
    EventFanoutJob::new(orders.clone(), handlers)
        .drain_one_round()
        .await
        .unwrap();
    let notifications = f.table_in(schema, "event_notifications");
    let id: Uuid = f.texts(&format!("SELECT id FROM {notifications}")).await[0]
        .parse()
        .unwrap();
    let now = SystemClock.instant();
    let state = async || f.texts(&format!("SELECT state FROM {notifications}")).await[0].clone();
    let attempts = async || {
        f.number(&format!("SELECT attempts FROM {notifications}"))
            .await
    };
    let mut db = orders.primary(GLOBAL).unwrap();

    // WHEN / THEN - the three updates the handling job makes when a call fails or runs out of time
    EventNotificationRepository::mark_failed_bucket(
        &mut db,
        &[id],
        now + chrono::TimeDelta::seconds(30),
        now,
    )
    .await
    .unwrap();
    assert_eq!(state().await, "FAILED");
    assert_eq!(attempts().await, 1);

    EventNotificationRepository::mark_expired_all_post_failure(&mut db, &[id], now)
        .await
        .unwrap();
    assert_eq!(state().await, "EXPIRED");
    assert_eq!(attempts().await, 2);

    EventNotificationRepository::mark_expired_all_preflight(&mut db, &[id], now)
        .await
        .unwrap();
    assert_eq!(attempts().await, 2);
    let due = EventNotificationRepository::find_due(&mut db, 10, now + chrono::TimeDelta::hours(1))
        .await
        .unwrap();
    assert!(due.is_empty(), "{due:?}");
    assert!(handler.seen().is_empty());
    // AND - the app's own eventlog tables saw none of it
    if f.dialect != Dialect::Sqlite {
        let default = eventlog_table(f.dialect, "event_notifications");
        assert_eq!(
            f.number(&format!("SELECT COUNT(*) FROM {default}")).await,
            0
        );
    }
    let rows = EventNotificationRepository::find_all(&mut db)
        .await
        .unwrap();
    assert_eq!(rows[0].state, EventNotificationState::Expired);
}

async fn two_apps_with_their_own_names_do_not_see_each_others_events(f: &Fixture) {
    let (orders_schema, billing_schema) = ("orders_eventlog", "billing_eventlog");
    f.event_tables_in(orders_schema).await;
    f.event_tables_in(billing_schema).await;
    let orders = f.named_registry(orders_schema);
    let billing = f.named_registry(billing_schema);
    let orders_handler = Recorder::<WalletCreatedEvent>::new(&f.named("email"));
    let billing_handler = Recorder::<WalletCreatedEvent>::new(&f.named("email"));
    let drain = async |registry: &AsyncDatabaseRegistry, handler: &Recorder<WalletCreatedEvent>| {
        let handlers = EventHandlerRegistry::builder()
            .with_handler(handler.clone())
            .build()
            .unwrap();
        EventFanoutJob::new(registry.clone(), handlers.clone())
            .drain_one_round()
            .await
            .unwrap();
        EventHandlingJob::new(registry.clone(), handlers)
            .drain_one_round()
            .await
            .unwrap();
    };

    // GIVEN - the orders app writes one event
    let orders_wallet = f.create_on(&orders).await;

    // WHEN - the billing app runs its jobs first
    drain(&billing, &billing_handler).await;

    // THEN - it found nothing, and left the orders event waiting
    assert_eq!(
        f.number(&format!(
            "SELECT COUNT(*) FROM {billing_schema}.event_notifications"
        ))
        .await,
        0
    );
    assert_eq!(
        f.number(&format!(
            "SELECT COUNT(*) FROM {orders_schema}.events WHERE delivered = FALSE"
        ))
        .await,
        1
    );
    assert!(billing_handler.seen().is_empty());

    // WHEN - each app writes and runs its own
    let billing_wallet = f.create_on(&billing).await;
    drain(&orders, &orders_handler).await;
    drain(&billing, &billing_handler).await;

    // THEN - each handled its own event only
    assert_eq!(orders_handler.seen(), [orders_wallet.id().to_string()]);
    assert_eq!(billing_handler.seen(), [billing_wallet.id().to_string()]);
    for schema in [orders_schema, billing_schema] {
        assert_eq!(
            f.number(&format!(
                "SELECT COUNT(*) FROM {schema}.event_notifications WHERE state = 'SUCCEEDED'"
            ))
            .await,
            1
        );
    }
}
