//! Reading the Avro messages Java's `OutboxToAvroTransform` writes: ported from ekbatan-py's
//! `tests/unit/test_streaming_formats.py`.
//!
//! The fixtures were written by Java itself (see `fixtures/streaming/README.md`): its transform
//! on two known rows, with the payload schema it was given. So these read what Java actually
//! puts on Kafka, not what an encoder of our own agrees with. Both steps are Java's: the
//! envelope, whose payload stays encoded, then the payload with its event type's own schema.

use std::path::PathBuf;
use std::str::FromStr;

use chrono::{DateTime, TimeZone, Utc};
use ekbatan_action_event::avro::apache_avro::types::Value;
use ekbatan_action_event::avro::apache_avro::{Decimal, Schema};
use ekbatan_action_event::avro::{
    ACTION_EVENT_SCHEMA, read_avro_payload, read_avro_payload_with_writer_schemas, record_to_json,
};
use ekbatan_action_event::{ActionEvent, tree_to_value};
use serde_json::json;
use uuid::Uuid;

fn fixture(name: &str) -> Vec<u8> {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests/fixtures/streaming/avro",
        name,
    ]
    .iter()
    .collect();
    std::fs::read(path).unwrap()
}

fn payload_schema() -> Schema {
    Schema::parse_str(std::str::from_utf8(&fixture("TestEvent.avsc")).unwrap()).unwrap()
}

/// The probe's rows: three times apart, so no two can be swapped unseen.
fn time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

/// The first probe row, as every format must read it, payload aside.
fn an_event() -> ActionEvent<Vec<u8>> {
    ActionEvent {
        id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b").unwrap(),
        namespace: "wallet".into(),
        action_id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c").unwrap(),
        action_name: "WalletDepositMoneyAction".into(),
        action_params: json!({"amount": "5.00", "note": "first"})
            .as_object()
            .unwrap()
            .clone(),
        started_date: time("2026-07-31T10:15:30.123456Z"),
        completion_date: time("2026-07-31T10:15:31.654321Z"),
        model_id: Some("wallet-1".into()),
        model_type: Some("Wallet".into()),
        event_type: Some("TestEvent".into()),
        payload: None,
        event_date: time("2026-07-31T10:15:31.500000Z"),
        delivered: false,
    }
}

fn no_model() -> ActionEvent<Vec<u8>> {
    ActionEvent {
        id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5d").unwrap(),
        action_id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5e").unwrap(),
        model_id: None,
        model_type: None,
        ..an_event()
    }
}

fn without_payload(event: &ActionEvent<Vec<u8>>) -> ActionEvent<Vec<u8>> {
    ActionEvent {
        payload: None,
        ..event.clone()
    }
}

fn field<'a>(record: &'a Value, name: &str) -> &'a Value {
    let Value::Record(fields) = record else {
        panic!("not a record: {record:?}")
    };
    &fields.iter().find(|(field, _)| field == name).unwrap().1
}

fn decimal(unscaled: i64) -> Value {
    let bytes = unscaled.to_be_bytes();
    // Avro's decimal bytes are the shortest two's complement form, as Java's BigInteger gives.
    let mut start = 0;
    while start < 7
        && ((bytes[start] == 0 && bytes[start + 1] & 0x80 == 0)
            || (bytes[start] == 0xFF && bytes[start + 1] & 0x80 != 0))
    {
        start += 1;
    }
    Value::Decimal(Decimal::new(&bytes[start..]).unwrap())
}

#[test]
fn an_avro_message_java_wrote_is_read_whole() {
    // The envelope needs no payload schema; the payload is read with its own.
    let event = ActionEvent::from_avro(&fixture("event.bin")).unwrap();
    assert_eq!(without_payload(&event), an_event());
    let payload = read_avro_payload(event.payload.as_deref().unwrap(), &payload_schema()).unwrap();
    assert_eq!(field(&payload, "name"), &Value::String("Ada".into()));
    assert_eq!(field(&payload, "amount"), &decimal(7710));
    let at = Utc
        .with_ymd_and_hms(2026, 7, 31, 10, 15, 30)
        .unwrap()
        .timestamp_millis()
        + 123;
    assert_eq!(field(&payload, "at"), &Value::TimestampMillis(at));
    assert_eq!(
        field(&payload, "ref"),
        &Value::Union(2, Box::new(Value::String("ORDER-123".into())))
    );
}

