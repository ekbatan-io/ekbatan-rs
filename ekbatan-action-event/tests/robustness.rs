//! Rust reads what Java reads, to the same values, and refuses what Java refuses: on the 62 inputs
//! Java's generated readers were run on (`fixtures/streaming/robustness/`, Java's answer per
//! input in `java.out`). Ported from ekbatan-py's `tests/unit/test_streaming_robustness.py`.
//!
//! The inputs are messages as the transforms write them, and every way one can be cut short,
//! corrupt, foreign or from another schema version. Each difference from Java is listed below
//! with its reason; any other fails.

use std::collections::BTreeMap;
use std::path::PathBuf;

use chrono::{DateTime, Utc};
use ekbatan_action_event::avro::apache_avro::Schema;
use ekbatan_action_event::avro::apache_avro::types::Value as Avro;
use ekbatan_action_event::avro::read_avro_payload_with_writer_schemas;
use ekbatan_action_event::{ActionEvent, Error};
use prost::Message;
use serde_json::{Value, json};

fn robustness(path: &str) -> PathBuf {
    [
        env!("CARGO_MANIFEST_DIR"),
        "tests/fixtures/streaming/robustness",
        path,
    ]
    .iter()
    .collect()
}

/// Read by Java's generated classes, refused here, and the words the refusal starts with. Java's
/// Avro and Protobuf classes hold each field as the text it was sent as; this crate's fields are
/// typed as Java's JSON `ActionEvent` types them, and these values do not fit the type.
const RUST_REFUSES: [(&str, &str); 7] = [
    ("AE18", "id is not a UUID"),
    ("AE19", "action_params is not JSON: "),
    (
        "AE20",
        "action_params is JSON but not an object: it holds an array",
    ),
    // An empty message: every field at its default, so the id is "".
    ("PE03", "id is not a UUID"),
    ("PE12", "id is not a UUID"),
    ("PE13", "action_params is not JSON: "),
    // "": written with a descriptor that lacks the field.
    ("PE14", "action_id is not a UUID"),
];

/// The writer schemas Java's decoders held for each case, added in the order its probe ran.
fn writers(case: &str) -> &'static [&'static str] {
    const ALL_THREE: &[&str] = &[
        "payload-older.avsc",
        "payload-newer.avsc",
        "payload-lacking.avsc",
    ];
    match case {
        "AE27" => &["envelope-newer.avsc"],
        "AP09" => &["payload-older.avsc"],
        "AP10" => &["payload-older.avsc", "payload-newer.avsc"],
        "AP14" | "AP11" | "AP12" => ALL_THREE,
        _ => &[],
    }
}

fn schema(name: &str) -> Schema {
    let text = std::fs::read_to_string(robustness(&format!("avro/{name}"))).unwrap();
    Schema::parse_str(&text).unwrap()
}

struct Answer {
    case: String,
    ok: bool,
    detail: String,
}

fn java_out(format: &str) -> Vec<Answer> {
    std::fs::read_to_string(robustness(&format!("{format}/java.out")))
        .unwrap()
        .lines()
        .map(|line| {
            let mut parts = line.splitn(3, '\t');
            let case = parts.next().unwrap().to_owned();
            let ok = parts.next().unwrap() == "OK";
            Answer {
                case,
                ok,
                detail: parts.next().unwrap().to_owned(),
            }
        })
        .collect()
}

fn case_bytes(format: &str, case: &str) -> Vec<u8> {
    std::fs::read(robustness(&format!("{format}/cases/{case}.bin"))).unwrap()
}

