//! The handler time limit (docs/HANDLER-TIMEOUT-LEDGER.md) on PostgreSQL, MySQL, MariaDB and
//! SQLite, with async and blocking handlers. A call past its limit is given up on: recorded
//! FAILED with its retry 30 s out, one WARN line, a `timed_out` duration, while the rest of its
//! batch is saved; an async call is stopped, a blocking one runs on and anything it does later
//! is ignored. A handler's own limit wins over the job's, longer or shorter. Switched off, the
//! job waits for every call as before, a handler's own limit included. In the real job loop a
//! stuck handler holds back neither a later event nor `stop()`. A timed-out row whose retry would
//! fall past the retention window expires. Zero limits are refused. The settings are read from
//! real YAML and TOML files. Last, the twin check's lines, on PostgreSQL.
//!
//! A test binary of its own: it installs the process's `tracing` subscriber and meter provider.
//! Each run names its handlers after its database, so the lines and metrics it reads are its own.

mod common;

use std::marker::PhantomData;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, Once, OnceLock};
use std::time::Duration;

use chrono::TimeDelta;
use ekbatan::action::ActionRegistry;
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncEventHandler};
use ekbatan::blocking::EventHandler;
use ekbatan::distributed_jobs::JobRegistry;
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob, EventNotification,
    EventNotificationRepository, EventNotificationState, LocalEventHandlerConfig,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    ConnectionProvider, Dialect, EkbatanConfig, Error, Persistable, ShardIdentifier, SystemClock,
};
use opentelemetry::{KeyValue, global};
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{
    InMemoryMetricExporter, InMemoryMetricExporterBuilder, PeriodicReader, SdkMeterProvider,
    Temporality,
};
use rust_decimal::Decimal;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Level, Metadata, Subscriber};
use uuid::Uuid;
use wallet_example::action::{
    WalletCreateAction, WalletDepositMoneyAction, wallet_create_action, wallet_deposit_money_action,
};
use wallet_example::model::{Wallet, WalletCreatedEvent, WalletMoneyDepositedEvent};
use wallet_example::repository::WalletRepository;

use common::{Cluster, GLOBAL, MEXICO, eventlog_table, start};

use EventNotificationState::{Expired, Failed, Pending, Succeeded};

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

/// On a current-thread runtime a blocking handler runs on a thread of its own, so the runtime's
/// one thread stays free: the limit holds there too, a batch's blocking handlers run side by
/// side, ekbatan's blocking API works inside them, and a later event is handled while one of
/// them is stuck. Let through, the stuck call ends, and says and writes nothing.
#[tokio::test(flavor = "current_thread")]
async fn on_a_current_thread_runtime_the_limit_holds_too() {
    observe();
    let f = Fixture::start(Dialect::Sqlite).await;
    let (stuck, slow, slower, later) = (
        "stuck-blocking-current",
        "slow-blocking-current",
        "slower-blocking-current",
        "later-current",
    );
    let gate = Gate::default();
    let _open = gate.opens_when_dropped();
    let stuck_handler = StuckBlocking::new(stuck, &gate, false);
    let ended = stuck_handler.ended.clone();
    let at_once = Arc::new(AtOnce::default());
    let later_handler = Quick::<WalletMoneyDepositedEvent>::new(later);
    let later_calls = later_handler.calls.clone();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(stuck_handler)
        .with_handler(SlowBlocking {
            name: slow.to_owned(),
            takes: Duration::from_millis(700),
            through_the_blocking_api: false,
            at_once: at_once.clone(),
        })
        .with_handler(SlowBlocking {
            name: slower.to_owned(),
            takes: Duration::from_millis(700),
            through_the_blocking_api: true,
            at_once: at_once.clone(),
        })
        .with_handler(later_handler)
        .build()
        .unwrap();
    let handling = f
        .handling(&handlers)
        .handler_timeout(Duration::from_secs(1))
        .unwrap();
    let wallet = f.create().await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    let began = std::time::Instant::now();
    bounded(handling.drain_one_round()).await.unwrap();
    let took = began.elapsed();
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(3),
        "{took:?}"
    );
    let stuck_row = f.row(stuck).await;
    assert_eq!((stuck_row.state, stuck_row.attempts), (Failed, 1));
    assert_eq!(
        lines_about(stuck_row.event_id),
        [timeout_line(stuck, "PT1S", stuck_row.event_id)]
    );
    assert_eq!(f.row(slow).await.state, Succeeded);
    assert_eq!(f.row(slower).await.state, Succeeded);
    assert_eq!(
        at_once.most.load(Ordering::SeqCst),
        2,
        "the batch's blocking handlers ran side by side"
    );
    assert!(!ended.load(Ordering::SeqCst), "a blocking call runs on");

    // A later event, while the stuck call still holds its thread.
    f.deposit(&wallet).await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    bounded(handling.drain_one_round()).await.unwrap();
    assert_eq!(f.row(later).await.state, Succeeded);
    assert_eq!(later_calls.load(Ordering::SeqCst), 1);
    assert!(!ended.load(Ordering::SeqCst), "still stuck");

    gate.open();
    eventually("the stuck call ends", || ended.load(Ordering::SeqCst)).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(lines_about(stuck_row.event_id).len(), 1);
    let after = f.row(stuck).await;
    assert_eq!(
        (after.state, after.attempts, after.updated_date),
        (stuck_row.state, stuck_row.attempts, stuck_row.updated_date)
    );
}

