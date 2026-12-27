//! `tree_to_value` turns the JSON objects the three readers hand over into the app's own type,
//! every number as it was written: `12345678901234567890123456790`, past 64 bits, into a
//! `Decimal`, which `serde_json::from_value` refuses. The Avro and Protobuf messages are the ones
//! Java's transforms wrote (`fixtures/streaming/exact-numbers`), their `action_params` given that
//! number here.
//!
//! A value the type can't take is refused naming the field, never repeating the value.

use std::path::PathBuf;

use ekbatan_action_event::avro::action_event_schema;
use ekbatan_action_event::avro::apache_avro::reader::datum::GenericDatumReader;
use ekbatan_action_event::avro::apache_avro::types::Value as AvroValue;
use ekbatan_action_event::avro::apache_avro::writer::datum::GenericDatumWriter;
use ekbatan_action_event::{ActionEvent, JsonObject, MessageOptions, tree_to_value};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Number, Value, json};

/// Past 64 bits, and past `f64`'s 17 digits.
const BIG: &str = "12345678901234567890123456790";
/// Fifty decimals: past `Decimal`'s 28 digits.
const LONG: &str = "3.14159265358979323846264338327950288419716939937510";

fn fixture(name: &str) -> Vec<u8> {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "tests/fixtures/streaming/exact-numbers",
        name,
    ]
    .iter()
    .collect();
    std::fs::read(path).unwrap()
}

