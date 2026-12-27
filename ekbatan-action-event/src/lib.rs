//! Reads the outbox events Ekbatan publishes, on the consumer's side: Java's
//! `ekbatan-action-event-json`, `-avro` and `-protobuf` in one crate.
//!
//! Every event an action writes lands in the `eventlog.events` table. Debezium carries each new
//! row to Kafka, either as JSON or, through Java's Kafka Connect transforms
//! (`OutboxToAvroTransform`, `OutboxToProtobufTransform`), as one Avro or Protobuf message. This
//! crate reads all three into one [`ActionEvent`]:
//!
//! | Kafka carries | read with | the payload |
//! | --- | --- | --- |
//! | Debezium's JSON row | [`ActionEvent::from_row`], [`ActionEvent::from_message`] | a JSON object |
//! | the Avro transform's message (feature `avro`) | `ActionEvent::from_avro` | the event's own Avro message, read with `avro::read_avro_payload` |
//! | the Protobuf transform's message (feature `protobuf`) | `ActionEvent::from_protobuf` | the event's own Protobuf message, read with the app's own prost type |
//!
//! A value the typed fields cannot hold (an id that is not a UUID, `action_params` that is not
//! a JSON object, a time outside the years a date holds) is refused with an [`Error`] that names
//! the field and never repeats what it holds: `action_params` is whatever an action was given.
//!
//! [`tree_to_value`] turns a JSON payload, or the `action_params` from any of the three, into a
//! type of the app's own, every number as it was written.

use std::fmt;

use chrono::{DateTime, Utc};
use serde::de::DeserializeOwned;
use serde_json::error::Category;
use serde_json::{Map, Value};
use serde_path_to_error::Segment;
use uuid::Uuid;

#[cfg(feature = "avro")]
pub mod avro;
#[cfg(feature = "protobuf")]
mod protobuf;

/// A JSON object: Java's `ObjectNode`.
pub type JsonObject = Map<String, Value>;

/// One outbox row, as a consumer gets it: the fields of Java's `ActionEvent`, typed as Java's
/// JSON `ActionEvent` types them.
///
/// `P` is the payload: a [`JsonObject`] when the row was read from JSON, and the event's own
/// encoded message (`Vec<u8>`) when it was read from Avro or Protobuf, where the payload is
/// read in a second step with that event type's own schema. A consumer can route on
/// `event_type` without a schema for every event a topic carries.
#[derive(Debug, Clone, PartialEq)]
pub struct ActionEvent<P> {
    /// The event's id: the outbox row's primary key.
    pub id: Uuid,
    /// The namespace the action ran in.
    pub namespace: String,
    /// The id of the action run that wrote the event; the same for every event of one run.
    pub action_id: Uuid,
    /// The action's name, such as `WalletDepositMoneyAction`.
    pub action_name: String,
    /// The parameters the action was given.
    pub action_params: JsonObject,
    /// When the action run started, in UTC.
    pub started_date: DateTime<Utc>,
    /// When the action run finished, in UTC.
    pub completion_date: DateTime<Utc>,
    /// The id of the model the event is about; empty on a sentinel row.
    pub model_id: Option<String>,
    /// The model's type, such as `Wallet`; empty when `model_id` is.
    pub model_type: Option<String>,
    /// The event's type, such as `WalletMoneyDepositedEvent`; empty on a sentinel row.
    pub event_type: Option<String>,
    /// The event itself; empty on a sentinel row.
    pub payload: Option<P>,
    /// When the event happened, in UTC.
    pub event_date: DateTime<Utc>,
    /// Whether Ekbatan's local event handler has fanned the row out already.
    pub delivered: bool,
}

impl<P> ActionEvent<P> {
    /// Whether this row records an action run that emitted no event: Ekbatan writes one such
    /// row (a *sentinel*) for a run with no events, so every run can be found afterwards. Its
    /// `event_type`, `model_id`, `model_type` and `payload` are empty.
    pub fn is_sentinel(&self) -> bool {
        self.event_type.is_none()
    }
}

/// Why a message could not be read. It names the field or the part of the message, and never
/// repeats a value it holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error {
    message: String,
}

impl Error {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

/// What a JSON message's connector did to the row, for [`ActionEvent::from_message`].
///
/// Both are off by default, because which of them applies is a property of the pipeline, not
/// of the row: Debezium sends a JSON column as text, and a zone-less timestamp column as
/// microseconds from the epoch (with its default `time.precision.mode`; `connect` sends
/// milliseconds), but another converter or transform may not. Saying so is
/// louder than a guess: a value in the other form is refused, naming the option.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MessageOptions {
    json_columns_are_strings: bool,
    timestamps_are_epoch_micros: bool,
}

