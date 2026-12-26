//! Java's Kafka Connect transforms on rows this port wrote (`docs/EVENTS-PARITY-LEDGER.md`, R11).
//!
//! On PostgreSQL, MySQL and MariaDB the app writes, through its executor, an action's events:
//! a `WalletCreatedEvent` and two `StreamingProbeEvent`s, between them bytes (empty once), a
//! decimal, an instant (once before 1970), a local date-time and an optional field (set once,
//! empty once); and a sentinel row, from an action that emitted nothing. `rows_on_<db>` reads the
//! rows back as Debezium's JSON converter carries them (ids and JSON columns as text, times as
//! microseconds from the epoch, `delivered` as PostgreSQL's boolean or MySQL's `TINYINT(1)`
//! number) and reads each with `ActionEvent::from_message`.
//!
//! Java's `OutboxToAvroTransform` and `OutboxToProtobufTransform` then encode those rows
//! (`scripts/events-twins/streaming/run.sh`, from a throwaway clone of the Java repo), and
//! `java_s_messages_for_<db>` reads what they wrote with this port's readers: the envelope must be
//! the row, and the payload the event this app wrote. A plain `cargo test` reads the messages
//! recorded in `tests/fixtures/streaming-twins/`; `STREAMING_TWINS_JAVA_DIR` names a fresh run's.
//! `STREAMING_TWINS_OUT` makes `rows_on_<db>` write the rows it read, for Java's probes.
//!
//! The `e2e_*` tests are the end-to-end run, by hand (R12): `scripts/events-twins/streaming/e2e.sh`
//! starts PostgreSQL or MySQL, Kafka and Debezium with Java's transforms, and runs them in turn:
//! `e2e_migrate` and `e2e_write` are the app, and `e2e_read` reads what Kafka holds: the raw JSON
//! topic with `from_message`, the Avro and Protobuf topics with this port's readers.

mod common;

use std::collections::BTreeMap;
use std::str::FromStr;
use std::sync::Arc;

use chrono::{DateTime, NaiveDateTime, TimeDelta, Utc};
use ekbatan::action::{ActionPlan, ActionRegistry};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncTransactionManager};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, ConnectionProvider, DataSourceConfig, Dialect, Error, Instant, action, action_params,
    model_event,
};
use ekbatan_action_event::avro::apache_avro::Schema;
use ekbatan_action_event::avro::apache_avro::types::Value as Avro;
use ekbatan_action_event::avro::read_avro_payload;
use ekbatan_action_event::{ActionEvent, JsonObject, MessageOptions};
use ekbatan_test_support::VirtualClock;
use prost::Message;
use rust_decimal::Decimal;
use serde_json::{Value, json};
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, start};

const NAMESPACE: &str = "wallet.streaming";

/// Every kind of value worth a transform's conversion: bytes, a decimal, an instant, a local
/// date-time, an optional field, and durations (Java's `PT1.5S` text, a string in both schemas).
#[model_event(Wallet)]
pub struct StreamingProbeEvent {
    pub raw: Vec<u8>,
    pub amount: Decimal,
    pub at: DateTime<Utc>,
    pub local_at: NaiveDateTime,
    pub note: Option<String>,
    pub wait: TimeDelta,
    pub pause: Option<std::time::Duration>,
}

#[action_params]
pub struct ProbeParams {
    pub owner_id: Uuid,
    pub amount: Decimal,
    pub local_at: NaiveDateTime,
    pub raw: Vec<u8>,
}

/// Opens a wallet (its `WalletCreatedEvent`) with two probe events.
struct StreamingProbeAction {
    clock: Arc<VirtualClock>,
}

