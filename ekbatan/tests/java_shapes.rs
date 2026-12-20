//! `#[model_event]` and `#[action_params]` write bytes and times as Java's Jackson does, by
//! putting `ekbatan::json`'s `with` modules on such fields themselves.

use chrono::{DateTime, FixedOffset, NaiveDateTime, NaiveTime};
use ekbatan::AnyModelEvent;
use ekbatan::json::to_string;

struct Wallet;

/// `0x01 0x02 0xff` as hex, a way of the app's own.
mod as_hex {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        let hex: String = bytes.iter().map(|b| format!("{b:02x}")).collect();
        serializer.serialize_str(&hex)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let hex = String::deserialize(deserializer)?;
        Ok((0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
            .collect())
    }
}

#[ekbatan::model_event(Wallet)]
pub struct ShapesEvent {
    pub raw: Vec<u8>,
    pub local_at: NaiveDateTime,
    pub clock: NaiveTime,
    pub at_offset: DateTime<FixedOffset>,
    pub maybe_raw: Option<Vec<u8>>,
    pub maybe_at: Option<NaiveDateTime>,
    #[serde(default)]
    pub maybe_clock: Option<NaiveTime>,
    #[serde(with = "as_hex")]
    pub own_way: Vec<u8>,
    #[serde(skip)]
    pub skipped: Vec<u8>,
    pub numbers: Vec<u16>,
}

#[ekbatan::action_params]
pub struct ShapesParams {
    pub signature: Vec<u8>,
    pub due_at: Option<NaiveDateTime>,
}

fn event() -> ShapesEvent {
    ShapesEvent {
        raw: vec![1, 2, 0xff],
        local_at: "2025-01-01T10:00:00.6".parse().unwrap(),
        clock: "10:15:30.120".parse().unwrap(),
        at_offset: DateTime::parse_from_rfc3339("2025-01-01T00:00:00.5Z").unwrap(),
        maybe_raw: None,
        maybe_at: Some("2025-01-01T10:00:00".parse().unwrap()),
        maybe_clock: None,
        own_way: vec![1, 2, 0xff],
        skipped: vec![9],
        numbers: vec![1, 2, 255],
    }
}

#[test]
fn an_event_writes_bytes_and_times_as_jackson() {
    assert_eq!(
        event().to_json().unwrap(),
        r#"{"raw":"AQL/","localAt":"2025-01-01T10:00:00.6","clock":"10:15:30.12","atOffset":"2025-01-01T00:00:00.5Z","maybeRaw":null,"maybeAt":"2025-01-01T10:00:00","maybeClock":null,"ownWay":"0102ff","numbers":[1,2,255]}"#
    );
}

#[test]
fn an_event_reads_back_what_it_wrote_and_what_serde_wrote_before() {
    let written: ShapesEvent = serde_json::from_str(&event().to_json().unwrap()).unwrap();
    assert_eq!(written.to_json().unwrap(), event().to_json().unwrap());

    let before: ShapesEvent = serde_json::from_str(
        r#"{"raw":[1,2,255],"localAt":"2025-01-01T10:00:00.600","clock":"10:15:30.120","atOffset":"2025-01-01T00:00:00.500+00:00","maybeRaw":[7],"ownWay":"0102ff","numbers":[1,2,255]}"#,
    )
    .unwrap();
    assert_eq!(before.raw, vec![1, 2, 0xff]);
    assert_eq!(before.local_at, event().local_at);
    assert_eq!(before.at_offset, event().at_offset);
    assert_eq!(before.maybe_raw, Some(vec![7]));
    // An `Option` left out reads as `None`, as serde's own `Option` does.
    assert_eq!(before.maybe_at, None);
    assert_eq!(before.maybe_clock, None);
}

#[test]
fn a_null_where_a_value_is_needed_is_refused() {
    let error = serde_json::from_str::<ShapesEvent>(
        r#"{"raw":null,"localAt":"2025-01-01T10:00:00","clock":"10:15:30","atOffset":"2025-01-01T00:00:00Z","ownWay":"","numbers":[]}"#,
    )
    .unwrap_err();
    assert!(
        error.to_string().contains("null where bytes was expected"),
        "{error}"
    );
}

#[test]
fn params_write_bytes_and_times_as_jackson() {
    let params = ShapesParams {
        signature: vec![1, 2, 0xff, 0x3e],
        due_at: Some("2025-01-01T10:00:00.010".parse().unwrap()),
    };
    let text = to_string(&params).unwrap();
    assert_eq!(
        text,
        r#"{"signature":"AQL/Pg==","dueAt":"2025-01-01T10:00:00.01"}"#
    );
    let read: ShapesParams = serde_json::from_str(&text).unwrap();
    assert_eq!(read.signature, params.signature);
    assert_eq!(read.due_at, params.due_at);
    let none: ShapesParams = serde_json::from_str(r#"{"signature":""}"#).unwrap();
    assert_eq!((none.signature, none.due_at), (vec![], None));
}
