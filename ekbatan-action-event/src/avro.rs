//! Avro: Java's `ekbatan-action-event-avro`.
//!
//! Java's `OutboxToAvroTransform` writes each event as Avro's *single-object encoding*: the two
//! bytes `C3 01`, the writer schema's 8-byte fingerprint (CRC-64-AVRO of its canonical form,
//! little-endian), then the record. The envelope is written so with [`ACTION_EVENT_SCHEMA`], and
//! its `payload` holds the event, written so with that event type's own schema (the one the
//! transform's `payload.schemas` maps `<namespace>.avro.<EventType>` to).
//!
//! The fingerprint is checked before a byte of the record is read, as Java's
//! `BinaryMessageDecoder` checks it: a message written with another schema is refused, not
//! misread. Other versions of a schema are read once given as writer schemas (Java's
//! `addSchema`): Avro's schema resolution then takes each to the schema in hand.

use std::sync::LazyLock;

pub use apache_avro;
use apache_avro::Schema;
use apache_avro::error::Details;
use apache_avro::reader::datum::GenericDatumReader;
use apache_avro::types::Value;

use crate::{ActionEvent, Error, object_in, time_in, uuid_in};

/// The envelope's schema: Java's `ActionEvent.avsc`, byte for byte. The transform is configured
/// with the same file (`action.event.schema`).
pub const ACTION_EVENT_SCHEMA: &str = include_str!("../schemas/ActionEvent.avsc");

const MARKER: [u8; 2] = [0xC3, 0x01];
const HEADER: usize = 10;

/// A schema, ready to read with: its fingerprint worked out once.
struct Prepared {
    schema: Schema,
    fingerprint: [u8; 8],
}

impl Prepared {
    fn new(schema: Schema) -> Self {
        let fingerprint = fingerprint(&schema);
        Self {
            schema,
            fingerprint,
        }
    }
}

static ENVELOPE: LazyLock<Prepared> = LazyLock::new(|| {
    Prepared::new(Schema::parse_str(ACTION_EVENT_SCHEMA).expect("Java's ActionEvent.avsc parses"))
});

/// The envelope's schema, parsed.
pub fn action_event_schema() -> &'static Schema {
    &ENVELOPE.schema
}

/// The schema's fingerprint as the single-object header carries it: CRC-64-AVRO of its Parsing
/// Canonical Form, little-endian.
fn fingerprint(schema: &Schema) -> [u8; 8] {
    crc_64_avro(canonical_form(schema).as_bytes()).to_le_bytes()
}

/// The Avro specification's 64-bit Rabin fingerprint, as Java's
/// `SchemaNormalization.fingerprint64`.
fn crc_64_avro(data: &[u8]) -> u64 {
    const EMPTY: u64 = 0xc15d_213a_a4d7_a795;
    const TABLE: [u64; 256] = {
        let mut table = [0u64; 256];
        let mut i = 0;
        while i < 256 {
            let mut fp = i as u64;
            let mut bit = 0;
            while bit < 8 {
                fp = (fp >> 1) ^ (EMPTY & (fp & 1).wrapping_neg());
                bit += 1;
            }
            table[i] = fp;
            i += 1;
        }
        table
    };
    let mut fp = EMPTY;
    for byte in data {
        fp = (fp >> 8) ^ TABLE[((fp ^ u64::from(*byte)) & 0xff) as usize];
    }
    fp
}

/// The schema's Parsing Canonical Form, written as Java's `SchemaNormalization.toParsingForm`
/// writes it: a logical type is its underlying type (`"long"` for a `timestamp-micros`, `"bytes"`
/// for a `decimal`, with no precision or scale), names are full names, and a named type's
/// second appearance is its name.
///
/// apache-avro's own `canonical_form` keeps `{"type":"long"}` and a decimal's precision and
/// scale, so its fingerprints are not Java's: every message Java writes would be refused.
fn canonical_form(schema: &Schema) -> String {
    let mut out = String::new();
    let mut seen = std::collections::HashSet::new();
    write_canonical(schema, &mut seen, &mut out);
    out
}

