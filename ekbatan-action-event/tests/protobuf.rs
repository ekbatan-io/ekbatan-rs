//! Reading the Protobuf messages Java's `OutboxToProtobufTransform` writes: ported from
//! ekbatan-py's `tests/unit/test_streaming_formats.py`.
//!
//! The fixtures were written by Java itself (see `fixtures/streaming/README.md`). The envelope
//! is read with no payload type; the payload with the app's own, as Java's
//! `MyEvent.parseFrom(event.getPayload())`.

use std::path::PathBuf;

use chrono::{DateTime, Utc};
use ekbatan_action_event::ActionEvent;
use prost::Message;
use serde_json::json;
use uuid::Uuid;

fn fixture(name: &str) -> Vec<u8> {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests/fixtures/streaming/protobuf",
        name,
    ]
    .iter()
    .collect();
    std::fs::read(path).unwrap()
}

/// `wallet.proto.TestEvent`, the payload type the probe gave Java's transform, as an app
/// declares it for prost.
#[derive(Clone, PartialEq, Message)]
struct TestEvent {
    #[prost(string, tag = "1")]
    name: String,
    #[prost(double, tag = "2")]
    amount: f64,
    #[prost(string, tag = "3")]
    reference: String,
}

fn time(text: &str) -> DateTime<Utc> {
    DateTime::parse_from_rfc3339(text)
        .unwrap()
        .with_timezone(&Utc)
}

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

fn without_payload(event: &ActionEvent<Vec<u8>>) -> ActionEvent<Vec<u8>> {
    ActionEvent {
        payload: None,
        ..event.clone()
    }
}

#[test]
fn a_protobuf_message_java_wrote_is_read_whole() {
    let event = ActionEvent::from_protobuf(&fixture("event.bin")).unwrap();
    assert_eq!(without_payload(&event), an_event());
    let body = TestEvent::decode(event.payload.as_deref().unwrap()).unwrap();
    assert_eq!(
        body,
        TestEvent {
            name: "Ada".into(),
            amount: 77.1,
            reference: "ORDER-123".into(),
        }
    );
}

#[test]
fn a_protobuf_message_with_no_model() {
    let event = ActionEvent::from_protobuf(&fixture("no-model.bin")).unwrap();
    assert_eq!(
        without_payload(&event),
        ActionEvent {
            id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5d").unwrap(),
            action_id: Uuid::parse_str("0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5e").unwrap(),
            model_id: None,
            model_type: None,
            ..an_event()
        }
    );
    let body = TestEvent::decode(event.payload.as_deref().unwrap()).unwrap();
    assert_eq!(
        body,
        TestEvent {
            name: "Bo".into(),
            amount: 0.5,
            reference: "42".into(),
        }
    );
}

#[test]
fn bytes_that_are_not_a_protobuf_action_event_are_refused() {
    let refused = ActionEvent::from_protobuf(b"\xff\xff\xff\xff")
        .unwrap_err()
        .to_string();
    assert!(
        refused.starts_with("the message is not a protobuf ActionEvent: "),
        "{refused}"
    );
}