impl MessageOptions {
    /// Neither conversion: the plain row [`ActionEvent::from_row`] reads.
    pub const fn new() -> Self {
        Self {
            json_columns_are_strings: false,
            timestamps_are_epoch_micros: false,
        }
    }

    /// `action_params` and `payload` arrive as JSON text, to be parsed (Debezium's way).
    pub const fn json_columns_are_strings(mut self) -> Self {
        self.json_columns_are_strings = true;
        self
    }

    /// `started_date`, `completion_date` and `event_date` arrive as whole microseconds from the
    /// epoch (Debezium's way for PostgreSQL's `TIMESTAMP` and MySQL's `DATETIME(6)`).
    pub const fn timestamps_are_epoch_micros(mut self) -> Self {
        self.timestamps_are_epoch_micros = true;
        self
    }
}

/// The fields a row must have; the others (`model_id`, `model_type`, `event_type`, `payload`
/// and `delivered`) are empty on a sentinel row, or default.
const REQUIRED: [&str; 8] = [
    "action_id",
    "action_name",
    "action_params",
    "completion_date",
    "event_date",
    "id",
    "namespace",
    "started_date",
];

impl ActionEvent<JsonObject> {
    /// Reads a row given as a JSON object keyed by column name: ids as text, `action_params`
    /// and `payload` as JSON objects, times as ISO-8601 text with a zone (`Z` or an offset), and
    /// `delivered` as a boolean, or as a number the way MySQL's `TINYINT(1)` arrives (anything
    /// but 0 is true, as Java's transforms read it).
    ///
    /// `model_id`, `model_type`, `event_type`, `payload` and `delivered` may be missing or
    /// null; every other field must be there.
    ///
    /// # Errors
    ///
    /// When `row` is not a JSON object, a field is missing, or a value is not of its field's
    /// type. The error names the field and never repeats its value.
    pub fn from_row(row: &Value) -> Result<Self, Error> {
        Self::from_message(row, MessageOptions::new())
    }

    /// Reads a row the way a connector sent it: [`from_row`](Self::from_row), first undoing the
    /// conversions `options` names.
    ///
    /// With Debezium's JSON converter, the row is the message's `after` (under `payload` when
    /// the converter includes schemas), or the whole message when the connector unwraps it
    /// (`ExtractNewRecordState`); taking it out is the caller's step, because which applies is
    /// the pipeline's choice.
    ///
    /// # Errors
    ///
    /// As [`from_row`](Self::from_row); a JSON column given as text that is not a JSON object,
    /// and a time in a form `options` does not allow, are refused too.
    pub fn from_message(row: &Value, options: MessageOptions) -> Result<Self, Error> {
        let Value::Object(row) = row else {
            return Err(Error::new(format!(
                "not an outbox row: the message holds {}, not a JSON object",
                json_kind(row)
            )));
        };
        let missing: Vec<&str> = REQUIRED
            .iter()
            .copied()
            .filter(|name| row.get(*name).is_none_or(Value::is_null))
            .collect();
        if !missing.is_empty() {
            return Err(Error::new(format!(
                "not an outbox row: missing {}",
                missing.join(", ")
            )));
        }
        let field = |name: &str| &row[name];
        Ok(ActionEvent {
            id: uuid_in("id", json_text("id", field("id"))?)?,
            namespace: json_text("namespace", field("namespace"))?.to_owned(),
            action_id: uuid_in("action_id", json_text("action_id", field("action_id"))?)?,
            action_name: json_text("action_name", field("action_name"))?.to_owned(),
            action_params: json_object("action_params", field("action_params"), options)?,
            started_date: json_time("started_date", field("started_date"), options)?,
            completion_date: json_time("completion_date", field("completion_date"), options)?,
            model_id: json_optional_text("model_id", row.get("model_id"))?,
            model_type: json_optional_text("model_type", row.get("model_type"))?,
            event_type: json_optional_text("event_type", row.get("event_type"))?,
            payload: match row.get("payload") {
                None | Some(Value::Null) => None,
                Some(value) => Some(json_object("payload", value, options)?),
            },
            event_date: json_time("event_date", field("event_date"), options)?,
            delivered: json_delivered(row.get("delivered"))?,
        })
    }
}

fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