/// The refusals, word for word (the ledger's messages, with Rust's names).
const GLOBAL_ZERO: &str = "handler_timeout must be more than zero (left out, it is 1 minute); to \
                           turn the limit off, set handler_timeout_enabled to false";

fn handler_zero(name: &str) -> String {
    format!(
        "Handler '{name}' returned a timeout() of PT0S; it must be more than zero, or None to use \
         the job's handler_timeout"
    )
}

// ------------------------------------------------------------------------------ logs and metrics

static LINES: Mutex<Vec<(Level, String)>> = Mutex::new(Vec::new());

/// Keeps every line Ekbatan logs, with its level.
struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata.target().starts_with("ekbatan")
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
        LINES
            .lock()
            .unwrap()
            .push((*event.metadata().level(), message.0));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// Installs the log capture and the meter provider, once for the binary.
fn observe() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        tracing::subscriber::set_global_default(Capture {
            next_span: AtomicU64::new(0),
        })
        .expect("the only subscriber");
    });
    metrics();
}

/// The lines logged so far that name `event_id`.
fn lines_about(event_id: Uuid) -> Vec<(Level, String)> {
    let id = event_id.to_string();
    LINES
        .lock()
        .unwrap()
        .iter()
        .filter(|(_, line)| line.contains(&id))
        .cloned()
        .collect()
}

fn metrics() -> &'static (InMemoryMetricExporter, SdkMeterProvider) {
    static METRICS: OnceLock<(InMemoryMetricExporter, SdkMeterProvider)> = OnceLock::new();
    METRICS.get_or_init(|| {
        let exporter = InMemoryMetricExporterBuilder::new()
            .with_temporality(Temporality::Delta)
            .build();
        let provider = SdkMeterProvider::builder()
            .with_reader(PeriodicReader::builder(exporter.clone()).build())
            .build();
        global::set_meter_provider(provider.clone());
        (exporter, provider)
    })
}

/// How many calls of `handler` `ekbatan.events.handler.duration` holds with this `outcome`.
fn calls_timed(handler: &str, outcome: &str) -> u64 {
    let (exporter, provider) = metrics();
    provider.force_flush().unwrap();
    let has = |attributes: &[KeyValue], key: &str, value: &str| {
        attributes
            .iter()
            .any(|kv| kv.key.as_str() == key && kv.value.as_str() == value)
    };
    let mut count = 0;
    for resource in exporter.get_finished_metrics().unwrap() {
        for scope in resource.scope_metrics() {
            for metric in scope
                .metrics()
                .filter(|m| m.name() == "ekbatan.events.handler.duration")
            {
                if let AggregatedMetrics::F64(MetricData::Histogram(histogram)) = metric.data() {
                    for point in histogram.data_points() {
                        let attributes: Vec<KeyValue> = point.attributes().cloned().collect();
                        if has(&attributes, "handler", handler)
                            && has(&attributes, "outcome", outcome)
                        {
                            count += point.count();
                        }
                    }
                }
            }
        }
    }
    count
}

// ------------------------------------------------------------------------------ the handlers

/// How long a gate holds a handler at most, so a test that fails before opening it can't leave
/// a thread waiting for ever.
const HOLD: Duration = Duration::from_secs(60);

/// Holds a handler until the test opens it.
#[derive(Clone, Default)]
struct Gate(Arc<(Mutex<bool>, Condvar)>);

impl Gate {
    fn open(&self) {
        let (open, changed) = &*self.0;
        *open.lock().unwrap() = true;
        changed.notify_all();
    }

    fn is_open(&self) -> bool {
        *self.0.0.lock().unwrap()
    }

    fn wait_blocking(&self) {
        let (open, changed) = &*self.0;
        let guard = open.lock().unwrap();
        let _ = changed
            .wait_timeout_while(guard, HOLD, |open| !*open)
            .unwrap();
    }