#[action]
impl StreamingProbeAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &ProbeParams) -> Result<String, Error> {
        let wallet = Wallet::create_wallet(
            GLOBAL,
            params.owner_id,
            "EUR",
            params.amount,
            self.clock.instant(),
        )
        .with_event(StreamingProbeEvent {
            raw: vec![1, 2, 0xff, 0x3e],
            amount: Decimal::new(1050, 2),
            at: "2025-01-01T00:00:00.123456Z".parse().unwrap(),
            local_at: "2025-01-01T10:00:00.600".parse().unwrap(),
            note: Some("first deposit".to_owned()),
            wait: first_wait(),
            pause: Some(first_pause()),
        })
        .with_event(StreamingProbeEvent {
            raw: Vec::new(),
            amount: Decimal::new(1_234_567_891, 2),
            at: "1969-12-31T23:59:59.999999Z".parse().unwrap(),
            local_at: "1999-12-31T23:59:59.999999".parse().unwrap(),
            note: None,
            wait: second_wait(),
            pause: None,
        })
        .build()?;
        plan.add(wallet)?;
        Ok("ok".to_owned())
    }
}

#[action_params]
pub struct WhyParams {
    pub why: String,
}

/// Changes nothing: its run leaves only the sentinel row.
struct NoOpAction;

#[action]
impl NoOpAction {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &WhyParams) -> Result<String, Error> {
        Ok("ok".to_owned())
    }
}

/// -1 h -0.5 s: Java's `PT-1H-0.5S`.
fn first_wait() -> TimeDelta {
    TimeDelta::new(-3601, 500_000_000).unwrap()
}

/// 26 h 3 min 4.000005 s: Java's `PT26H3M4.000005S`.
fn first_pause() -> std::time::Duration {
    std::time::Duration::new(93_784, 5_000)
}

/// 1 ns: Java's `PT0.000000001S`.
fn second_wait() -> TimeDelta {
    TimeDelta::nanoseconds(1)
}

fn t0() -> Instant {
    "2026-01-01T10:00:00Z".parse().unwrap()
}

const DEBEZIUM: MessageOptions = MessageOptions::new()
    .json_columns_are_strings()
    .timestamps_are_epoch_micros();

fn fixtures() -> String {
    format!(
        "{}/tests/fixtures/streaming-twins",
        env!("CARGO_MANIFEST_DIR")
    )
}

// ---------------------------------------------------------------------- the rows Rust writes

#[tokio::test(flavor = "multi_thread")]
async fn rows_on_pg() {
    rows(Dialect::Postgres, "pg").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_on_mysql() {
    rows(Dialect::MySql, "mysql").await;
}

#[tokio::test(flavor = "multi_thread")]
async fn rows_on_mariadb() {
    rows(Dialect::MariaDb, "mariadb").await;
}

async fn rows(dialect: Dialect, db: &str) {
    let cluster = start(dialect).await;
    write_events(cluster.registry().await).await;

    let rows = debezium_rows(&cluster, dialect).await;
    // Written before any check, so Java's probes can be given rows that fail one.
    let lines: Vec<String> = rows.iter().map(Value::to_string).collect();
    if let Ok(dir) = std::env::var("STREAMING_TWINS_OUT")
        && !dir.is_empty()
    {
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(format!("{dir}/rows.{db}.jsonl"), lines.join("\n") + "\n").unwrap();
    }
    assert_eq!(rows.len(), 4, "three events and a sentinel");
    check_the_json_reader(&rows);
    // The recorded rows are this test's, with other ids: what Java's recorded messages hold.
    let recorded = std::fs::read_to_string(format!("{}/rows.{db}.jsonl", fixtures()))
        .unwrap_or_else(|e| panic!("the recorded rows for {db}: {e}"));
    let recorded: Vec<Value> = recorded
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    assert_eq!(
        rows.iter().map(without_ids).collect::<Vec<_>>(),
        recorded.iter().map(without_ids).collect::<Vec<_>>(),
        "the rows differ from the recorded ones: record them again with \
         scripts/events-twins/streaming/run.sh, and see what Java makes of them"
    );
}

/// The app's two actions: the probe's three events, then the sentinel row.
async fn write_events(registry: AsyncDatabaseRegistry) {
    let clock = Arc::new(VirtualClock::new());
    clock.pause_at(t0());
    let executor = AsyncActionExecutor::builder()
        .namespace(NAMESPACE)
        .database_registry(registry.clone())
        .clock(clock.clone())
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(Arc::new(WalletRepository::new(registry.clone())))
                .build(),
        )
        .action_registry(
            ActionRegistry::builder()
                .with_action(StreamingProbeAction {
                    clock: clock.clone(),
                })
                .with_action(NoOpAction)
                .build(),
        )
        .build()
        .unwrap();
    executor
        .execute::<StreamingProbeAction>(
            None,
            ProbeParams {
                owner_id: Uuid::parse_str("f47ac10b-58cc-4372-a567-0e02b2c3d479").unwrap(),
                amount: Decimal::new(150, 2),
                local_at: "2025-01-01T10:00:00.600".parse().unwrap(),
                raw: vec![1, 2, 0xff],
            },
        )
        .await
        .unwrap();
    executor
        .execute::<NoOpAction>(
            None,
            WhyParams {
                why: "nothing".to_owned(),
            },
        )
        .await
        .unwrap();
}