#[test]
fn an_avro_message_with_no_model_and_the_union_s_other_branch() {
    let event = ActionEvent::from_avro(&fixture("no-model.bin")).unwrap();
    assert_eq!(without_payload(&event), no_model());
    let payload = read_avro_payload(event.payload.as_deref().unwrap(), &payload_schema()).unwrap();
    assert_eq!(field(&payload, "name"), &Value::String("Bo".into()));
    assert_eq!(field(&payload, "amount"), &decimal(50));
    assert_eq!(
        field(&payload, "ref"),
        &Value::Union(1, Box::new(Value::Long(42)))
    );
}

#[test]
fn an_avro_payload_schema_with_the_name_but_not_the_fields_is_refused() {
    // The fingerprint is checked before a byte is read, as Java's `fromByteBuffer` checks it: a
    // schema that merely shares the name would otherwise misread the payload.
    let event = ActionEvent::from_avro(&fixture("event.bin")).unwrap();
    let other = Schema::parse_str(
        r#"{"type":"record","name":"TestEvent","namespace":"wallet.avro",
            "fields":[{"name":"name","type":"string"}]}"#,
    )
    .unwrap();
    let refused = read_avro_payload(event.payload.as_deref().unwrap(), &other).unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("the payload was written with another schema: fingerprint "),
        "{refused}"
    );
}

#[test]
fn an_avro_message_written_with_another_envelope_schema_is_refused() {
    let mut data = fixture("event.bin");
    data[2] ^= 0xFF; // one byte of the fingerprint
    let refused = ActionEvent::from_avro(&data).unwrap_err();
    assert!(
        refused
            .to_string()
            .starts_with("the message was written with another schema: fingerprint "),
        "{refused}"
    );
}

#[test]
fn bytes_that_are_not_single_object_avro_are_refused() {
    for (data, why) in [
        (&b"\x00\x01plain avro"[..], "it does not start with C3 01"),
        (
            &b"\xc3\x01short"[..],
            "it is 7 bytes, shorter than the 10-byte header",
        ),
    ] {
        let refused = ActionEvent::from_avro(data).unwrap_err().to_string();
        assert_eq!(
            refused,
            format!("the message is not in Avro's single-object encoding: {why}")
        );
        let refused = read_avro_payload(data, &payload_schema())
            .unwrap_err()
            .to_string();
        assert_eq!(
            refused,
            format!("the payload is not in Avro's single-object encoding: {why}")
        );
    }
}

#[test]
fn the_envelope_schema_is_java_s_byte_for_byte() {
    // Copied from Java's `ActionEvent.avsc`; the probe copied the same file from Java's build.
    assert_eq!(ACTION_EVENT_SCHEMA.as_bytes(), fixture("ActionEvent.avsc"));
}

#[test]
fn a_payload_turns_into_a_type_of_the_app_s_own() {
    // What a consumer does with the record: apache-avro's serde support, into its own struct.
    #[derive(Debug, PartialEq, serde::Deserialize)]
    struct TestEvent {
        name: String,
        amount: Decimal,
        at: i64,
        #[serde(rename = "ref")]
        reference: Option<String>,
    }
    let event = ActionEvent::from_avro(&fixture("event.bin")).unwrap();
    let record = read_avro_payload(event.payload.as_deref().unwrap(), &payload_schema()).unwrap();
    let body: TestEvent = ekbatan_action_event::avro::apache_avro::from_value(&record).unwrap();
    assert_eq!(body.name, "Ada");
    assert_eq!(
        Vec::<u8>::try_from(&body.amount).unwrap(),
        7710u16.to_be_bytes()
    );
    assert_eq!(body.reference.as_deref(), Some("ORDER-123"));
    assert_eq!(body.at, 1_785_492_930_123);
}