fn write_canonical(
    schema: &Schema,
    seen: &mut std::collections::HashSet<String>,
    out: &mut String,
) {
    use apache_avro::schema::{InnerDecimalSchema, UuidSchema};
    let primitive = |out: &mut String, name: &str| {
        out.push('"');
        out.push_str(name);
        out.push('"');
    };
    match schema {
        Schema::Null => primitive(out, "null"),
        Schema::Boolean => primitive(out, "boolean"),
        Schema::Int | Schema::Date | Schema::TimeMillis => primitive(out, "int"),
        Schema::Long
        | Schema::TimeMicros
        | Schema::TimestampMillis
        | Schema::TimestampMicros
        | Schema::TimestampNanos
        | Schema::LocalTimestampMillis
        | Schema::LocalTimestampMicros
        | Schema::LocalTimestampNanos => primitive(out, "long"),
        Schema::Float => primitive(out, "float"),
        Schema::Double => primitive(out, "double"),
        Schema::Bytes | Schema::BigDecimal => primitive(out, "bytes"),
        Schema::String => primitive(out, "string"),
        Schema::Decimal(decimal) => match &decimal.inner {
            InnerDecimalSchema::Bytes => primitive(out, "bytes"),
            InnerDecimalSchema::Fixed(fixed) => write_named_fixed(fixed, seen, out),
        },
        Schema::Uuid(UuidSchema::String) => primitive(out, "string"),
        Schema::Uuid(UuidSchema::Bytes) => primitive(out, "bytes"),
        Schema::Uuid(UuidSchema::Fixed(fixed)) | Schema::Duration(fixed) | Schema::Fixed(fixed) => {
            write_named_fixed(fixed, seen, out);
        }
        Schema::Union(union) => {
            out.push('[');
            for (i, variant) in union.variants().iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(variant, seen, out);
            }
            out.push(']');
        }
        Schema::Array(array) => {
            out.push_str("{\"type\":\"array\",\"items\":");
            write_canonical(&array.items, seen, out);
            out.push('}');
        }
        Schema::Map(map) => {
            out.push_str("{\"type\":\"map\",\"values\":");
            write_canonical(&map.types, seen, out);
            out.push('}');
        }
        Schema::Enum(schema) => {
            let name = schema.name.fullname(None);
            if !seen.insert(name.clone()) {
                return primitive(out, &name);
            }
            out.push_str(&format!(
                "{{\"name\":\"{name}\",\"type\":\"enum\",\"symbols\":["
            ));
            for (i, symbol) in schema.symbols.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                primitive(out, symbol);
            }
            out.push_str("]}");
        }
        Schema::Record(record) => {
            let name = record.name.fullname(None);
            if !seen.insert(name.clone()) {
                return primitive(out, &name);
            }
            out.push_str(&format!(
                "{{\"name\":\"{name}\",\"type\":\"record\",\"fields\":["
            ));
            for (i, field) in record.fields.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&format!("{{\"name\":\"{}\",\"type\":", field.name));
                write_canonical(&field.schema, seen, out);
                out.push('}');
            }
            out.push_str("]}");
        }
        Schema::Ref { name } => primitive(out, &name.fullname(None)),
    }
}

fn write_named_fixed(
    fixed: &apache_avro::schema::FixedSchema,
    seen: &mut std::collections::HashSet<String>,
    out: &mut String,
) {
    let name = fixed.name.fullname(None);
    if seen.insert(name.clone()) {
        out.push_str(&format!(
            "{{\"name\":\"{name}\",\"type\":\"fixed\",\"size\":{}}}",
            fixed.size
        ));
    } else {
        out.push('"');
        out.push_str(&name);
        out.push('"');
    }
}

/// Java prints a fingerprint as the signed number its 8 bytes make, little-endian.
fn java_number(fingerprint: [u8; 8]) -> i64 {
    i64::from_le_bytes(fingerprint)
}