    async fn wait(&self) {
        let until = std::time::Instant::now() + HOLD;
        while !self.is_open() && std::time::Instant::now() < until {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    }

    /// Opens the gate when dropped: when the test ends, or fails.
    fn opens_when_dropped(&self) -> impl Drop {
        struct Opener(Gate);
        impl Drop for Opener {
            fn drop(&mut self) {
                self.0.open();
            }
        }
        Opener(self.clone())
    }
}

/// Sets its flag when dropped, unless disarmed first.
struct OnDrop(Option<Arc<AtomicBool>>);

impl Drop for OnDrop {
    fn drop(&mut self) {
        if let Some(flag) = &self.0 {
            flag.store(true, Ordering::SeqCst);
        }
    }
}

/// Waits at its gate, as an async handler. A call the job gives up on is dropped at its
/// `.await`, which `stopped` records. Let through, it succeeds.
struct StuckAsync {
    name: String,
    own: Option<Duration>,
    gate: Gate,
    calls: Arc<AtomicU32>,
    stopped: Arc<AtomicBool>,
}

impl StuckAsync {
    fn new(name: &str, own: Option<Duration>, gate: &Gate) -> Self {
        StuckAsync {
            name: name.to_owned(),
            own,
            gate: gate.clone(),
            calls: Arc::default(),
            stopped: Arc::default(),
        }
    }
}

impl AsyncEventHandler for StuckAsync {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    fn timeout(&self) -> Option<Duration> {
        self.own
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        let mut stopped = OnDrop(Some(self.stopped.clone()));
        self.gate.wait().await;
        stopped.0 = None;
        Ok(())
    }
}

/// Waits at its gate, as a blocking handler, which nothing can stop: `ended` records that it got
/// to the end. Let through, it fails if `fails`, else succeeds.
struct StuckBlocking {
    name: String,
    gate: Gate,
    fails: bool,
    calls: Arc<AtomicU32>,
    ended: Arc<AtomicBool>,
}

impl StuckBlocking {
    fn new(name: &str, gate: &Gate, fails: bool) -> Self {
        StuckBlocking {
            name: name.to_owned(),
            gate: gate.clone(),
            fails,
            calls: Arc::default(),
            ended: Arc::default(),
        }
    }
}

impl EventHandler for StuckBlocking {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.gate.wait_blocking();
        self.ended.store(true, Ordering::SeqCst);
        if self.fails {
            Err(Error::Unexpected("failed after its limit".to_owned()))
        } else {
            Ok(())
        }
    }
}

/// How many calls run at once, and the most there were.
#[derive(Default)]
struct AtOnce {
    now: AtomicU32,
    most: AtomicU32,
}

/// Blocks its thread for `takes`, then succeeds: with a plain sleep, or waiting through
/// ekbatan's blocking API.
struct SlowBlocking {
    name: String,
    takes: Duration,
    through_the_blocking_api: bool,
    at_once: Arc<AtOnce>,
}

impl EventHandler for SlowBlocking {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        let now = self.at_once.now.fetch_add(1, Ordering::SeqCst) + 1;
        self.at_once.most.fetch_max(now, Ordering::SeqCst);
        if self.through_the_blocking_api {
            ekbatan::blocking::block_on(tokio::time::sleep(self.takes));
        } else {
            std::thread::sleep(self.takes);
        }
        self.at_once.now.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

/// Counts its calls.
struct Quick<E> {
    name: String,
    calls: Arc<AtomicU32>,
    event: PhantomData<fn() -> E>,
}

impl<E> Quick<E> {
    fn new(name: &str) -> Self {
        Quick {
            name: name.to_owned(),
            calls: Arc::default(),
            event: PhantomData,
        }
    }
}

impl<E: ekbatan::AnyModelEvent + serde::de::DeserializeOwned + Send> AsyncEventHandler
    for Quick<E>
{
    type Event = E;

    fn name(&self) -> String {
        self.name.clone()
    }

    async fn handle(&self, _: EventEnvelope<E>) -> Result<(), Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }
}

/// Takes `takes`, under a limit of its own.
struct Patient {
    name: String,
    own: Option<Duration>,
    takes: Duration,
}

impl AsyncEventHandler for Patient {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.clone()
    }

    fn timeout(&self) -> Option<Duration> {
        self.own
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        tokio::time::sleep(self.takes).await;
        Ok(())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    Async,
    Blocking,
}

// ------------------------------------------------------------------------------ the fixture

const SHARDS: [ShardIdentifier; 2] = [GLOBAL, MEXICO];

struct Fixture {
    dialect: Dialect,
    cluster: Cluster,
    registry: AsyncDatabaseRegistry,
    executor: AsyncActionExecutor,
}

