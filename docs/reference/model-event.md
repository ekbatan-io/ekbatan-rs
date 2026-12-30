# ModelEvent

An event is a record that something happened to a model: opened, deposited, closed. A model carries the events of its change, and each one becomes a row in eventlog.events when the action commits. #[model_event] turns a plain struct into one.

## Declaring an event

```rust
use ekbatan::model_event;

#[model_event(Wallet)]
pub struct WalletMoneyDepositedEvent {
    pub amount: Decimal,
    pub new_balance: Decimal,
}
```

`#[model_event(Wallet)]` names the model the event belongs to. It writes:

- `#[derive(Clone, Debug, Serialize, Deserialize)]`, with serde's
  `#[serde(rename_all = "camelCase")]`. Don't derive these yourself.
- `impl AnyModelEvent`: what every event can do, whatever its model: write its JSON.
- `impl ModelEvent<Wallet>`: what lets `with_event` on a `Wallet` take it.

The struct can't have generic parameters. Its field types must implement serde's `Serialize`
and `Deserialize`. Your app needs no serde dependency for the derive itself: the macro uses the
one inside `ekbatan`. Your own `#[serde(...)]` lines go below the macro's line, on the struct or
on its fields.

The event holds only its own fields. It has no model id: the event log takes the id and the type
name from the model the event is attached to. So no field may be written as `modelId` or
`modelName`: a field named `model_id` or `model_name`, or renamed to either, doesn't compile
(rename the field, or give it another key with `#[serde(rename = "...")]`). One that gets into
the JSON another way, through a `#[serde(flatten)]` field, fails the write with
`Error::Invalid`, and the action's changes on that shard roll back.

**An event with no fields needs braces**:

```rust
#[model_event(Wallet)]
pub struct WalletClosedEvent {}
```

A unit struct (`pub struct WalletClosedEvent;`) or a tuple struct
(`pub struct WalletClosedEvent(i64);`) doesn't compile: an event is written as a JSON object of
its named fields.

```rust
// ekbatan::AnyModelEvent
pub trait AnyModelEvent: EventTypeInfo + fmt::Debug + Send + Sync + 'static {
    fn to_json(&self) -> Result<String, Error>;
}

// ekbatan::EventTypeInfo: Ekbatan implements it for every event
pub trait EventTypeInfo {
    fn event_type(&self) -> &'static str;   // "WalletMoneyDepositedEvent"
    fn type_path(&self) -> &'static str;    // the full path, module included
    fn as_any(&self) -> &dyn std::any::Any;
}
```

An event is named by its struct, as a Java event is by its class: `event_type()` is the
struct's name, and its handlers subscribe by that name.
`ekbatan::event_type_name::<WalletMoneyDepositedEvent>()` gives the same name from the type
alone. Ekbatan implements `EventTypeInfo` for every event, and an impl of your own doesn't
compile, so no event can be written under another name. To change the name, rename the struct.

### Without the macro

An event can also be written by hand, as a Java event class is. Write what the macro would:

```rust
use ekbatan::{AnyModelEvent, ModelEvent};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WalletNoteAddedEvent {
    pub note_text: String,
}

impl AnyModelEvent for WalletNoteAddedEvent {
    fn to_json(&self) -> Result<String, ekbatan::Error> {
        ekbatan::json::to_string(self)
    }
}

impl ModelEvent<Wallet> for WalletNoteAddedEvent {}
```

It is named by its type all the same: there is no `event_type` for it to write. What the macro
checks or adds is then yours to get right:

- **Java's keys**: `rename_all = "camelCase"`, so `note_text` is written `noteText`.
- **Java's form for some types**: the macro adds `#[serde(with = "ekbatan::json::bytes")]` to a
  `Vec<u8>` field, `ekbatan::json::local_date_time`, `local_time` or `offset_date_time` to a
  `NaiveDateTime`, `NaiveTime` or `DateTime<FixedOffset>` field, and `ekbatan::json::duration`
  to a `TimeDelta` or `Duration` field, in an `Option` too. Without them, bytes are written as a
  list of numbers, durations as serde's own pairs of numbers, and times not as Java writes them.
- **An object of its fields**, with no key of its own named `modelId` or `modelName`. JSON that
  isn't an object, or that has one of those keys, fails the write with `Error::Invalid`, and the
  action's changes on that shard roll back.
- **`Deserialize`**, so a handler can read the event back.

## Writing a good event

Put in it what a reader needs to act on, and nothing else. Name it in the past tense: it
describes something that already happened.

A request id, a delivery address, a flag: these belong to one run of the action, not to what
happened to the wallet. Put them in the action's params. They are saved on the same row, and a
handler reads them from `envelope.action_params`.

## Attaching one

Attach an event inside the model's own method, as part of the change:

```rust
self.copy()
    .with_event(WalletMoneyDepositedEvent { amount, new_balance })
    .balance(new_balance)
    .build()
```

