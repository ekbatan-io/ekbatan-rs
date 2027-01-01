# Streaming readers

Reading the events a service streamed to Kafka: Debezium's JSON rows, and the Avro and Protobuf messages that Java Ekbatan's Kafka Connect transforms write. The `ekbatan-action-event` crate reads JSON always, and Avro and Protobuf as features.

```
eventlog.events ──► Debezium, in Kafka Connect ──► Kafka ──► your consumer
                     │                                        │
                     ├─ JSON (Debezium's own converter)       ├─ ActionEvent::from_message
                     ├─ OutboxToAvroTransform     (Java)      ├─ ActionEvent::from_avro
                     └─ OutboxToProtobufTransform (Java)      └─ ActionEvent::from_protobuf
```

The transforms are Java Ekbatan's Kafka Connect plugins, `ekbatan-debezium-smt-avro` and
`ekbatan-debezium-smt-protobuf`. Kafka Connect is a Java program and runs them, not your
service. They encode the rows this port writes as they encode Java's, on PostgreSQL, MySQL and
MariaDB.

This crate has no Kafka client. Take a message's value from the client you use (rdkafka,
rskafka, ...) and give its bytes to a reader.

The connector reads the service's `events` table: `eventlog.events`, or `<name>.events` when the
service names another schema with `sharding.eventlog_schema` (see
[Another schema name](/reference/tables/#another-schema-name)). List that name in the
connector's `schema.include.list` (PostgreSQL) or `database.include.list` (MySQL, MariaDB); the
topic is named after it too.

## Add the crate

It is not on crates.io yet; take it by path or git:

```toml
[dependencies]
ekbatan-action-event = { path = "../ekbatan-action-event", features = ["avro", "protobuf"] }
```

| feature | adds |
| --- | --- |
| none | `ActionEvent::from_row` and `ActionEvent::from_message`, for JSON |
| `avro` | `ActionEvent::from_avro` and the `avro` module, with apache-avro as `avro::apache_avro` |
| `protobuf` | `ActionEvent::from_protobuf` |

It brings no database driver and no async runtime.

## ActionEvent

Every reader gives an `ActionEvent<P>`: one outbox row, typed.

| field | type | holds |
| --- | --- | --- |
| `id` | `Uuid` | the event row's id: a good key for dropping repeats |
| `namespace` | `String` | the service that wrote it |
| `action_id`, `action_name` | `Uuid`, `String` | the action that wrote it |
| `action_params` | `JsonObject` | the action's parameters |
| `started_date`, `completion_date`, `event_date` | `DateTime<Utc>` | when the action ran, and when the event was made |
| `model_id`, `model_type`, `event_type` | `Option<String>` | the model and the event's type |
| `payload` | `Option<P>` | the event: a JSON object from the JSON readers, the event's own message as bytes from Avro and Protobuf |
| `delivered` | `bool` | `false` when written |

An action that emitted no event still writes one row, with no event type and no payload.
`is_sentinel()` is true for that row; skip it.

## Raw JSON

With Debezium's JSON converter, each message is a change event, and the row is under `after`:

```rust
use ekbatan_action_event::{ActionEvent, JsonObject, MessageOptions};

fn read(value: &[u8]) -> Result<Option<ActionEvent<JsonObject>>, Box<dyn std::error::Error>> {
    let message: serde_json::Value = serde_json::from_slice(value)?;
    // Inserts and snapshot reads; an update is the local event handler marking a row delivered.
    if !matches!(message["op"].as_str(), Some("c" | "r")) {
        return Ok(None);
    }
    let options = MessageOptions::new()
        .json_columns_are_strings() // Debezium sends JSON columns as text
        .timestamps_are_epoch_micros(); // and TIMESTAMP / DATETIME(6) columns as microseconds
    let event = ActionEvent::from_message(&message["after"], options)?;
    if event.is_sentinel() {
        return Ok(None); // an action that emitted no event
    }
    Ok(Some(event))
}
```

`from_message` takes the row, not the whole message. When the converter includes schemas, the
row is under `payload.after`; when the connector unwraps the change event
(`ExtractNewRecordState`), the row is the whole message. Your pipeline decides which, so taking
the row out is your code's job.

The two options undo Debezium's conversions: JSON columns (`jsonb` on PostgreSQL, text with a JSON
check on MySQL, `JSON` on MariaDB) arrive as text, and time columns as microseconds since 1970.
Without them,
`from_message` reads the row as `from_row` does: JSON columns as objects, and times as ISO-8601
text with a zone. Keep Debezium's default `time.precision.mode`: its `connect` mode sends
milliseconds instead, which a number alone cannot tell apart. `delivered` arrives as a boolean
from PostgreSQL, and as a number from MySQL and MariaDB, whose `BOOLEAN` is `TINYINT(1)`;
both read.

## Your own type

`tree_to_value` turns the payload into a type of your own, as Jackson's `treeToValue` does in
Java:

```rust
use ekbatan_action_event::{ActionEvent, Error, JsonObject, tree_to_value};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WalletCreated {
    owner_id: uuid::Uuid,
    currency: String,
    initial_balance: rust_decimal::Decimal,
}

fn wallet_created(event: &ActionEvent<JsonObject>) -> Result<Option<WalletCreated>, Error> {
    match (event.event_type.as_deref(), &event.payload) {
        (Some("WalletCreatedEvent"), Some(payload)) => Ok(Some(tree_to_value(payload)?)),
        _ => Ok(None),
    }
}
```

It reads the object from its text, so every number reaches your type as it was written. Use it
rather than `serde_json::from_value`, which refuses a whole number past 64 bits
(`12345678901234567890123456790`) for a `Decimal`.

It reads `action_params` the same way, which is a JSON object from all three readers, Avro and
Protobuf too.

A value your type can't take fails, naming the field and the kind of value it holds, never the
value itself: `items[1].amount: holds text, where it takes a Decimal type representing a
fixed-point number`.

## Avro

Java's `OutboxToAvroTransform` writes each event as one Avro message: the envelope, Java's
`ActionEvent.avsc` (this crate carries the same file), with the event's own message inside as
bytes. Both use Avro's single-object encoding: the bytes `C3 01`, the schema's 8-byte
fingerprint, then the record. The reader checks the marker and the fingerprint before it reads
the record.

The transform picks a payload's schema by the record's full name, `<namespace>.avro.<EventType>`.
For the event `WalletCreatedEvent` of the service with namespace `wallet`, that is a record
named `WalletCreatedEvent` in the Avro namespace `wallet.avro`. Read the payload with the same
schema:

```rust
use ekbatan_action_event::avro::{apache_avro, read_avro_payload, record_to_json};
use ekbatan_action_event::{ActionEvent, tree_to_value};

#[derive(serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WalletCreated {
    owner_id: uuid::Uuid,
    currency: String,
    initial_balance: rust_decimal::Decimal,
    created_at: chrono::DateTime<chrono::Utc>,
}

fn read(
    value: &[u8],
    schema: &apache_avro::Schema, // wallet.avro.WalletCreatedEvent
) -> Result<Option<WalletCreated>, Box<dyn std::error::Error>> {
    let event = ActionEvent::from_avro(value)?;
    let Some(payload) = event.payload.as_deref() else {
        return Ok(None);
    };
    let record = read_avro_payload(payload, schema)?;
    Ok(Some(tree_to_value(&record_to_json(&record, schema)?)?))
}
```

`record_to_json` gives the record the shapes the JSON stream's payload has: a `decimal` as a
number at its schema's scale (`120.50`), a timestamp as Java's `Instant` text, a `date` as
`2026-12-30`, a `time-micros` as `10:15:30.123456`, bytes as base64 text, an enum as its symbol.
So one type of your own reads an event from either stream, with the same `tree_to_value`, and the
same marks on its fields: `#[serde(with = "ekbatan::json::bytes")]` on a `Vec<u8>`, `duration`
on a duration, `number` on an `f64` that may be NaN.

`apache_avro::from_value` reads the record too, in apache-avro's own shapes rather than Java's: a
decimal as its unscaled bytes, with no scale, a timestamp as a number of microseconds, a date as
a number of days; a `Decimal`, `DateTime<Utc>`, `NaiveDate` or plain `Vec<u8>` field refuses them.

A message written with another version of a schema is refused, and the error names its
fingerprint as Java's logs print it. Give the reader that version to read it:
`read_avro_payload_with_writer_schemas(payload, &schema, &[older])` reads it with Avro's schema
resolution, as Java's `addSchema` does. `ActionEvent::from_avro_with_writer_schemas` does the
same for the envelope.

What the transform makes of the payload's JSON, by the event field's Rust type:

| the event's field | its Avro type |
| --- | --- |
| `Decimal` | with a known number of decimal places: `bytes` with `decimal`, its precision and scale. The number is taken at the schema's scale, and one with more decimal places or more digits than the schema allows fails the record, never rounded. With no limit: `string`, which receives the number's text, every digit, as in Protobuf |
| `f64`, `f32` | `double`, `float`; NaN, Infinity and -Infinity included, which the app writes as text |
| `DateTime<Utc>` | `long` with `timestamp-micros` |
| `NaiveDateTime` | `string`: the transform fills no local date-time type, so it stays the text the app wrote |
| `Uuid` | `string` with `uuid` |
| `Vec<u8>` | `bytes`, from the base64 text the app wrote |
| `TimeDelta`, `std::time::Duration` | `string`: Java's text the app wrote, `PT1.5S` |
| `Option<T>` | `["null", T]` with `"default": null` |

A decimal in a `string` field and NaN or Infinity in a `double` arrive with Java's next release:
Ekbatan for Java 1.3.2's Avro transform refuses a number in a `string` field, and NaN or Infinity
in a `double`. A key the schema lacks is dropped, with a warning in Kafka Connect's log.

A duration is Java's text in a `string` field: a type of your own reads it marked as the macro
marks an event's field:

```rust
#[derive(serde::Deserialize)]
struct Waited {
    #[serde(with = "ekbatan::json::duration")]
    wait: chrono::TimeDelta,
}
```

## Protobuf

Java's `OutboxToProtobufTransform` writes the envelope as the message
`io.ekbatan.events.streaming.actionevent.protobuf.ActionEvent`, Java's `ActionEvent.proto` (this
crate carries the same file), with the event's own message inside as bytes. The crate reads the
envelope without `protoc`; decode the payload with your own prost type.

