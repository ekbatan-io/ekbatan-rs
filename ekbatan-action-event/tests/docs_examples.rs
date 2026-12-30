//! The code of `docs/reference/events/streaming.md`, run: on Debezium's own JSON messages
//! (`fixtures/debezium/`) and on the Avro and Protobuf messages Java's transforms wrote
//! (`fixtures/streaming/`). A change to the page's code belongs here too.

use std::error::Error;

use ekbatan_action_event::avro::{apache_avro, read_avro_payload, record_to_json};
use ekbatan_action_event::{ActionEvent, JsonObject, MessageOptions, tree_to_value};
use prost::Message;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

fn fixture(path: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{path}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

// ---------------------------------------------------------------------------- the page's code

/// The page's "Raw JSON" example: one message value from the topic.
fn read_json(value: &[u8]) -> Result<Option<ActionEvent<JsonObject>>> {
    let message: serde_json::Value = serde_json::from_slice(value)?;
    // Inserts and snapshot reads; an update is the local event handler marking a row delivered.
    if !matches!(message["op"].as_str(), Some("c" | "r")) {
        return Ok(None);
    }
    let options = MessageOptions::new()
        .json_columns_are_strings() // Debezium sends JSON columns as text
        .timestamps_are_epoch_micros(); // and TIMESTAMP / DATETIME(6) columns as microseconds
    let event = ActionEvent::from_message(&message["after"], options)?;
    if event.is_sentinel() {
        return Ok(None); // an action that emitted no event
    }
    Ok(Some(event))
}

/// The page's "Your own type" example.
#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WalletCreated {
    owner_id: uuid::Uuid,
    currency: String,
    initial_balance: rust_decimal::Decimal,
}

fn wallet_created(
    event: &ActionEvent<JsonObject>,
) -> std::result::Result<Option<WalletCreated>, ekbatan_action_event::Error> {
    match (event.event_type.as_deref(), &event.payload) {
        (Some("WalletCreatedEvent"), Some(payload)) => Ok(Some(tree_to_value(payload)?)),
        _ => Ok(None),
    }
}

/// The page's Avro example's payload type: `wallet.avro.TestEvent` here, with the natural types
/// the page's `WalletCreated` uses: a `Decimal` and a `DateTime<Utc>`.
#[derive(Debug, serde::Deserialize)]
struct TestEvent {
    name: String,
    amount: rust_decimal::Decimal,
    at: chrono::DateTime<chrono::Utc>,
    #[serde(rename = "ref")]
    reference: Option<String>,
}

/// The page's "Avro" example.
fn read_avro(value: &[u8], schema: &apache_avro::Schema) -> Result<Option<TestEvent>> {
    let event = ActionEvent::from_avro(value)?;
    let Some(payload) = event.payload.as_deref() else {
        return Ok(None);
    };
    let record = read_avro_payload(payload, schema)?;
    Ok(Some(tree_to_value(&record_to_json(&record, schema)?)?))
}

/// The page's Protobuf example's payload type: `wallet.proto.TestEvent` here, as prost-build
/// writes it.
#[derive(Clone, PartialEq, Message)]
struct TestEventProto {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(double, tag = "2")]
    amount: f64,
    #[prost(string, tag = "3")]
    reference: String,
}

/// The page's "Protobuf" example.
fn read_protobuf(value: &[u8]) -> Result<Option<TestEventProto>> {
    let event = ActionEvent::from_protobuf(value)?;
    let Some(payload) = event.payload.as_deref() else {
        return Ok(None);
    };
    Ok(Some(TestEventProto::decode(payload)?))
}

// ---------------------------------------------------------------------------- run on real messages

#[test]
fn the_json_example_reads_debezium_s_messages() {
    for db in ["pg", "mysql"] {
        let text = String::from_utf8(fixture(&format!("debezium/{db}.jsonl"))).unwrap();
        let events: Vec<ActionEvent<JsonObject>> = text
            .lines()
            .filter_map(|line| read_json(line.as_bytes()).unwrap())
            .collect();
        assert_eq!(events.len(), 3, "{db}: three events, the sentinel skipped");
        for event in &events {
            assert_eq!(event.namespace, "wallet.streaming");
            assert_eq!(event.model_type.as_deref(), Some("Wallet"));
            assert!(!event.delivered, "{db}");
            let payload = event.payload.as_ref().unwrap();
            assert_eq!(payload["modelName"], "Wallet");
        }
    }
    // An update is skipped; a message that is not JSON is an error.
    let update = br#"{"op":"u","after":{}}"#;
    assert!(read_json(update).unwrap().is_none());
    assert!(read_json(b"not json").is_err());
}

#[test]
fn the_own_type_example_reads_debezium_s_messages() {
    // The MySQL rows were recorded when the event log used MySQL's `JSON` type (before
    // EKB-0225), which keeps a number as a double.
    for (db, balance) in [("pg", "1.50"), ("mysql", "1.5")] {
        let text = String::from_utf8(fixture(&format!("debezium/{db}.jsonl"))).unwrap();
        let created: Vec<WalletCreated> = text
            .lines()
            .filter_map(|line| read_json(line.as_bytes()).unwrap())
            .filter_map(|event| wallet_created(&event).unwrap())
            .collect();
        assert_eq!(created.len(), 1, "{db}");
        assert_eq!(
            created[0].owner_id.to_string(),
            "f47ac10b-58cc-4372-a567-0e02b2c3d479"
        );
        assert_eq!(created[0].currency, "EUR");
        assert_eq!(created[0].initial_balance.to_string(), balance, "{db}");
    }
}

#[test]
fn the_avro_example_reads_java_s_message() {
    let schema = apache_avro::Schema::parse_str(
        &String::from_utf8(fixture("streaming/avro/TestEvent.avsc")).unwrap(),
    )
    .unwrap();
    let event = read_avro(&fixture("streaming/avro/event.bin"), &schema)
        .unwrap()
        .unwrap();
    assert_eq!(event.name, "Ada");
    assert_eq!(event.amount.to_string(), "77.10");
    assert_eq!(event.at.to_rfc3339(), "2026-07-31T10:15:30.123+00:00");
    assert_eq!(event.reference.as_deref(), Some("ORDER-123"));
}

#[test]
fn the_protobuf_example_reads_java_s_message() {
    let event = read_protobuf(&fixture("streaming/protobuf/event.bin"))
        .unwrap()
        .unwrap();
    assert_eq!(event.name, "Ada");
    assert_eq!(event.amount, 77.1);
    assert_eq!(event.reference, "ORDER-123");
}