/// The outbox rows, as Debezium's JSON converter carries them, in a fixed order.
async fn debezium_rows(cluster: &common::Cluster, dialect: Dialect) -> Vec<Value> {
    let postgres = dialect == Dialect::Postgres;
    let text = |column: &str| {
        if postgres {
            format!("{column}::text")
        } else {
            format!("CAST({column} AS CHAR)")
        }
    };
    let micros = |column: &str| {
        if postgres {
            format!("(EXTRACT(EPOCH FROM {column}) * 1000000)::bigint")
        } else {
            format!("TIMESTAMPDIFF(MICROSECOND, '1970-01-01 00:00:00', {column})")
        }
    };
    let delivered = if postgres {
        "delivered::text"
    } else {
        "delivered + 0"
    };
    let sql = format!(
        "SELECT {}, namespace, {}, action_name, {}, {}, {}, model_id, model_type, event_type, {}, {}, {} \
         FROM eventlog.events",
        text("id"),
        text("action_id"),
        text("action_params"),
        micros("started_date"),
        micros("completion_date"),
        text("payload"),
        micros("event_date"),
        delivered,
    );
    let shard = cluster.shard(GLOBAL);
    let mut rows: Vec<Value> = shard
        .server
        .rows(&shard.database, &sql)
        .await
        .into_iter()
        .map(|row| {
            let text = |i: usize| row[i].clone().map_or(Value::Null, Value::String);
            let number = |i: usize| json!(row[i].as_deref().unwrap().parse::<i64>().unwrap());
            json!({
                "id": text(0),
                "namespace": text(1),
                "action_id": text(2),
                "action_name": text(3),
                "action_params": text(4),
                "started_date": number(5),
                "completion_date": number(6),
                "model_id": text(7),
                "model_type": text(8),
                "event_type": text(9),
                "payload": text(10),
                "event_date": number(11),
                // PostgreSQL's BOOLEAN reaches Debezium as a boolean; MySQL's and MariaDB's are
                // TINYINT(1), a number.
                "delivered": match row[12].as_deref().unwrap() {
                    "t" | "true" => json!(true),
                    "f" | "false" => json!(false),
                    number => json!(number.parse::<i64>().unwrap()),
                },
            })
        })
        .collect();
    let key = |row: &Value| {
        (
            row["action_name"].to_string(),
            row["event_type"].to_string(),
            row["payload"].to_string(),
        )
    };
    rows.sort_by_key(key);
    rows
}

/// The row, its ids replaced by their names: what stays the same from run to run.
fn without_ids(row: &Value) -> Value {
    let mut text = row.to_string();
    for column in ["id", "action_id", "model_id"] {
        if let Some(id) = row[column].as_str() {
            text = text.replace(id, &format!("<{column}>"));
        }
    }
    serde_json::from_str(&text).unwrap()
}

