//! Java's Debezium transform tests, ported where the case puts a value on Kafka that this crate's
//! readers must read, and the readers had no test of it yet:
//!
//! - `JsonToAvroTest`: Java's transform writes a JSON payload into the event's Avro record; here
//!   the record each case writes (Java's asserted output, built as an Avro value and checked
//!   against its schema) is read with `record_to_json`, as a consumer reads it;
//! - `OutboxToProtobufTransformTest`: an envelope time before 1970, written as Java's transform
//!   writes it (seconds negative, nanoseconds not), read with `ActionEvent::from_protobuf`;
//! - `OutboxColumnsTest`: Debezium's `time.precision.mode=connect`, whose milliseconds reach the
//!   JSON reader (`ActionEvent::from_message`), where Java's transform turns them into the same
//!   instant.
//!
//! Each case keeps Java's name. Where Rust reads the input another way, the case pins what Rust
//! does; docs/JAVA-TESTS-LEDGER.md (part di-streaming) gives Java's output beside it. The cases
//! where Java's transform refuses a payload are not here: nothing reaches Kafka to read.

#![cfg(all(feature = "avro", feature = "protobuf"))]

use chrono::{DateTime, Utc};
use ekbatan_action_event::avro::apache_avro::Schema;
use ekbatan_action_event::avro::apache_avro::types::Value;
use ekbatan_action_event::avro::record_to_json;
use ekbatan_action_event::{ActionEvent, MessageOptions};
use prost::Message;
use serde_json::json;

// ------------------------------------------------------------------------------------- helpers

fn time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text).unwrap().to_utc()
}

/// A payload schema of one record, `TestEvent`, as Java's cases declare it.
fn record_schema(fields: &str) -> Schema {
    Schema::parse_str(&format!(
        r#"{{"type":"record","name":"TestEvent","namespace":"wallet.avro","fields":[{fields}]}}"#
    ))
    .unwrap()
}

/// What a consumer gets from the record Java's case writes: `record_to_json`'s object. The record
/// is first checked against its schema, so it is one Java's transform could have written.
fn read(schema: &Schema, fields: Vec<(&str, Value)>) -> serde_json::Value {
    let record = Value::Record(
        fields
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect(),
    );
    record
        .validate(schema)
        .expect("the record matches its schema");
    serde_json::Value::Object(record_to_json(&record, schema).unwrap())
}

fn optional(branch: u32, value: Value) -> Value {
    Value::Union(branch, Box::new(value))
}

// ------------------------------------------------------------------------------- JsonToAvroTest

/// `{"s":"x","n":7,"b":true,"d":1.5}` into a string, a long, a boolean and a double.
#[test]
fn well_typed_values_convert() {
    let schema = record_schema(
        r#"{"name":"s","type":"string"},{"name":"n","type":"long"},
           {"name":"b","type":"boolean"},{"name":"d","type":"double"}"#,
    );
    let read = read(
        &schema,
        vec![
            ("s", Value::String("x".into())),
            ("n", Value::Long(7)),
            ("b", Value::Boolean(true)),
            ("d", Value::Double(1.5)),
        ],
    );
    assert_eq!(read, json!({"s": "x", "n": 7, "b": true, "d": 1.5}));
}

/// Java's transform picks the `Card` branch of `["null", Card, Bank]`; the consumer gets the card.
#[test]
fn a_union_of_records_picks_the_branch_that_explains_the_payload() {
    let schema = record_schema(
        r#"{"name":"method","type":["null",
             {"type":"record","name":"Card","fields":[
               {"name":"kind","type":"string"},{"name":"last4","type":"string"}]},
             {"type":"record","name":"Bank","fields":[
               {"name":"kind","type":"string"},
               {"name":"iban","type":["null","string"],"default":null}]}],
           "default":null}"#,
    );
    let card = Value::Record(vec![
        ("kind".into(), Value::String("card".into())),
        ("last4".into(), Value::String("1234".into())),
    ]);
    let read = read(&schema, vec![("method", optional(1, card))]);
    assert_eq!(read, json!({"method": {"kind": "card", "last4": "1234"}}));
}