fn params_text() -> String {
    format!(r#"{{"amount":{BIG},"exact":{LONG},"wide":{BIG},"signed":-{BIG},"maybe":{BIG}}}"#)
}

/// The params as an app declares them.
#[derive(Debug, Deserialize)]
struct Deposit {
    amount: Decimal,
    exact: Number,
    wide: u128,
    signed: i128,
    maybe: Option<Decimal>,
}

fn check(params: &JsonObject) {
    let typed: Deposit = tree_to_value(params).unwrap();
    assert_eq!(typed.amount.to_string(), BIG);
    assert_eq!(typed.exact.to_string(), LONG);
    assert_eq!(typed.wide.to_string(), BIG);
    assert_eq!(typed.signed.to_string(), format!("-{BIG}"));
    assert_eq!(typed.maybe.map(|m| m.to_string()).as_deref(), Some(BIG));
}

#[test]
fn from_value_refuses_what_tree_to_value_reads() {
    let params: JsonObject = serde_json::from_str(&params_text()).unwrap();
    let refused = serde_json::from_value::<Deposit>(Value::Object(params.clone()))
        .unwrap_err()
        .to_string();
    assert!(
        refused.starts_with(&format!(
            "invalid type: integer `{BIG}` as u128, expected a Decimal"
        )),
        "{refused}"
    );
    check(&params);
}

#[test]
fn a_json_row() {
    let row = |params: Value, payload: Value| {
        json!({
            "id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b",
            "namespace": "wallet",
            "action_id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c",
            "action_name": "DepositAction",
            "action_params": params,
            "started_date": "2026-07-31T10:15:30.123456Z",
            "completion_date": "2026-07-31T10:15:31.654321Z",
            "model_id": "wallet-1",
            "model_type": "Wallet",
            "event_type": "Deposited",
            "payload": payload,
            "event_date": "2026-07-31T10:15:31.5Z",
        })
    };
    // As the consumer's serde_json parses Kafka's message: the numbers keep their text.
    let params: Value = serde_json::from_str(&params_text()).unwrap();
    let event = ActionEvent::from_row(&row(params.clone(), params)).unwrap();
    check(&event.action_params);
    check(&event.payload.unwrap());

    // Debezium's way: both JSON columns as text.
    let event = ActionEvent::from_message(
        &row(json!(params_text()), json!(params_text())),
        MessageOptions::new().json_columns_are_strings(),
    )
    .unwrap();
    check(&event.action_params);
    check(&event.payload.unwrap());
}

#[test]
fn an_avro_message() {
    // Java's message, its action_params replaced: the envelope's record follows the marker and
    // the schema's fingerprint, 10 bytes.
    let java = fixture("avro/awkward.bin");
    let (header, mut datum) = java.split_at(10);
    let AvroValue::Record(mut fields) = GenericDatumReader::builder(action_event_schema())
        .build()
        .unwrap()
        .read_value(&mut datum)
        .unwrap()
    else {
        panic!("a record");
    };
    let params = fields
        .iter_mut()
        .find(|(name, _)| name == "action_params")
        .unwrap();
    assert!(matches!(&params.1, AvroValue::String(text) if !text.contains(BIG)));
    params.1 = AvroValue::String(params_text());
    let mut message = header.to_vec();
    let writer = GenericDatumWriter::builder(action_event_schema())
        .build()
        .unwrap();
    message.extend(
        writer
            .write_value_to_vec(AvroValue::Record(fields))
            .unwrap(),
    );

    let event = ActionEvent::from_avro(&message).unwrap();
    assert_eq!(event.event_type.as_deref(), Some("AwkwardEvent"));
    check(&event.action_params);
}

#[test]
fn a_protobuf_message() {
    // Java's message, its action_params given again at the end: a string field given twice takes
    // the last, in Protobuf's own rules.
    let mut message = fixture("protobuf/awkward.bin");
    let before = ActionEvent::from_protobuf(&message).unwrap();
    assert!(
        !Value::Object(before.action_params)
            .to_string()
            .contains(BIG)
    );
    prost::encoding::string::encode(5, &params_text(), &mut message);

    let event = ActionEvent::from_protobuf(&message).unwrap();
    assert_eq!(event.event_type.as_deref(), Some("AwkwardEvent"));
    check(&event.action_params);
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct Order {
    id: String,
    items: Vec<Item>,
    kind: Kind,
}

#[derive(Debug, Deserialize)]
#[allow(dead_code)]
struct Item {
    amount: Decimal,
    count: u32,
}

#[derive(Debug, Deserialize)]
enum Kind {
    Retail,
    Wholesale,
}

const SECRET: &str = "hunter2-Pa55word";

/// What tree_to_value says of `order`, checked never to hold the secret.
fn refusal(order: Value) -> String {
    let Value::Object(order) = order else {
        panic!("an object")
    };
    let message = tree_to_value::<Order>(&order).unwrap_err().to_string();
    assert!(!message.contains(SECRET), "{message}");
    assert!(!message.contains("42424242424"), "{message}");
    message
}

#[test]
fn a_value_the_type_cannot_take_is_named_never_repeated() {
    let order = |items: Value, kind: Value| json!({"id": "o-1", "items": items, "kind": kind});
    let item = json!({"amount": 1, "count": 1});
    for (given, said) in [
        (
            order(
                json!([item, {"amount": SECRET, "count": 1}]),
                json!("Retail"),
            ),
            "items[1].amount: holds text, where it takes a Decimal type representing a fixed-point \
             number",
        ),
        (
            order(
                json!([{"amount": 1, "count": 42_424_242_424_u64}]),
                json!("Retail"),
            ),
            "items[0].count: holds a number, where it takes u32",
        ),
        (
            order(json!([item]), json!(SECRET)),
            "kind: holds text, where it takes `Retail` or `Wholesale`",
        ),
        (
            json!({"id": 42_424_242_424_u64, "items": [], "kind": "Retail"}),
            "id: holds a number, where it takes a string",
        ),
        (
            order(json!([{"amount": 1}]), json!("Retail")),
            "items[0]: missing field `count`",
        ),
        (json!({"id": "o-1", "items": []}), "missing field `kind`"),
        (
            order(json!(SECRET), json!("Retail")),
            "items: holds text, where it takes a sequence",
        ),
    ] {
        assert_eq!(refusal(given), said);
    }
    // A message of the type's own, which may hold the value: the field and the kind instead.
    let said = refusal(order(
        json!([{"amount": 1e40, "count": 1}]),
        json!("Retail"),
    ));
    assert_eq!(said, "items[0].amount: holds a number its type refuses");
    let _ = (Kind::Retail, Kind::Wholesale);
}