/// `from_message` on each row: every field, typed.
fn check_the_json_reader(rows: &[Value]) {
    let events: Vec<ActionEvent<JsonObject>> = rows
        .iter()
        .map(|row| ActionEvent::from_message(row, DEBEZIUM).unwrap())
        .collect();
    let sentinel = &events[0];
    assert_eq!(sentinel.action_name, "NoOpAction");
    assert!(sentinel.is_sentinel());
    assert_eq!((&sentinel.model_id, &sentinel.payload), (&None, &None));
    assert_eq!(sentinel.action_params["why"], "nothing");
    for event in &events[1..] {
        assert_eq!(event.namespace, NAMESPACE);
        assert_eq!(event.action_name, "StreamingProbeAction");
        assert_eq!(event.model_type.as_deref(), Some("Wallet"));
        assert_eq!(event.started_date, t0());
        assert_eq!(event.completion_date, t0());
        assert_eq!(event.event_date, t0());
        assert!(!event.delivered);
        assert_eq!(event.action_params["raw"], "AQL/");
        assert_eq!(event.action_params["localAt"], "2025-01-01T10:00:00.6");
        let payload = event.payload.as_ref().unwrap();
        assert_eq!(payload["modelId"].as_str(), event.model_id.as_deref());
        assert_eq!(payload["modelName"], "Wallet");
    }
    assert_eq!(events[1].event_type.as_deref(), Some("StreamingProbeEvent"));
    assert_eq!(events[3].event_type.as_deref(), Some("WalletCreatedEvent"));
    let first = events[1..3]
        .iter()
        .find(|event| !event.payload.as_ref().unwrap()["note"].is_null())
        .unwrap();
    let payload = first.payload.as_ref().unwrap();
    assert_eq!(payload["raw"], "AQL/Pg==");
    assert_eq!(payload["at"], "2025-01-01T00:00:00.123456Z");
    assert_eq!(payload["note"], "first deposit");
    assert_eq!(decimal(&payload["amount"]), Decimal::new(1050, 2));
    assert_eq!(payload["wait"], "PT-1H-0.5S");
    assert_eq!(payload["pause"], "PT26H3M4.000005S");
    // The typed event reads them back.
    let typed: StreamingProbeEvent =
        serde_json::from_value(Value::Object(payload.clone())).unwrap();
    assert_eq!(
        (typed.wait, typed.pause),
        (first_wait(), Some(first_pause()))
    );
}

// ---------------------------------------------------------------------- what Java made of them

#[test]
fn java_s_messages_for_pg() {
    java_s_messages("pg");
}

#[test]
fn java_s_messages_for_mysql() {
    java_s_messages("mysql");
}

#[test]
fn java_s_messages_for_mariadb() {
    java_s_messages("mariadb");
}

/// `wallet.streaming.proto.StreamingProbeEvent`, for prost.
#[derive(Clone, PartialEq, Message)]
struct StreamingProbeEventProto {
    #[prost(string, tag = "1")]
    model_id: String,
    #[prost(string, tag = "2")]
    model_name: String,
    #[prost(bytes = "vec", tag = "3")]
    raw: Vec<u8>,
    #[prost(string, tag = "4")]
    amount: String,
    #[prost(message, optional, tag = "5")]
    at: Option<prost_types::Timestamp>,
    #[prost(string, tag = "6")]
    local_at: String,
    #[prost(string, optional, tag = "7")]
    note: Option<String>,
    #[prost(string, tag = "8")]
    wait: String,
    #[prost(string, optional, tag = "9")]
    pause: Option<String>,
}

#[derive(Clone, PartialEq, Message)]
struct WalletCreatedEventProto {
    #[prost(string, tag = "1")]
    model_id: String,
    #[prost(string, tag = "2")]
    model_name: String,
    #[prost(string, tag = "3")]
    owner_id: String,
    #[prost(string, tag = "4")]
    currency: String,
    #[prost(string, tag = "5")]
    initial_balance: String,
}

