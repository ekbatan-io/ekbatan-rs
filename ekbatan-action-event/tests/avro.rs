//! Reading the Avro messages Java's `OutboxToAvroTransform` writes: ported from ekbatan-py's
//! `tests/unit/test_streaming_formats.py`.
//!
//! The fixtures were written by Java itself (see `fixtures/streaming/README.md`): its transform
//! on two known rows, with the payload schema it was given. So these read what Java actually
//! puts on Kafka, not what an encoder of our own agrees with. Both steps are Java's: the
//! envelope, whose payload stays encoded, then the payload with its event type's own schema.

use std::path::PathBuf;

use chrono::{DateTime, TimeZone, Utc};
use ekbatan_action_event::ActionEvent;
use ekbatan_action_event::avro::apache_avro::types::Value;
use ekbatan_action_event::avro::apache_avro::{Decimal, Schema};
use ekbatan_action_event::avro::{
    ACTION_EVENT_SCHEMA, read_avro_payload, read_avro_payload_with_writer_schemas,
};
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