#[test]
fn writer_schemas_are_only_looked_at_for_another_fingerprint() {
    let event = ActionEvent::from_avro(&fixture("event.bin")).unwrap();
    let payload = event.payload.unwrap();
    let unrelated = Schema::parse_str(r#"{"type":"record","name":"Other","fields":[]}"#).unwrap();
    assert_eq!(
        read_avro_payload_with_writer_schemas(&payload, &payload_schema(), &[unrelated]).unwrap(),
        read_avro_payload(&payload, &payload_schema()).unwrap()
    );
}

// ------------------------------------------------------------------- record_to_json

/// A payload type of the app's own with natural Rust types: the same type reads the JSON stream's
/// payload, so `record_to_json` + `tree_to_value` give one type for both streams.
#[derive(serde::Deserialize, Debug, PartialEq)]
struct TestEvent {
    name: String,
    amount: rust_decimal::Decimal,
    at: DateTime<Utc>,
    #[serde(rename = "ref")]
    reference: Option<serde_json::Value>,
}

#[test]
fn a_java_written_payload_reads_into_natural_types_through_record_to_json() {
    let event = ActionEvent::from_avro(&fixture("event.bin")).unwrap();
    let schema = payload_schema();
    let record = read_avro_payload(event.payload.as_deref().unwrap(), &schema).unwrap();
    let object = record_to_json(&record, &schema).unwrap();
    assert_eq!(
        serde_json::to_string(&object).unwrap(),
        r#"{"amount":77.10,"at":"2026-07-31T10:15:30.123Z","name":"Ada","ref":"ORDER-123"}"#
    );
    let payload: TestEvent = tree_to_value(&object).unwrap();
    assert_eq!(payload.amount.to_string(), "77.10", "at the schema's scale");
    assert_eq!(payload.at, time("2026-07-31T10:15:30.123Z"));
    assert_eq!(payload.reference, Some(json!("ORDER-123")));

    // The other branch of the union, and a decimal below one.
    let event = ActionEvent::from_avro(&fixture("no-model.bin")).unwrap();
    let record = read_avro_payload(event.payload.as_deref().unwrap(), &schema).unwrap();
    let payload: TestEvent = tree_to_value(&record_to_json(&record, &schema).unwrap()).unwrap();
    assert_eq!(payload.amount.to_string(), "0.50");
    assert_eq!(payload.reference, Some(json!(42)));
}

const EVERY_TYPE: &str = r#"{
  "type": "record", "name": "Every", "namespace": "wallet.avro",
  "fields": [
    {"name": "amount", "type": {"type": "bytes", "logicalType": "decimal", "precision": 70, "scale": 2}},
    {"name": "negative", "type": {"type": "bytes", "logicalType": "decimal", "precision": 10, "scale": 3}},
    {"name": "whole", "type": {"type": "bytes", "logicalType": "decimal", "precision": 70, "scale": 0}},
    {"name": "fixedAmount", "type": {"type": "fixed", "name": "Money", "size": 8, "logicalType": "decimal", "precision": 18, "scale": 4}},
    {"name": "micros", "type": {"type": "long", "logicalType": "timestamp-micros"}},
    {"name": "nanos", "type": {"type": "long", "logicalType": "timestamp-nanos"}},
    {"name": "localMicros", "type": {"type": "long", "logicalType": "local-timestamp-micros"}},
    {"name": "on", "type": {"type": "int", "logicalType": "date"}},
    {"name": "clock", "type": {"type": "long", "logicalType": "time-micros"}},
    {"name": "clockMillis", "type": {"type": "int", "logicalType": "time-millis"}},
    {"name": "data", "type": "bytes"},
    {"name": "id", "type": {"type": "string", "logicalType": "uuid"}},
    {"name": "color", "type": {"type": "enum", "name": "Color", "symbols": ["RED", "GREEN"]}},
    {"name": "ratio", "type": "double"},
    {"name": "notANumber", "type": "double"},
    {"name": "small", "type": "float"},
    {"name": "count", "type": "long"},
    {"name": "maybe", "type": ["null", "string"], "default": null},
    {"name": "lines", "type": {"type": "array", "items": {"type": "record", "name": "Line", "fields": [
      {"name": "price", "type": {"type": "bytes", "logicalType": "decimal", "precision": 10, "scale": 2}}
    ]}}},
    {"name": "first", "type": ["null", "Line"], "default": null},
    {"name": "byKey", "type": {"type": "map", "values": {"type": "long", "logicalType": "timestamp-millis"}}}
  ]
}"#;