fn java_s_messages(db: &str) {
    let dir = std::env::var("STREAMING_TWINS_JAVA_DIR")
        .ok()
        .filter(|dir| !dir.is_empty())
        .unwrap_or_else(fixtures);
    let rows: Vec<Value> = std::fs::read_to_string(format!("{dir}/rows.{db}.jsonl"))
        .unwrap_or_else(|e| panic!("the rows Java encoded for {db}, in {dir}: {e}"))
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let schemas = payload_schemas();
    let mut checked = 0;
    for format in ["avro", "protobuf"] {
        let index = std::fs::read_to_string(format!("{dir}/java.{format}.{db}.out"))
            .unwrap_or_else(|e| panic!("Java's {format} answers for {db}, in {dir}: {e}"));
        let answers: Vec<&str> = index.lines().collect();
        assert_eq!(answers.len(), rows.len(), "one answer per row");
        for (n, (row, answer)) in rows.iter().zip(answers).enumerate() {
            let expected = ActionEvent::from_message(row, DEBEZIUM).unwrap();
            if expected.is_sentinel() {
                assert_eq!(
                    answer,
                    format!("{n}\tSKIPPED"),
                    "Java drops the sentinel row"
                );
                continue;
            }
            let (answer, java_read) = answer.split_once("\tread ").unwrap_or((answer, ""));
            assert_eq!(answer, format!("{n}\tWRITTEN"), "{format} row {n}");
            check_java_s_read(&format!("{format} row {n}"), java_read, &expected);
            let bytes = std::fs::read(format!("{dir}/{format}.{db}.{n}.bin")).unwrap();
            check_message(
                &format!("{format} row {n}"),
                format,
                &bytes,
                &expected,
                &schemas,
            );
            checked += 1;
        }
    }
    assert_eq!(checked, 6, "three events, in two formats");
}

/// What Java read back from its own message (`Duration.parse` of each duration's text, as a Java
/// consumer of the topic would): the durations the app wrote. `wait=s,n pause=s,n|null`, Java's
/// seconds and nanoseconds, for a `StreamingProbeEvent`; nothing for another event.
fn check_java_s_read(what: &str, java_read: &str, expected: &ActionEvent<JsonObject>) {
    if expected.event_type.as_deref() != Some("StreamingProbeEvent") {
        assert_eq!(java_read, "", "{what}");
        return;
    }
    let typed: StreamingProbeEvent =
        serde_json::from_value(Value::Object(expected.payload.clone().unwrap())).unwrap();
    let parts = |nanos: i128| {
        format!(
            "{},{}",
            nanos.div_euclid(1_000_000_000),
            nanos.rem_euclid(1_000_000_000)
        )
    };
    let wait = i128::from(typed.wait.num_seconds()) * 1_000_000_000
        + i128::from(typed.wait.subsec_nanos());
    let pause = typed
        .pause
        .map_or("null".to_owned(), |p| parts(p.as_nanos() as i128));
    assert_eq!(
        java_read,
        format!("wait={} pause={pause}", parts(wait)),
        "{what}"
    );
}

/// The event the app wrote, read back from its JSON.
fn typed_probe(written: &JsonObject) -> StreamingProbeEvent {
    serde_json::from_value(Value::Object(written.clone())).unwrap()
}

/// The payload schemas of the event types, by event type.
fn payload_schemas() -> BTreeMap<String, Schema> {
    ["StreamingProbeEvent", "WalletCreatedEvent"]
        .into_iter()
        .map(|event_type| {
            let path = format!("{}/schemas/{NAMESPACE}.avro.{event_type}.avsc", fixtures());
            let text = std::fs::read_to_string(path).unwrap();
            (event_type.to_owned(), Schema::parse_str(&text).unwrap())
        })
        .collect()
}

/// A message Java's transform wrote, read with this port's reader: the envelope must be the row,
/// and the payload the event the app wrote.
fn check_message(
    what: &str,
    format: &str,
    bytes: &[u8],
    expected: &ActionEvent<JsonObject>,
    schemas: &BTreeMap<String, Schema>,
) {
    let read = match format {
        "avro" => ActionEvent::from_avro(bytes),
        _ => ActionEvent::from_protobuf(bytes),
    }
    .unwrap_or_else(|e| panic!("{what}: {e}"));
    assert_eq!(envelope(&read), envelope(expected), "{what}");
    let written = expected.payload.as_ref().unwrap();
    let payload = read.payload.unwrap();
    let event_type = read.event_type.unwrap();
    match format {
        "avro" => check_avro_payload(&event_type, &payload, &schemas[&event_type], written),
        _ => check_protobuf_payload(&event_type, &payload, written),
    }
}

