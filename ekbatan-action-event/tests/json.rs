//! Reading Debezium's JSON rows: `ActionEvent::from_row` and `from_message`, with the semantics of
//! ekbatan-py's (its `tests/unit/test_streaming*.py`), typed as Java's JSON `ActionEvent`.
//!
//! The end-to-end run (`scripts/events-twins/streaming/e2e.sh`) reads rows Debezium really sent;
//! these hold every rule to a row written here.

use chrono::{DateTime, Utc};
use ekbatan_action_event::{ActionEvent, JsonObject, MessageOptions};
use serde_json::{Value, json};
use uuid::Uuid;

/// A row as Debezium's PostgreSQL connector sends it with the JSON converter: JSON columns as
/// text, times as microseconds from the epoch.
fn debezium_row() -> Value {
    json!({
        "id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b",
        "namespace": "wallet",
        "action_id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c",
        "action_name": "WalletDepositMoneyAction",
        "action_params": "{\"amount\":\"5.00\",\"note\":\"first\"}",
        "started_date": 1_785_492_930_123_456_i64,
        "completion_date": 1_785_492_931_654_321_i64,
        "model_id": "wallet-1",
        "model_type": "Wallet",
        "event_type": "WalletMoneyDepositedEvent",
        "payload": "{\"amount\":77.10,\"note\":\"first\"}",
        "event_date": 1_785_492_931_500_000_i64,
        "delivered": false,
    })
}

const DEBEZIUM: MessageOptions = MessageOptions::new()
    .json_columns_are_strings()
    .timestamps_are_epoch_micros();

fn object(value: Value) -> JsonObject {
    value.as_object().unwrap().clone()
}

fn time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

fn refusal(row: &Value, options: MessageOptions) -> String {
    ActionEvent::from_message(row, options)
        .unwrap_err()
        .to_string()
}