fn full_name(schema: &Schema) -> String {
    match schema {
        Schema::Record(record) => record.name.fullname(None),
        Schema::Enum(schema) => schema.name.fullname(None),
        Schema::Fixed(schema) => schema.name.fullname(None),
        _ => "the schema given".to_owned(),
    }
}

/// Reads one single-object message: `what` is "the message" or "the payload".
fn read(
    what: &str,
    data: &[u8],
    reader: &Prepared,
    writer_schemas: &[Schema],
) -> Result<Value, Error> {
    if data.len() < HEADER {
        return Err(Error::new(format!(
            "{what} is not in Avro's single-object encoding: it is {} bytes, shorter than the \
             10-byte header",
            data.len()
        )));
    }
    if data[..2] != MARKER {
        return Err(Error::new(format!(
            "{what} is not in Avro's single-object encoding: it does not start with C3 01"
        )));
    }
    let mut written_with = [0u8; 8];
    written_with.copy_from_slice(&data[2..HEADER]);
    let mut body = &data[HEADER..];
    let name = full_name(&reader.schema);
    let read = if written_with == reader.fingerprint {
        GenericDatumReader::builder(&reader.schema)
            .build()
            .and_then(|datum| datum.read_value(&mut body))
    } else {
        let Some(writer) = writer_schemas
            .iter()
            .find(|schema| fingerprint(schema) == written_with)
        else {
            let given = if writer_schemas.is_empty() {
                String::new()
            } else {
                format!(
                    ", and no writer schema given has it ({} given)",
                    writer_schemas.len()
                )
            };
            return Err(Error::new(format!(
                "{what} was written with another schema: fingerprint {}, where this reader's {name} \
                 is {}{given}",
                java_number(written_with),
                java_number(reader.fingerprint)
            )));
        };
        GenericDatumReader::builder(writer)
            .reader_schema(&reader.schema)
            .build()
            .and_then(|datum| datum.read_value(&mut body))
    };
    // Bytes left over after the record are not looked at, as Java's decoder leaves them.
    read.map_err(|error| {
        Error::new(format!(
            "{what} cannot be read as {name}: {}",
            why(error.details())
        ))
    })
}

/// Why Avro could not read a record, in words that never carry a value: many of the library's
/// own messages print the value they stopped at, which may be anything an action was given.
fn why(details: &Details) -> String {
    match details {
        Details::ReadBoolean(_)
        | Details::ReadBytes(_)
        | Details::ReadString(_)
        | Details::ReadDouble(_)
        | Details::ReadFloat(_)
        | Details::ReadDuration(_)
        | Details::ReadFixed(..)
        | Details::ReadVariableIntegerBytes(_)
        | Details::ReadIntoBuf(_) => "it ends before the record does".to_owned(),
        Details::GetUnionVariant { .. } => {
            "it picks a union branch the schema does not have".to_owned()
        }
        Details::ConvertI64ToUsize(..) => "it gives a negative length".to_owned(),
        Details::MemoryAllocation { .. } => "it gives a length too large to read".to_owned(),
        Details::ConvertToUtf8(_) | Details::ConvertToUtf8Error(_) => {
            "it holds text that is not UTF-8".to_owned()
        }
        Details::DecimalIsZeroLength => "it holds a decimal with no bytes".to_owned(),
        Details::BoolValue(_) => "it holds a boolean that is neither 0 nor 1".to_owned(),
        Details::IntegerOverflow => "it holds a number too long for its type".to_owned(),
        Details::GetEnumSymbol(_) => "it holds an enum index the schema does not have".to_owned(),
        // The writer's schema lacks a field this one has no default for: a field's name.
        Details::GetField(field) => {
            format!("the writer's schema has no field {field}, and this schema gives it no default")
        }
        _ => "its bytes do not match the schema".to_owned(),
    }
}