/// Avro's decimal bytes: the shortest two's complement form of `unscaled`, as Java writes them.
fn decimal_of(unscaled: &str) -> Value {
    let big: num_bigint::BigInt = unscaled.parse().unwrap();
    Value::Decimal(Decimal::new(big.to_signed_bytes_be()).unwrap())
}

#[derive(serde::Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
#[allow(dead_code)]
enum Color {
    #[serde(rename = "RED")]
    Red,
    #[serde(rename = "GREEN")]
    Green,
}

#[derive(serde::Deserialize, Debug)]
struct Line {
    price: rust_decimal::Decimal,
}

#[derive(serde::Deserialize, Debug)]
#[serde(rename_all = "camelCase")]
struct Every {
    amount: serde_json::Number,
    negative: rust_decimal::Decimal,
    whole: serde_json::Number,
    fixed_amount: rust_decimal::Decimal,
    micros: DateTime<Utc>,
    nanos: DateTime<Utc>,
    local_micros: chrono::NaiveDateTime,
    on: chrono::NaiveDate,
    clock: chrono::NaiveTime,
    clock_millis: chrono::NaiveTime,
    data: String,
    id: Uuid,
    color: Color,
    ratio: f64,
    not_a_number: String,
    small: f32,
    count: i64,
    maybe: Option<String>,
    lines: Vec<Line>,
    first: Option<Line>,
    by_key: std::collections::BTreeMap<String, DateTime<Utc>>,
}

fn every_record() -> Value {
    let sixty = "123456789012345678901234567890123456789012345678901234567890";
    Value::Record(vec![
        ("amount".into(), decimal_of(&format!("{sixty}50"))),
        ("negative".into(), decimal_of("-5")),
        ("whole".into(), decimal_of(sixty)),
        ("fixedAmount".into(), {
            let Value::Decimal(decimal) = decimal_of("12345") else {
                unreachable!()
            };
            let mut bytes = vec![0u8; 8];
            let raw: Vec<u8> = num_bigint::BigInt::from(decimal).to_signed_bytes_be();
            bytes[8 - raw.len()..].copy_from_slice(&raw);
            Value::Decimal(Decimal::new(&bytes).unwrap())
        }),
        (
            "micros".into(),
            Value::TimestampMicros(1_798_592_150_123_456),
        ),
        (
            "nanos".into(),
            Value::TimestampNanos(1_798_592_150_123_456_789),
        ),
        (
            "localMicros".into(),
            Value::LocalTimestampMicros(1_798_592_150_100_000),
        ),
        ("on".into(), Value::Date(20_817)),
        ("clock".into(), Value::TimeMicros(36_930_120_000)),
        ("clockMillis".into(), Value::TimeMillis(36_930_120)),
        ("data".into(), Value::Bytes(vec![1, 2, 255])),
        ("id".into(), Value::Uuid(Uuid::nil())),
        ("color".into(), Value::Enum(1, "GREEN".into())),
        ("ratio".into(), Value::Double(0.1)),
        ("notANumber".into(), Value::Double(f64::NAN)),
        ("small".into(), Value::Float(1.1)),
        ("count".into(), Value::Long(i64::MAX)),
        ("maybe".into(), Value::Union(0, Box::new(Value::Null))),
        (
            "lines".into(),
            Value::Array(vec![
                Value::Record(vec![("price".into(), decimal_of("12050"))]),
                Value::Record(vec![("price".into(), decimal_of("1"))]),
            ]),
        ),
        (
            "first".into(),
            Value::Union(
                1,
                Box::new(Value::Record(vec![("price".into(), decimal_of("700"))])),
            ),
        ),
        (
            "byKey".into(),
            Value::Map(
                [
                    ("b".to_owned(), Value::TimestampMillis(0)),
                    ("a".to_owned(), Value::TimestampMillis(1_500)),
                ]
                .into_iter()
                .collect(),
            ),
        ),
    ])
}

