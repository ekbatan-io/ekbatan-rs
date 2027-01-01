//! Java's `ActionEventTest` (ekbatan-action-event-json), the cases Rust's own tests lacked.
//!
//! Java's `ActionEvent` is a class Jackson writes and reads, with camelCase keys. Rust's is a
//! struct this crate only reads, from the outbox row as the connector sends it (column names,
//! snake_case); nothing here writes one. So Java's round trip becomes: Java's own JSON is not an
//! outbox row to Rust (pinned below), and the row Rust reads keeps every number, as Java's test
//! asks of the JSON it reads.

use ekbatan_action_event::{ActionEvent, JsonObject, tree_to_value};
use rust_decimal::Decimal;
use serde::Deserialize;
use serde_json::{Number, Value};

/// What a consumer's event type reads from the payload: Java's `Deposit` record, in the types a
/// Rust app would pick. `big` has 60 digits, past a `Decimal`'s 28, so it is a `Number`, which
/// keeps them all (Java: `BigDecimal`).
#[derive(Debug, Deserialize)]
struct Deposit {
    amount: Decimal,
    rate: Decimal,
    big: Number,
    huge: u128,
    ratio: f64,
}

/// The action params, as an app reads them.
#[derive(Debug, Deserialize)]
struct Params {
    amount: Decimal,
    tiny: Decimal,
}

const BIG: &str = "123456789012345678901234567890.123456789012345678901234567890";

/// Java's JSON, the payload first, as a row Rust reads: column names, and the columns a row must
/// have (Java's test leaves them out; its reader doesn't ask for them).
fn row_text() -> String {
    format!(
        r#"{{"payload":{{"amount":120.50,"rate":0.123456789012345678,
              "big":{BIG},
              "huge":1180591620717411303424,"ratio":0.1}},
             "action_params":{{"amount":19.99,"tiny":1E-7}},
             "id":"0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b","namespace":"wallet",
             "action_id":"0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c","action_name":"DepositAction",
             "started_date":"2026-08-02T10:15:30.123456Z",
             "completion_date":"2026-08-02T10:15:30.223456Z",
             "event_date":"2026-08-02T10:15:30.123456Z","delivered":true}}"#
    )
}

fn number(object: &JsonObject, key: &str) -> String {
    match &object[key] {
        Value::Number(number) => number.to_string(),
        other => panic!("{key} is not a number: {other}"),
    }
}

#[test]
fn a_number_keeps_its_digits_whatever_mapper_reads_the_event() {
    println!("case: a_number_keeps_its_digits_whatever_mapper_reads_the_event");
    // As the consumer's serde_json parses Kafka's message.
    let row: Value = serde_json::from_str(&row_text()).unwrap();
    let event = ActionEvent::from_row(&row).unwrap();
    let payload = event.payload.as_ref().unwrap();
    let deposit: Deposit = tree_to_value(payload).unwrap();

    assert_eq!(deposit.amount.to_string(), "120.50");
    assert_eq!(deposit.rate.to_string(), "0.123456789012345678");
    assert_eq!(deposit.big.to_string(), BIG);
    assert_eq!(deposit.huge, 2u128.pow(70));
    assert_eq!(deposit.ratio, 0.1);
    // The params as the row holds them, each number's text as written.
    assert_eq!(number(&event.action_params, "amount"), "19.99");
    // serde_json writes the exponent's E in lower case; the digits and the value are the same.
    assert_eq!(number(&event.action_params, "tiny"), "1e-7");
    // Read into the app's own decimals, as Java reads `decimalValue()`.
    let params: Params = tree_to_value(&event.action_params).unwrap();
    println!(
        "  params read as Decimal: {} and {}",
        params.amount, params.tiny
    );
    assert_eq!(params.amount.to_string(), "19.99");
    assert_eq!(params.tiny, Decimal::new(1, 7));
    // The fields after the payload land too.
    assert_eq!(event.namespace, "wallet");
    assert_eq!(
        event
            .event_date
            .to_rfc3339_opts(chrono::SecondsFormat::Micros, true),
        "2026-08-02T10:15:30.123456Z"
    );
    assert!(event.delivered);
}

/// Differs: Rust has no writer, and Java's JSON (what Jackson writes for `ActionEvent`, keys in
/// camelCase) is not an outbox row to it.
#[test]
fn an_action_event_round_trips_through_jackson() {
    println!("case: an_action_event_round_trips_through_jackson");
    let jackson_wrote = r#"{"id":"0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b","namespace":"wallet",
        "actionId":"0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c","actionName":"DepositAction",
        "actionParams":{"walletId":"wallet-1"},"startedDate":"2026-08-02T10:15:30.123456Z",
        "completionDate":"2026-08-02T10:15:30.223456Z","modelId":"wallet-1","modelType":"Wallet",
        "eventType":"WalletMoneyDepositedEvent","payload":{"amount":"77.10"},
        "eventDate":"2026-08-02T10:15:30.123456Z","delivered":false}"#;
    let refused = ActionEvent::from_row(&serde_json::from_str(jackson_wrote).unwrap())
        .unwrap_err()
        .to_string();
    println!("  Rust: {refused}");
    assert_eq!(
        refused,
        "not an outbox row: missing action_id, action_name, action_params, completion_date, \
         event_date, started_date"
    );
}