/// The event without its payload's value, whichever type that is.
fn envelope<P>(event: &ActionEvent<P>) -> ActionEvent<()> {
    ActionEvent {
        id: event.id,
        namespace: event.namespace.clone(),
        action_id: event.action_id,
        action_name: event.action_name.clone(),
        action_params: event.action_params.clone(),
        started_date: event.started_date,
        completion_date: event.completion_date,
        model_id: event.model_id.clone(),
        model_type: event.model_type.clone(),
        event_type: event.event_type.clone(),
        payload: event.payload.as_ref().map(|_| ()),
        event_date: event.event_date,
        delivered: event.delivered,
    }
}

fn check_avro_payload(event_type: &str, payload: &[u8], schema: &Schema, written: &JsonObject) {
    let record = read_avro_payload(payload, schema).unwrap();
    let Avro::Record(fields) = record else {
        panic!("not a record")
    };
    let field = |name: &str| fields.iter().find(|(f, _)| f == name).unwrap().1.clone();
    let text = |name: &str| match field(name) {
        Avro::String(text) => text,
        Avro::Uuid(id) => id.to_string(),
        other => panic!("{name}: {other:?}"),
    };
    let avro_decimal = |name: &str| match field(name) {
        Avro::Decimal(decimal) => {
            let bytes = Vec::<u8>::try_from(&decimal).unwrap();
            let negative = bytes.first().is_some_and(|b| b & 0x80 != 0);
            let mut unscaled: i128 = if negative { -1 } else { 0 };
            for byte in bytes {
                unscaled = (unscaled << 8) | i128::from(byte);
            }
            Decimal::from_i128_with_scale(unscaled, 2)
        }
        other => panic!("{name}: {other:?}"),
    };
    assert_eq!(text("modelId"), written["modelId"].as_str().unwrap());
    assert_eq!(text("modelName"), written["modelName"].as_str().unwrap());
    match event_type {
        "StreamingProbeEvent" => {
            let Avro::Bytes(raw) = field("raw") else {
                panic!("raw")
            };
            assert_eq!(base64(&raw), written["raw"].as_str().unwrap());
            assert_eq!(
                avro_decimal("amount"),
                as_java_scales_it(&written["amount"])
            );
            assert_eq!(
                field("at"),
                Avro::TimestampMicros(instant(&written["at"]).timestamp_micros())
            );
            assert_eq!(text("localAt"), written["localAt"].as_str().unwrap());
            match (field("note"), &written["note"]) {
                (Avro::Union(_, note), Value::Null) => assert_eq!(*note, Avro::Null),
                (Avro::Union(_, note), Value::String(written)) => {
                    assert_eq!(*note, Avro::String(written.clone()));
                }
                other => panic!("note: {other:?}"),
            }
            assert_eq!(text("wait"), written["wait"].as_str().unwrap());
            match (field("pause"), &written["pause"]) {
                (Avro::Union(_, pause), Value::Null) => assert_eq!(*pause, Avro::Null),
                (Avro::Union(_, pause), Value::String(written)) => {
                    assert_eq!(*pause, Avro::String(written.clone()));
                }
                other => panic!("pause: {other:?}"),
            }
            // A type of the app's own reads the durations, through apache_avro's serde.
            #[derive(serde::Deserialize)]
            struct Waits {
                #[serde(with = "ekbatan::json::duration")]
                wait: TimeDelta,
                #[serde(with = "ekbatan::json::duration", default)]
                pause: Option<std::time::Duration>,
            }
            let waits: Waits =
                ekbatan_action_event::avro::apache_avro::from_value(&Avro::Record(fields.clone()))
                    .unwrap();
            let typed = typed_probe(written);
            assert_eq!((waits.wait, waits.pause), (typed.wait, typed.pause));
        }
        "WalletCreatedEvent" => {
            assert_eq!(text("ownerId"), written["ownerId"].as_str().unwrap());
            assert_eq!(text("currency"), written["currency"].as_str().unwrap());
            assert_eq!(
                avro_decimal("initialBalance"),
                as_java_scales_it(&written["initialBalance"])
            );
        }
        other => panic!("no schema for {other}"),
    }
}

