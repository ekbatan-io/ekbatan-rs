//! Protobuf: Java's `ekbatan-action-event-protobuf`.
//!
//! Java's `OutboxToProtobufTransform` writes each event as the `ActionEvent` message of
//! `schemas/ActionEvent.proto` (Java's file, byte for byte), its `payload` the event's own
//! message, encoded with the message type the transform's `payload.descriptors` maps
//! `<namespace>.proto.<EventType>` to.
//!
//! The envelope is read by the hand-written message below, so no `protoc` is needed. It reads as
//! protobuf-java's generated `ActionEvent.parseFrom` reads: a field it does not know is skipped,
//! and so is a known field sent with another wire type (protobuf-java keeps both as unknown
//! fields); a string that is not UTF-8, a zero tag, or a message cut short is refused.

use chrono::{DateTime, Utc};
use prost::bytes::{Buf, BufMut};
use prost::encoding::{
    DecodeContext, WireType, bool as pbool, bytes as pbytes, int32, int64, message, skip_field,
    string,
};
use prost::{DecodeError, Message};

use crate::{ActionEvent, Error, object_in, outside_the_years, uuid_in};

/// `google.protobuf.Timestamp`.
#[derive(Debug, Clone, Default, PartialEq)]
struct Timestamp {
    seconds: i64,
    nanos: i32,
}

impl Message for Timestamp {
    fn encode_raw(&self, buf: &mut impl BufMut) {
        if self.seconds != 0 {
            int64::encode(1, &self.seconds, buf);
        }
        if self.nanos != 0 {
            int32::encode(2, &self.nanos, buf);
        }
    }

    fn merge_field(
        &mut self,
        tag: u32,
        wire_type: WireType,
        buf: &mut impl Buf,
        ctx: DecodeContext,
    ) -> Result<(), DecodeError> {
        match (tag, wire_type) {
            (1, WireType::Varint) => int64::merge(wire_type, &mut self.seconds, buf, ctx),
            (2, WireType::Varint) => int32::merge(wire_type, &mut self.nanos, buf, ctx),
            _ => skip_field(wire_type, tag, buf, ctx),
        }
    }

