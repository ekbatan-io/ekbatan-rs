//! The awkward event's numbers reach a consumer as they were written, from every format: a
//! trailing zero, 18 and 50 decimals, 60 digits, an exponent, a negative, a whole number past 64
//! bits, the largest 64-bit one, a double, and text with Persian, an emoji, quotes, a backslash, a
//! newline and a control character.
//!
//! The Avro and Protobuf messages were written by Java's own transforms, from a row whose
//! `payload` and `action_params` are `fixtures/streaming/exact-numbers/input/` (see that folder's
//! README). The JSON rows are built here from the same text: one as Debezium sends it, with the
//! JSON columns as text, and one as a plain row.
//!
//! This crate turns on serde_json's `arbitrary_precision`, so a number keeps its text in the
//! readers' JSON objects and in the consumer's own `serde_json` too: `120.50` stays `120.50`.
//! Without it every one of these numbers but the largest long and the double would change.

use std::path::PathBuf;

use ekbatan_action_event::avro::apache_avro::Schema;
use ekbatan_action_event::avro::apache_avro::types::Value as AvroValue;
use ekbatan_action_event::avro::read_avro_payload;
use ekbatan_action_event::{ActionEvent, JsonObject, MessageOptions};
use num_bigint::{BigInt, Sign};
use prost::Message;
use prost_types::field_descriptor_proto::Type;
use serde::Deserialize;
use serde_json::{Number, Value, json};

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

fn fixture_text(name: &str) -> String {
    String::from_utf8(fixture(name)).unwrap()
}

const TEXT: &str = "Persian: \u{633}\u{644}\u{627}\u{645}, emoji: \u{1f642}, \"q\" \\ \n \u{1}";

/// Each number as Java, Python and this port write it, then the text.
const WRITTEN: [(&str, &str); 9] = [
    ("trailingZero", "120.50"),
    ("eighteenDecimals", "0.123456789012345678"),
    (
        "fiftyDecimals",
        "3.14159265358979323846264338327950288419716939937510",
    ),
    (
        "sixtyDigits",
        "123456789012345678901234567890.123456789012345678901234567890",
    ),
    ("tiny", "1E-7"),
    ("negative", "-0.01"),
    ("hugeWhole", "1180591620717411303424"),
    ("largestLong", "9223372036854775807"),
    ("aDouble", "0.1"),
];

/// serde_json writes an exponent with a small `e`: `1E-7` comes back as `1e-7`, the same number.
fn as_serde_json_writes_it(written: &str) -> String {
    written.replace('E', "e")
}

/// Each number of a JSON object as its text, and its `text`.
fn numbers_of(object: &JsonObject) -> Vec<(String, String)> {
    let mut seen: Vec<(String, String)> = WRITTEN
        .iter()
        .map(|(key, _)| {
            let value = &object[*key];
            assert!(value.is_number(), "{key} is {value}");
            ((*key).to_owned(), value.to_string())
        })
        .collect();
    seen.push((
        "text".to_owned(),
        object["text"].as_str().unwrap().to_owned(),
    ));
    seen
}

fn written_as_serde_json_writes_it() -> Vec<(String, String)> {
    let mut want: Vec<(String, String)> = WRITTEN
        .iter()
        .map(|(key, text)| ((*key).to_owned(), as_serde_json_writes_it(text)))
        .collect();
    want.push(("text".to_owned(), TEXT.to_owned()));
    want
}

/// The awkward event as a consumer declares it: a decimal too long for any fixed-size type as
/// serde_json's `Number`, which keeps its text.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Awkward {
    trailing_zero: Number,
    eighteen_decimals: Number,
    fifty_decimals: Number,
    sixty_digits: Number,
    tiny: Number,
    negative: Number,
    huge_whole: u128,
    largest_long: i64,
    a_double: f64,
    text: String,
}

impl Awkward {
    fn shown(&self) -> Vec<(String, String)> {
        vec![
            ("trailingZero".into(), self.trailing_zero.to_string()),
            (
                "eighteenDecimals".into(),
                self.eighteen_decimals.to_string(),
            ),
            ("fiftyDecimals".into(), self.fifty_decimals.to_string()),
            ("sixtyDigits".into(), self.sixty_digits.to_string()),
            ("tiny".into(), self.tiny.to_string()),
            ("negative".into(), self.negative.to_string()),
            ("hugeWhole".into(), self.huge_whole.to_string()),
            ("largestLong".into(), self.largest_long.to_string()),
            ("aDouble".into(), format!("{:?}", self.a_double)),
            ("text".into(), self.text.clone()),
        ]
    }
}

fn row_text() -> String {
    format!(
        r#"{{"id":"0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b","namespace":"wallet","action_id":"0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c","action_name":"AwkwardAction","action_params":{params},"started_date":"2026-07-31T10:15:30.123456Z","completion_date":"2026-07-31T10:15:31.654321Z","model_id":"wallet-1","model_type":"Wallet","event_type":"AwkwardEvent","payload":{payload},"event_date":"2026-07-31T10:15:31.5Z","delivered":false}}"#,
        params = fixture_text("input/params.json"),
        payload = fixture_text("input/payload.json"),
    )
}