fn check_protobuf_payload(event_type: &str, payload: &[u8], written: &JsonObject) {
    match event_type {
        "StreamingProbeEvent" => {
            let event = StreamingProbeEventProto::decode(payload).unwrap();
            assert_eq!(event.model_id, written["modelId"].as_str().unwrap());
            assert_eq!(event.model_name, written["modelName"].as_str().unwrap());
            assert_eq!(base64(&event.raw), written["raw"].as_str().unwrap());
            assert_eq!(decimal(&json!(event.amount)), decimal(&written["amount"]));
            let at = event.at.unwrap();
            assert_eq!(
                DateTime::from_timestamp(at.seconds, at.nanos as u32).unwrap(),
                instant(&written["at"])
            );
            assert_eq!(event.local_at, written["localAt"].as_str().unwrap());
            assert_eq!(event.note.as_deref(), written["note"].as_str());
            assert_eq!(event.wait, written["wait"].as_str().unwrap());
            assert_eq!(event.pause.as_deref(), written["pause"].as_str());
            // The text read as a duration, as an app reads a string field.
            use serde::de::IntoDeserializer;
            let text: serde::de::value::StrDeserializer<'_, serde::de::value::Error> =
                event.wait.as_str().into_deserializer();
            let wait: TimeDelta = ekbatan::json::duration::deserialize(text).unwrap();
            assert_eq!(wait, typed_probe(written).wait);
        }
        "WalletCreatedEvent" => {
            let event = WalletCreatedEventProto::decode(payload).unwrap();
            assert_eq!(event.model_id, written["modelId"].as_str().unwrap());
            assert_eq!(event.owner_id, written["ownerId"].as_str().unwrap());
            assert_eq!(event.currency, written["currency"].as_str().unwrap());
            assert_eq!(
                decimal(&json!(event.initial_balance)),
                decimal(&written["initialBalance"])
            );
        }
        other => panic!("no message type for {other}"),
    }
}

/// What Java's Avro transform makes of a JSON number for a `decimal` field: Jackson reads it as
/// a double, whose shortest form the transform then scales; text is taken exactly. So a number a
/// double can't hold comes back rounded, and the long digits of a database still on MySQL's `JSON`
/// type (where Debezium sends the app's 12345678.91 as 12345678.9100000001490116119384765625)
/// come back as 12345678.91.
fn as_java_scales_it(value: &Value) -> Decimal {
    match value {
        Value::Number(number) => {
            let double: f64 = number.to_string().parse().unwrap();
            decimal(&Value::String(double.to_string()))
        }
        other => decimal(other),
    }
}

/// A decimal written as a JSON number, or as text (a Protobuf `string` holds it so).
fn decimal(value: &Value) -> Decimal {
    let text = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    Decimal::from_str(&text)
        .or_else(|_| Decimal::from_scientific(&text))
        .unwrap_or_else(|e| panic!("{text} is not a decimal: {e}"))
}

fn instant(value: &Value) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(value.as_str().unwrap())
        .unwrap()
        .with_timezone(&Utc)
}