/// Java writes a double's NaN and infinities from the payload's texts; the consumer gets Java's
/// texts back, as for a double (avro.rs `record_to_json_gives_each_avro_type_java_s_json_shape`).
#[test]
fn nan_and_infinity_as_text_fill_a_float() {
    let schema = record_schema(r#"{"name":"f","type":"float"}"#);
    let shown: Vec<serde_json::Value> = [f32::NAN, f32::INFINITY, f32::NEG_INFINITY]
        .into_iter()
        .map(|value| read(&schema, vec![("f", Value::Float(value))])["f"].clone())
        .collect();
    println!("float NaN, Infinity, -Infinity read as: {shown:?}");
    assert_eq!(shown, [json!("NaN"), json!("Infinity"), json!("-Infinity")]);
}

#[test]
fn nan_as_text_fills_an_optional_double_and_a_union_without_a_string_branch() {
    let optional_double = record_schema(r#"{"name":"d","type":["null","double"],"default":null}"#);
    let numbers = record_schema(r#"{"name":"d","type":["null","long","double"],"default":null}"#);

    let nan = read(
        &optional_double,
        vec![("d", optional(1, Value::Double(f64::NAN)))],
    );
    let minus_infinity = read(
        &numbers,
        vec![("d", optional(2, Value::Double(f64::NEG_INFINITY)))],
    );

    assert_eq!(nan, json!({"d": "NaN"}));
    assert_eq!(minus_infinity, json!({"d": "-Infinity"}));
}

/// `1.0`, `1e2`, `-0` and 2147483647 into an int, `1.0E10` and the largest long into a long: each
/// is a whole number on Kafka and reaches the consumer as one.
#[test]
fn a_whole_value_written_with_a_fraction_or_an_exponent_passes() {
    let as_int = record_schema(r#"{"name":"n","type":"int"}"#);
    let as_long = record_schema(r#"{"name":"n","type":"long"}"#);

    let ints: Vec<serde_json::Value> = [1, 100, 0, i32::MAX]
        .into_iter()
        .map(|n| read(&as_int, vec![("n", Value::Int(n))])["n"].clone())
        .collect();
    let longs: Vec<serde_json::Value> = [10_000_000_000, i64::MAX]
        .into_iter()
        .map(|n| read(&as_long, vec![("n", Value::Long(n))])["n"].clone())
        .collect();

    assert_eq!(ints, [json!(1), json!(100), json!(0), json!(2_147_483_647)]);
    assert_eq!(
        longs,
        [
            json!(10_000_000_000_i64),
            json!(9_223_372_036_854_775_807_i64)
        ]
    );
}

/// The values Java's case lets through: the largest double and float, a float's infinity given
/// as text, and `1e-400`, which is 0 in a double.
#[test]
fn a_number_past_the_range_of_a_double_or_a_float_fails_rather_than_turning_into_infinity() {
    let as_double = record_schema(r#"{"name":"n","type":"double"}"#);
    let as_float = record_schema(r#"{"name":"n","type":"float"}"#);

    let largest_double = read(&as_double, vec![("n", Value::Double(f64::MAX))]);
    let largest_float = read(&as_float, vec![("n", Value::Float(f32::MAX))]);
    let float_infinity = read(&as_float, vec![("n", Value::Float(f32::INFINITY))]);
    let zero = read(&as_double, vec![("n", Value::Double(0.0))]);

    println!(
        "largest double: {largest_double}, largest float: {largest_float}, \
         float infinity: {float_infinity}, zero: {zero}"
    );
    assert_eq!(largest_double["n"].as_f64(), Some(f64::MAX));
    // The float's own shortest text (Java's `3.4028235E38`), in plain digits: as a float, the
    // largest one again.
    let float_text = largest_float["n"].to_string();
    assert_eq!(float_text, "340282350000000000000000000000000000000");
    assert_eq!(float_text.parse::<f32>(), Ok(f32::MAX));
    assert_eq!(float_infinity, json!({"n": "Infinity"}));
    assert_eq!(zero["n"].as_f64(), Some(0.0));
}

#[test]
fn a_fraction_in_a_union_of_int_and_double_goes_to_the_double() {
    let schema = record_schema(r#"{"name":"n","type":["null","int","double"],"default":null}"#);

    let fraction = read(&schema, vec![("n", optional(2, Value::Double(1.5)))]);
    let whole = read(&schema, vec![("n", optional(1, Value::Int(7)))]);

    assert_eq!(fraction, json!({"n": 1.5}));
    assert_eq!(whole, json!({"n": 7}));
}

#[test]
fn a_number_in_a_union_with_a_number_branch_stays_a_number() {
    let string_first =
        record_schema(r#"{"name":"n","type":["null","string","long"],"default":null}"#);
    let double_after =
        record_schema(r#"{"name":"n","type":["null","string","double"],"default":null}"#);

    let long = read(&string_first, vec![("n", optional(2, Value::Long(42)))]);
    let double = read(&double_after, vec![("n", optional(2, Value::Double(1.5)))]);

    assert_eq!(long, json!({"n": 42}));
    assert_eq!(double, json!({"n": 1.5}));
}

/// The texts `"NaN"` and `"Infinity"` stay text in `["null","double","string"]`: the consumer gets
/// the same JSON as from a double holding NaN, so the type the app reads it into decides.
#[test]
fn the_text_nan_in_a_union_with_a_string_branch_stays_text() {
    let schema = record_schema(r#"{"name":"n","type":["null","double","string"],"default":null}"#);

    let nan = read(
        &schema,
        vec![("n", optional(2, Value::String("NaN".into())))],
    );
    let infinity = read(
        &schema,
        vec![("n", optional(2, Value::String("Infinity".into())))],
    );

    assert_eq!(nan, json!({"n": "NaN"}));
    assert_eq!(infinity, json!({"n": "Infinity"}));
}

#[test]
fn nested_records_and_arrays_convert_all_the_way_down() {
    let schema = record_schema(
        r#"{"name":"lines","type":{"type":"array","items":{"type":"record","name":"Line","fields":[
             {"name":"sku","type":"string"},{"name":"qty","type":"int"}]}}}"#,
    );
    let line = |sku: &str, qty: i32| {
        Value::Record(vec![
            ("sku".into(), Value::String(sku.into())),
            ("qty".into(), Value::Int(qty)),
        ])
    };

    let read = read(
        &schema,
        vec![("lines", Value::Array(vec![line("A", 2), line("B", 3)]))],
    );

    assert_eq!(
        read,
        json!({"lines": [{"sku": "A", "qty": 2}, {"sku": "B", "qty": 3}]})
    );
}

// ----------------------------------------------------------------- OutboxToProtobufTransformTest

/// Java's `ActionEvent.proto`, as a producer writes it: `schemas/ActionEvent.proto`'s field numbers.
#[derive(Clone, PartialEq, Message)]
struct Envelope {
    #[prost(string, tag = "1")]
    id: String,
    #[prost(string, tag = "2")]
    namespace: String,
    #[prost(string, tag = "3")]
    action_id: String,
    #[prost(string, tag = "4")]
    action_name: String,
    #[prost(string, tag = "5")]
    action_params: String,
    #[prost(message, optional, tag = "6")]
    started_date: Option<prost_types::Timestamp>,
    #[prost(message, optional, tag = "7")]
    completion_date: Option<prost_types::Timestamp>,
    #[prost(string, optional, tag = "8")]
    model_id: Option<String>,
    #[prost(string, optional, tag = "9")]
    model_type: Option<String>,
    #[prost(string, optional, tag = "10")]
    event_type: Option<String>,
    #[prost(bytes = "vec", optional, tag = "11")]
    payload: Option<Vec<u8>>,
    #[prost(message, optional, tag = "12")]
    event_date: Option<prost_types::Timestamp>,
    #[prost(bool, tag = "13")]
    delivered: bool,
}

fn envelope_with_event_date(event_date: prost_types::Timestamp) -> Vec<u8> {
    let now = prost_types::Timestamp {
        seconds: 1_785_492_930,
        nanos: 123_000_000,
    };
    Envelope {
        id: "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b".into(),
        namespace: "wallet".into(),
        action_id: "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c".into(),
        action_name: "DepositMoney".into(),
        action_params: r#"{"amount":"5.00"}"#.into(),
        started_date: Some(now),
        completion_date: Some(now),
        model_id: Some("wallet-1".into()),
        model_type: Some("Wallet".into()),
        event_type: Some("TestEvent".into()),
        payload: Some(vec![1, 2, 3]),
        event_date: Some(event_date),
        delivered: false,
    }
    .encode_to_vec()
}

/// Java's transform splits 1969-07-20T20:17:40.123456Z into negative seconds and nanoseconds in
/// 0..999,999,999 (floor division), as a Timestamp must hold them; the reader gives the instant
/// back. The split `/` and `%` would have made (nanoseconds below zero) is refused, not read as
/// another time.
#[test]
fn an_instant_before_1970_keeps_the_non_negative_nanos_protobuf_requires() {
    let apollo = time("1969-07-20T20:17:40.123456Z");
    let written = prost_types::Timestamp {
        seconds: apollo.timestamp(),
        nanos: i32::try_from(apollo.timestamp_subsec_nanos()).unwrap(),
    };
    assert!(written.seconds < 0);
    assert!((0..1_000_000_000).contains(&written.nanos));

    let event = ActionEvent::from_protobuf(&envelope_with_event_date(written)).unwrap();
    assert_eq!(event.event_date, apollo);

    let truncated = prost_types::Timestamp {
        seconds: written.seconds + 1,
        nanos: written.nanos - 1_000_000_000,
    };
    let refused = ActionEvent::from_protobuf(&envelope_with_event_date(truncated)).unwrap_err();
    println!("a Timestamp with negative nanoseconds: {refused}");
    assert_eq!(
        refused.to_string(),
        "event_date has nanoseconds outside 0 to 999,999,999, which no Timestamp may have"
    );
}

// ---------------------------------------------------------------------------- OutboxColumnsTest

/// A row as Debezium's JSON converter sends it: JSON columns as text, times as numbers.
fn debezium_row(started_date: serde_json::Value) -> serde_json::Value {
    json!({
        "id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b",
        "namespace": "wallet",
        "action_id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c",
        "action_name": "DepositMoney",
        "action_params": "{\"amount\":\"5.00\"}",
        "started_date": started_date,
        "completion_date": 1_785_492_930_123_000_i64,
        "model_id": "wallet-1",
        "model_type": "Wallet",
        "event_type": "TestEvent",
        "payload": "{\"name\":\"Ada\"}",
        "event_date": 1_785_492_930_123_000_i64,
        "delivered": false,
    })
}

/// Java: with `time.precision.mode=connect`, Debezium sends a zone-less timestamp column as a
/// `java.util.Date`, milliseconds, and the transform reads it as the same instant. Rust's JSON
/// reader takes a number only as microseconds (`MessageOptions::timestamps_are_epoch_micros`,
/// whose docs say `connect` sends milliseconds): with the option, the milliseconds of
/// 2026-07-31T10:15:30.123Z read as a time in January 1970; without it, the number is refused.
#[test]
fn time_precision_mode_connect_sends_a_java_util_date() {
    let millis = 1_785_492_930_123_i64; // 2026-07-31T10:15:30.123Z
    let row = debezium_row(json!(millis));

    let debezium = MessageOptions::new()
        .json_columns_are_strings()
        .timestamps_are_epoch_micros();
    let read = ActionEvent::from_message(&row, debezium).unwrap();
    let refused = ActionEvent::from_message(&row, MessageOptions::new().json_columns_are_strings())
        .unwrap_err();

    println!(
        "milliseconds read as microseconds: {}; without the option: {refused}",
        read.started_date
    );
    assert_eq!(read.started_date, time("1970-01-21T15:58:12.930123Z"));
    assert_eq!(
        refused.to_string(),
        "started_date is a number, not ISO-8601 text; read with \
         MessageOptions::timestamps_are_epoch_micros when the connector sends times as \
         microseconds from the epoch"
    );
}