#[test]
fn a_debezium_row_is_read_whole() {
    let event = ActionEvent::from_message(&debezium_row(), DEBEZIUM).unwrap();
    assert_eq!(
        event,
        ActionEvent {
            id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b").unwrap(),
            namespace: "wallet".into(),
            action_id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c").unwrap(),
            action_name: "WalletDepositMoneyAction".into(),
            action_params: object(json!({"amount": "5.00", "note": "first"})),
            started_date: time("2026-07-31T10:15:30.123456Z"),
            completion_date: time("2026-07-31T10:15:31.654321Z"),
            model_id: Some("wallet-1".into()),
            model_type: Some("Wallet".into()),
            event_type: Some("WalletMoneyDepositedEvent".into()),
            // Parsed from the same text: with serde_json's `arbitrary_precision` on (an app's
            // choice, and this workspace's), 77.10 keeps its digits; a literal would not.
            payload: Some(object(
                serde_json::from_str(r#"{"amount":77.10,"note":"first"}"#).unwrap()
            )),
            event_date: time("2026-07-31T10:15:31.5Z"),
            delivered: false,
        }
    );
    assert!(!event.is_sentinel());
}

#[test]
fn a_plain_row_is_read_by_from_row() {
    // JSON columns as objects and times as ISO-8601 with a zone: no option needed.
    let mut row = debezium_row();
    row["action_params"] = json!({"amount": "5.00"});
    row["payload"] = json!({"amount": 77.10});
    row["started_date"] = json!("2026-07-31T10:15:30.123456Z");
    row["completion_date"] = json!("2026-07-31T12:15:31.654321+02:00");
    row["event_date"] = json!("2026-07-31T10:15:31.5Z");
    let event = ActionEvent::from_row(&row).unwrap();
    assert_eq!(event.started_date, time("2026-07-31T10:15:30.123456Z"));
    assert_eq!(event.completion_date, time("2026-07-31T10:15:31.654321Z"));
    assert_eq!(event.payload, Some(object(json!({"amount": 77.10}))));
    // Both forms are read with the options on too: they only allow the other form.
    assert_eq!(ActionEvent::from_message(&row, DEBEZIUM).unwrap(), event);
}

#[test]
fn delivered_is_read_as_mysql_sends_it() {
    // MySQL's and MariaDB's BOOLEAN is TINYINT(1): Debezium sends a number, and Java's transforms
    // read anything but 0 as true.
    for (sent, read) in [
        (json!(0), false),
        (json!(1), true),
        (json!(true), true),
        (json!(null), false),
    ] {
        let mut row = debezium_row();
        row["delivered"] = sent.clone();
        let event = ActionEvent::from_message(&row, DEBEZIUM).unwrap();
        assert_eq!(event.delivered, read, "{sent}");
    }
    let mut row = debezium_row();
    row.as_object_mut().unwrap().remove("delivered");
    assert!(!ActionEvent::from_message(&row, DEBEZIUM).unwrap().delivered);
    row["delivered"] = json!("yes");
    assert_eq!(
        refusal(&row, DEBEZIUM),
        "delivered is not true or false: it holds a string"
    );
}

#[test]
fn a_sentinel_row_reads_with_its_four_empty_fields() {
    let mut row = debezium_row();
    for column in ["model_id", "model_type", "event_type", "payload"] {
        row[column] = Value::Null;
    }
    let event = ActionEvent::from_message(&row, DEBEZIUM).unwrap();
    assert!(event.is_sentinel());
    assert_eq!(
        (event.model_id, event.model_type, event.payload),
        (None, None, None)
    );
    // Missing reads as null.
    let mut row = debezium_row();
    for column in ["model_id", "model_type", "event_type", "payload"] {
        row.as_object_mut().unwrap().remove(column);
    }
    assert!(
        ActionEvent::from_message(&row, DEBEZIUM)
            .unwrap()
            .is_sentinel()
    );
}

#[test]
fn a_row_without_a_required_field_is_not_an_outbox_row() {
    let mut row = debezium_row();
    row.as_object_mut().unwrap().remove("id");
    row["action_id"] = Value::Null;
    assert_eq!(
        refusal(&row, DEBEZIUM),
        "not an outbox row: missing action_id, id"
    );
    assert_eq!(
        refusal(&json!(["not", "a", "row"]), DEBEZIUM),
        "not an outbox row: the message holds an array, not a JSON object"
    );
}

#[test]
fn the_other_form_is_refused_naming_the_option() {
    // Which conversion applies is the pipeline's; a guess would be right for one and wrong for
    // the next, so a value in the form not allowed is refused, saying what allows it.
    let row = debezium_row();
    assert_eq!(
        refusal(&row, MessageOptions::new().timestamps_are_epoch_micros()),
        "action_params is text, not a JSON object; read with \
         MessageOptions::json_columns_are_strings when the connector sends JSON columns as text"
    );
    assert_eq!(
        refusal(&row, MessageOptions::new().json_columns_are_strings()),
        "started_date is a number, not ISO-8601 text; read with \
         MessageOptions::timestamps_are_epoch_micros when the connector sends times as \
         microseconds from the epoch"
    );
}

#[test]
fn ids_are_the_36_character_form_java_reads() {
    let mut row = debezium_row();
    row["id"] = json!("0198f4a21c3d7e4f8a9b0c1d2e3f4a5b"); // no hyphens: Java's UUID.fromString refuses it
    assert_eq!(refusal(&row, DEBEZIUM), "id is not a UUID");
    row["id"] = json!("0198F4A2-1C3D-7E4F-8A9B-0C1D2E3F4A5B"); // upper case: Java reads it
    assert_eq!(
        ActionEvent::from_message(&row, DEBEZIUM).unwrap().id,
        Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b").unwrap()
    );
    row["id"] = json!(42);
    assert_eq!(refusal(&row, DEBEZIUM), "id is not text: it holds a number");
}

#[test]
fn times_are_exact_to_the_microsecond_on_both_sides_of_the_epoch() {
    let mut row = debezium_row();
    row["started_date"] = json!(-1);
    row["completion_date"] = json!(253_402_300_800_000_000_i64); // 10000-01-01
    let event = ActionEvent::from_message(&row, DEBEZIUM).unwrap();
    assert_eq!(event.started_date, time("1969-12-31T23:59:59.999999Z"));
    assert_eq!(
        event.completion_date.timestamp_micros(),
        253_402_300_800_000_000
    );
    row["event_date"] = json!(1.5);
    assert_eq!(
        refusal(&row, DEBEZIUM),
        "event_date is not a whole number of microseconds that fits in 64 bits"
    );
    row["event_date"] = json!("2026-07-31T10:15:31.5"); // no zone: Java's Instant.parse refuses it
    assert_eq!(
        refusal(&row, DEBEZIUM),
        "event_date is not an ISO-8601 time with a zone, such as 2026-07-31T10:15:30.123456Z"
    );
}

#[test]
fn a_refused_json_column_is_not_repeated_in_the_error() {
    // `action_params` can hold anything an action was given, a password included; the error says
    // what is wrong with it and never what it holds.
    for params in [
        json!("password=s3cret-value"),
        json!("[\"s3cret-value\"]"),
        json!("{\"password\":\"s3cret-value\""),
        json!("\"s3cret-value\""),
        json!(["s3cret-value"]),
    ] {
        let mut row = debezium_row();
        row["action_params"] = params.clone();
        let refused = refusal(&row, DEBEZIUM);
        assert!(refused.starts_with("action_params "), "{refused}");
        assert!(!refused.contains("s3cret"), "{refused}");
    }
    // Nor is an id that is not one.
    let mut row = debezium_row();
    row["id"] = json!("s3cret-value");
    assert!(!refusal(&row, DEBEZIUM).contains("s3cret"));
}

#[test]
fn a_json_column_built_to_overflow_the_stack_is_refused() {
    // RUSTSEC-2026-0650: with serde_json's `raw_value` on (axum turns it on), text nesting
    // `$serde_json::private::RawValue` objects got past serde_json's limit of 128 levels and
    // overflowed the stack, before serde_json 1.0.157. A message's JSON column is such a text,
    // and whoever can put a key into `action_params` can write one.
    fn nested(layers: usize) -> String {
        let mut nested = "1".to_owned();
        for _ in 0..layers {
            let text = format!("{}{nested}{}", "[".repeat(120), "]".repeat(120))
                .replace('\\', "\\u005c")
                .replace('"', "\\u0022");
            nested = format!(r#"{{"$serde_json::private::RawValue":"{text}"}}"#);
        }
        nested
    }
    let mut row = debezium_row();
    row["action_params"] = json!(nested(400));
    let refused = refusal(&row, DEBEZIUM);
    assert!(
        refused.starts_with("action_params is not JSON: "),
        "{refused}"
    );
}