fn base64(bytes: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let n = chunk.iter().fold(0u32, |n, b| (n << 8) | u32::from(*b)) << (8 * (3 - chunk.len()));
        for i in 0..4 {
            if i <= chunk.len() {
                out.push(ALPHABET[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

// ---------------------------------------------------------------------- end to end, by hand (R12)

/// The database `scripts/events-twins/streaming/e2e.sh` started: its dialect, name, and a
/// config with the login it was given.
fn e2e_database() -> (Dialect, String, DataSourceConfig) {
    let var = |name: &str| {
        std::env::var(name).unwrap_or_else(|_| panic!("{name} is set: run e2e.sh, not this test"))
    };
    let db = var("STREAMING_E2E_DB");
    let dialect = match db.as_str() {
        "pg" => Dialect::Postgres,
        "mysql" => Dialect::MySql,
        other => panic!("no end-to-end run for {other}"),
    };
    let config = DataSourceConfig {
        username: Some(var("STREAMING_E2E_USER")),
        password: Some(var("STREAMING_E2E_PASSWORD")),
        ..DataSourceConfig::new(dialect, var("STREAMING_E2E_URL"), 2)
    };
    (dialect, db, config)
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "end to end, by hand: scripts/events-twins/streaming/e2e.sh"]
async fn e2e_migrate() {
    let (_, db, config) = e2e_database();
    let folder = if db == "pg" { "postgres" } else { "mysql" };
    Migrator::builder()
        .with_targets([Migrator::target(GLOBAL, config)])
        .locations([format!(
            "{}/migrations/{folder}",
            env!("CARGO_MANIFEST_DIR")
        )])
        .migrate()
        .await
        .expect("migrations apply");
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "end to end, by hand: scripts/events-twins/streaming/e2e.sh"]
async fn e2e_write() {
    let (_, _, config) = e2e_database();
    let primary = ConnectionProvider::from_config(&config).expect("a pool");
    let manager = AsyncTransactionManager::new(GLOBAL, primary, None);
    write_events(AsyncDatabaseRegistry::new(GLOBAL, vec![manager]).expect("a registry")).await;
}

/// Kafka's console consumer, given `BytesDeserializer`, prints one message a line: printable
/// ASCII as itself, any other byte (a backslash and a line break included) as `\xHH`.
fn kafka_messages(path: &str) -> Vec<Vec<u8>> {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("{path}: {e}"));
    text.lines()
        .filter(|line| !line.is_empty())
        .map(|line| {
            let line = line.as_bytes();
            let mut bytes = Vec::with_capacity(line.len());
            let mut i = 0;
            while i < line.len() {
                if line[i] == b'\\' {
                    assert_eq!(line[i + 1], b'x', "an escape is \\xHH");
                    let hex = std::str::from_utf8(&line[i + 2..i + 4]).unwrap();
                    bytes.push(u8::from_str_radix(hex, 16).unwrap());
                    i += 4;
                } else {
                    bytes.push(line[i]);
                    i += 1;
                }
            }
            bytes
        })
        .collect()
}

#[test]
#[ignore = "end to end, by hand: scripts/events-twins/streaming/e2e.sh"]
fn e2e_read() {
    let (_, db, _) = e2e_database();
    let dir = std::env::var("STREAMING_E2E_DIR").expect("STREAMING_E2E_DIR is set");
    // The raw JSON topic: Debezium's change events, the row under `after`.
    let mut rows: Vec<Value> = kafka_messages(&format!("{dir}/json.{db}.txt"))
        .iter()
        .map(|message| serde_json::from_slice::<Value>(message).expect("a JSON message"))
        .inspect(|message| assert_eq!(message["op"], "c", "an insert"))
        .map(|message| message["after"].clone())
        .collect();
    rows.sort_by_key(|row| {
        (
            row["action_name"].to_string(),
            row["event_type"].to_string(),
        )
    });
    assert_eq!(rows.len(), 4, "three events and a sentinel");
    check_the_json_reader(&rows);
    let by_id: BTreeMap<Uuid, ActionEvent<JsonObject>> = rows
        .iter()
        .map(|row| ActionEvent::from_message(row, DEBEZIUM).unwrap())
        .map(|event| (event.id, event))
        .collect();
    // The Avro and Protobuf topics: Java's transforms on the same rows, the sentinel dropped.
    let schemas = payload_schemas();
    for format in ["avro", "protobuf"] {
        let messages = kafka_messages(&format!("{dir}/{format}.{db}.txt"));
        assert_eq!(messages.len(), 3, "{format}: the three events");
        for (n, bytes) in messages.iter().enumerate() {
            let id = match format {
                "avro" => ActionEvent::from_avro(bytes).map(|event| event.id),
                _ => ActionEvent::from_protobuf(bytes).map(|event| event.id),
            }
            .unwrap_or_else(|e| panic!("{format} message {n}: {e}"));
            let what = format!("{format} message {n}");
            check_message(&what, format, bytes, &by_id[&id], &schemas);
        }
    }
}
