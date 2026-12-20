//! The events twin check, this port's side: the scenarios of Java Ekbatan's probe
//! (`scripts/events-twins/java/EventsTwinProbe.java`), on PostgreSQL, MySQL and MariaDB, printing
//! the same `PROBE key: value` lines. Each run compares them with Java's, recorded in
//! `tests/fixtures/events-twins/java.<db>.out`; a difference fails the test unless
//! `known-differences.txt` lists it, with Rust's value and why.
//!
//! `scripts/events-twins/run.sh` runs Java's side again and this test against it:
//! `EVENTS_TWINS_JAVA_DIR` names the folder with Java's fresh lines, and `EVENTS_TWINS_OUT` a
//! folder for this side's lines.
//!
//! A test binary of its own: it installs the process's `tracing` subscriber and meter provider,
//! and runs one database at a time.

mod common;

use std::collections::BTreeMap;
use std::fmt::Display;
use std::sync::atomic::{AtomicI32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime, NaiveTime, TimeDelta, Utc};
use ekbatan::action::{
    ActionPlan, ActionRegistry, EmittedEvent, EventPersister, ExecutionConfiguration,
    SingleTableJsonEventPersister,
};
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncDistributedJob, AsyncTransactionManager,
};
use ekbatan::blocking::EventHandler;
use ekbatan::distributed_jobs::IntoSchedule;
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    AnyModelEvent, Clock, ConnectionProvider, Dialect, Error, Instant, Model, Persistable, action,
    action_params, model_event,
};
use ekbatan_test_support::VirtualClock;
use opentelemetry::global;
use opentelemetry_sdk::metrics::data::{AggregatedMetrics, MetricData};
use opentelemetry_sdk::metrics::{InMemoryMetricExporter, PeriodicReader, SdkMeterProvider};
use rust_decimal::Decimal;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{Cluster, GLOBAL, MEXICO, Server, start, start_one};

#[tokio::test(flavor = "multi_thread")]
async fn on_pg() {
    run(Dialect::Postgres, "pg").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql, "mysql").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb, "mariadb").await;
}

/// One database at a time: the log lines and metrics are the process's.
static SERIAL: Mutex<()> = Mutex::new(());

async fn run(dialect: Dialect, db: &'static str) {
    let _one_at_a_time = SERIAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    install_log_capture();
    LOGS.lock().unwrap().clear();
    let lines = Probe::start(dialect, db).await.run().await;
    if let Ok(dir) = std::env::var("EVENTS_TWINS_OUT") {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/rust.{db}.out"), lines.join("\n") + "\n").unwrap();
    }
    let java_dir = std::env::var("EVENTS_TWINS_JAVA_DIR")
        .ok()
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(|| format!("{}/tests/fixtures/events-twins", env!("CARGO_MANIFEST_DIR")));
    compare(db, &java_dir, &lines);
}

// ---------------------------------------------------------------------- comparing with Java

