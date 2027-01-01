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

/// Durations: chrono's `TimeDelta`, by either name, and `std::time::Duration`, plain or optional.
#[ekbatan::model_event(Wallet)]
pub struct WaitedEvent {
    pub wait: chrono::TimeDelta,
    pub also_wait: chrono::Duration,
    pub pause: std::time::Duration,
    pub maybe_wait: Option<chrono::TimeDelta>,
    pub maybe_pause: Option<core::time::Duration>,
    #[serde(with = "as_millis")]
    pub own_way: std::time::Duration,
}

/// Milliseconds as a number, a way of the app's own.
mod as_millis {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(
        value: &std::time::Duration,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        serializer.serialize_u64(value.as_millis() as u64)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<std::time::Duration, D::Error> {
        Ok(std::time::Duration::from_millis(u64::deserialize(
            deserializer,
        )?))
    }
}

#[ekbatan::action_params]
pub struct WaitParams {
    pub timeout: std::time::Duration,
    pub grace: Option<chrono::Duration>,
}

fn waited() -> WaitedEvent {
    WaitedEvent {
        wait: chrono::TimeDelta::new(-3601, 500_000_000).unwrap(),
        also_wait: chrono::Duration::nanoseconds(1),
        pause: std::time::Duration::new(93_784, 5_000),
        maybe_wait: None,
        maybe_pause: Some(std::time::Duration::from_secs(31_536_000)),
        own_way: std::time::Duration::from_millis(1500),
    }
}

#[test]
fn an_event_writes_durations_as_jackson() {
    assert_eq!(
        waited().to_json().unwrap(),
        r#"{"wait":"PT-1H-0.5S","alsoWait":"PT0.000000001S","pause":"PT26H3M4.000005S","maybeWait":null,"maybePause":"PT8760H","ownWay":1500}"#
    );
    let back: WaitedEvent = serde_json::from_str(&waited().to_json().unwrap()).unwrap();
    assert_eq!(back.to_json().unwrap(), waited().to_json().unwrap());
    // An `Option` left out reads as `None`; Java's other forms read too.
    let java: WaitedEvent = serde_json::from_str(
        r#"{"wait":"-PT1H0.5S","alsoWait":"pt0.000000001s","pause":"P1DT2H3M4,000005S","ownWay":1500}"#,
    )
    .unwrap();
    assert_eq!(java.wait, waited().wait);
    assert_eq!(java.also_wait, waited().also_wait);
    assert_eq!(java.pause, waited().pause);
    assert_eq!((java.maybe_wait, java.maybe_pause), (None, None));
}

#[test]
fn params_write_durations_as_jackson() {
    let params = WaitParams {
        timeout: std::time::Duration::from_millis(1500),
        grace: Some(chrono::Duration::minutes(-90)),
    };
    let text = to_string(&params).unwrap();
    assert_eq!(text, r#"{"timeout":"PT1.5S","grace":"PT-1H-30M"}"#);
    let read: WaitParams = serde_json::from_str(&text).unwrap();
    assert_eq!((read.timeout, read.grace), (params.timeout, params.grace));
}

/// Without the module serde writes its own shapes, which Java refuses: what `#[model_event]` puts
/// right.
#[test]
fn serde_s_own_shapes_are_not_java_s() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Plain {
        wait: chrono::TimeDelta,
        pause: std::time::Duration,
    }
    let plain = Plain {
        wait: waited().wait,
        pause: waited().pause,
    };
    assert_eq!(
        to_string(&plain).unwrap(),
        r#"{"wait":[-3601,500000000],"pause":{"secs":93784,"nanos":5000}}"#
    );
    assert!(
        serde_json::from_str::<Plain>(r#"{"wait":"PT-1H-0.5S","pause":"PT26H3M4.000005S"}"#)
            .is_err()
    );
}

/// Floating-point numbers: `f64` and `f32`, plain or optional, NaN and the infinities as Java's
/// text.
#[ekbatan::model_event(Wallet)]
pub struct MeasuredEvent {
    pub ratio: f64,
    pub peak: f32,
    pub low: f64,
    pub maybe: Option<f64>,
    pub maybe_single: Option<f32>,
    pub plain: f64,
}

#[ekbatan::action_params]
pub struct MeasureParams {
    pub threshold: f64,
    pub cap: Option<f32>,
}

fn measured() -> MeasuredEvent {
    MeasuredEvent {
        ratio: f64::NAN,
        peak: f32::INFINITY,
        low: f64::NEG_INFINITY,
        maybe: None,
        maybe_single: Some(f32::NAN),
        plain: 0.1,
    }
}

#[test]
fn an_event_writes_nan_and_the_infinities_as_jackson() {
    let text = measured().to_json().unwrap();
    assert_eq!(
        text,
        r#"{"ratio":"NaN","peak":"Infinity","low":"-Infinity","maybe":null,"maybeSingle":"NaN","plain":0.1}"#
    );
    let back: MeasuredEvent = serde_json::from_str(&text).unwrap();
    assert!(back.ratio.is_nan() && back.maybe_single.unwrap().is_nan());
    assert_eq!((back.peak, back.low), (f32::INFINITY, f64::NEG_INFINITY));
    assert_eq!((back.maybe, back.plain), (None, 0.1));
    // An `Option` left out reads as `None`; Java's other spellings read too.
    let java: MeasuredEvent =
        serde_json::from_str(r#"{"ratio":"NaN","peak":"+INF","low":"-INF","plain":1.0E20}"#)
            .unwrap();
    assert_eq!((java.peak, java.low), (f32::INFINITY, f64::NEG_INFINITY));
    assert_eq!(
        (java.maybe, java.maybe_single, java.plain),
        (None, None, 1e20)
    );
}

#[test]
fn params_write_nan_and_the_infinities_as_jackson() {
    let params = MeasureParams {
        threshold: f64::NEG_INFINITY,
        cap: Some(f32::NAN),
    };
    let text = to_string(&params).unwrap();
    assert_eq!(text, r#"{"threshold":"-Infinity","cap":"NaN"}"#);
    let read: MeasureParams = serde_json::from_str(&text).unwrap();
    assert_eq!(read.threshold, f64::NEG_INFINITY);
    assert!(read.cap.unwrap().is_nan());
}

/// Without the module serde writes `null` for NaN and the infinities: the value is lost, and
/// Java's text is refused.
#[test]
fn serde_s_own_floats_lose_nan() {
    #[derive(serde::Serialize, serde::Deserialize)]
    struct Plain {
        ratio: f64,
        peak: f32,
    }
    let plain = Plain {
        ratio: f64::NAN,
        peak: f32::INFINITY,
    };
    assert_eq!(to_string(&plain).unwrap(), r#"{"ratio":null,"peak":null}"#);
    assert!(serde_json::from_str::<Plain>(r#"{"ratio":"NaN","peak":"Infinity"}"#).is_err());
}

#[ekbatan::model_event(Wallet)]
pub struct NotedEvent {
    pub note: String,
}

/// Where reading a payload is stricter than Jackson (DECISIONS-TO-REVIEW, "The audit's items"):
/// Java reads `{"note":5}` as the text "5", keeps the last of two `note` keys and leaves a missing
/// one null (ekbatan-py's twin runs, behaviour-parity G rows 80, 83, 84). serde refuses all three,
/// as a handler's read does, the event then failing that handler's call.
#[test]
fn a_payload_jackson_would_bend_is_refused() {
    let refused = |json: &str| {
        serde_json::from_str::<NotedEvent>(json)
            .unwrap_err()
            .to_string()
    };
    let number = refused(r#"{"note":5}"#);
    assert!(number.contains("expected a string"), "{number}");
    let twice = refused(r#"{"note":"a","note":"b"}"#);
    assert!(twice.contains("duplicate field `note`"), "{twice}");
    let missing = refused("{}");
    assert!(missing.contains("missing field `note`"), "{missing}");
    assert_eq!(
        serde_json::from_str::<NotedEvent>(r#"{"note":"b","modelId":"x"}"#)
            .unwrap()
            .note,
        "b",
        "a key the struct doesn't declare is passed over, as Jackson's is"
    );
}