The transform finds the payload's message type by its full name, so the proto package must be
`<namespace>.proto` and the message named after the event type: `wallet.proto.WalletCreatedEvent`.
It fills the message from the payload's JSON with protobuf's own JSON parser, which matches the
app's camelCase keys to the fields' JSON names (`owner_id` takes `ownerId`) and drops keys the
message lacks. Give it a descriptor set built with `protoc --include_imports`, so the files your
`.proto` imports travel with it.

```rust
use ekbatan_action_event::ActionEvent;
use prost::Message;

fn read(value: &[u8]) -> Result<Option<WalletCreatedEvent>, Box<dyn std::error::Error>> {
    let event = ActionEvent::from_protobuf(value)?;
    let Some(payload) = event.payload.as_deref() else {
        return Ok(None);
    };
    Ok(Some(WalletCreatedEvent::decode(payload)?)) // your prost type
}
```

| the event's field | its Protobuf type |
| --- | --- |
| `Decimal` | `string`: the number's text is kept, where a `double` would round it |
| `DateTime<Utc>` | `google.protobuf.Timestamp` |
| `NaiveDateTime` | `string` |
| `Uuid` | `string` |
| `Vec<u8>` | `bytes` |
| `TimeDelta`, `std::time::Duration` | `string`: Java's text the app wrote, `PT1.5S` |
| `Option<T>` | `optional T`, or a wrapper type such as `google.protobuf.DoubleValue`: a `None` arrives as not set. A plain number field can't be "not set", so a `None` arrives as `0` |