/// Microseconds since the epoch, and any nanoseconds left over below a microsecond: the probe's
/// `time()`.
fn java_time(time: DateTime<Utc>) -> String {
    let micros = time.timestamp() * 1_000_000 + i64::from(time.timestamp_subsec_nanos() / 1000);
    let below = time.timestamp_subsec_nanos() % 1000;
    if below == 0 {
        micros.to_string()
    } else {
        format!("{micros}+{below}ns")
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// An envelope in the shape the probe printed it.
fn envelope_as_java_prints_it(event: &ActionEvent<Vec<u8>>) -> Value {
    json!({
        "id": event.id.to_string(),
        "namespace": event.namespace,
        "action_id": event.action_id.to_string(),
        "action_name": event.action_name,
        "action_params": Value::Object(event.action_params.clone()),
        "started_date": java_time(event.started_date),
        "completion_date": java_time(event.completion_date),
        "model_id": event.model_id,
        "model_type": event.model_type,
        "event_type": event.event_type,
        "payload": event.payload.as_deref().map(hex),
        "event_date": java_time(event.event_date),
        "delivered": event.delivered,
    })
}

/// Java's line, with `action_params` parsed: Java printed the text it holds, this crate holds the
/// object, and the order of its keys is not part of it.
fn java_envelope(detail: &str) -> Value {
    let mut value: Value = serde_json::from_str(detail).unwrap();
    let params = value["action_params"].as_str().unwrap().to_owned();
    if let Ok(object @ Value::Object(_)) = serde_json::from_str::<Value>(&params) {
        value["action_params"] = object;
    }
    value
}

/// A decimal's unscaled two's complement bytes, at scale 2, as `BigDecimal.toPlainString`.
fn plain_decimal(bytes: &[u8]) -> String {
    let negative = bytes.first().is_some_and(|byte| byte & 0x80 != 0);
    let mut unscaled: i128 = if negative { -1 } else { 0 };
    for byte in bytes {
        unscaled = (unscaled << 8) | i128::from(*byte);
    }
    let sign = if unscaled < 0 { "-" } else { "" };
    let magnitude = unscaled.unsigned_abs();
    format!("{sign}{}.{:02}", magnitude / 100, magnitude % 100)
}

fn avro_payload_as_java_prints_it(record: &Avro) -> Value {
    let Avro::Record(fields) = record else {
        panic!("not a record")
    };
    let field = |name: &str| &fields.iter().find(|(field, _)| field == name).unwrap().1;
    let text = |name: &str| match field(name) {
        Avro::String(text) => text.clone(),
        other => panic!("{name} is {other:?}"),
    };
    let Avro::Decimal(amount) = field("amount") else {
        panic!("amount is not a decimal")
    };
    json!({
        "modelId": text("modelId"),
        "modelName": text("modelName"),
        "amount": plain_decimal(&Vec::<u8>::try_from(amount).unwrap()),
    })
}

/// `com.example.finance.proto.WalletMoneyDepositedEvent`, the probe's payload type.
#[derive(Clone, PartialEq, Message)]
struct WalletMoneyDepositedEvent {
    #[prost(string, tag = "1")]
    model_id: String,
    #[prost(string, tag = "2")]
    model_name: String,
    #[prost(string, tag = "3")]
    amount: String,
}

/// What this crate makes of one input: the value, as Java prints it, or the refusal's words.
fn rust_reads(format: &str, case: &str) -> Result<Value, String> {
    let data = case_bytes(format, case);
    let as_text = |error: Error| error.to_string();
    match &case[..2] {
        "AE" => {
            let writers: Vec<Schema> = writers(case).iter().map(|name| schema(name)).collect();
            ActionEvent::from_avro_with_writer_schemas(&data, &writers)
                .map(|event| envelope_as_java_prints_it(&event))
                .map_err(as_text)
        }
        "AP" => {
            let writers: Vec<Schema> = writers(case).iter().map(|name| schema(name)).collect();
            read_avro_payload_with_writer_schemas(&data, &schema("payload.avsc"), &writers)
                .map(|record| avro_payload_as_java_prints_it(&record))
                .map_err(as_text)
        }
        "PE" => ActionEvent::from_protobuf(&data)
            .map(|event| envelope_as_java_prints_it(&event))
            .map_err(as_text),
        "PP" => WalletMoneyDepositedEvent::decode(data.as_slice())
            .map(|event| {
                json!({
                    "modelId": event.model_id,
                    "modelName": event.model_name,
                    "amount": event.amount,
                })
            })
            .map_err(|error| error.to_string()),
        other => panic!("no reader for {other}"),
    }
}

/// The words a refusal of Java's exception must start with or hold here.
fn refusal_for(case: &str, java: &str) -> String {
    let (class, message) = java.split_once(": ").unwrap_or((java, ""));
    let what = if case.starts_with("AE") || case.starts_with("PE") {
        "the message"
    } else {
        "the payload"
    };
    match class {
        "BadHeaderException" => format!("{what} is not in Avro's single-object encoding"),
        // Java names the fingerprint as a number; this names the same one.
        "MissingSchemaException" => format!(
            "{what} was written with another schema: fingerprint {}, ",
            message.rsplit(' ').next().unwrap()
        ),
        "AvroRuntimeException"
        | "ArrayIndexOutOfBoundsException"
        | "AvroTypeException"
        | "NumberFormatException" => format!("{what} cannot be read as "),
        "InvalidProtocolBufferException" if case.starts_with("PE") => {
            "the message is not a protobuf ActionEvent: ".to_owned()
        }
        // The payload is read by the app's own prost type; any refusal of prost's is one.
        "InvalidProtocolBufferException" => "failed to decode Protobuf message".to_owned(),
        other => panic!("no Rust refusal known for Java's {other}"),
    }
}

fn compare(format: &str) -> Vec<String> {
    let refuses: BTreeMap<&str, &str> = RUST_REFUSES.into_iter().collect();
    let mut problems = Vec::new();
    for answer in java_out(format) {
        let case = answer.case.as_str();
        let rust = rust_reads(format, case);
        println!(
            "{case}\tJava {}\tRust {}",
            if answer.ok { "reads" } else { "refuses" },
            match &rust {
                Ok(_) => "reads".to_owned(),
                Err(error) => format!("refuses: {error}"),
            }
        );
        match (answer.ok, rust, refuses.get(case)) {
            (true, Ok(value), None) => {
                let java = if case.starts_with("AE") || case.starts_with("PE") {
                    java_envelope(&answer.detail)
                } else {
                    serde_json::from_str(&answer.detail).unwrap()
                };
                if value != java {
                    problems.push(format!("{case}: Java read {java}, Rust {value}"));
                }
            }
            (true, Err(error), Some(expected)) if error.starts_with(expected) => {}
            (false, Err(error), None) => {
                let expected = refusal_for(case, &answer.detail);
                if !error.starts_with(&expected) && !error.contains(&expected) {
                    problems.push(format!(
                        "{case}: Java refused ({}), Rust refused in other words: {error}",
                        answer.detail
                    ));
                }
            }
            (java_reads, rust, listed) => problems.push(format!(
                "{case}: Java {}, Rust {rust:?}, listed as a difference: {listed:?}",
                if java_reads { "reads" } else { "refuses" }
            )),
        }
    }
    problems
}

#[test]
fn avro_as_java_reads_it() {
    let problems = compare("avro");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn protobuf_as_java_reads_it() {
    let problems = compare("protobuf");
    assert!(problems.is_empty(), "{}", problems.join("\n"));
}

#[test]
fn every_input_of_the_comparison_is_a_case() {
    for format in ["avro", "protobuf"] {
        let mut answered: Vec<String> = java_out(format).into_iter().map(|a| a.case).collect();
        let mut files: Vec<String> = std::fs::read_dir(robustness(&format!("{format}/cases")))
            .unwrap()
            .map(|entry| {
                let name = entry.unwrap().file_name().into_string().unwrap();
                name.trim_end_matches(".bin").to_owned()
            })
            .collect();
        answered.sort();
        files.sort();
        assert_eq!(answered, files, "{format}");
    }
    assert_eq!(java_out("avro").len() + java_out("protobuf").len(), 62);
}

#[test]
fn where_java_and_rust_read_a_value_python_could_not() {
    // A time after the year 9999, nanoseconds below a microsecond, and a decimal with no bytes:
    // Python's datetime and fastavro differ from Java here; chrono and apache-avro do not.
    for (format, case, expected) in [
        ("avro", "AE21", Ok("253402300800000000")),
        ("protobuf", "PE15", Ok("1785492930123456+789ns")),
        ("protobuf", "PE16", Ok("253402300800000000")),
        (
            "avro",
            "AP11",
            Err(
                "the payload cannot be read as com.example.finance.avro.WalletMoneyDepositedEvent: \
                 it holds a decimal with no bytes",
            ),
        ),
    ] {
        let read = rust_reads(format, case);
        match expected {
            Ok(started) => assert_eq!(read.unwrap()["started_date"], started, "{case}"),
            Err(words) => assert_eq!(read.unwrap_err(), words, "{case}"),
        }
    }
}

#[test]
fn writer_schemas_that_do_not_match_change_nothing() {
    // The schemas a consumer holds are given once, for every message: a message written with the
    // reader's own schema is read with it whatever else is given.
    let data = case_bytes("avro", "AP01");
    let all: Vec<Schema> = writers("AP14").iter().map(|name| schema(name)).collect();
    assert_eq!(
        read_avro_payload_with_writer_schemas(&data, &schema("payload.avsc"), &all).unwrap(),
        read_avro_payload_with_writer_schemas(&data, &schema("payload.avsc"), &[]).unwrap()
    );
}

#[test]
fn the_readers_can_be_shared_between_threads() {
    // Java's generated decoders are shared by every thread of a consumer; so are these.
    let cases = [
        ("avro", "AE01"),
        ("avro", "AE27"),
        ("avro", "AP10"),
        ("protobuf", "PE01"),
    ];
    let expected: Vec<_> = cases
        .iter()
        .map(|(format, case)| rust_reads(format, case))
        .collect();
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    for _ in 0..50 {
                        let read: Vec<_> = cases
                            .iter()
                            .map(|(format, case)| rust_reads(format, case))
                            .collect();
                        assert_eq!(read, expected);
                    }
                })
            })
            .collect();
        for worker in workers {
            worker.join().unwrap();
        }
    });
}