/// Every key either side printed must have the same value on both (`missing` when a side
/// didn't print it), unless `known-differences.txt` lists it for this database with Rust's
/// value: key, databases (`all` or e.g. `mysql,mariadb`), Rust's value, why; tab-separated.
/// A listed key whose difference is gone fails too, so the list only holds real differences.
/// Keys starting `java_only.` are Java's notes. All problems are reported at once.
fn compare(db: &str, java_dir: &str, rust: &[String]) {
    let java_text = std::fs::read_to_string(format!("{java_dir}/java.{db}.out"))
        .unwrap_or_else(|e| panic!("Java's lines for {db} in {java_dir}: {e}"));
    let known_text = std::fs::read_to_string(format!(
        "{}/tests/fixtures/events-twins/known-differences.txt",
        env!("CARGO_MANIFEST_DIR")
    ))
    .expect("known-differences.txt");
    let parse = |lines: &mut dyn Iterator<Item = &str>| {
        let mut map = BTreeMap::new();
        for line in lines {
            let line = line.strip_prefix("PROBE ").unwrap_or(line);
            let (key, value) = line
                .split_once(": ")
                .or_else(|| line.strip_suffix(':').map(|key| (key, "")))
                .unwrap_or_else(|| panic!("not a `key: value` line: {line}"));
            if !key.starts_with("java_only.") {
                map.insert(key.to_owned(), value.to_owned());
            }
        }
        map
    };
    let java = parse(&mut java_text.lines().filter(|l| l.starts_with("PROBE ")));
    let rust = parse(&mut rust.iter().map(String::as_str));
    let mut known: BTreeMap<String, String> = BTreeMap::new();
    for line in known_text.lines() {
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        let fields: Vec<&str> = line.split('\t').collect();
        assert!(
            fields.len() == 4,
            "known-differences.txt: key, databases, Rust's value, why (tab-separated): {line}"
        );
        if fields[1] == "all" || fields[1].split(',').any(|d| d == db) {
            let listed = known.insert(fields[0].to_owned(), fields[2].to_owned());
            assert!(
                listed.is_none(),
                "known-differences.txt lists {} twice for {db}",
                fields[0]
            );
        }
    }
    let mut problems = Vec::new();
    let keys: std::collections::BTreeSet<&String> = java.keys().chain(rust.keys()).collect();
    for key in keys {
        let java_value = java.get(key).map_or("missing", String::as_str);
        let rust_value = rust.get(key).map_or("missing", String::as_str);
        match known.remove(key) {
            None if rust_value == java_value => {}
            None => problems.push(format!("{key}\n    java: {java_value}\n    rust: {rust_value}")),
            Some(_) if rust_value == java_value => problems.push(format!(
                "{key}: listed as a difference, but Rust now prints Java's value: take it off the list"
            )),
            Some(listed) if listed == rust_value => {}
            Some(listed) => problems.push(format!(
                "{key}\n    java:   {java_value}\n    rust:   {rust_value}\n    listed: {listed}"
            )),
        }
    }
    for key in known.keys() {
        problems.push(format!(
            "{key}: listed as a difference, but neither side prints it"
        ));
    }
    assert!(
        problems.is_empty(),
        "{db}: {} difference(s) from Java:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

// ---------------------------------------------------------------------- logs

/// (scenario, level, message) of each line the local event handler logged.
static LOGS: Mutex<Vec<(String, String, String)>> = Mutex::new(Vec::new());
static SCENARIO: Mutex<String> = Mutex::new(String::new());

struct Capture {
    next_span: AtomicU64,
}

impl Subscriber for Capture {
    fn enabled(&self, metadata: &Metadata<'_>) -> bool {
        metadata
            .target()
            .starts_with("ekbatan::local_event_handler")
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
        let scenario = SCENARIO.lock().unwrap().clone();
        LOGS.lock()
            .unwrap()
            .push((scenario, event.metadata().level().to_string(), message.0));
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

fn install_log_capture() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tracing::subscriber::set_global_default(Capture {
            next_span: AtomicU64::new(0),
        })
        .expect("the only subscriber");
    });
}

// ---------------------------------------------------------------------- the events

/// The model the handler-side events name; the probe writes their rows itself.
pub struct Widget;

#[model_event(Widget)]
pub struct WidgetCreatedEvent {
    pub name: String,
    pub color: String,
}

#[model_event(Widget)]
pub struct NoteCreatedEvent {
    pub widget_id: String,
    pub text: String,
}

/// A same-simple-name event, for the collision checks.
mod other {
    #[ekbatan::model_event(super::Widget)]
    pub struct WidgetCreatedEvent {}
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Color {
    Red,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Nested {
    pub amount: Decimal,
    pub currency: String,
}

/// Every kind of value an event field may hold: Java's `FormatsProbeEvent`, field for field.
#[model_event(Widget)]
pub struct FormatsProbeEvent {
    pub text: String,
    pub count: i64,
    pub ratio: f64,
    pub amount: Decimal,
    pub reference: Uuid,
    pub at: DateTime<Utc>,
    pub local_at: NaiveDateTime,
    pub at_utc_offset: DateTime<FixedOffset>,
    pub at_offset: DateTime<FixedOffset>,
    pub day: NaiveDate,
    pub clock: NaiveTime,
    pub color: Color,
    pub missing: Option<String>,
    pub tags: Vec<String>,
    pub nested: Nested,
    pub flag: bool,
    pub raw: Vec<u8>,
}

fn formats_event() -> FormatsProbeEvent {
    FormatsProbeEvent {
        text: "caf\u{e9} \u{20ac} </tag> \"q\" \\ \n \u{1}".to_owned(),
        count: 1_152_921_504_606_846_976,
        ratio: 0.1,
        amount: Decimal::new(1050, 2),
        reference: Uuid::parse_str("f47ac10b-58cc-4372-a567-0e02b2c3d479").unwrap(),
        at: "2025-01-01T00:00:00.120Z".parse().unwrap(),
        local_at: "2025-01-01T10:00:00.600".parse().unwrap(),
        at_utc_offset: DateTime::parse_from_rfc3339("2025-01-01T10:00:00Z").unwrap(),
        at_offset: DateTime::parse_from_rfc3339("2025-01-01T10:00:00.600+02:00").unwrap(),
        day: "2025-01-31".parse().unwrap(),
        clock: "10:15:30.600".parse().unwrap(),
        color: Color::Red,
        missing: None,
        tags: vec!["b".to_owned(), "a".to_owned()],
        nested: Nested {
            amount: Decimal::new(500, 2),
            currency: "EUR".to_owned(),
        },
        flag: true,
        raw: vec![1, 2, 0xff, 0x3e],
    }
}

#[action_params]
pub struct FormatsParams {
    pub kind: String,
    pub count: i32,
    pub amount: Decimal,
    pub local_at: NaiveDateTime,
    pub raw: Vec<u8>,
}

fn formats_params() -> FormatsParams {
    FormatsParams {
        kind: "probe".to_owned(),
        count: 5,
        amount: Decimal::new(150, 2),
        local_at: "2025-01-01T10:00:00.600".parse().unwrap(),
        raw: vec![1, 2, 0xff],
    }
}

// ---------------------------------------------------------------------- the actions

#[action_params]
pub struct AmountParams {
    pub amount: Decimal,
}

#[action_params]
pub struct WhyParams {
    pub why: String,
}

/// Deposits into the wallet it was handed (not one read from the database): Java's probe's
/// `WidgetRecolorAction`.
struct DepositHanded {
    handed: Arc<Mutex<Option<Wallet>>>,
}

#[action]
impl DepositHanded {
    async fn perform(&self, plan: &mut ActionPlan, params: &AmountParams) -> Result<Wallet, Error> {
        let wallet = self.handed.lock().unwrap().clone().expect("a wallet");
        plan.update(wallet.deposit(params.amount)?)
    }
}

/// Closes the wallet it was handed: Java's probe's `WidgetRenameAction`.
struct CloseHanded {
    handed: Arc<Mutex<Option<Wallet>>>,
}

#[action]
impl CloseHanded {
    async fn perform(&self, plan: &mut ActionPlan, _params: &WhyParams) -> Result<Wallet, Error> {
        let wallet = self.handed.lock().unwrap().clone().expect("a wallet");
        plan.update(wallet.close()?)
    }
}

/// Opens one wallet on each shard.
struct TwoShardCreate {
    clock: Arc<VirtualClock>,
}

#[action]
impl TwoShardCreate {
    async fn perform(&self, plan: &mut ActionPlan, _params: &WhyParams) -> Result<String, Error> {
        for shard in [GLOBAL, MEXICO] {
            plan.add(
                Wallet::create_wallet(
                    shard,
                    Uuid::new_v4(),
                    "EUR",
                    Decimal::ONE,
                    self.clock.instant(),
                )
                .build()?,
            )?;
        }
        Ok("ok".to_owned())
    }
}

/// Changes nothing.
struct NoOpAction;

#[action]
impl NoOpAction {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &WhyParams) -> Result<String, Error> {
        Ok("ok".to_owned())
    }
}

// ---------------------------------------------------------------------- the handlers

static CURRENT: AtomicI32 = AtomicI32::new(0);
static MAX: AtomicI32 = AtomicI32::new(0);

/// A recording handler, blocking as Java's are: "ok", "fail" (an `Err`), "error" (a panic) or
/// "slow" (400 ms).
struct Rec<E> {
    name: String,
    aliases: Vec<String>,
    mode: &'static str,
    received: Arc<Mutex<Vec<EventEnvelope<E>>>>,
    order: Arc<Mutex<Vec<String>>>,
}

impl<E> Clone for Rec<E> {
    fn clone(&self) -> Self {
        Rec {
            name: self.name.clone(),
            aliases: self.aliases.clone(),
            mode: self.mode,
            received: self.received.clone(),
            order: self.order.clone(),
        }
    }
}

fn rec<E>(name: &str, mode: &'static str) -> Rec<E> {
    rec_aliased(name, mode, &[])
}

fn rec_aliased<E>(name: &str, mode: &'static str, aliases: &[&str]) -> Rec<E> {
    Rec {
        name: name.to_owned(),
        aliases: aliases.iter().map(|a| (*a).to_owned()).collect(),
        mode,
        received: Arc::new(Mutex::new(Vec::new())),
        order: Arc::new(Mutex::new(Vec::new())),
    }
}

impl<E> Rec<E> {
    fn calls(&self) -> usize {
        self.received.lock().unwrap().len()
    }
}

impl<E: AnyModelEvent + DeserializeOwned + Send + Clone> EventHandler for Rec<E> {
    type Event = E;

    fn name(&self) -> String {
        self.name.clone()
    }

    fn aliases(&self) -> Vec<String> {
        self.aliases.clone()
    }

    fn handle(&self, envelope: EventEnvelope<E>) -> Result<(), Error> {
        self.order
            .lock()
            .unwrap()
            .push(envelope.model_id.clone().unwrap_or_default());
        self.received.lock().unwrap().push(envelope);
        match self.mode {
            "fail" => Err(Error::Unexpected("handler boom".to_owned())),
            "error" => panic!("error boom"),
            "slow" => {
                let now = CURRENT.fetch_add(1, Ordering::SeqCst) + 1;
                MAX.fetch_max(now, Ordering::SeqCst);
                std::thread::sleep(Duration::from_millis(400));
                CURRENT.fetch_sub(1, Ordering::SeqCst);
                Ok(())
            }
            _ => Ok(()),
        }
    }
}

/// Moves the clock on by 100 s, then fails.
struct Mover {
    clock: Arc<VirtualClock>,
}

impl EventHandler for Mover {
    type Event = WidgetCreatedEvent;

    fn name(&self) -> String {
        "mover".to_owned()
    }

    fn handle(&self, _: EventEnvelope<WidgetCreatedEvent>) -> Result<(), Error> {
        self.clock.advance(TimeDelta::seconds(100)).unwrap();
        Err(Error::Unexpected("moved".to_owned()))
    }
}

// ---------------------------------------------------------------------- helpers (Java's have the same)

fn t0() -> Instant {
    "2026-01-01T10:00:00Z".parse().unwrap()
}

fn secs(n: i64) -> TimeDelta {
    TimeDelta::seconds(n)
}

fn id(n: u64) -> Uuid {
    Uuid::parse_str(&format!("00000000-0000-0000-0000-{n:012}")).unwrap()
}

fn lbl(uuid: &str) -> String {
    format!("e{}", uuid[24..].parse::<u64>().unwrap())
}

fn ts(at: Instant) -> String {
    format!("'{}'", at.format("%Y-%m-%d %H:%M:%S"))
}

fn fmt(at: Instant) -> String {
    at.format("%Y-%m-%d %H:%M:%S").to_string()
}

/// A value as both sides print it: a timestamp as `yyyy-MM-dd HH:mm:ss[.ffffff]`.
fn norm(value: Option<String>) -> String {
    let Some(value) = value else {
        return "null".to_owned();
    };
    let shape = value.len() >= 19 && value.as_bytes()[10] == b' '
        || value.len() >= 19 && value.as_bytes()[10] == b'T';
    if shape {
        let spaced = value.replacen('T', " ", 1);
        let parsed = NaiveDateTime::parse_from_str(&spaced, "%Y-%m-%d %H:%M:%S%.f")
            .or_else(|_| NaiveDateTime::parse_from_str(&spaced, "%Y-%m-%d %H:%M:%S"));
        if let Ok(at) = parsed {
            let micros = at.and_utc().timestamp_subsec_micros();
            let base = at.format("%Y-%m-%d %H:%M:%S").to_string();
            return if micros == 0 {
                base
            } else {
                format!("{base}.{micros:06}")
            };
        }
    }
    value
}

fn at(normalized: &str) -> Instant {
    NaiveDateTime::parse_from_str(normalized, "%Y-%m-%d %H:%M:%S")
        .unwrap()
        .and_utc()
}

fn bool_sql(expression: &str) -> String {
    format!("CASE WHEN {expression} THEN 'true' ELSE 'false' END")
}

fn widget_payload(n: u64, extra: &str) -> String {
    format!(r#"{{"modelId":"m-{n}","modelName":"Widget","name":"name-{n}","color":"red"{extra}}}"#)
}

fn note_payload(n: u64) -> String {
    format!(r#"{{"modelId":"m-{n}","modelName":"Note","widgetId":"w-{n}","text":"t-{n}"}}"#)
}

const EV: &str = "eventlog.events";
const NT: &str = "eventlog.event_notifications";

fn event_sql(n: u64, event_type: Option<&str>, date: Instant, payload: Option<&str>) -> String {
    let quote = |v: Option<String>| v.map_or("NULL".to_owned(), |v| format!("'{v}'"));
    format!(
        "INSERT INTO {EV} (id, namespace, action_id, action_name, action_params, started_date, \
         completion_date, model_id, model_type, event_type, payload, event_date, delivered) VALUES \
         ('{}', 'ns', '{}', 'SomeAction', '{{\"k\":\"v\"}}', {d}, {d}, {}, {}, {}, {}, {d}, FALSE)",
        id(n),
        id(1000 + n),
        quote(event_type.map(|_| format!("m-{n}"))),
        quote(event_type.map(|_| "Widget".to_owned())),
        quote(event_type.map(str::to_owned)),
        quote(payload.map(str::to_owned)),
        d = ts(date),
    )
}

fn notif_sql(
    n: u64,
    event_n: u64,
    handler: &str,
    next_retry: Instant,
    event_date: Instant,
) -> String {
    format!(
        "INSERT INTO {NT} (id, event_id, handler_name, namespace, action_id, action_name, \
         action_params, started_date, completion_date, model_id, model_type, event_type, payload, \
         event_date, state, attempts, next_retry_at, created_date, updated_date) VALUES ('{}', \
         '{}', '{handler}', 'ns', '{}', 'SomeAction', '{{}}', {e}, {e}, 'm-{event_n}', 'Widget', \
         'WidgetCreatedEvent', '{}', {e}, 'PENDING', 0, {}, {e}, {e})",
        id(500 + n),
        id(event_n),
        id(1000 + event_n),
        widget_payload(event_n, ""),
        ts(next_retry),
        e = ts(event_date),
    )
}

const NCOLS: &str =
    "event_id, handler_name, state, attempts, next_retry_at, created_date, updated_date";

/// Java's `err`: "ok", or "refused: " and the error.
fn err<T>(result: Result<T, Error>) -> String {
    match result {
        Ok(_) => "ok".to_owned(),
        Err(e) => format!("refused: {e}"),
    }
}

fn list<T: Display>(items: impl IntoIterator<Item = T>) -> String {
    let items: Vec<String> = items.into_iter().map(|i| i.to_string()).collect();
    format!("[{}]", items.join(", "))
}

#[derive(Clone, Copy)]
enum On {
    S0,
    S1,
    Replica,
}

struct Probe {
    dialect: Dialect,
    cluster: Cluster,
    /// Shard 0's replica: a database of the same server on PostgreSQL, a server of its own on
    /// MySQL and MariaDB (their eventlog is a database of the server).
    replica: Arc<Server>,
    replica_database: String,
    reg: AsyncDatabaseRegistry,
    replica_reg: AsyncDatabaseRegistry,
    lines: Mutex<Vec<String>>,
}

impl Probe {
    async fn start(dialect: Dialect, _db: &str) -> Probe {
        let cluster = start(dialect).await;
        let (replica, replica_database) = match dialect {
            Dialect::Postgres => {
                cluster.run_sql(GLOBAL, "CREATE DATABASE replica_0").await;
                (cluster.shard(GLOBAL).server.clone(), "replica_0".to_owned())
            }
            _ => {
                let server = start_one(dialect).await;
                let database = server.first_database.to_owned();
                (Arc::new(server), database)
            }
        };
        let reg = cluster.registry().await;
        let replica_config = replica.config(&replica_database);
        Migrator::builder()
            .with_targets([Migrator::target(GLOBAL, replica_config.clone())])
            .locations([cluster.migrations()])
            .migrate()
            .await
            .expect("the replica migrates");
        let replica_reg = AsyncDatabaseRegistry::new(
            GLOBAL,
            [AsyncTransactionManager::new(
                GLOBAL,
                ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap(),
                Some(ConnectionProvider::from_config(&replica_config).unwrap()),
            )],
        )
        .unwrap();
        Probe {
            dialect,
            cluster,
            replica,
            replica_database,
            reg,
            replica_reg,
            lines: Mutex::new(Vec::new()),
        }
    }

    fn p(&self, key: &str, value: impl Display) {
        self.lines
            .lock()
            .unwrap()
            .push(format!("PROBE {key}: {value}"));
    }

    fn server(&self, on: On) -> (&Server, &str) {
        match on {
            On::S0 => {
                let s = self.cluster.shard(GLOBAL);
                (&s.server, &s.database)
            }
            On::S1 => {
                let s = self.cluster.shard(MEXICO);
                (&s.server, &s.database)
            }
            On::Replica => (&self.replica, &self.replica_database),
        }
    }

    async fn exec(&self, on: On, sql: &str) {
        let (server, database) = self.server(on);
        server.run_sql(database, sql).await;
    }

    async fn rows(&self, on: On, sql: &str) -> Vec<String> {
        let (server, database) = self.server(on);
        server
            .rows(database, sql)
            .await
            .into_iter()
            .map(|row| row.into_iter().map(norm).collect::<Vec<_>>().join(" | "))
            .collect()
    }

    async fn one(&self, on: On, sql: &str) -> String {
        self.rows(on, sql).await.remove(0)
    }

    fn json_text(&self, column: &str) -> String {
        match self.dialect {
            Dialect::Postgres => format!("{column}::text"),
            Dialect::MySql => format!("CAST({column} AS CHAR)"),
            _ => column.to_owned(),
        }
    }

    async fn event(
        &self,
        on: On,
        n: u64,
        event_type: Option<&str>,
        date: Instant,
        payload: Option<&str>,
    ) {
        self.exec(on, &event_sql(n, event_type, date, payload))
            .await;
    }

    async fn dump_notifs(&self, prefix: &str, on: On) {
        let all = self
            .rows(
                on,
                &format!("SELECT {NCOLS} FROM {NT} ORDER BY event_id, handler_name"),
            )
            .await;
        self.p(&format!("{prefix}.count"), all.len());
        for row in all {
            let (event, rest) = row.split_once(" | ").unwrap();
            let (handler, rest) = rest.split_once(" | ").unwrap();
            self.p(&format!("{prefix}.{}.{handler}", lbl(event)), rest);
        }
    }

    async fn state(&self, on: On, event_n: u64, handler: &str) -> String {
        let rows = self
            .rows(
                on,
                &format!(
                    "SELECT state, attempts, next_retry_at, updated_date FROM {NT} WHERE \
                     event_id = '{}' AND handler_name = '{handler}'",
                    id(event_n)
                ),
            )
            .await;
        rows.into_iter().next().unwrap_or_else(|| "none".to_owned())
    }

    async fn clean(&self) {
        for on in [On::S0, On::S1, On::Replica] {
            self.exec(on, &format!("DELETE FROM {NT}")).await;
            self.exec(on, &format!("DELETE FROM {EV}")).await;
        }
    }

    fn fanout(
        &self,
        reg: &AsyncDatabaseRegistry,
        handlers: &EventHandlerRegistry,
        clock: &Arc<VirtualClock>,
        batch: u64,
    ) -> EventFanoutJob {
        EventFanoutJob::new(reg.clone(), handlers.clone())
            .clock(clock.clone())
            .batch_size(batch)
    }

    fn handling_with(
        &self,
        reg: &AsyncDatabaseRegistry,
        handlers: &EventHandlerRegistry,
        clock: &Arc<VirtualClock>,
        batch: u64,
        retention: Duration,
        cap: Duration,
    ) -> EventHandlingJob {
        EventHandlingJob::new(reg.clone(), handlers.clone())
            .clock(clock.clone())
            .batch_size(batch)
            .retention_window(retention)
            .max_backoff_cap(cap)
    }

    fn handling(
        &self,
        handlers: &EventHandlerRegistry,
        clock: &Arc<VirtualClock>,
    ) -> EventHandlingJob {
        self.handling_with(
            &self.reg,
            handlers,
            clock,
            100,
            Duration::from_secs(7 * 24 * 3600),
            Duration::from_secs(300),
        )
    }

    async fn run(self) -> Vec<String> {
        self.clean().await;
        self.g_registry();
        self.clean().await;
        self.w_persister().await;
        self.clean().await;
        self.w_executor().await;
        self.clean().await;
        self.f_fanout_and_happy_path().await;
        self.clean().await;
        self.d_duplicates().await;
        self.clean().await;
        self.b_backoff_schedule().await;
        self.clean().await;
        self.x_expiry().await;
        self.clean().await;
        self.e_errors_missing_alias().await;
        self.clean().await;
        self.t_outcome_writes().await;
        self.clean().await;
        self.r_replica().await;
        self.clean().await;
        self.c_batches_concurrency_order().await;
        self.clean().await;
        self.j_jobs().await;
        self.clean().await;
        self.n_logs_and_metrics().await;
        self.lines.into_inner().unwrap()
    }

    // ------------------------------------------------------------------ registry (C4, C5)

    fn g_registry(&self) {
        let a = rec_aliased::<WidgetCreatedEvent>("a", "ok", &["a-old"]);
        self.p(
            "g.same_handler_twice",
            err(EventHandlerRegistry::builder()
                .with_handler(a.clone())
                .with_handler(a.clone())
                .build()),
        );
        self.p(
            "g.duplicate_name",
            err(EventHandlerRegistry::builder()
                .with_handler(a.clone())
                .with_handler(rec::<NoteCreatedEvent>("a", "ok"))
                .build()),
        );
        self.p(
            "g.alias_equals_other_name",
            err(EventHandlerRegistry::builder()
                .with_handler(a.clone())
                .with_handler(rec_aliased::<NoteCreatedEvent>("b", "ok", &["a"]))
                .build()),
        );
        self.p(
            "g.name_equals_other_alias",
            err(EventHandlerRegistry::builder()
                .with_handler(a.clone())
                .with_handler(rec::<NoteCreatedEvent>("a-old", "ok"))
                .build()),
        );
        self.p(
            "g.alias_equals_own_name",
            err(EventHandlerRegistry::builder()
                .with_handler(rec_aliased::<NoteCreatedEvent>("c", "ok", &["c"]))
                .build()),
        );
        self.p(
            "g.blank_alias",
            err(EventHandlerRegistry::builder()
                .with_handler(rec_aliased::<NoteCreatedEvent>("c", "ok", &[" "]))
                .build()),
        );
        self.p(
            "g.blank_name",
            err(EventHandlerRegistry::builder()
                .with_handler(rec::<NoteCreatedEvent>(" ", "ok"))
                .build()),
        );
        let collision = err(EventHandlerRegistry::builder()
            .with_handler(a.clone())
            .with_handler(rec::<other::WidgetCreatedEvent>("d", "ok"))
            .build());
        self.p(
            "g.simple_name_collision",
            &collision[..collision.find(" maps").unwrap_or(0)],
        );
        let r = EventHandlerRegistry::builder()
            .with_handler(a.clone())
            .with_handler(rec::<NoteCreatedEvent>("n1", "ok"))
            .with_handler(rec::<WidgetCreatedEvent>("a2", "ok"))
            .build()
            .unwrap();
        self.p("g.handled_event_types", list(r.handled_event_types()));
        self.p(
            "g.subscribers_widget",
            list(r.subscribers_for("WidgetCreatedEvent")),
        );
        self.p("g.subscribers_unknown", list(r.subscribers_for("Nope")));
    }

    // ------------------------------------------------------------------ writing: the persister

    async fn w_persister(&self) {
        let persister = SingleTableJsonEventPersister::new();
        let started: Instant = "2025-01-15T10:00:00.123456Z".parse().unwrap();
        let completed: Instant = "2025-01-15T10:00:01Z".parse().unwrap();
        let params = ekbatan::json::to_string(&formats_params()).unwrap();
        let event = formats_event();
        let persist = async |name: &str, params: &str, events: &[EmittedEvent<'_>], action: u64| {
            let manager = self.reg.transaction_manager(GLOBAL).unwrap();
            let mut tx = manager.begin().await.unwrap();
            let written = persister
                .persist_action_events(
                    &mut tx,
                    "probe.ns",
                    name,
                    started,
                    completed,
                    params,
                    events,
                    GLOBAL,
                    id(action),
                )
                .await;
            match written {
                Ok(()) => tx.commit().await.map(|_| ()),
                Err(e) => {
                    let _ = tx.rollback().await;
                    Err(e)
                }
            }
        };
        persist(
            "FormatsAction",
            &params,
            &[EmittedEvent {
                model_id: "m-1",
                model_name: "Widget",
                event: &event,
            }],
            900,
        )
        .await
        .unwrap();
        let ecols = "id, namespace, action_id, action_name, started_date, completion_date, \
                     model_id, model_type, event_type, event_date, ";
        let row = self
            .one(
                On::S0,
                &format!(
                    "SELECT {ecols}{}, {}, {} FROM {EV}",
                    bool_sql("delivered"),
                    self.json_text("action_params"),
                    self.json_text("payload")
                ),
            )
            .await;
        let row: Vec<&str> = row.split(" | ").collect();
        self.p(
            "w.persister.rows",
            self.one(On::S0, &format!("SELECT count(*) FROM {EV}"))
                .await,
        );
        self.p("w.persister.id_version", &row[0][14..15]);
        let names = [
            "namespace",
            "action_id",
            "action_name",
            "started_date",
            "completion_date",
            "model_id",
            "model_type",
            "event_type",
            "event_date",
            "delivered",
            "action_params",
            "payload",
        ];
        for (i, name) in names.iter().enumerate() {
            self.p(&format!("w.persister.{name}"), row[i + 1]);
        }
        let payload = self
            .one(
                On::S0,
                &format!("SELECT {} FROM {EV}", self.json_text("payload")),
            )
            .await;
        let back: Result<FormatsProbeEvent, _> = serde_json::from_str(&payload);
        let read_back = match back {
            Ok(back) => {
                let sent = formats_event();
                list([
                    back.text == sent.text,
                    back.count == sent.count,
                    back.ratio == sent.ratio,
                    back.amount == sent.amount,
                    back.reference == sent.reference,
                    back.at == sent.at,
                    back.local_at == sent.local_at,
                    back.at_utc_offset == sent.at_utc_offset,
                    back.at_offset == sent.at_offset,
                    back.day == sent.day,
                    back.clock == sent.clock,
                    back.color == sent.color,
                    back.missing.is_none(),
                    back.tags == sent.tags,
                    back.nested.amount == sent.nested.amount,
                    back.flag == sent.flag,
                    back.raw == sent.raw,
                ])
            }
            Err(e) => format!("unreadable: {e}"),
        };
        self.p("w.persister.read_back_equal", read_back);

        // An action that emitted nothing: one row with no event.
        self.clean().await;
        persist("NoOpAction", &params, &[], 901).await.unwrap();
        let sentinel = self
            .one(
                On::S0,
                &format!(
                    "SELECT {ecols}{}, {}, CASE WHEN payload IS NULL THEN 'null' ELSE 'set' END \
                     FROM {EV}",
                    bool_sql("delivered"),
                    self.json_text("action_params"),
                ),
            )
            .await;
        let sentinel: Vec<&str> = sentinel.split(" | ").collect();
        for (i, name) in names.iter().enumerate() {
            self.p(&format!("w.sentinel.{name}"), sentinel[i + 1]);
        }

        // Refusals.
        let created = WidgetCreatedEvent {
            name: "n".to_owned(),
            color: "c".to_owned(),
        };
        let colliding = other::WidgetCreatedEvent {};
        let collision = err(persist(
            "CollisionAction",
            &params,
            &[
                EmittedEvent {
                    model_id: "w",
                    model_name: "Widget",
                    event: &created,
                },
                EmittedEvent {
                    model_id: "x",
                    model_name: "Widget",
                    event: &colliding,
                },
            ],
            902,
        )
        .await);
        self.p(
            "w.refused.simple_name_collision",
            &collision[..collision.find(" maps").unwrap_or(0)],
        );
        self.p(
            "w.refused.list_params",
            err(persist("ListParams", r#"["a"]"#, &[], 903).await),
        );
        self.p(
            "w.refused.scalar_params",
            err(persist("ScalarParams", r#""text""#, &[], 904).await),
        );
        self.p(
            "w.refused.rows_written",
            self.one(On::S0, &format!("SELECT count(*) FROM {EV}"))
                .await,
        );
    }

    // ------------------------------------------------------------------ writing: the executor

    async fn w_executor(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let first: Arc<Mutex<Option<Wallet>>> = Arc::new(Mutex::new(None));
        let second: Arc<Mutex<Option<Wallet>>> = Arc::new(Mutex::new(None));
        let wallets = Arc::new(WalletRepository::new(self.reg.clone()));
        let executor = AsyncActionExecutor::builder()
            .namespace("probe.ns")
            .database_registry(self.reg.clone())
            .clock(clock.clone())
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets)
                    .build(),
            )
            .action_registry(
                ActionRegistry::builder()
                    .with_action(WalletCreateAction {
                        clock: clock.clone(),
                    })
                    .with_action(DepositHanded {
                        handed: first.clone(),
                    })
                    .with_action(CloseHanded {
                        handed: second.clone(),
                    })
                    .with_action(TwoShardCreate {
                        clock: clock.clone(),
                    })
                    .with_action(NoOpAction)
                    .build(),
            )
            .build()
            .unwrap();
        let create = |name: &str| wallet_create_action::Params {
            country_code: None,
            owner_id: Uuid::new_v4(),
            currency: name[..3].to_uppercase(),
            initial_balance: Decimal::ONE,
        };

        // W1: one created model, one row.
        let created: Wallet = executor
            .execute::<WalletCreateAction>(None, create("alpha"))
            .await
            .unwrap();
        let r = self
            .one(
                On::S0,
                &format!(
                    "SELECT id, namespace, action_id, action_name, started_date, \
                     completion_date, model_id, model_type, event_type, event_date, {}, {} FROM {EV}",
                    bool_sql("delivered"),
                    self.json_text("payload")
                ),
            )
            .await;
        let r: Vec<&str> = r.split(" | ").collect();
        self.p(
            "w.executor.rows",
            self.one(On::S0, &format!("SELECT count(*) FROM {EV}"))
                .await,
        );
        self.p("w.executor.id_version", &r[0][14..15]);
        self.p("w.executor.namespace", r[1]);
        self.p("w.executor.action_id_version", &r[2][14..15]);
        self.p(
            "w.executor.action_name_is_the_action_type",
            r[3] == "WalletCreateAction",
        );
        self.p("w.executor.started_date", r[4]);
        self.p("w.executor.completion_date", r[5]);
        self.p(
            "w.executor.model_id_is_the_model_id",
            r[6] == created.id().to_string(),
        );
        self.p("w.executor.model_type_is_the_model_type", r[7] == "Wallet");
        self.p(
            "w.executor.event_type_is_the_event_type",
            r[8] == "WalletCreatedEvent",
        );
        self.p("w.executor.event_date", r[9]);
        self.p("w.executor.delivered", r[10]);
        let payload: serde_json::Value = serde_json::from_str(r[11]).unwrap();
        self.p(
            "w.executor.payload_model_id_is_the_model_id",
            payload["modelId"] == created.id().to_string(),
        );
        self.p(
            "w.executor.payload_model_name_is_the_model_type",
            payload["modelName"] == "Wallet",
        );
        self.p("w.executor.returned_model_events", created.events().len());

        // W2: an action that changes nothing writes one row with no event.
        self.clean().await;
        executor
            .execute::<NoOpAction>(
                None,
                WhyParams {
                    why: "nothing".to_owned(),
                },
            )
            .await
            .unwrap();
        self.p(
            "w.noop.rows",
            list(
                self.rows(
                    On::S0,
                    &format!(
                        "SELECT count(*), {}, {} FROM {EV}",
                        bool_sql("min(model_id) IS NULL"),
                        bool_sql("min(event_type) IS NULL")
                    ),
                )
                .await,
            ),
        );

        // W3: one action on two shards: one action id.
        self.clean().await;
        executor
            .execute_with::<TwoShardCreate>(
                None,
                WhyParams {
                    why: "both".to_owned(),
                },
                &ExecutionConfiguration::builder().allow_cross_shard(true),
            )
            .await
            .unwrap();
        let a0 = self
            .rows(On::S0, &format!("SELECT action_id FROM {EV}"))
            .await;
        let a1 = self
            .rows(On::S1, &format!("SELECT action_id FROM {EV}"))
            .await;
        self.p("w.cross_shard.rows", format!("{},{}", a0.len(), a1.len()));
        self.p("w.cross_shard.one_action_id", a0 == a1);

        // W8: a model an action returned, handed to the next action.
        self.clean().await;
        let start: Wallet = executor
            .execute::<WalletCreateAction>(None, create("w8x"))
            .await
            .unwrap();
        *first.lock().unwrap() = Some(start);
        let deposited: Wallet = executor
            .execute::<DepositHanded>(
                None,
                AmountParams {
                    amount: Decimal::TEN,
                },
            )
            .await
            .unwrap();
        self.p("w.reuse.first_returned_events", deposited.events().len());
        self.exec(On::S0, &format!("DELETE FROM {EV}")).await;
        *second.lock().unwrap() = Some(deposited);
        let closed: Wallet = executor
            .execute::<CloseHanded>(
                None,
                WhyParams {
                    why: "reuse".to_owned(),
                },
            )
            .await
            .unwrap();
        let written = self
            .rows(
                On::S0,
                &format!("SELECT event_type FROM {EV} ORDER BY event_type"),
            )
            .await;
        let mut roles: Vec<String> = written
            .into_iter()
            .map(|t| match t.as_str() {
                "WalletCreatedEvent" => "created".to_owned(),
                "WalletMoneyDepositedEvent" => "first".to_owned(),
                "WalletClosedEvent" => "second".to_owned(),
                _ => t,
            })
            .collect();
        roles.sort();
        self.p("w.reuse.second_action_rows", list(roles));
        self.p("w.reuse.second_returned_events", closed.events().len());
    }

    // ------------------------------------------------------------------ fan-out and a happy path

    async fn f_fanout_and_happy_path(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let email = rec::<WidgetCreatedEvent>("email", "ok");
        let indexer = rec::<WidgetCreatedEvent>("indexer", "ok");
        let hr = EventHandlerRegistry::builder()
            .with_handler(email.clone())
            .with_handler(indexer.clone())
            .build()
            .unwrap();
        let t0 = t0();
        self.event(
            On::S0,
            1,
            Some("WidgetCreatedEvent"),
            t0 - secs(300),
            Some(&widget_payload(1, "")),
        )
        .await;
        self.event(
            On::S0,
            2,
            Some("WidgetCreatedEvent"),
            t0 - secs(600),
            Some(&widget_payload(2, "")),
        )
        .await;
        self.event(
            On::S0,
            3,
            Some("NoteCreatedEvent"),
            t0 - secs(420),
            Some(&note_payload(3)),
        )
        .await;
        self.event(On::S0, 4, None, t0 - secs(60), None).await;
        self.event(
            On::S1,
            5,
            Some("WidgetCreatedEvent"),
            t0 - secs(180),
            Some(&widget_payload(5, "")),
        )
        .await;
        self.event(
            On::S0,
            6,
            Some("WidgetCreatedEvent"),
            t0 - secs(200),
            Some(&widget_payload(6, ",\"extra\":1")),
        )
        .await;

        let fj = self.fanout(&self.reg, &hr, &clock, 200);
        self.p("f.round1.any", show(fj.drain_one_round().await));
        for on in [On::S0, On::S1] {
            for r in self
                .rows(
                    on,
                    &format!("SELECT id, {} FROM {EV} ORDER BY id", bool_sql("delivered")),
                )
                .await
            {
                let (event, delivered) = r.split_once(" | ").unwrap();
                self.p(&format!("f.delivered.{}", lbl(event)), delivered);
            }
        }
        self.dump_notifs("f.s0", On::S0).await;
        self.dump_notifs("f.s1", On::S1).await;
        let mut mismatch = 0;
        for col in [
            "namespace",
            "action_id",
            "action_name",
            "started_date",
            "completion_date",
            "model_id",
            "model_type",
            "event_type",
            "event_date",
        ] {
            mismatch += self
                .one(
                    On::S0,
                    &format!(
                        "SELECT count(*) FROM {NT} n JOIN {EV} e ON e.id = n.event_id WHERE NOT \
                         (n.{col} = e.{col})"
                    ),
                )
                .await
                .parse::<i64>()
                .unwrap();
        }
        for col in ["action_params", "payload"] {
            for r in self
                .rows(
                    On::S0,
                    &format!(
                        "SELECT {}, {} FROM {NT} n JOIN {EV} e ON e.id = n.event_id",
                        self.json_text(&format!("n.{col}")),
                        self.json_text(&format!("e.{col}"))
                    ),
                )
                .await
            {
                let (n, e) = r.split_once(" | ").unwrap();
                let n: serde_json::Value = serde_json::from_str(n).unwrap();
                let e: serde_json::Value = serde_json::from_str(e).unwrap();
                if n != e {
                    mismatch += 1;
                }
            }
        }
        self.p("f.copied_mismatch", mismatch);

        self.p("f.round2.any", show(fj.drain_one_round().await));
        self.exec(
            On::S0,
            &format!("UPDATE {EV} SET delivered = FALSE WHERE id = '{}'", id(1)),
        )
        .await;
        let refanout = fj.drain_one_round().await;
        if let Ok(any) = &refanout {
            self.p("f.refanout.any", any);
        }
        self.p("f.refanout.outcome", err(refanout));
        self.p(
            "f.refanout.count",
            self.one(On::S0, &format!("SELECT count(*) FROM {NT}"))
                .await,
        );
        self.p(
            "f.refanout.e1_delivered",
            self.one(
                On::S0,
                &format!(
                    "SELECT {} FROM {EV} WHERE id = '{}'",
                    bool_sql("delivered"),
                    id(1)
                ),
            )
            .await,
        );

        clock.pause_at(t0);
        let hj = self.handling(&hr, &clock);
        self.p("f.handle1.any", show(hj.drain_one_round().await));
        self.dump_notifs("f.after.s0", On::S0).await;
        self.dump_notifs("f.after.s1", On::S1).await;
        for h in [&email, &indexer] {
            let mut lines: Vec<String> = h
                .received
                .lock()
                .unwrap()
                .iter()
                .map(|e| {
                    let params: serde_json::Value = serde_json::from_str(&e.action_params).unwrap();
                    format!(
                        "{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}/{}",
                        lbl(&e.event_id.to_string()),
                        e.model_id.as_deref().unwrap_or("null"),
                        e.model_type.as_deref().unwrap_or("null"),
                        e.event.name,
                        e.event.color,
                        e.namespace,
                        &e.action_id.to_string()[24..],
                        e.action_name,
                        params,
                        fmt(e.event_date),
                        fmt(e.started_date),
                        fmt(e.completion_date)
                    )
                })
                .collect();
            lines.sort();
            self.p(&format!("f.received.{}", h.name), list(lines));
        }
        self.p("f.handle2.any", show(hj.drain_one_round().await));

        let audit = rec::<NoteCreatedEvent>("note-audit", "ok");
        let hr2 = EventHandlerRegistry::builder()
            .with_handler(email.clone())
            .with_handler(indexer.clone())
            .with_handler(audit.clone())
            .build()
            .unwrap();
        self.p(
            "f.late.any",
            show(
                self.fanout(&self.reg, &hr2, &clock, 200)
                    .drain_one_round()
                    .await,
            ),
        );
        self.p(
            "f.late.e3_delivered",
            self.one(
                On::S0,
                &format!(
                    "SELECT {} FROM {EV} WHERE id = '{}'",
                    bool_sql("delivered"),
                    id(3)
                ),
            )
            .await,
        );
        self.p("f.late.e3_row", self.state(On::S0, 3, "note-audit").await);
        self.p(
            "f.late.e4_sentinel_delivered",
            self.one(
                On::S0,
                &format!(
                    "SELECT {} FROM {EV} WHERE id = '{}'",
                    bool_sql("delivered"),
                    id(4)
                ),
            )
            .await,
        );
        self.handling(&hr2, &clock).drain_one_round().await.unwrap();
        let received: Vec<String> = audit
            .received
            .lock()
            .unwrap()
            .iter()
            .map(|e| format!("{}/{}", e.event.widget_id, e.event.text))
            .collect();
        self.p("f.late.audit_received", list(received));
    }

    // ------------------------------------------------------------------ duplicates (C2)

    async fn d_duplicates(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let hr = EventHandlerRegistry::builder()
            .with_handler(rec::<WidgetCreatedEvent>("email", "ok"))
            .build()
            .unwrap();
        let t0 = t0();
        self.event(
            On::S0,
            1,
            Some("WidgetCreatedEvent"),
            t0,
            Some(&widget_payload(1, "")),
        )
        .await;
        self.event(
            On::S0,
            2,
            Some("WidgetCreatedEvent"),
            t0,
            Some(&widget_payload(2, "")),
        )
        .await;
        self.exec(On::S0, &notif_sql(1, 1, "email", t0, t0)).await;
        let existing = self
            .fanout(&self.reg, &hr, &clock, 200)
            .drain_one_round()
            .await;
        if let Ok(any) = &existing {
            self.p("d.existing.any", any);
        }
        self.p("d.existing.outcome", err(existing));
        self.p(
            "d.existing.count",
            self.one(On::S0, &format!("SELECT count(*) FROM {NT}"))
                .await,
        );
        self.p(
            "d.existing.undelivered",
            self.one(
                On::S0,
                &format!("SELECT count(*) FROM {EV} WHERE NOT (delivered)"),
            )
            .await,
        );
        self.clean().await;
        for i in 1..=50 {
            self.event(
                On::S0,
                i,
                Some("WidgetCreatedEvent"),
                t0,
                Some(&widget_payload(i, "")),
            )
            .await;
        }
        let one = self.fanout(&self.reg, &hr, &clock, 200);
        let two = self.fanout(&self.reg, &hr, &clock, 200);
        let _ = tokio::join!(one.drain_one_round(), two.drain_one_round());
        self.p(
            "d.concurrent.then_one_more_round",
            err(one.drain_one_round().await),
        );
        self.p(
            "d.concurrent.count",
            self.one(On::S0, &format!("SELECT count(*) FROM {NT}"))
                .await,
        );
        self.p(
            "d.concurrent.undelivered",
            self.one(
                On::S0,
                &format!("SELECT count(*) FROM {EV} WHERE NOT (delivered)"),
            )
            .await,
        );
    }

    // ------------------------------------------------------------------ backoff (C6)

    async fn b_backoff_schedule(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let failing = rec::<WidgetCreatedEvent>("failing", "fail");
        let hr = EventHandlerRegistry::builder()
            .with_handler(failing.clone())
            .build()
            .unwrap();
        let t0 = t0();
        self.event(
            On::S0,
            1,
            Some("WidgetCreatedEvent"),
            t0,
            Some(&widget_payload(1, "")),
        )
        .await;
        self.fanout(&self.reg, &hr, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.p("b.initial", self.state(On::S0, 1, "failing").await);
        let hj = self.handling(&hr, &clock);
        for step in 1..=8 {
            let state = self.state(On::S0, 1, "failing").await;
            let mut next_retry = at(state.split(" | ").nth(2).unwrap());
            if next_retry < t0 {
                next_retry = t0;
            }
            clock.pause_at(next_retry - secs(1));
            self.p(
                &format!("b.step{step}.early_any"),
                show(hj.drain_one_round().await),
            );
            clock.pause_at(next_retry);
            self.p(
                &format!("b.step{step}.any"),
                show(hj.drain_one_round().await),
            );
            let state = self.state(On::S0, 1, "failing").await;
            let st: Vec<&str> = state.split(" | ").collect();
            self.p(
                &format!("b.step{step}"),
                format!(
                    "{} attempts={} delay={}s updated={}",
                    st[0],
                    st[1],
                    (at(st[2]) - next_retry).num_seconds(),
                    st[3]
                ),
            );
        }
        self.p("b.calls", failing.calls());
    }

    // ------------------------------------------------------------------ expiry (C7, C8)

    async fn x_expiry(&self) {
        let retention = Duration::from_secs(600);
        let cap = Duration::from_secs(300);
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let t0 = t0();
        let failing = rec::<WidgetCreatedEvent>("failing", "fail");
        let hr = EventHandlerRegistry::builder()
            .with_handler(failing.clone())
            .build()
            .unwrap();
        self.event(
            On::S0,
            1,
            Some("WidgetCreatedEvent"),
            t0,
            Some(&widget_payload(1, "")),
        )
        .await;
        self.fanout(&self.reg, &hr, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        let hj = self.handling_with(&self.reg, &hr, &clock, 100, retention, cap);
        for step in 1..=8 {
            let state = self.state(On::S0, 1, "failing").await;
            let st0: Vec<&str> = state.split(" | ").collect();
            if st0[0] == "EXPIRED" {
                break;
            }
            let mut next_retry = at(st0[2]);
            if next_retry < t0 {
                next_retry = t0;
            }
            clock.pause_at(next_retry);
            hj.drain_one_round().await.unwrap();
            let state = self.state(On::S0, 1, "failing").await;
            let st: Vec<&str> = state.split(" | ").collect();
            self.p(
                &format!("x.step{step}"),
                format!(
                    "at=+{}s {} attempts={} next=+{}s calls={}",
                    (next_retry - t0).num_seconds(),
                    st[0],
                    st[1],
                    (at(st[2]) - t0).num_seconds(),
                    failing.calls()
                ),
            );
        }

        self.clean().await;
        let ok = rec::<WidgetCreatedEvent>("ok", "ok");
        let hr2 = EventHandlerRegistry::builder()
            .with_handler(ok.clone())
            .build()
            .unwrap();
        let window = TimeDelta::from_std(retention).unwrap();
        self.event(
            On::S0,
            11,
            Some("WidgetCreatedEvent"),
            t0 - window,
            Some(&widget_payload(11, "")),
        )
        .await;
        self.event(
            On::S0,
            12,
            Some("WidgetCreatedEvent"),
            t0 - window - secs(1),
            Some(&widget_payload(12, "")),
        )
        .await;
        self.event(
            On::S0,
            13,
            Some("WidgetCreatedEvent"),
            t0 - window + secs(1),
            Some(&widget_payload(13, "")),
        )
        .await;
        clock.pause_at(t0);
        self.fanout(&self.reg, &hr2, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.handling_with(&self.reg, &hr2, &clock, 100, retention, cap)
            .drain_one_round()
            .await
            .unwrap();
        self.p("x.boundary.exact", self.state(On::S0, 11, "ok").await);
        self.p(
            "x.boundary.one_second_older",
            self.state(On::S0, 12, "ok").await,
        );
        self.p(
            "x.boundary.one_second_younger",
            self.state(On::S0, 13, "ok").await,
        );
        let mut calls: Vec<String> = ok
            .received
            .lock()
            .unwrap()
            .iter()
            .map(|e| e.model_id.clone().unwrap_or_default())
            .collect();
        calls.sort();
        self.p("x.boundary.calls", list(calls));

        self.clean().await;
        let f2 = rec::<WidgetCreatedEvent>("failing", "fail");
        let hr3 = EventHandlerRegistry::builder()
            .with_handler(f2.clone())
            .build()
            .unwrap();
        self.event(
            On::S0,
            21,
            Some("WidgetCreatedEvent"),
            t0 - secs(590),
            Some(&widget_payload(21, "")),
        )
        .await;
        clock.pause_at(t0);
        self.fanout(&self.reg, &hr3, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.handling_with(&self.reg, &hr3, &clock, 100, retention, cap)
            .drain_one_round()
            .await
            .unwrap();
        self.p(
            "x.near_deadline.first_failure",
            self.state(On::S0, 21, "failing").await,
        );

        self.clean().await;
        let slow_clock = Arc::new(VirtualClock::new());
        slow_clock.pause_at(t0);
        let hr4 = EventHandlerRegistry::builder()
            .with_handler(Mover {
                clock: slow_clock.clone(),
            })
            .build()
            .unwrap();
        self.event(
            On::S0,
            31,
            Some("WidgetCreatedEvent"),
            t0 - secs(500),
            Some(&widget_payload(31, "")),
        )
        .await;
        self.fanout(&self.reg, &hr4, &slow_clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.handling_with(&self.reg, &hr4, &slow_clock, 100, retention, cap)
            .drain_one_round()
            .await
            .unwrap();
        self.p(
            "x.clock_after_handlers.row",
            self.state(On::S0, 31, "mover").await,
        );
    }

    // ------------------------------------------------------------------ errors, missing handler, aliases

    async fn e_errors_missing_alias(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let t0 = t0();
        let ok = rec::<WidgetCreatedEvent>("ok", "ok");
        let error = rec::<WidgetCreatedEvent>("error", "error");
        let fail = rec::<WidgetCreatedEvent>("fail", "fail");
        let ghost = rec::<WidgetCreatedEvent>("ghost", "ok");
        let hr = EventHandlerRegistry::builder()
            .with_handler(ok.clone())
            .with_handler(error.clone())
            .with_handler(fail.clone())
            .with_handler(ghost.clone())
            .build()
            .unwrap();
        self.event(
            On::S0,
            1,
            Some("WidgetCreatedEvent"),
            t0,
            Some(&widget_payload(1, "")),
        )
        .await;
        self.fanout(&self.reg, &hr, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        let without = EventHandlerRegistry::builder()
            .with_handler(ok.clone())
            .with_handler(error.clone())
            .with_handler(fail.clone())
            .build()
            .unwrap();
        let hj = self.handling(&without, &clock);
        self.p("e.round1.any", show(hj.drain_one_round().await));
        for h in ["ok", "error", "fail", "ghost"] {
            self.p(&format!("e.round1.{h}"), self.state(On::S0, 1, h).await);
        }
        clock.pause_at(t0 + secs(30));
        hj.drain_one_round().await.unwrap();
        for h in ["ok", "error", "fail", "ghost"] {
            self.p(&format!("e.round2.{h}"), self.state(On::S0, 1, h).await);
        }
        clock.pause_at(t0 + secs(90));
        hj.drain_one_round().await.unwrap();
        self.p("e.round3.ghost", self.state(On::S0, 1, "ghost").await);
        self.p(
            "e.calls",
            format!("{}/{}/{}", ok.calls(), error.calls(), fail.calls()),
        );

        self.clean().await;
        clock.pause_at(t0);
        let old = rec::<NoteCreatedEvent>("old-name", "ok");
        self.event(
            On::S0,
            2,
            Some("NoteCreatedEvent"),
            t0,
            Some(&note_payload(2)),
        )
        .await;
        self.fanout(
            &self.reg,
            &EventHandlerRegistry::builder()
                .with_handler(old)
                .build()
                .unwrap(),
            &clock,
            200,
        )
        .drain_one_round()
        .await
        .unwrap();
        let renamed = rec_aliased::<NoteCreatedEvent>("new-name", "ok", &["old-name"]);
        let hr2 = EventHandlerRegistry::builder()
            .with_handler(renamed.clone())
            .build()
            .unwrap();
        self.handling(&hr2, &clock).drain_one_round().await.unwrap();
        self.p("e.alias.old_row", self.state(On::S0, 2, "old-name").await);
        self.p("e.alias.calls", renamed.calls());
        self.event(
            On::S0,
            3,
            Some("NoteCreatedEvent"),
            t0,
            Some(&note_payload(3)),
        )
        .await;
        self.fanout(&self.reg, &hr2, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.p(
            "e.alias.new_rows",
            list(
                self.rows(
                    On::S0,
                    &format!("SELECT handler_name FROM {NT} WHERE event_id = '{}'", id(3)),
                )
                .await,
            ),
        );
    }

    // ------------------------------------------------------------------ outcome writes (C9)

    async fn t_outcome_writes(&self) {
        match self.dialect {
            Dialect::Postgres => {
                self.exec(
                    On::S0,
                    "CREATE OR REPLACE FUNCTION refuse_failed() RETURNS trigger AS $$ BEGIN IF \
                     NEW.state = 'FAILED' THEN RAISE EXCEPTION 'no FAILED allowed'; END IF; \
                     RETURN NEW; END $$ LANGUAGE plpgsql",
                )
                .await;
                self.exec(
                    On::S0,
                    &format!(
                        "CREATE TRIGGER refuse_failed BEFORE UPDATE ON {NT} FOR EACH ROW EXECUTE \
                         FUNCTION refuse_failed()"
                    ),
                )
                .await;
            }
            _ => {
                self.exec(
                    On::S0,
                    &format!(
                        "CREATE TRIGGER eventlog.refuse_failed BEFORE UPDATE ON {NT} FOR EACH ROW \
                         BEGIN IF NEW.state = 'FAILED' THEN SIGNAL SQLSTATE '45000' SET \
                         MESSAGE_TEXT = 'no FAILED allowed'; END IF; END"
                    ),
                )
                .await;
            }
        }
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let ok = rec::<WidgetCreatedEvent>("ok", "ok");
        let fail = rec::<WidgetCreatedEvent>("fail", "fail");
        let hr = EventHandlerRegistry::builder()
            .with_handler(ok.clone())
            .with_handler(fail.clone())
            .build()
            .unwrap();
        self.event(
            On::S0,
            3,
            Some("WidgetCreatedEvent"),
            t0(),
            Some(&widget_payload(3, "")),
        )
        .await;
        self.fanout(&self.reg, &hr, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        let threw = self.handling(&hr, &clock).drain_one_round().await.is_err();
        self.p("t.outcome_write_failed.threw", threw);
        let ok_row = self.state(On::S0, 3, "ok").await;
        self.p(
            "t.outcome_write_failed.ok_row",
            ok_row.split(" | ").next().unwrap(),
        );
        let fail_row = self.state(On::S0, 3, "fail").await;
        self.p(
            "t.outcome_write_failed.fail_row",
            fail_row.split(" | ").next().unwrap(),
        );
        let _ = self.handling(&hr, &clock).drain_one_round().await;
        self.p(
            "t.outcome_write_failed.ok_calls_after_two_rounds",
            ok.calls(),
        );
        let drop = if self.dialect == Dialect::Postgres {
            format!("DROP TRIGGER refuse_failed ON {NT}")
        } else {
            "DROP TRIGGER eventlog.refuse_failed".to_owned()
        };
        self.exec(On::S0, &drop).await;
    }

    // ------------------------------------------------------------------ the replica (C3)

    async fn r_replica(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let t0 = t0();
        let ok = rec::<WidgetCreatedEvent>("ok", "ok");
        let hr = EventHandlerRegistry::builder()
            .with_handler(ok.clone())
            .build()
            .unwrap();
        self.event(
            On::S0,
            1,
            Some("WidgetCreatedEvent"),
            t0,
            Some(&widget_payload(1, "")),
        )
        .await;
        self.p(
            "r.fanout.any",
            show(
                self.fanout(&self.replica_reg, &hr, &clock, 200)
                    .drain_one_round()
                    .await,
            ),
        );
        self.p(
            "r.fanout.primary_notifications",
            self.one(On::S0, &format!("SELECT count(*) FROM {NT}"))
                .await,
        );
        self.exec(
            On::Replica,
            &event_sql(
                2,
                Some("WidgetCreatedEvent"),
                t0,
                Some(&widget_payload(2, "")),
            ),
        )
        .await;
        let from_replica = self
            .fanout(&self.replica_reg, &hr, &clock, 200)
            .drain_one_round()
            .await;
        if let Ok(any) = &from_replica {
            self.p("r.fanout_from_replica.result", any);
        }
        self.p("r.fanout_from_replica.any", err(from_replica));
        self.p(
            "r.fanout_from_replica.primary_notifications",
            list(
                self.rows(
                    On::S0,
                    &format!("SELECT event_id FROM {NT} ORDER BY event_id"),
                )
                .await,
            ),
        );
        self.exec(On::S0, &format!("DELETE FROM {NT}")).await;
        self.exec(On::S0, &notif_sql(1, 1, "ok", t0, t0)).await;
        self.p(
            "r.handling.any",
            show(
                self.handling_with(
                    &self.replica_reg,
                    &hr,
                    &clock,
                    100,
                    Duration::from_secs(7 * 24 * 3600),
                    Duration::from_secs(300),
                )
                .drain_one_round()
                .await,
            ),
        );
        self.p("r.handling.calls", ok.calls());
    }

    // ------------------------------------------------------------------ batches, parallel handlers, order

    async fn c_batches_concurrency_order(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let t0 = t0();
        let ok = rec::<WidgetCreatedEvent>("ok", "ok");
        let hr = EventHandlerRegistry::builder()
            .with_handler(ok.clone())
            .build()
            .unwrap();
        for i in 1..=250u64 {
            self.event(
                On::S0,
                i,
                Some("WidgetCreatedEvent"),
                t0 - secs(1000 - i as i64),
                Some(&widget_payload(i, "")),
            )
            .await;
        }
        EventFanoutJob::new(self.reg.clone(), hr.clone())
            .clock(clock.clone())
            .drain_one_round()
            .await
            .unwrap();
        self.p(
            "c.default_fanout_batch",
            self.one(
                On::S0,
                &format!("SELECT count(*) FROM {EV} WHERE delivered"),
            )
            .await,
        );
        self.p(
            "c.fanout_took_oldest",
            self.one(
                On::S0,
                &format!(
                    "SELECT {} FROM {EV} WHERE delivered",
                    bool_sql(&format!(
                        "max(event_date) < (SELECT min(event_date) FROM {EV} WHERE NOT \
                         (delivered))"
                    ))
                ),
            )
            .await,
        );
        EventHandlingJob::new(self.reg.clone(), hr.clone())
            .clock(clock.clone())
            .drain_one_round()
            .await
            .unwrap();
        self.p(
            "c.default_handling_batch",
            self.one(
                On::S0,
                &format!("SELECT count(*) FROM {NT} WHERE state = 'SUCCEEDED'"),
            )
            .await,
        );

        self.clean().await;
        CURRENT.store(0, Ordering::SeqCst);
        MAX.store(0, Ordering::SeqCst);
        let slow = rec::<WidgetCreatedEvent>("slow", "slow");
        let hr_slow = EventHandlerRegistry::builder()
            .with_handler(slow.clone())
            .build()
            .unwrap();
        for i in 1..=3 {
            self.event(
                On::S0,
                i,
                Some("WidgetCreatedEvent"),
                t0,
                Some(&widget_payload(i, "")),
            )
            .await;
        }
        for i in 4..=5 {
            self.event(
                On::S1,
                i,
                Some("WidgetCreatedEvent"),
                t0,
                Some(&widget_payload(i, "")),
            )
            .await;
        }
        self.fanout(&self.reg, &hr_slow, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.handling(&hr_slow, &clock)
            .drain_one_round()
            .await
            .unwrap();
        self.p("c.max_concurrent_handlers", MAX.load(Ordering::SeqCst));
        self.p("c.slow_calls", slow.calls());

        self.clean().await;
        let r = rec::<WidgetCreatedEvent>("rec", "ok");
        let hr_rec = EventHandlerRegistry::builder()
            .with_handler(r.clone())
            .build()
            .unwrap();
        self.event(
            On::S0,
            1,
            Some("WidgetCreatedEvent"),
            t0 - secs(300),
            Some(&widget_payload(1, "")),
        )
        .await;
        clock.pause_at(t0);
        self.fanout(&self.reg, &hr_rec, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.event(
            On::S0,
            2,
            Some("WidgetCreatedEvent"),
            t0 - secs(600),
            Some(&widget_payload(2, "")),
        )
        .await;
        clock.pause_at(t0 + secs(60));
        self.fanout(&self.reg, &hr_rec, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.dump_notifs("c.order", On::S0).await;
        clock.pause_at(t0 + secs(120));
        let one_at_a_time = self.handling_with(
            &self.reg,
            &hr_rec,
            &clock,
            1,
            Duration::from_secs(7 * 24 * 3600),
            Duration::from_secs(300),
        );
        one_at_a_time.drain_one_round().await.unwrap();
        one_at_a_time.drain_one_round().await.unwrap();
        self.p("c.order.handled", list(r.order.lock().unwrap().iter()));

        self.clean().await;
        let fut = rec::<WidgetCreatedEvent>("fut", "ok");
        let hr_fut = EventHandlerRegistry::builder()
            .with_handler(fut.clone())
            .build()
            .unwrap();
        self.event(
            On::S0,
            9,
            Some("WidgetCreatedEvent"),
            t0 + secs(3600),
            Some(&widget_payload(9, "")),
        )
        .await;
        clock.pause_at(t0);
        self.fanout(&self.reg, &hr_fut, &clock, 200)
            .drain_one_round()
            .await
            .unwrap();
        self.handling(&hr_fut, &clock)
            .drain_one_round()
            .await
            .unwrap();
        self.p("c.future_event.row", self.state(On::S0, 9, "fut").await);
        self.p("c.future_event.calls", fut.calls());
    }

    // ------------------------------------------------------------------ jobs (C16)

    async fn j_jobs(&self) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let hr = EventHandlerRegistry::builder()
            .with_handler(rec::<WidgetCreatedEvent>("ok", "ok"))
            .build()
            .unwrap();
        let fj = EventFanoutJob::new(self.reg.clone(), hr.clone()).clock(clock.clone());
        let hj = EventHandlingJob::new(self.reg.clone(), hr.clone()).clock(clock.clone());
        self.p("j.fanout.name", AsyncDistributedJob::name(&fj));
        self.p("j.handling.name", AsyncDistributedJob::name(&hj));
        self.p("j.fanout.schedule", fj.schedule().unwrap().into_schedule());
        self.p(
            "j.handling.schedule",
            hj.schedule().unwrap().into_schedule(),
        );
        self.p(
            "j.empty_registry_fanout.any",
            show(
                self.fanout(
                    &self.reg,
                    &EventHandlerRegistry::builder().build().unwrap(),
                    &clock,
                    200,
                )
                .drain_one_round()
                .await,
            ),
        );
    }

    // ------------------------------------------------------------------ logs and metrics (C13, C14)

    async fn scenario<F: Future<Output = Result<(), Error>>>(&self, name: &str, body: F) {
        *SCENARIO.lock().unwrap() = name.to_owned();
        let outcome = body.await;
        self.p(&format!("{name}.outcome"), err(outcome));
        *SCENARIO.lock().unwrap() = String::new();
        let mut lines: Vec<String> = LOGS
            .lock()
            .unwrap()
            .iter()
            .filter(|(scenario, _, _)| scenario == name)
            .map(|(_, level, message)| format!("{level} {}", message.replace('\n', "\\n")))
            .collect();
        lines.sort();
        for (i, line) in lines.iter().enumerate() {
            self.p(&format!("{name}.log.{i}"), line);
        }
    }

    async fn n_logs_and_metrics(&self) {
        let exporter = InMemoryMetricExporter::default();
        let provider = SdkMeterProvider::builder()
            .with_reader(PeriodicReader::builder(exporter.clone()).build())
            .build();
        global::set_meter_provider(provider.clone());
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(t0());
        let t0 = t0();
        let hr = EventHandlerRegistry::builder()
            .with_handler(rec::<WidgetCreatedEvent>("ok-handler", "ok"))
            .with_handler(rec::<WidgetCreatedEvent>("fail-handler", "fail"))
            .with_handler(rec::<WidgetCreatedEvent>("error-handler", "error"))
            .build()
            .unwrap();
        let fj = self.fanout(&self.reg, &hr, &clock, 200);
        let hj = self.handling_with(
            &self.reg,
            &hr,
            &clock,
            100,
            Duration::from_secs(24 * 3600),
            Duration::from_secs(300),
        );
        let day = TimeDelta::days(1);
        self.scenario("n.e1_fanout", async {
            self.event(
                On::S0,
                1,
                Some("WidgetCreatedEvent"),
                t0,
                Some(&widget_payload(1, "")),
            )
            .await;
            self.event(
                On::S0,
                2,
                Some("WidgetCreatedEvent"),
                t0,
                Some(&widget_payload(2, "")),
            )
            .await;
            fj.drain_one_round().await.map(|_| ())
        })
        .await;
        self.scenario("n.e2_handle_round", async {
            hj.drain_one_round().await.map(|_| ())
        })
        .await;
        self.scenario("n.e3_expired_preflight", async {
            self.exec(On::S0, &format!("DELETE FROM {NT}")).await;
            self.exec(On::S0, &notif_sql(1, 1, "ok-handler", t0, t0 - day - day))
                .await;
            self.exec(On::S0, &notif_sql(2, 2, "ok-handler", t0, t0 - day - day))
                .await;
            hj.drain_one_round().await.map(|_| ())
        })
        .await;
        self.scenario("n.e4_expired_postfailure", async {
            self.exec(On::S0, &format!("DELETE FROM {NT}")).await;
            self.exec(
                On::S0,
                &notif_sql(3, 3, "fail-handler", t0, t0 - day + secs(1)),
            )
            .await;
            hj.drain_one_round().await.map(|_| ())
        })
        .await;
        self.scenario("n.e5_missing_handler", async {
            self.exec(On::S0, &format!("DELETE FROM {NT}")).await;
            self.exec(On::S0, &notif_sql(4, 4, "ghost-handler", t0, t0))
                .await;
            hj.drain_one_round().await.map(|_| ())
        })
        .await;
        provider.force_flush().unwrap();
        let mut all = BTreeMap::new();
        for resource in exporter.get_finished_metrics().unwrap() {
            for scope in resource.scope_metrics() {
                for m in scope.metrics() {
                    if !m.name().starts_with("ekbatan.events") {
                        continue;
                    }
                    let mut head = format!(
                        "scope={} type={{}} unit={} desc={}",
                        scope.scope().name(),
                        m.unit(),
                        m.description()
                    );
                    let attributes = |attrs: &mut dyn Iterator<Item = &opentelemetry::KeyValue>| {
                        let sorted: BTreeMap<String, String> = attrs
                            .map(|kv| (kv.key.to_string(), kv.value.to_string()))
                            .collect();
                        let pairs: Vec<String> =
                            sorted.iter().map(|(k, v)| format!("{k}={v}")).collect();
                        format!("{{{}}}", pairs.join(", "))
                    };
                    match m.data() {
                        AggregatedMetrics::U64(MetricData::Sum(sum)) => {
                            head = head.replace("{}", "LONG_SUM")
                                + &format!(" monotonic={}", sum.is_monotonic());
                            for point in sum.data_points() {
                                all.insert(
                                    format!("{} {}", m.name(), attributes(&mut point.attributes())),
                                    format!("value={}", point.value()),
                                );
                            }
                        }
                        AggregatedMetrics::F64(MetricData::Histogram(histogram)) => {
                            head = head.replace("{}", "HISTOGRAM");
                            for point in histogram.data_points() {
                                all.insert(
                                    format!("{} {}", m.name(), attributes(&mut point.attributes())),
                                    format!(
                                        "count={} boundaries={}",
                                        point.count(),
                                        point.bounds().count()
                                    ),
                                );
                            }
                        }
                        other => head = head.replace("{}", &format!("{other:?}")),
                    }
                    all.insert(format!("{} (instrument)", m.name()), head);
                }
            }
        }
        for (key, value) in all {
            self.p(&format!("metric.{key}"), value);
        }
    }
}

/// `drain_one_round`'s answer as Java prints it, or the error.
fn show(result: Result<bool, Error>) -> String {
    match result {
        Ok(any) => any.to_string(),
        Err(e) => format!("error: {e}"),
    }
}