impl ActionEvent<Vec<u8>> {
    /// Reads a message Java's `OutboxToAvroTransform` wrote: Java's
    /// `ActionEvent.fromByteBuffer`. The payload stays the event's own encoded message; read it
    /// with [`read_avro_payload`] and that event type's schema.
    ///
    /// # Errors
    ///
    /// When the bytes are not single-object Avro, were written with another schema, are cut
    /// short or corrupt, or hold a value the typed fields cannot hold.
    pub fn from_avro(data: &[u8]) -> Result<Self, Error> {
        Self::from_avro_with_writer_schemas(data, &[])
    }

    /// [`from_avro`](Self::from_avro), also reading envelopes written with the schemas given,
    /// such as a newer Ekbatan's: Avro's schema resolution takes each to Java's schema.
    ///
    /// # Errors
    ///
    /// As [`from_avro`](Self::from_avro).
    pub fn from_avro_with_writer_schemas(
        data: &[u8],
        writer_schemas: &[Schema],
    ) -> Result<Self, Error> {
        let record = read("the message", data, &ENVELOPE, writer_schemas)?;
        envelope(record)
    }
}

/// Reads an event's payload with its event type's schema: the record, as Avro reads it.
///
/// [`apache_avro::from_value`] turns it into a type of the app's own.
///
/// # Errors
///
/// When the bytes are not single-object Avro, were written with another schema (another event
/// type's, or another version of this one: see [`read_avro_payload_with_writer_schemas`]), or
/// are cut short or corrupt.
pub fn read_avro_payload(data: &[u8], schema: &Schema) -> Result<Value, Error> {
    read_avro_payload_with_writer_schemas(data, schema, &[])
}

/// [`read_avro_payload`], also reading payloads written with the versions of the schema given,
/// as Java's `MyEvent.getDecoder().addSchema(...)`: older ones, or a newer one deployed before
/// this consumer. Avro's schema resolution takes each to `schema`: a field `schema` lacks is
/// dropped, one the writer lacks takes `schema`'s default, and a version lacking a field
/// `schema` has no default for is refused.
///
/// # Errors
///
/// As [`read_avro_payload`].
pub fn read_avro_payload_with_writer_schemas(
    data: &[u8],
    schema: &Schema,
    writer_schemas: &[Schema],
) -> Result<Value, Error> {
    read(
        "the payload",
        data,
        &Prepared::new(schema.clone()),
        writer_schemas,
    )
}

/// The envelope's record as an [`ActionEvent`]. After schema resolution it has Java's fields,
/// in Java's types; a field missing here means the schema in hand is not Java's.
fn envelope(record: Value) -> Result<ActionEvent<Vec<u8>>, Error> {
    let Value::Record(fields) = record else {
        return Err(Error::new("the message is not an ActionEvent record"));
    };
    let mut id = None;
    let mut namespace = None;
    let mut action_id = None;
    let mut action_name = None;
    let mut action_params = None;
    let mut started_date = None;
    let mut completion_date = None;
    let mut model_id = None;
    let mut model_type = None;
    let mut event_type = None;
    let mut payload = None;
    let mut event_date = None;
    let mut delivered = None;
    for (name, value) in fields {
        match name.as_str() {
            "id" => id = Some(uuid_in("id", &text("id", value)?)?),
            "namespace" => namespace = Some(text("namespace", value)?),
            "action_id" => action_id = Some(uuid_in("action_id", &text("action_id", value)?)?),
            "action_name" => action_name = Some(text("action_name", value)?),
            "action_params" => {
                action_params = Some(object_in("action_params", &text("action_params", value)?)?);
            }
            "started_date" => started_date = Some(time("started_date", value)?),
            "completion_date" => completion_date = Some(time("completion_date", value)?),
            "model_id" => model_id = optional_text("model_id", value)?,
            "model_type" => model_type = optional_text("model_type", value)?,
            "event_type" => event_type = optional_text("event_type", value)?,
            "payload" => payload = optional_bytes("payload", value)?,
            "event_date" => event_date = Some(time("event_date", value)?),
            "delivered" => delivered = Some(boolean("delivered", value)?),
            _ => {}
        }
    }
    let required = |name: &str| Error::new(format!("the message has no {name}"));
    Ok(ActionEvent {
        id: id.ok_or_else(|| required("id"))?,
        namespace: namespace.ok_or_else(|| required("namespace"))?,
        action_id: action_id.ok_or_else(|| required("action_id"))?,
        action_name: action_name.ok_or_else(|| required("action_name"))?,
        action_params: action_params.ok_or_else(|| required("action_params"))?,
        started_date: started_date.ok_or_else(|| required("started_date"))?,
        completion_date: completion_date.ok_or_else(|| required("completion_date"))?,
        model_id,
        model_type,
        event_type,
        payload,
        event_date: event_date.ok_or_else(|| required("event_date"))?,
        delivered: delivered.ok_or_else(|| required("delivered"))?,
    })
}