fn json_text<'a>(column: &str, value: &'a Value) -> Result<&'a str, Error> {
    match value {
        Value::String(text) => Ok(text),
        other => Err(Error::new(format!(
            "{column} is not text: it holds {}",
            json_kind(other)
        ))),
    }
}

fn json_optional_text(column: &str, value: Option<&Value>) -> Result<Option<String>, Error> {
    match value {
        None | Some(Value::Null) => Ok(None),
        Some(value) => json_text(column, value).map(|text| Some(text.to_owned())),
    }
}

fn json_object(column: &str, value: &Value, options: MessageOptions) -> Result<JsonObject, Error> {
    match value {
        Value::Object(object) => Ok(object.clone()),
        Value::String(text) if options.json_columns_are_strings => object_in(column, text),
        Value::String(_) => Err(Error::new(format!(
            "{column} is text, not a JSON object; read with \
             MessageOptions::json_columns_are_strings when the connector sends JSON columns as text"
        ))),
        other => Err(Error::new(format!(
            "{column} is not a JSON object: it holds {}",
            json_kind(other)
        ))),
    }
}

fn json_time(column: &str, value: &Value, options: MessageOptions) -> Result<DateTime<Utc>, Error> {
    match value {
        Value::String(text) => DateTime::parse_from_rfc3339(text)
            .map(|time| time.with_timezone(&Utc))
            .map_err(|_| {
                Error::new(format!(
                    "{column} is not an ISO-8601 time with a zone, such as 2026-07-31T10:15:30.123456Z"
                ))
            }),
        Value::Number(number) if options.timestamps_are_epoch_micros => match number.as_i64() {
            Some(micros) => time_in(column, micros),
            None => Err(Error::new(format!(
                "{column} is not a whole number of microseconds that fits in 64 bits"
            ))),
        },
        Value::Number(_) => Err(Error::new(format!(
            "{column} is a number, not ISO-8601 text; read with \
             MessageOptions::timestamps_are_epoch_micros when the connector sends times as \
             microseconds from the epoch"
        ))),
        other => Err(Error::new(format!(
            "{column} is not a time: it holds {}",
            json_kind(other)
        ))),
    }
}

fn json_delivered(value: Option<&Value>) -> Result<bool, Error> {
    match value {
        None | Some(Value::Null) => Ok(false),
        Some(Value::Bool(flag)) => Ok(*flag),
        Some(Value::Number(number)) => match number.as_i64() {
            Some(flag) => Ok(flag != 0),
            None => Err(Error::new("delivered is a number, but not a whole one")),
        },
        Some(other) => Err(Error::new(format!(
            "delivered is not true or false: it holds {}",
            json_kind(other)
        ))),
    }
}

/// An id column's text as a UUID: only the 36-character form with hyphens, the one Ekbatan
/// writes and Java's `UUID.fromString` reads.
pub(crate) fn uuid_in(column: &str, text: &str) -> Result<Uuid, Error> {
    if text.len() == 36
        && let Ok(id) = Uuid::try_parse(text)
    {
        return Ok(id);
    }
    Err(Error::new(format!("{column} is not a UUID")))
}

/// A JSON column's text, parsed: refused unless it holds an object, and never repeated.
pub(crate) fn object_in(column: &str, text: &str) -> Result<JsonObject, Error> {
    match serde_json::from_str::<Value>(text) {
        Ok(Value::Object(object)) => Ok(object),
        Ok(other) => Err(Error::new(format!(
            "{column} is JSON but not an object: it holds {}",
            json_kind(&other)
        ))),
        // serde_json's message says where the text stopped being JSON, never what it holds.
        Err(error) => Err(Error::new(format!("{column} is not JSON: {error}"))),
    }
}

/// Whole microseconds from the epoch, as the transforms and Debezium write them.
pub(crate) fn time_in(column: &str, micros: i64) -> Result<DateTime<Utc>, Error> {
    DateTime::from_timestamp_micros(micros).ok_or_else(|| outside_the_years(column))
}

pub(crate) fn outside_the_years(column: &str) -> Error {
    Error::new(format!(
        "{column} is outside the years a date can hold here, about 262,000 years either side of year 0"
    ))
}