`with_event` takes `impl ModelEvent<Wallet>`. An event declared for another model doesn't
compile there. The model makes the event, the action stages the model, and the executor writes
both. See [Model: Events](/reference/model/#events).

## How an event becomes a row

```
wallet.deposit(...)          the new wallet carries the event
   |
plan.update(wallet)          the event goes with the wallet
   |
the executor commits         one row in eventlog.events per event, same transaction
```

Each row's columns come from four places:

| column | from |
|---|---|
| `namespace` | the executor's namespace |
| `action_id` | one new UUID per call, the same on every shard the call writes |
| `action_name` | the action's type name, without its path or generic arguments: `WalletDepositMoneyAction` |
| `action_params` | the action's params, as JSON |
| `started_date` | the executor's clock, when this attempt began |
| `completion_date` · `event_date` | the executor's clock, inside the shard's transaction |
| `model_id` | the id of the model the event is attached to, as text |
| `model_type` | that model's type name: `Wallet` |
| `event_type` | the event's type name: `WalletMoneyDepositedEvent` |
| `payload` | the event as JSON, below |
| `delivered` | `false` |
| `id` | a new UUID per row |

So a reader can tell which action and which model an event belongs to without opening the
payload, and can route on `event_type` without parsing it. Handlers subscribe by `event_type`
too.

**`event_type` is the struct's name, without its module path.** Renaming the struct changes it,
and readers subscribed to the old name stop getting it. Two event types with the same name in
different modules are refused when the second is written (`Error::Invalid`, "Event type simple
name collision"), because a reader routes on the name alone.

The full list of columns is on [`events`](/reference/tables/events/).

## The payload

```json
{"modelId":"0193...","modelName":"Wallet","amount":5.50,"newBalance":15.50}
```

- **`modelId` and `modelName` come first**, then the event's own fields in the order they are
  declared.
- **Keys are camelCase**: `new_balance` is written `newBalance`. A struct nested inside an event
  keeps its own field names, unless you give it `#[serde(rename_all = "camelCase")]` too. Without
  it, Java's and Python's readers don't refuse `unit_price`: they skip a key they don't know, so
  their `unitPrice` reads as null (checked by a run).
- **A `Decimal` is a JSON number**, with its digits kept: `10.50`, `0.00`, and `1E-7` once the
  exponent is below -6. Never `-0`.
- **An `f64` or `f32`** is written like `0.1`, `1.0`, `1.0E20`, `1.234E-5`. NaN and the
  infinities are the text `"NaN"`, `"Infinity"` and `"-Infinity"`.
- **An `Instant`** is ISO-8601 text ending in `Z`.
- **A `NaiveDateTime`** is ISO-8601 text with no zone, and a fraction with no trailing zeros:
  `2025-01-01T10:00:00.6`. **A `NaiveTime`** the same way: `10:15:30.12`. **A
  `DateTime<FixedOffset>`** ends in its offset, `Z` for zero: `2025-01-01T12:00:00.5+02:00`.
- **Bytes** (`Vec<u8>`) are base64 text: `"AQL/"`.
- **A duration**, chrono's `TimeDelta` (also named `chrono::Duration`) or `std::time::Duration`,
  is Java's `Duration` text: `"PT1.5S"`, `"PT-0.5S"`, `"PT26H3M4.000005S"`, `"PT0S"`. It has
  hours, minutes and seconds, never days, and each part carries the sign: -1 h -0.5 s is
  `"PT-1H-0.5S"`.
- **A `Uuid`** is its text. **An `Id` or `ShardedId`** is `{"id":"...","value":"..."}`, both
  the same UUID.
- **An enum** is written by serde's rules: a unit variant `Opened` is `"Opened"`. To write
  `"OPENED"`, put `#[serde(rename_all = "SCREAMING_SNAKE_CASE")]` on the enum. Java's and
  Python's readers and Java's Avro transform refuse `"Opened"` where their enum has `OPENED`, and
  so does the Protobuf transform from Java's next release; Ekbatan for Java 1.3.2's turns it into
  the enum's first value.

`#[model_event]` writes those date-times, bytes, durations and numbers this way itself, on
fields of those types and on their `Option`s (a missing key reads as `None`). Rows written before read back as
well: bytes as an array of numbers, times with `.600` or `+00:00`. A struct nested inside an event
keeps its own serde rules: give its fields `#[serde(with = "ekbatan::json::bytes")]`, or
`local_date_time`, `local_time`, `offset_date_time`, `duration`, `number`, `big_number`. Without
them serde writes its own shapes, which Java's readers don't take: NaN as null, so the value is
lost; a duration as `{"secs":1,"nanos":500000000}`; bytes as `[1,2,255]`.

A number field reads what Java reads into the matching Java type (`i64` as a `long`, `f64` as a
`double`, `Decimal` as a `BigDecimal`), so a Java or Python service's events read the same here:

- **Text holding a number** reads as the number: `"5"`, `" 5 "`, `"-007"`. A whole-number field
  takes a sign and digits only, so `"5.0"`, `"1e3"` and `"1_0"` are refused; an `f64` or a
  `Decimal` also takes `".5"`, `"5."` and `"1E3"`.
- **A whole-number field cuts a fraction** toward zero: `5.99` is 5, `-5.5` is -5. A number
  outside the field's range is refused.
- **NaN and the infinities**: an `f64` or `f32` takes `"NaN"`, `"Infinity"`, `"-Infinity"`,
  `"+Infinity"`, `"INF"`, `"-INF"` and `"+INF"`, exactly as written.
- **Empty text and `"null"`** are no value: `None` in an `Option`, refused otherwise.
- **`true`, `false`, an array or an object** are refused.

`i128` and the unsigned types have no Java twin: they read as Java reads a `BigInteger`, within
their own range. Two differences on purpose: Java's `byte` reads 128 to 255 as -128 to -1, where
an `i8` refuses them, and Java reads the number `-0.0` as `0.0`, where an `f64` keeps the sign.

A `Decimal` holds about 28 digits. A number it can't hold exactly is refused, never rounded:
rust_decimal's own `from_str` would turn `0.12345678901234567890123456789` into
`0.1234567890123456789012345679` without a word. Zeros at the end past the 28th decimal place
are dropped, which changes no number.

**A number of any size**, as Java's `BigInteger` and `BigDecimal` hold it, takes a type of your
choice: num-bigint's `BigInt` or `BigUint`, bigdecimal's `BigDecimal`. Add the crate you need;
Ekbatan depends on neither, so only an app that needs every digit pays for it. The macro gives
fields of those three types, and their `Option`s, `ekbatan::json::big_number`:

```rust
#[ekbatan::model_event(Wallet)]
pub struct TokensMinted {
    pub amount: bigdecimal::BigDecimal, // 120.50, or 297 decimals: written as a JSON number
    pub supply: num_bigint::BigUint,    // 2^256 - 1
}
```

- **Writing**: a JSON number holding every digit, as Java writes a `BigInteger` or a
  `BigDecimal`: `120.50`, and `1.23E-7` where Java uses an exponent. Without the module,
  num-bigint would write `[1,[...]]` and bigdecimal text.
- **Reading**: a JSON number or text holding one, read by the type's own `FromStr`. A `BigInt`
  refuses a fraction or an exponent (`1.5`, `1E+3`), where Java's `BigInteger` would cut `1.5` to
  1.

`big_number` takes any type that prints itself as a number and reads itself from one, so a type
with another name (a `U256` of your own) works too:
`#[serde(with = "ekbatan::json::big_number")]`, or `big_number::option` on its `Option`.

A duration reads what Java reads, and nothing else: the text in every form Java takes (`P1DT2H`
with days, `-PT1S`, `PT1H-30M`, lowercase `pt1.5s`), a JSON number of seconds (`1.5`), and empty
text as no value. A value the field can't hold is refused too:

- **`std::time::Duration` can't be negative.** Use `TimeDelta` for a field that can be: a Java
  app may well write `PT-1.5S`. A handler given one fails, and its log names the field:
  `lapse: a negative duration, which std::time::Duration can't hold ...`.
- **`TimeDelta` holds about 292 million years** either way. Java's `Duration` holds more, so a
  longer one Java wrote is refused.
- **`std::time::Duration` holds up to 2^64 seconds**, twice Java's limit. One past Java's can't
  be written: the action fails, as Java could not read it.
- **Python keeps microseconds**: there, `PT0.000000001S` reads as zero.

This is the JSON Ekbatan for Java writes for the same event, checked against values Java wrote:
a Java service reads these rows, and a Rust one reads Java's. Known gaps, both avoidable:

- **A `HashMap`** comes out in random order. Use `BTreeMap` (sorted) or an ordered map.
- **A `Decimal`** keeps at most 28 digits, and no negative scale (`1E+3`): it is written
  `1000`. Reading a number it can't hold, it refuses it. For more, use `BigDecimal` (see
  above).

Every database keeps the digits: PostgreSQL's `jsonb`, MySQL's and MariaDB's text with a JSON
check, and SQLite's `TEXT`. On MySQL that takes the text columns the
[`events`](/reference/tables/events/#mysql) page shows: MySQL's own `JSON` type keeps a number
with a fraction as a double, so `10.00` would read back as `10.0`. On MariaDB, rows Java wrote
have a space after each `:` and `,`; the JSON is the same. A handler is given every number as
written: see [what each database keeps](/reference/tables/events/#what-each-database-keeps).

## Reading it back

The derived `Deserialize` reads a payload back into the struct. Keys the struct doesn't declare,
such as `modelId`, are ignored. A missing key is an error, unless the field is an `Option`.

- **In this service**: a [local event handler](/reference/events/local-event-handler/) gets an
  `EventEnvelope<WalletMoneyDepositedEvent>`, with the typed event in `.event` and the row's
  other columns beside it.
- **By hand**: `EventEntityRepository::find_all(&mut db)` reads the rows as `EventEntity`
  values, payload as JSON text.

## See also

- [Model](/reference/model/) - what carries events
- [`events`](/reference/tables/events/) - the table, column by column
- [Types across ports](/reference/events/types-across-ports/) - what changes when Java, Python
  and Rust read each other's events
- [Learn: The outbox](/learn/outbox/)
