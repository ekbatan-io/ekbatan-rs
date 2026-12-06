//! Task data to bytes and back: Java's `serializer` package.
//!
//! A task's data goes through a `serde_json::Value` on its way to and from the `task_data`
//! column: the data type serializes into a `Value` (with serde), and the [`Serializer`] turns the
//! `Value` into bytes. That keeps the trait object-safe, so the scheduler holds any serializer as
//! `Arc<dyn Serializer>`, and a custom one (compressed, encrypted, ...) only deals in `Value`s.
//! The default, [`JsonSerializer`], writes UTF-8 JSON.
//!
//! Data that serializes to null (`()`, `None`) is stored as NULL, as Java stores null data; NULL
//! reads back as null, which `()` and `Option` accept and other types refuse.
//!
//! [`SerializerWithFallbackDeserializers`] writes with one serializer and reads with a second
//! when the first cannot read the data: for moving from one format to another without
//! rewriting the rows already there.

use std::any::type_name;
use std::fmt;
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Error;
use crate::task::TaskData;

/// Task data to bytes and back: Java's `Serializer`.
pub trait Serializer: Send + Sync + fmt::Debug {
    fn serialize(&self, data: &Value) -> Result<Vec<u8>, Error>;

    fn deserialize(&self, bytes: &[u8]) -> Result<Value, Error>;

    /// The serializer to read with when this one cannot read data into the type asked for (see
    /// [`SerializerWithFallbackDeserializers`]). None, unless overridden.
    fn fallback_deserializer(&self) -> Option<&dyn Serializer> {
        None
    }
}

impl<'s> dyn Serializer + 's {
    /// `data` as the `task_data` column holds it: none (NULL) when it serializes to null.
    pub fn serialize_data<T: Serialize + ?Sized>(&self, data: &T) -> Result<TaskData, Error> {
        let value = serde_json::to_value(data).map_err(|e| {
            serialization(
                format!("Failed to serialize task data of type {}", type_name::<T>()),
                e,
            )
        })?;
        if value.is_null() {
            return Ok(None);
        }
        self.serialize(&value).map(Some)
    }

    /// The column's bytes as a `T`. NULL reads as null. When this serializer cannot read them
    /// into a `T` and has a fallback, the fallback is asked, and its answer stands.
    pub fn deserialize_data<T: DeserializeOwned>(&self, data: Option<&[u8]>) -> Result<T, Error> {
        match self.deserialize_data_alone(data) {
            Ok(read) => Ok(read),
            Err(error) => match self.fallback_deserializer() {
                Some(fallback) => {
                    tracing::debug!(
                        "Failed to deserialize data. Trying fallback Serializer. ({error})"
                    );
                    fallback.deserialize_data(data)
                }
                None => Err(error),
            },
        }
    }

    fn deserialize_data_alone<T: DeserializeOwned>(&self, data: Option<&[u8]>) -> Result<T, Error> {
        let value = match data {
            None => Value::Null,
            Some(bytes) => self.deserialize(bytes)?,
        };
        serde_json::from_value(value).map_err(|e| {
            serialization(
                format!("Failed to deserialize task data into {}", type_name::<T>()),
                e,
            )
        })
    }
}

/// Writes with one serializer; reads with it, or, when it cannot read the data into the type
/// asked for, with a second: Java's `SerializerWithFallbackDeserializers`. For moving to a new
/// format (or a new shape of data) while rows in the old one remain: the old rows are read by
/// the fallback, and each is rewritten in the new format the next time it is saved.
#[derive(Clone)]
pub struct SerializerWithFallbackDeserializers {
    serializer: Arc<dyn Serializer>,
    fallback_deserializer: Arc<dyn Serializer>,
}

impl SerializerWithFallbackDeserializers {
    pub fn new(
        serializer: impl Serializer + 'static,
        fallback_deserializer: impl Serializer + 'static,
    ) -> Self {
        SerializerWithFallbackDeserializers {
            serializer: Arc::new(serializer),
            fallback_deserializer: Arc::new(fallback_deserializer),
        }
    }
}

impl Serializer for SerializerWithFallbackDeserializers {
    fn serialize(&self, data: &Value) -> Result<Vec<u8>, Error> {
        self.serializer.serialize(data)
    }