    fn encoded_len(&self) -> usize {
        (if self.seconds != 0 {
            int64::encoded_len(1, &self.seconds)
        } else {
            0
        }) + (if self.nanos != 0 {
            int32::encoded_len(2, &self.nanos)
        } else {
            0
        })
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// `io.ekbatan.events.streaming.actionevent.protobuf.ActionEvent`, field for field.
#[derive(Debug, Clone, Default, PartialEq)]
struct Envelope {
    id: String,
    namespace: String,
    action_id: String,
    action_name: String,
    action_params: String,
    started_date: Option<Timestamp>,
    completion_date: Option<Timestamp>,
    model_id: Option<String>,
    model_type: Option<String>,
    event_type: Option<String>,
    payload: Option<Vec<u8>>,
    event_date: Option<Timestamp>,
    delivered: bool,
}

/// The field numbers, names and kinds of Java's `ActionEvent.proto`; a test holds them to the
/// descriptor Java's build compiles from it.
#[cfg(test)]
pub(crate) const FIELDS: [(u32, &str, &str); 13] = [
    (1, "id", "string"),
    (2, "namespace", "string"),
    (3, "action_id", "string"),
    (4, "action_name", "string"),
    (5, "action_params", "string"),
    (6, "started_date", ".google.protobuf.Timestamp"),
    (7, "completion_date", ".google.protobuf.Timestamp"),
    (8, "model_id", "optional string"),
    (9, "model_type", "optional string"),
    (10, "event_type", "optional string"),
    (11, "payload", "optional bytes"),
    (12, "event_date", ".google.protobuf.Timestamp"),
    (13, "delivered", "bool"),
];

impl Message for Envelope {
    fn encode_raw(&self, buf: &mut impl BufMut) {
        for (tag, value) in [
            (1, &self.id),
            (2, &self.namespace),
            (3, &self.action_id),
            (4, &self.action_name),
            (5, &self.action_params),
        ] {
            if !value.is_empty() {
                string::encode(tag, value, buf);
            }
        }
        if let Some(time) = &self.started_date {
            message::encode(6, time, buf);
        }
        if let Some(time) = &self.completion_date {
            message::encode(7, time, buf);
        }
        for (tag, value) in [
            (8, &self.model_id),
            (9, &self.model_type),
            (10, &self.event_type),
        ] {
            if let Some(value) = value {
                string::encode(tag, value, buf);
            }
        }
        if let Some(payload) = &self.payload {
            pbytes::encode(11, payload, buf);
        }
        if let Some(time) = &self.event_date {
            message::encode(12, time, buf);
        }
        if self.delivered {
            pbool::encode(13, &self.delivered, buf);
        }
    }

    fn merge_field(
        &mut self,
        tag: u32,
        wire_type: WireType,
        buf: &mut impl Buf,
        ctx: DecodeContext,
    ) -> Result<(), DecodeError> {
        use WireType::{LengthDelimited, Varint};
        match (tag, wire_type) {
            (1, LengthDelimited) => string::merge(wire_type, &mut self.id, buf, ctx),
            (2, LengthDelimited) => string::merge(wire_type, &mut self.namespace, buf, ctx),
            (3, LengthDelimited) => string::merge(wire_type, &mut self.action_id, buf, ctx),
            (4, LengthDelimited) => string::merge(wire_type, &mut self.action_name, buf, ctx),
            (5, LengthDelimited) => string::merge(wire_type, &mut self.action_params, buf, ctx),
            (6, LengthDelimited) => message::merge(
                wire_type,
                self.started_date.get_or_insert_with(Timestamp::default),
                buf,
                ctx,
            ),
            (7, LengthDelimited) => message::merge(
                wire_type,
                self.completion_date.get_or_insert_with(Timestamp::default),
                buf,
                ctx,
            ),
            (8, LengthDelimited) => string::merge(
                wire_type,
                self.model_id.get_or_insert_with(String::new),
                buf,
                ctx,
            ),
            (9, LengthDelimited) => string::merge(
                wire_type,
                self.model_type.get_or_insert_with(String::new),
                buf,
                ctx,
            ),
            (10, LengthDelimited) => string::merge(
                wire_type,
                self.event_type.get_or_insert_with(String::new),
                buf,
                ctx,
            ),
            (11, LengthDelimited) => pbytes::merge(
                wire_type,
                self.payload.get_or_insert_with(Vec::new),
                buf,
                ctx,
            ),
            (12, LengthDelimited) => message::merge(
                wire_type,
                self.event_date.get_or_insert_with(Timestamp::default),
                buf,
                ctx,
            ),
            (13, Varint) => pbool::merge(wire_type, &mut self.delivered, buf, ctx),
            // Unknown, or known with another wire type: protobuf-java keeps both as unknown
            // fields, and reads on.
            _ => skip_field(wire_type, tag, buf, ctx),
        }
    }

    fn encoded_len(&self) -> usize {
        let mut len = 0;
        for (tag, value) in [
            (1, &self.id),
            (2, &self.namespace),
            (3, &self.action_id),
            (4, &self.action_name),
            (5, &self.action_params),
        ] {
            if !value.is_empty() {
                len += string::encoded_len(tag, value);
            }
        }
        for (tag, time) in [
            (6, &self.started_date),
            (7, &self.completion_date),
            (12, &self.event_date),
        ] {
            if let Some(time) = time {
                len += message::encoded_len(tag, time);
            }
        }
        for (tag, value) in [
            (8, &self.model_id),
            (9, &self.model_type),
            (10, &self.event_type),
        ] {
            if let Some(value) = value {
                len += string::encoded_len(tag, value);
            }
        }
        if let Some(payload) = &self.payload {
            len += pbytes::encoded_len(11, payload);
        }
        if self.delivered {
            len += pbool::encoded_len(13, &self.delivered);
        }
        len
    }

    fn clear(&mut self) {
        *self = Self::default();
    }
}

/// A `Timestamp` as a time: Java's value to the nanosecond. One the transform did not set reads
/// as the epoch, as Java's default `Timestamp` does.
fn time_of(field: &str, time: Option<Timestamp>) -> Result<DateTime<Utc>, Error> {
    let Timestamp { seconds, nanos } = time.unwrap_or_default();
    let nanos = u32::try_from(nanos)
        .ok()
        .filter(|nanos| *nanos < 1_000_000_000)
        .ok_or_else(|| {
            Error::new(format!(
                "{field} has nanoseconds outside 0 to 999,999,999, which no Timestamp may have"
            ))
        })?;
    DateTime::from_timestamp(seconds, nanos).ok_or_else(|| outside_the_years(field))
}

impl ActionEvent<Vec<u8>> {
    /// Reads a message Java's `OutboxToProtobufTransform` wrote: Java's `ActionEvent.parseFrom`.
    /// The payload stays the event's own encoded message; read it with the app's own prost
    /// type for that event type, as `MyEvent::decode(payload.as_slice())`.
    ///
    /// # Errors
    ///
    /// When the bytes are not a protobuf `ActionEvent` (cut short, a zero tag, text that is not
    /// UTF-8), or hold a value the typed fields cannot hold: an id that is not a UUID (an empty
    /// one included), `action_params` that is not a JSON object.
    pub fn from_protobuf(data: &[u8]) -> Result<Self, Error> {
        let envelope = Envelope::decode(data).map_err(|error| {
            // prost's messages say what was wrong with the bytes, never what they held.
            Error::new(format!(
                "the message is not a protobuf ActionEvent: {error}"
            ))
        })?;
        Ok(ActionEvent {
            id: uuid_in("id", &envelope.id)?,
            namespace: envelope.namespace,
            action_id: uuid_in("action_id", &envelope.action_id)?,
            action_name: envelope.action_name,
            action_params: object_in("action_params", &envelope.action_params)?,
            started_date: time_of("started_date", envelope.started_date)?,
            completion_date: time_of("completion_date", envelope.completion_date)?,
            model_id: envelope.model_id,
            model_type: envelope.model_type,
            event_type: envelope.event_type,
            payload: envelope.payload,
            event_date: time_of("event_date", envelope.event_date)?,
            delivered: envelope.delivered,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The hand-written message is Java's: every field of the descriptor Java's build compiled
    /// from `ActionEvent.proto` (the probe's `ActionEvent.desc`), by number, name and kind.
    #[test]
    fn the_hand_written_envelope_has_java_s_fields() {
        let path = concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/fixtures/streaming/protobuf/ActionEvent.desc"
        );
        let set = prost_types::FileDescriptorSet::decode(std::fs::read(path).unwrap().as_slice())
            .unwrap();
        let file = set
            .file
            .iter()
            .find(|file| file.package() == "io.ekbatan.events.streaming.actionevent.protobuf")
            .expect("Java's envelope file");
        let message = file
            .message_type
            .iter()
            .find(|message| message.name() == "ActionEvent")
            .expect("the ActionEvent message");
        let java: Vec<(u32, String, String)> = message
            .field
            .iter()
            .map(|field| {
                use prost_types::field_descriptor_proto::Type;
                let kind = match field.r#type() {
                    Type::String => "string".to_owned(),
                    Type::Bytes => "bytes".to_owned(),
                    Type::Bool => "bool".to_owned(),
                    Type::Message => field.type_name().to_owned(),
                    other => format!("{other:?}"),
                };
                let kind = if field.proto3_optional() {
                    format!("optional {kind}")
                } else {
                    kind
                };
                (field.number() as u32, field.name().to_owned(), kind)
            })
            .collect();
        let rust: Vec<(u32, String, String)> = FIELDS
            .iter()
            .map(|(number, name, kind)| (*number, (*name).to_owned(), (*kind).to_owned()))
            .collect();
        assert_eq!(java, rust);
    }

    /// What this writes, the reader reads back: every field set, and none.
    #[test]
    fn an_envelope_survives_its_own_round_trip() {
        let full = Envelope {
            id: "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5b".into(),
            namespace: "wallet".into(),
            action_id: "0198f4a2-1c3d-7e4f-8a9b-0c1d2e3f4a5c".into(),
            action_name: "WalletDepositMoneyAction".into(),
            action_params: "{}".into(),
            started_date: Some(Timestamp {
                seconds: -1,
                nanos: 999_999_999,
            }),
            completion_date: Some(Timestamp {
                seconds: 1,
                nanos: 0,
            }),
            model_id: Some(String::new()),
            model_type: Some("Wallet".into()),
            event_type: None,
            payload: Some(vec![0, 1, 2]),
            event_date: Some(Timestamp::default()),
            delivered: true,
        };
        let bytes = full.encode_to_vec();
        assert_eq!(bytes.len(), full.encoded_len());
        assert_eq!(Envelope::decode(bytes.as_slice()).unwrap(), full);
        assert_eq!(
            Envelope::decode(&[][..]).unwrap(),
            Envelope::default(),
            "an empty message is every field at its default"
        );
    }
}