prost gives a duration's field as its text. Read it as a duration with `ekbatan::json::duration`:

```rust
use serde::de::IntoDeserializer;
use serde::de::value::{Error, StrDeserializer};

let text: StrDeserializer<'_, Error> = event.wait.as_str().into_deserializer();
let wait: chrono::TimeDelta = ekbatan::json::duration::deserialize(text)?;
```

The envelope's times are read to the nanosecond, and years past 9999 are read, as Java reads
them.

## When a message is refused

Every reader returns `ekbatan_action_event::Error`. Its message names the field and what is wrong
with it, and never repeats a value: `action_params` holds whatever an action was given, a
password included.

The readers refuse what Java's readers refuse: bytes cut short, a missing marker, a fingerprint
they do not know, a schema without a field the envelope needs. They also refuse values the typed
fields cannot hold, which Java's generated Avro and Protobuf classes read as text: an id that is
not a UUID, and `action_params` that is not a JSON object. Ekbatan never writes those.

## Numbers arrive exactly

Every number in `payload` and `action_params` reaches you as the app wrote it, from all three
formats. That was checked with messages Java's transforms wrote for an event holding a trailing
zero (`120.50`), 18 and 50 decimals, 60 digits, an exponent (`1E-7`), a negative, a whole number
past 64 bits, the largest 64-bit one, a double, and text with Persian, an emoji, quotes, a
backslash, a newline and a control character. What each format does with them:

- **JSON:** each number keeps its text, in the reader's objects and in your own serde_json
  (see [below](#serde_jsons-features)). serde_json writes an exponent with a small `e`: `1E-7`
  reads back as `1e-7`, the same number.
- **Avro:** each decimal at its schema's scale, which must fit it: `1E-7` in a field of scale 7
  is `0.0000001`. A `string` field holds the number's own text, `1E-7`, as Protobuf's does (from
  Java's next release). Ekbatan for Java 1.3.2's Avro transform reads a payload's numbers as
  doubles, so past about 17 digits its message already holds them rounded.
- **Protobuf:** a `string` field keeps the number's text; a `double` field keeps about 17 digits.
- **Your own types:** [`tree_to_value`](#your-own-type) hands each number over as written. A
  `Decimal` keeps at most 28 digits: rust_decimal's own serde rounds the decimals past them
  without a word, and `#[serde(with = "ekbatan::json::number")]` on the field refuses such a
  number instead. An `f64` keeps about 17. serde_json's `Number` keeps any number whole, and so
  do num-bigint's `BigInt` and bigdecimal's `BigDecimal` marked
  `#[serde(with = "ekbatan::json::big_number")]`. [Types across ports](/reference/events/types-across-ports/)
  lists what changes between Java, Python and Rust.

## Per database

- **PostgreSQL:** `jsonb` keeps a number's digits (`10.50`) and reorders an object's keys.
- **MySQL:** the two columns are text with a JSON check, so the JSON reaches Kafka as the app
  wrote it. A database still made with MySQL's `JSON` type keeps a number as a double: `10.50`
  comes back as `10.5`, and Debezium sends a number of 10,000,000 or more, or below 0.001, in
  full (`12345678.91` as `12345678.9100000001490116119384765625`). Ekbatan for Java 1.3.2's Avro
  transform gives `12345678.91` back at the schema's scale; from Java's next release it refuses
  the record, as the number has more decimal places than the schema allows. A Protobuf `string`
  keeps the long text. The [`events`](/reference/tables/events/#mysql) page says how to change
  such a database.
- **MariaDB:** `JSON` is text, kept as the app wrote it.

## serde_json's features

The JSON readers hand back serde_json values, so two of serde_json's features matter:

- **`arbitrary_precision`** keeps a number's text, so `10.50` stays `10.50` and no digit is lost.
  This crate turns it on, and so does `ekbatan`; it is on in your own serde_json too, because
  Cargo turns a feature on for the whole build. Without it a number with a fraction, or past 64
  bits, is an `f64`. To read a number
  into rust_decimal's `Decimal`, turn on rust_decimal's `serde-with-arbitrary-precision`: without
  it, reading a `Decimal` fails with `invalid type: map` rather than losing digits.
- **`preserve_order`** keeps an object's keys in their order, as Java does. Without it, they are
  sorted. It matters only when you print the JSON.

## How it was proven

- **Java's messages.** The readers read whole the Avro and Protobuf messages Java's transforms
  wrote. On 62 more inputs (cut short, corrupt, foreign, or from other schema versions) they read
  and refuse what Java's readers do, apart from the seven typed-field refusals above.
- **This port's rows through Java's transforms.** Rows this port wrote on PostgreSQL, MySQL and
  MariaDB, encoded by Java's transforms and read back: bytes, a decimal, an instant, a local
  date-time and an optional field.
- **The awkward event.** The Avro and Protobuf messages Java's transforms wrote for it, an Avro
  one with each decimal in a `string` field and NaN and Infinity doubles, and its JSON row as
  Debezium sends it and as a plain row, read back with every digit
  (`ekbatan-action-event/tests/exact_numbers.rs`).
- **End to end.** On PostgreSQL and MySQL: this port's app, Debezium 3.7.0.Final with Java's
  transforms, Kafka, and all three formats read back.

## See also

- [Consuming events](/learn/consuming-events/#path-b---streaming-the-table-out) - choosing a
  delivery path
- [`events`](/reference/tables/events/) - the table's columns
- [Types across ports](/reference/events/types-across-ports/) - what changes when Java, Python
  and Rust read each other's events
- [Local event handler](/reference/events/local-event-handler/) - handling events inside your
  own service