#[test]
fn the_input_is_the_awkward_event() {
    let params: JsonObject = serde_json::from_str(&fixture_text("input/params.json")).unwrap();
    assert_eq!(numbers_of(&params), written_as_serde_json_writes_it());
    let payload = fixture_text("input/payload.json");
    for (key, text) in WRITTEN {
        assert!(payload.contains(&format!("\"{key}\":{text}")), "{key}");
    }
}

#[test]
fn a_json_row_keeps_every_number() {
    // The consumer parses Kafka's message itself: its serde_json keeps the digits as well.
    let row: Value = serde_json::from_str(&row_text()).unwrap();
    let event = ActionEvent::from_row(&row).unwrap();
    assert_eq!(
        numbers_of(&event.action_params),
        written_as_serde_json_writes_it()
    );
    let payload = event.payload.unwrap();
    assert_eq!(numbers_of(&payload), written_as_serde_json_writes_it());
    let typed: Awkward = serde_json::from_value(Value::Object(payload)).unwrap();
    assert_eq!(typed.shown(), written_as_serde_json_writes_it());
}

#[test]
fn a_debezium_row_with_json_as_text_keeps_every_number() {
    // Debezium sends the two JSON columns as text, parsed by the reader.
    let row = json!({
        "id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b",
        "namespace": "wallet",
        "action_id": "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c",
        "action_name": "AwkwardAction",
        "action_params": fixture_text("input/params.json"),
        "started_date": 1_785_492_930_123_456_i64,
        "completion_date": 1_785_492_931_654_321_i64,
        "model_id": "wallet-1",
        "model_type": "Wallet",
        "event_type": "AwkwardEvent",
        "payload": fixture_text("input/payload.json"),
        "event_date": 1_785_492_931_500_000_i64,
        "delivered": false,
    });
    let options = MessageOptions::new()
        .json_columns_are_strings()
        .timestamps_are_epoch_micros();
    let event = ActionEvent::from_message(&row, options).unwrap();
    assert_eq!(
        numbers_of(&event.action_params),
        written_as_serde_json_writes_it()
    );
    let typed: Awkward = serde_json::from_value(Value::Object(event.payload.unwrap())).unwrap();
    assert_eq!(typed.shown(), written_as_serde_json_writes_it());
}

/// An Avro decimal's value as text, with the point where the schema's scale puts it.
fn decimal_text(unscaled: BigInt, scale: usize) -> String {
    let sign = if unscaled.sign() == Sign::Minus {
        "-"
    } else {
        ""
    };
    let digits = format!("{:0>width$}", unscaled.magnitude(), width = scale + 1);
    let (whole, fraction) = digits.split_at(digits.len() - scale);
    if scale == 0 {
        format!("{sign}{whole}")
    } else {
        format!("{sign}{whole}.{fraction}")
    }
}

#[test]
fn avro_keeps_every_number() {
    let event = ActionEvent::from_avro(&fixture("avro/awkward.bin")).unwrap();
    assert_eq!(
        numbers_of(&event.action_params),
        written_as_serde_json_writes_it()
    );

    let schema_text = fixture_text("avro/AwkwardEvent.avsc");
    let schema = Schema::parse_str(&schema_text).unwrap();
    let scales: serde_json::Map<String, Value> = serde_json::from_str::<Value>(&schema_text)
        .unwrap()["fields"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|field| {
            let scale = field["type"].get("scale")?;
            Some((field["name"].as_str()?.to_owned(), scale.clone()))
        })
        .collect();
    let AvroValue::Record(fields) =
        read_avro_payload(event.payload.as_deref().unwrap(), &schema).unwrap()
    else {
        panic!("a record");
    };
    let shown: Vec<(String, String)> = fields
        .into_iter()
        .filter(|(name, _)| !name.starts_with("model"))
        .map(|(name, value)| {
            let text = match value {
                AvroValue::Decimal(decimal) => {
                    let scale = scales[&name].as_u64().unwrap() as usize;
                    decimal_text(BigInt::from(decimal), scale)
                }
                AvroValue::Long(long) => long.to_string(),
                AvroValue::Double(double) => format!("{double:?}"),
                AvroValue::String(text) => text,
                other => panic!("{name}: {other:?}"),
            };
            (name, text)
        })
        .collect();
    // Avro's own types: each decimal at the scale its schema gives, which fits it exactly, so
    // `1E-7` is `0.0000001`; the long a long, the double a double.
    let mut want = written_as_serde_json_writes_it();
    want[4].1 = "0.0000001".to_owned();
    assert_eq!(shown, want);
}

/// `wallet.proto.AwkwardEvent`, the payload type the probe gave Java's transform, as an app
/// declares it for prost: Protobuf has no decimal, so each one is a `string`.
#[derive(Clone, PartialEq, Message)]
struct AwkwardEvent {
    #[prost(string, tag = "1")]
    model_id: String,
    #[prost(string, tag = "2")]
    model_name: String,
    #[prost(string, tag = "3")]
    trailing_zero: String,
    #[prost(string, tag = "4")]
    eighteen_decimals: String,
    #[prost(string, tag = "5")]
    fifty_decimals: String,
    #[prost(string, tag = "6")]
    sixty_digits: String,
    #[prost(string, tag = "7")]
    tiny: String,
    #[prost(string, tag = "8")]
    negative: String,
    #[prost(string, tag = "9")]
    huge_whole: String,
    #[prost(int64, tag = "10")]
    largest_long: i64,
    #[prost(double, tag = "11")]
    a_double: f64,
    #[prost(string, tag = "12")]
    text: String,
}