impl Fixture {
    async fn start(dialect: Dialect) -> Fixture {
        let cluster = start(dialect).await;
        let registry = cluster.registry().await;
        let wallets = Arc::new(WalletRepository::new(registry.clone()));
        let executor = AsyncActionExecutor::builder()
            .namespace("test.handler_timeout")
            .database_registry(registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(WalletCreateAction {
                        clock: Arc::new(SystemClock),
                    })
                    .with_action(WalletDepositMoneyAction {
                        wallet_repository: wallets.clone(),
                    })
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets)
                    .build(),
            )
            .build()
            .unwrap();
        Fixture {
            dialect,
            cluster,
            registry,
            executor,
        }
    }

    /// A name for this run's handler: `what`, then the database.
    fn named(&self, what: &str) -> String {
        format!("{what}-{:?}", self.dialect).to_lowercase()
    }

    async fn clean(&self) {
        for shard in SHARDS {
            for table in [
                eventlog_table(self.dialect, "event_notifications"),
                eventlog_table(self.dialect, "events"),
                "wallets".to_owned(),
            ] {
                self.cluster
                    .run_sql(shard, &format!("DELETE FROM {table}"))
                    .await;
            }
        }
    }

    async fn create(&self) -> Wallet {
        self.executor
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

    async fn deposit(&self, wallet: &Wallet) {
        self.executor
            .execute::<WalletDepositMoneyAction>(
                None,
                wallet_deposit_money_action::Params {
                    wallet_id: *wallet.id(),
                    amount: Decimal::ONE,
                    recipient: None,
                },
            )
            .await
            .unwrap();
    }

    /// `handler`'s one notification row.
    async fn row(&self, handler: &str) -> EventNotification {
        let mut rows = Vec::new();
        for shard in SHARDS {
            let mut db = self.registry.primary(shard).unwrap();
            rows.extend(
                EventNotificationRepository::find_all(&mut db)
                    .await
                    .unwrap()
                    .into_iter()
                    .filter(|n| n.handler_name == handler),
            );
        }
        assert_eq!(rows.len(), 1, "{handler}: {rows:?}");
        rows.remove(0)
    }

    fn fanout(&self, handlers: &EventHandlerRegistry) -> EventFanoutJob {
        EventFanoutJob::new(self.registry.clone(), handlers.clone())
    }

    fn handling(&self, handlers: &EventHandlerRegistry) -> EventHandlingJob {
        EventHandlingJob::new(self.registry.clone(), handlers.clone())
    }

    /// The handling job as an app builds it from its config file: `text` is the file, YAML or
    /// TOML by its `extension`.
    fn handling_from_file(
        &self,
        handlers: &EventHandlerRegistry,
        extension: &str,
        text: &str,
    ) -> EventHandlingJob {
        let config = load(&self.named(extension), extension, text);
        config.handling_job(self.handling(handlers))
    }

    fn jobs_pool(&self) -> ConnectionProvider {
        ConnectionProvider::from_config(&self.cluster.config(GLOBAL)).unwrap()
    }
}

/// `text` written as a config file and read back, as `EkbatanConfig::load` reads a file.
fn load(tag: &str, extension: &str, text: &str) -> LocalEventHandlerConfig {
    let path =
        Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("handler-timeout-{tag}.{extension}"));
    std::fs::write(&path, text).unwrap();
    let config = EkbatanConfig::load(&path).unwrap();
    LocalEventHandlerConfig::from_value(config.local_event_handler.as_ref().unwrap()).unwrap()
}

/// `work`, failing after 20 seconds rather than hanging.
async fn bounded<T>(work: impl Future<Output = T>) -> T {
    tokio::time::timeout(Duration::from_secs(20), work)
        .await
        .expect("done within 20 seconds")
}

