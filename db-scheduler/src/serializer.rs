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

use std::any::type_name;
use std::fmt;

use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::Error;
use crate::task::TaskData;

/// Task data to bytes and back: Java's `Serializer`.
pub trait Serializer: Send + Sync + fmt::Debug {
    fn serialize(&self, data: &Value) -> Result<Vec<u8>, Error>;

    fn deserialize(&self, bytes: &[u8]) -> Result<Value, Error>;
}

impl dyn Serializer {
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

    /// The column's bytes as a `T`. NULL reads as null.
    pub fn deserialize_data<T: DeserializeOwned>(&self, data: Option<&[u8]>) -> Result<T, Error> {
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