#[test]
fn the_protobuf_type_is_the_one_java_was_given() {
    let set =
        prost_types::FileDescriptorSet::decode(&*fixture("protobuf/AwkwardEvent.desc")).unwrap();
    let message = set.file[0]
        .message_type
        .iter()
        .find(|m| m.name() == "AwkwardEvent")
        .unwrap();
    let fields: Vec<(i32, &str, Type)> = message
        .field
        .iter()
        .map(|f| (f.number(), f.name(), f.r#type()))
        .collect();
    let string = Type::String;
    assert_eq!(
        fields,
        [
            (1, "model_id", string),
            (2, "model_name", string),
            (3, "trailing_zero", string),
            (4, "eighteen_decimals", string),
            (5, "fifty_decimals", string),
            (6, "sixty_digits", string),
            (7, "tiny", string),
            (8, "negative", string),
            (9, "huge_whole", string),
            (10, "largest_long", Type::Int64),
            (11, "a_double", Type::Double),
            (12, "text", string),
        ]
    );
}

#[test]
fn protobuf_keeps_every_number_a_string_field_holds() {
    let event = ActionEvent::from_protobuf(&fixture("protobuf/awkward.bin")).unwrap();
    assert_eq!(
        numbers_of(&event.action_params),
        written_as_serde_json_writes_it()
    );
    let payload = AwkwardEvent::decode(event.payload.as_deref().unwrap()).unwrap();
    // Each decimal is a string field, holding the number's own text, `1E-7` included.
    let shown = vec![
        payload.trailing_zero,
        payload.eighteen_decimals,
        payload.fifty_decimals,
        payload.sixty_digits,
        payload.tiny,
        payload.negative,
        payload.huge_whole,
        payload.largest_long.to_string(),
        format!("{:?}", payload.a_double),
        payload.text,
    ];
    let mut want: Vec<String> = WRITTEN.iter().map(|(_, text)| (*text).to_owned()).collect();
    want.push(TEXT.to_owned());
    assert_eq!(shown, want);
}

/// The `avro-text` message: the same event with each decimal in a `string` field, as a schema
/// declares a decimal with no limit on its decimal places, plus one with 300 decimal places and
/// three doubles Java writes as text. Java's transform puts each number's own text into its
/// `string` field, the text a Protobuf `string` field holds.
fn as_text() -> Vec<(&'static str, String)> {
    let mut texts: Vec<(&'static str, String)> = WRITTEN[..7]
        .iter()
        .map(|(key, text)| (*key, (*text).to_owned()))
        .collect();
    texts.push(("unlimitedDecimal", format!("0.{}", "1234567890".repeat(30))));
    texts
}

fn avro_text_payload() -> std::collections::BTreeMap<String, AvroValue> {
    let event = ActionEvent::from_avro(&fixture("avro-text/awkward.bin")).unwrap();
    let schema = Schema::parse_str(&fixture_text("avro-text/AwkwardEvent.avsc")).unwrap();
    let AvroValue::Record(fields) =
        read_avro_payload(event.payload.as_deref().unwrap(), &schema).unwrap()
    else {
        panic!("a record");
    };
    fields.into_iter().collect()
}

#[test]
fn the_text_input_is_the_awkward_event_and_more() {
    let payload = fixture_text("input/payload-text.json");
    for (key, text) in as_text() {
        assert!(payload.contains(&format!("\"{key}\":{text}")), "{key}");
    }
    for (key, text) in [
        ("notANumber", "NaN"),
        ("plusInfinity", "Infinity"),
        ("minusInfinity", "-Infinity"),
    ] {
        assert!(payload.contains(&format!("\"{key}\":\"{text}\"")), "{key}");
    }
}

#[test]
fn avro_string_fields_keep_each_numbers_text() {
    let fields = avro_text_payload();
    // A string field is text: the number's own text, `1E-7` included, as Protobuf's holds it.
    for (key, text) in as_text() {
        assert_eq!(fields[key], AvroValue::String(text), "{key}");
    }
    assert_eq!(fields["largestLong"], AvroValue::Long(i64::MAX));
    assert_eq!(fields["aDouble"], AvroValue::Double(0.1));
    assert_eq!(fields["text"], AvroValue::String(TEXT.to_owned()));
}

#[test]
fn avro_doubles_hold_nan_and_infinity() {
    let fields = avro_text_payload();
    assert!(matches!(fields["notANumber"], AvroValue::Double(value) if value.is_nan()));
    assert_eq!(fields["plusInfinity"], AvroValue::Double(f64::INFINITY));
    assert_eq!(
        fields["minusInfinity"],
        AvroValue::Double(f64::NEG_INFINITY)
    );
}