    fn deserialize(&self, bytes: &[u8]) -> Result<Value, Error> {
        self.serializer.deserialize(bytes).or_else(|error| {
            tracing::debug!("Failed to deserialize data. Trying fallback Serializer. ({error})");
            self.fallback_deserializer.deserialize(bytes)
        })
    }

    fn fallback_deserializer(&self) -> Option<&dyn Serializer> {
        Some(&*self.fallback_deserializer)
    }
}

impl fmt::Debug for SerializerWithFallbackDeserializers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SerializerWithFallbackDeserializers")
            .field("serializer", &self.serializer)
            .field("fallback_deserializer", &self.fallback_deserializer)
            .finish()
    }
}

/// UTF-8 JSON, compact: the default serializer (Java's default is its own serialization, which
/// this port does not have; Java's JSON serializers are Gson and Jackson).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct JsonSerializer;

impl Serializer for JsonSerializer {
    fn serialize(&self, data: &Value) -> Result<Vec<u8>, Error> {
        serde_json::to_vec(data).map_err(|e| serialization("Failed to serialize object", e))
    }

    fn deserialize(&self, bytes: &[u8]) -> Result<Value, Error> {
        serde_json::from_slice(bytes).map_err(|e| serialization("Failed to deserialize object", e))
    }
}

fn serialization(message: impl Into<String>, cause: serde_json::Error) -> Error {
    Error::Serialization {
        message: format!("{}: {cause}", message.into()),
        cause: Some(Box::new(cause)),
    }
}

#[cfg(test)]
mod tests {
    use serde::Deserialize;

    use super::*;

    #[derive(Debug, PartialEq, Serialize, Deserialize)]
    struct Order {
        number: u32,
        lines: Vec<String>,
    }