#[test]
fn an_envelope_from_a_schema_lacking_fields_is_refused_even_when_given() {
    // AE25 was written with only some of the envelope's fields, as the transform allows. Given as
    // a writer schema, it still cannot be read: Java's envelope gives the missing fields no
    // default, so schema resolution refuses it, naming the field.
    let data = case_bytes("avro", "AE25");
    let refused =
        ActionEvent::from_avro_with_writer_schemas(&data, &[schema("envelope-subset.avsc")])
            .unwrap_err()
            .to_string();
    assert_eq!(
        refused,
        "the message cannot be read as io.ekbatan.events.streaming.actionevent.avro.ActionEvent: \
         the writer's schema has no field action_name, and this schema gives it no default"
    );
}

#[test]
fn a_refused_binary_message_never_repeats_what_it_holds() {
    // A message carries whatever an action was given, a password included: a refusal says what is
    // wrong and where, never what the message holds. Java's own messages, with a secret written
    // into `action_params` and the id, each change the same length so the rest stays well formed.
    const SECRET: &str = "s3cr3";
    fn find(bytes: &[u8], text: &[u8]) -> usize {
        let at: Vec<usize> = (0..=bytes.len() - text.len())
            .filter(|&i| &bytes[i..i + text.len()] == text)
            .collect();
        assert_eq!(at.len(), 1, "the text is in the message once");
        at[0]
    }
    fn with(bytes: &[u8], from: &str, to: &str) -> Vec<u8> {
        let to = format!("{to:<width$}", width = from.len());
        assert_eq!(to.len(), from.len());
        let at = find(bytes, from.as_bytes());
        let mut out = bytes.to_vec();
        out[at..at + from.len()].copy_from_slice(to.as_bytes());
        out
    }
    let params = r#"{"amount":"5.00","note":"first"}"#;
    let mut refusals = Vec::new();
    for format in ["avro", "protobuf"] {
        let path: PathBuf = [
            env!("CARGO_MANIFEST_DIR"),
            "tests/fixtures/streaming",
            format,
            "event.bin",
        ]
        .iter()
        .collect();
        let message = std::fs::read(path).unwrap();
        let read = |bytes: &[u8]| match format {
            "avro" => ActionEvent::from_avro(bytes),
            _ => ActionEvent::from_protobuf(bytes),
        };
        let holding = with(&message, params, &params.replace("first", SECRET));
        assert_eq!(
            read(&holding).unwrap().action_params["note"],
            SECRET,
            "{format}: a secret is only a value"
        );
        let cut = find(&holding, SECRET.as_bytes()) + SECRET.len();
        for (what, bytes) in [
            ("cut short just after it", holding[..cut].to_vec()),
            (
                "the id is not a UUID",
                with(
                    &holding,
                    "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b",
                    "s3cr3000-0000-0000-0000-000000000000",
                ),
            ),
            (
                "action_params is not JSON",
                with(&holding, &params.replace("first", SECRET), "password=s3cr3"),
            ),
            (
                "action_params is not an object",
                with(&holding, &params.replace("first", SECRET), r#"["s3cr3"]"#),
            ),
        ] {
            let refused = read(&bytes).expect_err(what).to_string();
            refusals.push(format!("{format}, {what}: {refused}"));
        }
    }
    for refusal in &refusals {
        assert!(!refusal.contains(SECRET), "{refusal}");
    }
    assert_eq!(refusals.len(), 8);
}