/// Turns a JSON object the readers hand over, an event's `payload` or its `action_params`, into a
/// type of the app's own: Jackson's `treeToValue`, as a Java consumer calls it
/// (`mapper.treeToValue(event.payload(), Deposited.class)`).
///
/// ```
/// # use ekbatan_action_event::{JsonObject, tree_to_value};
/// #[derive(serde::Deserialize)]
/// struct Deposited {
///     amount: rust_decimal::Decimal,
/// }
///
/// let payload: JsonObject =
///     serde_json::from_str(r#"{"amount":12345678901234567890123456790}"#).unwrap();
/// let event: Deposited = tree_to_value(&payload).unwrap();
/// assert_eq!(event.amount.to_string(), "12345678901234567890123456790");
/// ```
///
/// The object is read from its text, so each number reaches the type as it was written: a whole
/// number past 64 bits into a `Decimal`, and any number into serde_json's `Number`, which keeps
/// every digit. `serde_json::from_value` refuses a whole number past 64 bits for every type but
/// `u128`, `i128` and `Number`.
///
/// # Errors
///
/// When the object does not fit the type. The error names the field and the kind of value it
/// holds, and what the field takes when serde says it; it never repeats the value, which may be
/// anything an action was given.
pub fn tree_to_value<T: DeserializeOwned>(tree: &JsonObject) -> Result<T, Error> {
    let text = serde_json::to_string(tree)
        .map_err(|_| Error::new("the object could not be written as JSON text"))?;
    let mut deserializer = serde_json::Deserializer::from_str(&text);
    serde_path_to_error::deserialize(&mut deserializer).map_err(|error| refusal(tree, &error))
}

/// [`tree_to_value`]'s error: serde's own message where it holds no value (a missing field, a
/// list's length), and otherwise the field, the kind of value it holds and what it takes.
fn refusal(tree: &JsonObject, error: &serde_path_to_error::Error<serde_json::Error>) -> Error {
    let inner = error.inner();
    let full = inner.to_string();
    let message = full
        .strip_suffix(&format!(
            " at line {} column {}",
            inner.line(),
            inner.column()
        ))
        .unwrap_or(&full);
    // serde_json hands a number to a type that reads it whole (`Decimal`) under a key of its
    // own, which is no field of the app's.
    let segments: Vec<&Segment> = error
        .path()
        .iter()
        .filter(|segment| !matches!(segment, Segment::Map { key } if key == NUMBER_KEY))
        .collect();
    let path = shown_path(&segments);
    let at = |what: &str| {
        if path.is_empty() {
            what.to_owned()
        } else {
            format!("{path}: {what}")
        }
    };
    if inner.classify() != Category::Data
        || [
            "missing field `",
            "unknown field `",
            "duplicate field `",
            "invalid length ",
        ]
        .iter()
        .any(|start| message.starts_with(start))
    {
        return Error::new(at(message));
    }
    let kind = value_at(tree, &segments).map_or("a value", json_kind_noun);
    let takes = ["invalid type: ", "invalid value: ", "unknown variant `"]
        .iter()
        .any(|start| message.starts_with(start))
        .then(|| message.rsplit_once(", expected ").map(|(_, takes)| takes))
        .flatten();
    Error::new(at(&match takes {
        Some(takes) => format!("holds {kind}, where it takes {takes}"),
        None => format!("holds {kind} its type refuses"),
    }))
}

/// The key serde_json gives a number under, with `arbitrary_precision`, to a type that asks for
/// any value.
const NUMBER_KEY: &str = "$serde_json::private::Number";

/// A field's path as serde_path_to_error writes it: `items[1].amount`.
fn shown_path(segments: &[&Segment]) -> String {
    let mut path = String::new();
    for segment in segments {
        match segment {
            Segment::Seq { index } => path.push_str(&format!("[{index}]")),
            Segment::Map { key: name } | Segment::Enum { variant: name } => {
                if !path.is_empty() {
                    path.push('.');
                }
                path.push_str(name);
            }
            Segment::Unknown => {
                if !path.is_empty() {
                    path.push('.');
                }
                path.push('?');
            }
        }
    }
    path
}

/// The value at a path in the object, as far as the path can be followed.
fn value_at<'a>(tree: &'a JsonObject, segments: &[&Segment]) -> Option<&'a Value> {
    let mut segments = segments.iter().copied();
    let mut value = match segments.next()? {
        Segment::Map { key } | Segment::Enum { variant: key } => tree.get(key)?,
        _ => return None,
    };
    for segment in segments {
        value = match (segment, value) {
            (Segment::Map { key } | Segment::Enum { variant: key }, Value::Object(object)) => {
                object.get(key)?
            }
            (Segment::Seq { index }, Value::Array(items)) => items.get(*index)?,
            _ => return None,
        };
    }
    Some(value)
}

/// A JSON value's kind, as the subject of "holds".
fn json_kind_noun(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "true or false",
        Value::Number(_) => "a number",
        Value::String(_) => "text",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}