fn wrong_type(field: &str) -> Error {
    Error::new(format!(
        "the message's {field} is not of the type Java's ActionEvent.avsc gives it"
    ))
}

fn text(field: &str, value: Value) -> Result<String, Error> {
    match value {
        Value::String(text) => Ok(text),
        _ => Err(wrong_type(field)),
    }
}

fn optional_text(field: &str, value: Value) -> Result<Option<String>, Error> {
    match unwrap_union(value) {
        Value::Null => Ok(None),
        Value::String(text) => Ok(Some(text)),
        _ => Err(wrong_type(field)),
    }
}

fn optional_bytes(field: &str, value: Value) -> Result<Option<Vec<u8>>, Error> {
    match unwrap_union(value) {
        Value::Null => Ok(None),
        Value::Bytes(bytes) => Ok(Some(bytes)),
        _ => Err(wrong_type(field)),
    }
}

fn time(field: &str, value: Value) -> Result<chrono::DateTime<chrono::Utc>, Error> {
    match value {
        Value::TimestampMicros(micros) | Value::Long(micros) => time_in(field, micros),
        _ => Err(wrong_type(field)),
    }
}

fn boolean(field: &str, value: Value) -> Result<bool, Error> {
    match value {
        Value::Boolean(flag) => Ok(flag),
        _ => Err(wrong_type(field)),
    }
}

fn unwrap_union(value: Value) -> Value {
    match value {
        Value::Union(_, inner) => *inner,
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Java's answers (Avro 1.12.2's `SchemaNormalization`, recorded by
    /// `scripts/events-twins/streaming/canonical-form.sh`) for the envelope, every schema the
    /// fixtures were written with, and schemas with each rule of the form: nested names and
    /// namespaces, a name's second appearance, every logical type, enums, fixed, arrays, maps,
    /// unions, and attributes to strip.
    #[test]
    fn canonical_forms_and_fingerprints_are_java_s() {
        let dir = env!("CARGO_MANIFEST_DIR");
        let java =
            std::fs::read_to_string(format!("{dir}/tests/fixtures/avro-canonical-form/java.out"))
                .unwrap();
        let mut checked = 0;
        for line in java.lines() {
            let [path, form, number] = line.split('\t').collect::<Vec<_>>()[..] else {
                panic!("not a java.out line: {line}")
            };
            let text = std::fs::read_to_string(format!("{dir}/{path}")).unwrap();
            let schema = Schema::parse_str(&text).unwrap();
            assert_eq!(canonical_form(&schema), form, "{path}");
            assert_eq!(
                java_number(fingerprint(&schema)).to_string(),
                number,
                "{path}"
            );
            checked += 1;
        }
        assert_eq!(checked, 15);
    }

    #[test]
    fn crc_64_avro_is_the_specification_s() {
        // The specification's fingerprint of nothing is the empty value itself.
        assert_eq!(crc_64_avro(b""), 0xc15d_213a_a4d7_a795);
    }
}