#[test]
fn record_to_json_gives_each_avro_type_java_s_json_shape() {
    let schema = Schema::parse_str(EVERY_TYPE).unwrap();
    let record = every_record();
    // The value is one Avro accepts for the schema.
    record
        .validate(&schema)
        .expect("the test record matches its schema");
    let object = record_to_json(&record, &schema).unwrap();
    let sixty = "123456789012345678901234567890123456789012345678901234567890";
    assert_eq!(
        serde_json::Value::Object(object.clone()),
        json!({
            "amount": serde_json::Number::from_str(&format!("{sixty}.50")).unwrap(),
            "negative": serde_json::Number::from_str("-0.005").unwrap(),
            "whole": serde_json::Number::from_str(sixty).unwrap(),
            "fixedAmount": serde_json::Number::from_str("1.2345").unwrap(),
            "micros": "2026-12-30T00:55:50.123456Z",
            "nanos": "2026-12-30T00:55:50.123456789Z",
            "localMicros": "2026-12-30T00:55:50.100",
            "on": "2026-12-30",
            "clock": "10:15:30.120",
            "clockMillis": "10:15:30.120",
            "data": "AQL/",
            "id": "00000000-0000-0000-0000-000000000000",
            "color": "GREEN",
            "ratio": 0.1,
            "notANumber": "NaN",
            "small": serde_json::Number::from_str("1.1").unwrap(),
            "count": i64::MAX,
            "maybe": null,
            "lines": [{"price": serde_json::Number::from_str("120.50").unwrap()},
                      {"price": serde_json::Number::from_str("0.01").unwrap()}],
            "first": {"price": serde_json::Number::from_str("7.00").unwrap()},
            "byKey": {"a": "1970-01-01T00:00:01.500Z", "b": "1970-01-01T00:00:00Z"},
        })
    );
    let every: Every = tree_to_value(&object).unwrap();
    assert_eq!(
        every.amount.to_string(),
        format!("{sixty}.50"),
        "every digit"
    );
    assert_eq!(every.negative.to_string(), "-0.005");
    assert_eq!(every.whole.to_string(), sixty);
    assert_eq!(every.fixed_amount.to_string(), "1.2345");
    assert_eq!(every.micros, time("2026-12-30T00:55:50.123456Z"));
    assert_eq!(every.nanos, time("2026-12-30T00:55:50.123456789Z"));
    assert_eq!(every.local_micros.to_string(), "2026-12-30 00:55:50.100");
    assert_eq!(every.on.to_string(), "2026-12-30");
    assert_eq!(every.clock.to_string(), "10:15:30.120");
    assert_eq!(every.clock_millis, every.clock);
    assert_eq!(every.data, "AQL/");
    assert_eq!(every.id, Uuid::nil());
    assert!(matches!(every.color, Color::Green));
    assert_eq!((every.ratio, every.not_a_number.as_str()), (0.1, "NaN"));
    assert_eq!(every.small, 1.1_f32);
    assert_eq!(every.count, i64::MAX);
    assert_eq!(every.maybe, None);
    assert_eq!(every.lines[0].price.to_string(), "120.50");
    assert_eq!(every.first.unwrap().price.to_string(), "7.00");
    assert_eq!(every.by_key["a"], time("1970-01-01T00:00:01.5Z"));
}

#[test]
fn record_to_json_names_the_field_it_can_t_turn_and_never_its_value() {
    let schema = Schema::parse_str(
        r#"{"type": "record", "name": "Dated", "fields": [
            {"name": "lines", "type": {"type": "array", "items": {"type": "record", "name": "L", "fields": [
                {"name": "on", "type": {"type": "int", "logicalType": "date"}}]}}}]}"#,
    )
    .unwrap();
    let record = Value::Record(vec![(
        "lines".into(),
        Value::Array(vec![
            Value::Record(vec![("on".into(), Value::Date(0))]),
            Value::Record(vec![("on".into(), Value::Date(i32::MAX))]),
        ]),
    )]);
    let error = record_to_json(&record, &schema).unwrap_err().to_string();
    assert!(
        error.starts_with("lines[1].on: it holds a date outside the years"),
        "{error}"
    );
    assert!(!error.contains(&i32::MAX.to_string()));

    // A value that doesn't match its schema: a string where a date is due.
    let wrong = Value::Record(vec![(
        "lines".into(),
        Value::Array(vec![Value::Record(vec![(
            "on".into(),
            Value::String("secret".into()),
        )])]),
    )]);
    let error = record_to_json(&wrong, &schema).unwrap_err().to_string();
    assert_eq!(error, "lines[0].on: it does not match its schema");
}