/// Waits until `done`, at most 10 seconds.
async fn eventually(what: &str, mut done: impl FnMut() -> bool) {
    let until = std::time::Instant::now() + Duration::from_secs(10);
    while !done() {
        assert!(std::time::Instant::now() < until, "{what}: not within 10 s");
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn timeout_line(handler: &str, limit: &str, event_id: Uuid) -> (Level, String) {
    (
        Level::WARN,
        format!(
            "Handler '{handler}' timed out after {limit} while processing event {event_id} \
             (attempts=0)"
        ),
    )
}

// ------------------------------------------------------------------------------ the scenarios

async fn run(dialect: Dialect) {
    observe();
    let f = Fixture::start(dialect).await;
    let say = |case: &str| println!("[{dialect:?}] {case}");

    for kind in [Kind::Async, Kind::Blocking] {
        f.clean().await;
        past_its_limit_a_call_is_given_up_and_its_batch_saved(&f, kind).await;
        say(&format!(
            "{kind:?}: past its limit a call is given up on and its batch saved"
        ));
    }
    f.clean().await;
    a_handlers_own_limit_wins_over_the_jobs(&f).await;
    say("a handler's own limit wins over the job's");
    f.clean().await;
    switched_off_the_job_waits_as_before(&f, &f.named("off")).await;
    say("switched off, the job waits as before");
    f.clean().await;
    in_the_job_loop_a_stuck_handler_holds_back_nothing(&f).await;
    say("in the job loop a stuck handler holds back neither a later event nor stop()");
    f.clean().await;
    a_timed_out_call_past_its_window_expires(&f).await;
    say("a timed-out call past its window expires");
    zero_limits_are_refused(&f).await;
    say("zero limits are refused");
}

/// What one batch of `stuck`, `quick` and maybe `patient` came to.
struct Batch {
    took: Duration,
    stuck: EventNotification,
    quick: EventNotification,
    patient: Option<EventNotification>,
    /// The lines that name the event, after the round.
    lines: Vec<(Level, String)>,
    /// Whether the stop request reached the stuck call.
    stopped: bool,
}

/// One round over `stuck` (async or blocking), `quick` and, if named, `patient` (5 s of its own,
/// taking 2 s), all on one event, with the job's limit as `handling` sets it. Opens the gate
/// after, and checks that the late end of the stuck call says and writes nothing.
async fn one_batch(
    f: &Fixture,
    kind: Kind,
    names: (&str, &str, Option<&str>),
    handling: impl FnOnce(&EventHandlerRegistry) -> EventHandlingJob,
) -> Batch {
    let (stuck, quick, patient) = names;
    let gate = Gate::default();
    let _open = gate.opens_when_dropped();
    let (async_stuck, blocking_stuck) = (
        StuckAsync::new(stuck, None, &gate),
        StuckBlocking::new(stuck, &gate, true),
    );
    let (stopped, ended) = (async_stuck.stopped.clone(), blocking_stuck.ended.clone());
    let mut builder = EventHandlerRegistry::builder();
    builder = match kind {
        Kind::Async => builder.with_handler(async_stuck),
        Kind::Blocking => builder.with_handler(blocking_stuck),
    };
    builder = builder.with_handler(Quick::<WalletCreatedEvent>::new(quick));
    if let Some(patient) = patient {
        builder = builder.with_handler(Patient {
            name: patient.to_owned(),
            own: Some(Duration::from_secs(5)),
            takes: Duration::from_secs(2),
        });
    }
    let handlers = builder.build().unwrap();
    let handling = handling(&handlers);

    f.create().await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    let began = std::time::Instant::now();
    assert!(bounded(handling.drain_one_round()).await.unwrap());
    let took = began.elapsed();

    let stuck_row = f.row(stuck).await;
    let lines = lines_about(stuck_row.event_id);
    let stopped = match kind {
        Kind::Async => {
            // Dropped at its `.await` once the job gave up: a moment after the round.
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            while !stopped.load(Ordering::SeqCst) && std::time::Instant::now() < deadline {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            stopped.load(Ordering::SeqCst)
        }
        Kind::Blocking => {
            // Nothing can stop it: it is still at its gate.
            assert!(
                !ended.load(Ordering::SeqCst),
                "a blocking call runs on past its limit"
            );
            false
        }
    };

    // Let through, the stuck call ends - failing, if blocking - and says and writes nothing.
    gate.open();
    if kind == Kind::Blocking {
        eventually("the blocking call ends", || ended.load(Ordering::SeqCst)).await;
    }
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        lines_about(stuck_row.event_id),
        lines,
        "nothing more about the stuck call"
    );
    let later = f.row(stuck).await;
    assert_eq!(
        (later.state, later.attempts, later.updated_date),
        (stuck_row.state, stuck_row.attempts, stuck_row.updated_date),
        "its row as the job left it"
    );

    Batch {
        took,
        quick: f.row(quick).await,
        patient: match patient {
            Some(patient) => Some(f.row(patient).await),
            None => None,
        },
        stuck: stuck_row,
        lines,
        stopped,
    }
}

async fn past_its_limit_a_call_is_given_up_and_its_batch_saved(f: &Fixture, kind: Kind) {
    let (stuck, quick) = (
        f.named(&format!("stuck-{kind:?}")),
        f.named(&format!("quick-{kind:?}")),
    );
    // The limit from a YAML file, as an app reads it.
    let batch = one_batch(f, kind, (&stuck, &quick, None), |handlers| {
        f.handling_from_file(
            handlers,
            "yaml",
            "ekbatan:\n  local-event-handler:\n    handling-handler-timeout: PT1S\n",
        )
    })
    .await;

    assert!(
        batch.took >= Duration::from_secs(1) && batch.took < Duration::from_secs(4),
        "{:?}",
        batch.took
    );
    assert_eq!((batch.stuck.state, batch.stuck.attempts), (Failed, 1));
    assert_eq!(
        batch.stuck.next_retry_at - batch.stuck.updated_date,
        TimeDelta::seconds(30)
    );
    assert_eq!((batch.quick.state, batch.quick.attempts), (Succeeded, 1));
    assert_eq!(
        batch.lines,
        [timeout_line(&stuck, "PT1S", batch.stuck.event_id)]
    );
    assert_eq!(batch.stopped, kind == Kind::Async);
    assert_eq!(
        (
            calls_timed(&stuck, "timed_out"),
            calls_timed(&stuck, "failed"),
            calls_timed(&stuck, "succeeded")
        ),
        (1, 0, 0)
    );
    assert_eq!(calls_timed(&quick, "succeeded"), 1);
}

async fn a_handlers_own_limit_wins_over_the_jobs(f: &Fixture) {
    // Longer: 5 s of its own, taking 2 s, under the job's 1 s.
    let patient = f.named("patient");
    let handlers = EventHandlerRegistry::builder()
        .with_handler(Patient {
            name: patient.clone(),
            own: Some(Duration::from_secs(5)),
            takes: Duration::from_secs(2),
        })
        .build()
        .unwrap();
    let handling = f
        .handling(&handlers)
        .handler_timeout(Duration::from_secs(1))
        .unwrap();
    f.create().await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    let began = std::time::Instant::now();
    bounded(handling.drain_one_round()).await.unwrap();
    let took = began.elapsed();
    assert!(
        took >= Duration::from_secs(2) && took < Duration::from_millis(4500),
        "{took:?}"
    );
    let row = f.row(&patient).await;
    assert_eq!(row.state, Succeeded);
    assert!(lines_about(row.event_id).is_empty());

    // Shorter: 1 s of its own, under the job's minute (left out).
    f.clean().await;
    let hasty = f.named("hasty");
    let gate = Gate::default();
    let _open = gate.opens_when_dropped();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(StuckAsync::new(&hasty, Some(Duration::from_secs(1)), &gate))
        .build()
        .unwrap();
    f.create().await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    let began = std::time::Instant::now();
    bounded(f.handling(&handlers).drain_one_round())
        .await
        .unwrap();
    let took = began.elapsed();
    assert!(
        took >= Duration::from_secs(1) && took < Duration::from_secs(4),
        "{took:?}"
    );
    let row = f.row(&hasty).await;
    assert_eq!((row.state, row.attempts), (Failed, 1));
    assert_eq!(
        lines_about(row.event_id),
        [timeout_line(&hasty, "PT1S", row.event_id)]
    );
}

/// What the round did with limits off.
struct Off {
    returned_before_release: bool,
    quick_after_release: EventNotificationState,
}

/// Switched off (from a TOML file), the round waits for the stuck call, though the handler has
/// a 1 s limit of its own and the job's is 1 s too; its batch is saved once the call ends.
async fn switched_off_the_job_waits_as_before(f: &Fixture, tag: &str) -> Off {
    let (stuck, quick) = (format!("stuck-{tag}"), format!("quick-{tag}"));
    let gate = Gate::default();
    let _open = gate.opens_when_dropped();
    let stuck_handler = StuckAsync::new(&stuck, Some(Duration::from_secs(1)), &gate);
    let stopped = stuck_handler.stopped.clone();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(stuck_handler)
        .with_handler(Quick::<WalletCreatedEvent>::new(&quick))
        .build()
        .unwrap();
    let handling = f.handling_from_file(
        &handlers,
        "toml",
        "[ekbatan.local-event-handler]\nhandling_handler_timeout = \"PT1S\"\n\
         handling_handler_timeout_enabled = false\n",
    );
    f.create().await;
    f.fanout(&handlers).drain_one_round().await.unwrap();

    let round = tokio::spawn(async move { handling.drain_one_round().await });
    tokio::time::sleep(Duration::from_secs(3)).await;
    let returned_before_release = round.is_finished();
    assert!(
        !returned_before_release,
        "the round waits for the stuck call"
    );
    assert_eq!(
        f.row(&quick).await.state,
        Pending,
        "the batch is saved once every call has ended"
    );
    gate.open();
    bounded(round).await.unwrap().unwrap();
    let (stuck_row, quick_row) = (f.row(&stuck).await, f.row(&quick).await);
    assert_eq!((stuck_row.state, stuck_row.attempts), (Succeeded, 1));
    assert_eq!(quick_row.state, Succeeded);
    assert!(lines_about(stuck_row.event_id).is_empty());
    assert!(!stopped.load(Ordering::SeqCst));
    Off {
        returned_before_release,
        quick_after_release: quick_row.state,
    }
}

/// Both jobs in a JobRegistry, as an app runs them, the handling job with a 1 s limit: a blocking
/// handler stuck on a wallet's creation holds back neither the deposit after it nor `stop()`.
async fn in_the_job_loop_a_stuck_handler_holds_back_nothing(f: &Fixture) -> bool {
    let (stuck, later) = (f.named("loop-stuck"), f.named("loop-later"));
    let gate = Gate::default();
    let _open = gate.opens_when_dropped();
    let stuck_handler = StuckBlocking::new(&stuck, &gate, false);
    let (stuck_calls, ended) = (stuck_handler.calls.clone(), stuck_handler.ended.clone());
    let later_handler = Quick::<WalletMoneyDepositedEvent>::new(&later);
    let later_calls = later_handler.calls.clone();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(stuck_handler)
        .with_handler(later_handler)
        .build()
        .unwrap();
    let jobs = JobRegistry::builder()
        .connection_provider(f.jobs_pool())
        .poll_interval(Duration::from_millis(100))
        .heartbeat_interval(Duration::from_millis(500))
        .with_job(f.fanout(&handlers).poll_delay(Duration::from_millis(100)))
        .with_job(
            f.handling(&handlers)
                .poll_delay(Duration::from_millis(100))
                .handler_timeout(Duration::from_secs(1))
                .unwrap(),
        )
        .build()
        .await
        .unwrap();
    jobs.start().await.unwrap();

    let wallet = f.create().await;
    eventually("the stuck handler is called", || {
        stuck_calls.load(Ordering::SeqCst) == 1
    })
    .await;
    f.deposit(&wallet).await;
    eventually("the later event is handled", || {
        later_calls.load(Ordering::SeqCst) == 1
    })
    .await;
    assert!(
        !ended.load(Ordering::SeqCst),
        "still stuck when the later event was handled"
    );

    let stopping = std::time::Instant::now();
    jobs.stop().await;
    let took = stopping.elapsed();
    assert!(took < Duration::from_secs(3), "stop() took {took:?}");
    assert!(!ended.load(Ordering::SeqCst), "still stuck after stop()");
    let row = f.row(&stuck).await;
    assert_eq!((row.state, row.attempts), (Failed, 1));
    assert_eq!(
        lines_about(row.event_id),
        [timeout_line(&stuck, "PT1S", row.event_id)]
    );
    assert_eq!(stuck_calls.load(Ordering::SeqCst), 1);
    gate.open();
    eventually("the stuck call ends", || ended.load(Ordering::SeqCst)).await;
    later_calls.load(Ordering::SeqCst) == 1
}

/// Timed out, with its retry (30 s on) past the 10 s window: expired at once, and discarded.
async fn a_timed_out_call_past_its_window_expires(f: &Fixture) {
    let stuck = f.named("expiring");
    let gate = Gate::default();
    let _open = gate.opens_when_dropped();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(StuckAsync::new(&stuck, None, &gate))
        .build()
        .unwrap();
    let handling = f
        .handling(&handlers)
        .handler_timeout(Duration::from_secs(1))
        .unwrap()
        .retention_window(Duration::from_secs(10));
    f.create().await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    bounded(handling.drain_one_round()).await.unwrap();
    let row = f.row(&stuck).await;
    assert_eq!((row.state, row.attempts), (Expired, 1));
    assert_eq!(
        lines_about(row.event_id),
        [
            timeout_line(&stuck, "PT1S", row.event_id),
            (
                Level::ERROR,
                format!(
                    "DISCARDED 1 event notification(s) for handler '{stuck}' - each exhausted \
                     the retention window after repeated handler failures (PT10S). These events \
                     will never be delivered. Example event: {} (attempts=0).",
                    row.event_id
                )
            )
        ]
    );
}

/// What the refusals said.
struct Refusals {
    global_zero: String,
    handler_zero: String,
}

/// Zero for the job is refused when set; written into a config by hand, when the job is run or
/// scheduled. A handler's own zero is refused when its registry is built.
async fn zero_limits_are_refused(f: &Fixture) -> Refusals {
    let handlers = EventHandlerRegistry::builder()
        .with_handler(Quick::<WalletCreatedEvent>::new(&f.named("zero")))
        .build()
        .unwrap();
    let global_zero = match f.handling(&handlers).handler_timeout(Duration::ZERO) {
        Err(Error::Invalid(message)) => message,
        other => panic!("not refused: {:?}", other.err()),
    };
    assert_eq!(global_zero, GLOBAL_ZERO);

    let by_hand = LocalEventHandlerConfig {
        handling_handler_timeout: Some(Duration::ZERO),
        ..LocalEventHandlerConfig::default()
    };
    match by_hand
        .handling_job(f.handling(&handlers))
        .drain_one_round()
        .await
    {
        Err(Error::Invalid(message)) => assert_eq!(message, GLOBAL_ZERO),
        other => panic!("not refused: {other:?}"),
    }
    let scheduled = JobRegistry::builder()
        .connection_provider(f.jobs_pool())
        .with_job(by_hand.handling_job(f.handling(&handlers)))
        .build()
        .await;
    match scheduled {
        Err(error) => assert!(error.to_string().contains(GLOBAL_ZERO), "{error}"),
        Ok(_) => panic!("a registry with a zero limit was built"),
    }

    let name = f.named("own-zero");
    let gate = Gate::default();
    let handler_zero = match EventHandlerRegistry::builder()
        .with_handler(StuckAsync::new(&name, Some(Duration::ZERO), &gate))
        .build()
    {
        Err(Error::Invalid(message)) => message,
        other => panic!("not refused: {:?}", other.err()),
    };
    assert_eq!(handler_zero, self::handler_zero(&name));
    Refusals {
        global_zero,
        handler_zero,
    }
}

// ------------------------------------------------------------------------------ the twin lines

/// `d` written as Java's `Duration.toString()` writes whole seconds.
fn iso(d: TimeDelta) -> String {
    let millis = d.num_milliseconds();
    if millis % 1000 == 0 {
        format!("PT{}S", millis / 1000)
    } else {
        format!("PT{}S", millis as f64 / 1000.0)
    }
}

/// The twin check's lines (docs/HANDLER-TIMEOUT-LEDGER.md), on PostgreSQL, as the real runs
/// give them. Written to `HANDLER_TIMEOUT_TWINS_OUT` when it names a file.
#[tokio::test(flavor = "multi_thread")]
async fn twin_lines_on_postgres() {
    observe();
    let f = Fixture::start(Dialect::Postgres).await;
    let mut lines = Vec::new();

    // stuck, quick and patient in one batch, under the job's 1 s: blocking, then async.
    let mut first: Option<Vec<String>> = None;
    let mut stopped = Vec::new();
    for kind in [Kind::Blocking, Kind::Async] {
        f.clean().await;
        let batch = one_batch(&f, kind, ("stuck", "quick", Some("patient")), |handlers| {
            f.handling(handlers)
                .handler_timeout(Duration::from_secs(1))
                .unwrap()
        })
        .await;
        let patient = batch.patient.expect("patient's row");
        let id = batch.stuck.event_id.to_string();
        let log = batch
            .lines
            .iter()
            .find(|(level, line)| *level == Level::WARN && line.contains("timed out"))
            .map(|(_, line)| line.replace(&id, "<id>"))
            .unwrap_or_default();
        let these = vec![
            format!("PROBE twin.round_seconds: {}", batch.took.as_secs()),
            format!(
                "PROBE twin.stuck: {} attempts={} retry_in={}",
                batch.stuck.state.as_str(),
                batch.stuck.attempts,
                iso(batch.stuck.next_retry_at - batch.stuck.updated_date)
            ),
            format!(
                "PROBE twin.quick: {} attempts={}",
                batch.quick.state.as_str(),
                batch.quick.attempts
            ),
            format!(
                "PROBE twin.patient: {} attempts={}",
                patient.state.as_str(),
                patient.attempts
            ),
            format!("PROBE twin.log: {log}"),
        ];
        match &first {
            None => first = Some(these),
            Some(first) => assert_eq!(first, &these, "blocking and async agree"),
        }
        stopped.push(format!(
            "PROBE twin.stuck_stopped({}): {}",
            format!("{kind:?}").to_lowercase(),
            if batch.stopped { "yes" } else { "no" }
        ));
    }
    lines.extend(first.unwrap());
    lines.extend(stopped);

    f.clean().await;
    let off = switched_off_the_job_waits_as_before(&f, "twin-off").await;
    lines.push(format!(
        "PROBE off.round_returned_before_release: {}",
        if off.returned_before_release {
            "yes"
        } else {
            "no"
        }
    ));
    lines.push(format!(
        "PROBE off.quick_after_release: {}",
        off.quick_after_release.as_str()
    ));

    f.clean().await;
    let handled = in_the_job_loop_a_stuck_handler_holds_back_nothing(&f).await;
    lines.push(format!(
        "PROBE later.new_event_handled_while_stuck: {}",
        if handled { "yes" } else { "no" }
    ));

    let refusals = zero_limits_are_refused(&f).await;
    lines.push(format!(
        "PROBE validate.global_zero: {}",
        refusals.global_zero
    ));
    // The ledger names the handler `stuck` in this line.
    let gate = Gate::default();
    let refused = match EventHandlerRegistry::builder()
        .with_handler(StuckAsync::new("stuck", Some(Duration::ZERO), &gate))
        .build()
    {
        Err(Error::Invalid(message)) => message,
        other => panic!("not refused: {:?}", other.err()),
    };
    assert_eq!(
        refusals.handler_zero,
        handler_zero(&f.named("own-zero")),
        "the same words"
    );
    lines.push(format!("PROBE validate.handler_zero: {refused}"));

    let config = load(
        "twin",
        "yaml",
        "ekbatan:\n  local-event-handler:\n    handling-handler-timeout: PT2S\n    \
         handling-handler-timeout-enabled: false\n",
    );
    lines.push(format!(
        "PROBE config.timeout: {}",
        iso(TimeDelta::from_std(config.handling_handler_timeout.unwrap()).unwrap())
    ));
    lines.push(format!(
        "PROBE config.enabled: {}",
        config.handling_handler_timeout_enabled.unwrap()
    ));

    let text = lines.join("\n") + "\n";
    print!("{text}");
    if let Ok(out) = std::env::var("HANDLER_TIMEOUT_TWINS_OUT") {
        std::fs::write(out, &text).unwrap();
    }
}