    fn json() -> &'static dyn Serializer {
        &JsonSerializer
    }

    #[test]
    fn data_round_trips() {
        let order = Order {
            number: 7,
            lines: vec!["tea".into()],
        };
        let stored = json().serialize_data(&order).unwrap();
        assert_eq!(
            stored.as_deref(),
            Some(&br#"{"lines":["tea"],"number":7}"#[..])
        );
        let read: Order = json().deserialize_data(stored.as_deref()).unwrap();
        assert_eq!(read, order);
    }

    #[test]
    fn it_names_itself() {
        assert_eq!(format!("{JsonSerializer:?}"), "JsonSerializer");
    }

    #[test]
    fn data_can_stay_plain_json() {
        let value: Value = json().deserialize_data(Some(br#"{"n":[1,2]}"#)).unwrap();
        assert_eq!(value, serde_json::json!({"n": [1, 2]}));
    }

    #[test]
    fn null_data_is_stored_as_null() {
        assert_eq!(json().serialize_data(&()).unwrap(), None);
        assert_eq!(json().serialize_data(&None::<u32>).unwrap(), None);
        assert_eq!(
            json().serialize_data(&Some(3)).unwrap(),
            Some(b"3".to_vec())
        );
    }

    #[test]
    fn null_reads_back_as_unit_or_none_and_is_refused_by_other_types() {
        let unit: () = json().deserialize_data(None).unwrap();
        assert_eq!(unit, ());
        let none: Option<u32> = json().deserialize_data(None).unwrap();
        assert_eq!(none, None);
        let refused = json().deserialize_data::<Order>(None).unwrap_err();
        assert!(matches!(refused, Error::Serialization { .. }));
        assert!(
            refused.to_string().starts_with(
                "Failed to deserialize task data into db_scheduler::serializer::tests::Order: \
                 invalid type: null"
            ),
            "{refused}"
        );
    }

    #[test]
    fn bytes_that_are_not_json_are_refused() {
        let refused = json()
            .deserialize_data::<Order>(Some(b"not json"))
            .unwrap_err();
        assert!(matches!(refused, Error::Serialization { .. }));
        assert!(
            refused
                .to_string()
                .starts_with("Failed to deserialize object: "),
            "{refused}"
        );
        assert!(std::error::Error::source(&refused).is_some());
    }

    #[test]
    fn data_of_the_wrong_shape_is_refused() {
        let refused = json()
            .deserialize_data::<Order>(Some(br#"{"number":"seven"}"#))
            .unwrap_err();
        assert!(
            refused.to_string().contains("invalid type: string"),
            "{refused}"
        );
    }

    #[test]
    fn the_plain_json_types_round_trip() {
        let plain = serde_json::json!({
            "text": "caf\u{e9}",
            "whole": -7,
            "big": u64::MAX,
            "fraction": 0.25,
            "yes": true,
            "nothing": null,
            "list": [1, "two", [3]],
            "nested": {"a": {"b": []}},
        });
        let stored = json().serialize_data(&plain).unwrap();
        let read: Value = json().deserialize_data(stored.as_deref()).unwrap();
        assert_eq!(read, plain);
    }

    #[test]
    fn an_instant_round_trips() {
        // Java's serialize_instant (Gson, Jackson, Jackson 3); ekbatan-py's test_an_instant
        use chrono::{TimeZone, Utc};
        let instant = Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
            + chrono::TimeDelta::microseconds(123_456);
        let stored = json().serialize_data(&instant).unwrap();
        assert_eq!(
            stored.as_deref(),
            Some(&br#""2026-01-01T12:00:00.123456Z""#[..]),
            "ISO 8601 in UTC, as Gson's InstantAdapter writes it"
        );
        let read: crate::Instant = json().deserialize_data(stored.as_deref()).unwrap();
        assert_eq!(read, instant);
        let system_now = crate::Clock::now(&crate::SystemClock);
        let stored = json().serialize_data(&system_now).unwrap();
        let read: crate::Instant = json().deserialize_data(stored.as_deref()).unwrap();
        assert_eq!(read, system_now);
    }

    #[test]
    fn a_time_in_task_data_is_written_as_it_is() {
        // ekbatan-py's test_task_data_writes_a_time_as_it_is: no zone added to a time without
        // one, and a time with an offset keeps it, rather than being moved to UTC
        use chrono::{FixedOffset, NaiveDate, TimeZone};
        let naive = NaiveDate::from_ymd_opt(2026, 1, 1)
            .unwrap()
            .and_hms_micro_opt(12, 0, 0, 123_456)
            .unwrap();
        let tehran = FixedOffset::east_opt(3 * 3600 + 1800)
            .unwrap()
            .with_ymd_and_hms(2026, 1, 1, 15, 30, 0)
            .unwrap()
            + chrono::TimeDelta::microseconds(654_321);
        let stored = json()
            .serialize_data(&serde_json::json!({ "naive": naive, "tehran": tehran }))
            .unwrap();
        assert_eq!(
            stored.as_deref(),
            Some(&br#"{"naive":"2026-01-01T12:00:00.123456","tehran":"2026-01-01T15:30:00.654321+03:30"}"#[..])
        );
        let read: chrono::DateTime<FixedOffset> = json()
            .deserialize_data(Some(&br#""2026-01-01T15:30:00.654321+03:30""#[..]))
            .unwrap();
        assert_eq!((read, read.offset()), (tehran, tehran.offset()));
    }

    // ------------------------------------------------- SerializerWithFallbackDeserializers

    /// JSON behind a prefix: an "old format" the JSON serializer cannot read.
    #[derive(Debug)]
    struct Prefixed(&'static str);

    impl Serializer for Prefixed {
        fn serialize(&self, data: &Value) -> Result<Vec<u8>, Error> {
            let mut bytes = self.0.as_bytes().to_vec();
            bytes.extend(JsonSerializer.serialize(data)?);
            Ok(bytes)
        }

        fn deserialize(&self, bytes: &[u8]) -> Result<Value, Error> {
            match bytes.strip_prefix(self.0.as_bytes()) {
                Some(json) => JsonSerializer.deserialize(json),
                None => Err(Error::Serialization {
                    message: format!("not {}", self.0),
                    cause: None,
                }),
            }
        }
    }

    /// Reads an old shape of `Order`, where `number` was called `num`.
    #[derive(Debug)]
    struct OldShape;

    impl Serializer for OldShape {
        fn serialize(&self, data: &Value) -> Result<Vec<u8>, Error> {
            JsonSerializer.serialize(data)
        }

        fn deserialize(&self, bytes: &[u8]) -> Result<Value, Error> {
            let mut value = JsonSerializer.deserialize(bytes)?;
            if let Some(object) = value.as_object_mut()
                && let Some(number) = object.remove("num")
            {
                object.insert("number".into(), number);
            }
            Ok(value)
        }
    }

    fn order() -> Order {
        Order {
            number: 7,
            lines: vec!["tea".into()],
        }
    }

    #[test]
    fn it_writes_with_the_first_serializer() {
        let with_fallback =
            SerializerWithFallbackDeserializers::new(JsonSerializer, Prefixed("v0:"));
        let serializer: &dyn Serializer = &with_fallback;
        let stored = serializer.serialize_data(&order()).unwrap();
        assert_eq!(
            stored.as_deref(),
            Some(&br#"{"lines":["tea"],"number":7}"#[..])
        );
        let read: Order = serializer.deserialize_data(stored.as_deref()).unwrap();
        assert_eq!(read, order());
    }

    #[test]
    fn data_the_first_cannot_read_is_read_by_the_fallback() {
        let serializer: &dyn Serializer =
            &SerializerWithFallbackDeserializers::new(JsonSerializer, Prefixed("v0:"));
        let old = Prefixed("v0:")
            .serialize(&serde_json::to_value(order()).unwrap())
            .unwrap();
        let (logs, _guard) = crate::test_support::Logs::capture();
        let read: Order = serializer.deserialize_data(Some(&old)).unwrap();
        assert_eq!(read, order());
        assert!(
            logs.text()
                .contains("Failed to deserialize data. Trying fallback Serializer."),
            "{}",
            logs.text()
        );
        assert_eq!(
            serializer.deserialize(&old).unwrap(),
            serde_json::to_value(order()).unwrap(),
            "the plain read falls back too"
        );
    }

    #[test]
    fn data_of_an_old_shape_is_read_by_the_fallback() {
        // the bytes are JSON the first serializer reads, but not into the type asked for
        let serializer: &dyn Serializer =
            &SerializerWithFallbackDeserializers::new(JsonSerializer, OldShape);
        let read: Order = serializer
            .deserialize_data(Some(br#"{"lines":["tea"],"num":7}"#))
            .unwrap();
        assert_eq!(read, order());
    }

    #[test]
    fn when_both_fail_the_fallback_s_error_stands() {
        let serializer: &dyn Serializer =
            &SerializerWithFallbackDeserializers::new(JsonSerializer, Prefixed("v0:"));
        let refused = serializer
            .deserialize_data::<Order>(Some(b"neither"))
            .unwrap_err();
        assert_eq!(refused.to_string(), "not v0:");
        let null = serializer.deserialize_data::<Order>(None).unwrap_err();
        assert!(null.to_string().contains("invalid type: null"), "{null}");
    }

    #[test]
    fn fallbacks_chain() {
        let serializer: &dyn Serializer = &SerializerWithFallbackDeserializers::new(
            JsonSerializer,
            SerializerWithFallbackDeserializers::new(Prefixed("v1:"), Prefixed("v0:")),
        );
        for stored in [
            &br#"{"lines":["tea"],"number":7}"#[..],
            br#"v1:{"lines":["tea"],"number":7}"#,
            br#"v0:{"lines":["tea"],"number":7}"#,
        ] {
            let read: Order = serializer.deserialize_data(Some(stored)).unwrap();
            assert_eq!(read, order());
        }
    }

    #[test]
    fn a_plain_serializer_has_no_fallback_and_the_pair_names_both() {
        assert!(JsonSerializer.fallback_deserializer().is_none());
        let pair = SerializerWithFallbackDeserializers::new(JsonSerializer, Prefixed("v0:"));
        assert_eq!(
            format!("{pair:?}"),
            "SerializerWithFallbackDeserializers { serializer: JsonSerializer, \
             fallback_deserializer: Prefixed(\"v0:\") }"
        );
    }

    #[test]
    fn data_serde_cannot_write_is_refused() {
        // a map with keys JSON cannot hold
        let map: std::collections::HashMap<(u8, u8), u8> = [((1, 2), 3)].into();
        let refused = json().serialize_data(&map).unwrap_err();
        assert!(
            refused
                .to_string()
                .starts_with("Failed to serialize task data of type "),
            "{refused}"
        );
    }
}
