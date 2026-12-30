# Types across ports

What a value looks like after it travels between Java, Python and Rust services: what arrives as written, what changes, and what to do about it.

An event written by an Ekbatan service in one language can be read by a service in another:
Java, Python or Rust, through Kafka as JSON, Avro or Protobuf. Almost every value arrives as it
was written. This page lists the few that don't, and what to do about each.

Each fact here comes from a run: the same values written by each port's own event writer into
PostgreSQL and MySQL, turned into Kafka messages by Java's transforms, and read by each port's own
reader, in every direction.

## The short list

| the value | what happens on the way | what to do |
| --- | --- | --- |
| a decimal longer than 28 digits | a Rust `Decimal` can't hold it: Ekbatan's reader refuses it, rust_decimal's own serde rounds it | in Rust, read it into a `BigDecimal` |
| a number longer than 1,000 characters | Java refuses it when it reads it | carry it as text |
| NaN, Infinity, -Infinity | travel as text; Java 1.3.2's Avro transform refuses them, its next release takes them | with 1.3.2, use JSON or Protobuf for such events |
| a time with an offset (`+03:30`) | Java's readers give it in UTC | keep times in UTC, or turn one Jackson setting off |
| a time zone name (`Asia/Tehran`) | never travels | store the name in a text field of its own |
| a time's nanoseconds | Python and an Avro `timestamp-micros` field keep microseconds | keep times to the microsecond |
| a year after 9999 | Python refuses it | keep dates within years 1 to 9999 |
| text holding `\u0000` | PostgreSQL refuses it: the action fails | leave that character out |
| an empty list, in Protobuf | reads the same as a missing one | treat the two the same |
| a struct nested in an event | keeps serde's own field names: Java and Python skip `unit_price` and read their `unitPrice` as null | `#[serde(rename_all = "camelCase")]` on the struct |
| an enum variant `Red` | Java's and Python's readers and Java's transforms refuse it where the enum has `RED` | `#[serde(rename_all = "SCREAMING_SNAKE_CASE")]` on the enum |
| an enum name the schema lacks | refused, naming the field; Java 1.3.2's Protobuf transform turns it into the enum's first value | add new names to the schema before the app sends them |

## Numbers

**Decimals.** Java's `BigDecimal` and Python's `Decimal` keep every digit. Rust's `Decimal` holds
about 28 digits. Ekbatan's reader, which `#[model_event]` puts on a `Decimal` field
(`ekbatan::json::number`), refuses a longer number rather than round it; rust_decimal's own serde,
in a consumer's type without that module, rounds the decimals past the 28th without a word
(`0.123456789012345678901234567890` reads as `0.1234567890123456789012345679`). For every digit,
Rust has bigdecimal's `BigDecimal`: `#[model_event]` writes and reads it as a JSON number, and a
consumer's type marks it `#[serde(with = "ekbatan::json::big_number")]`.

**Very long numbers.** Java writes a number of any length, but its own JSON reader and its Avro
transform refuse one longer than 1,000 characters: "Number value length (1200) exceeds the maximum
allowed (1000 ...)". That is Jackson's guard against slow parsing. Python reads it.

**When every digit matters, carry the number as text.** A text field (`String`, `str`) arrives
unchanged in every port and every format, at any length. In Rust, serde_json's `Number` also keeps
a number whole, and so do `BigInt` and `BigDecimal`.

**Whole numbers.** Java's `BigInteger` has no limit, and Python's `int` reads up to 4,300
digits; Rust's integer types go to 128 bits (`i128`, `u128`), about 38 digits, and refuse a longer
number. Past that, Rust has num-bigint's `BigInt`, which `#[model_event]` writes and reads as a
JSON number, and a consumer's type marks `#[serde(with = "ekbatan::json::big_number")]`. A Rust
Kafka consumer reads a payload into its own type with
[`tree_to_value`](/reference/events/streaming/#your-own-type), so a number past 64 bits reaches a
`Decimal`, a `u128` or a `BigInt` as it was written.

**Doubles** (`double`, `float`, `f64`) keep about 17 digits, in every port.

- **NaN, Infinity and -Infinity** are written as the text `"NaN"`, `"Infinity"` and `"-Infinity"`
  by all three ports, and read back by all three. Protobuf carries them in a `double`, and so does
  Avro from Java's next release; Ekbatan for Java 1.3.2's Avro transform refuses an event holding
  one.
- **`-0.0`** comes back as `0.0` from PostgreSQL, and in Java from every database.

**Numbers written as text** (`"5"`, `" 1.5 "`) read as numbers in every port, as Java's Jackson
reads them; a whole-number field cuts a fraction toward zero (`5.99` is 5); empty text is no
value. Two Rust differences: an `i8` refuses 128 to 255, which Java's `byte` reads as -128 to
-1; and an `f64` keeps the sign of the number `-0.0`.

**Through Avro**, a decimal comes back at its schema's scale: `120.50` in a field of scale 18 is
`120.500000000000000000`, the same number. One that doesn't fit the scale is refused, naming the
field. Ekbatan for Java 1.3.2's Avro transform reads a number as a double first, so past about 17
digits it is already rounded. A decimal with no limit on its decimal places goes in a `string`
field, which receives the number's text, every digit, as in Protobuf. That arrives with Java's next
release: 1.3.2's Avro transform refuses a number in a `string` field.

**Through Protobuf**, give a decimal a `string` field: a `double` field keeps about 17 digits. A
number that can be null needs `optional` (or a wrapper type such as `DoubleValue`): a plain number
field turns null into `0`.

## Times

**An instant** (`Instant`, `DateTime<Utc>`, a Python `datetime` in UTC) is text ending in `Z`, and
every port reads it as the same moment. It is the simplest choice for a time that travels.

**Fractions of a second.** Java and Rust keep nanoseconds. Python keeps microseconds and drops the
rest without a warning, and an Avro `timestamp-micros` field keeps microseconds, even from Java
to Java; a `timestamp-nanos` field keeps nanoseconds.

**Years.** Python's `datetime` holds years 1 to 9999: year 10000 is refused.

**An offset** (`2026-03-14T14:00:00+03:30`). Python and Rust keep `+03:30`. Java's readers give
the same moment in UTC (`10:30:00Z`), because Jackson's
`DateTimeFeature.ADJUST_DATES_TO_CONTEXT_TIME_ZONE` is on by default; turn it off in the reader's
mapper to keep the offset.

**A time zone name** (`2026-03-14T15:09:26+03:30[Asia/Tehran]`) never travels. Java and Python
write the offset only, and Rust has no zone names. When the zone matters, say for a meeting at
9:00 Tehran time next year, keep the time and store the zone's name in a text field of its own:
`"zone": "Asia/Tehran"`.

## Durations

All three ports write a duration as Java's `Duration` text: `"PT1.5S"`, `"PT-1H-0.5S"`. Each port
reads the others'. Limits:

- **Python** keeps microseconds (`PT0.000000001S` reads as zero) and at most 999,999,999 days.
- **Rust:** a `std::time::Duration` can't be negative, so give a field that can be chrono's
  `TimeDelta`; a `TimeDelta` holds about 292 million years either way, less than Java's.

## Text

Any text travels unchanged: other scripts, emoji, quotes, backslashes, newlines, control
characters, at any length. One exception: PostgreSQL's `jsonb` refuses the zero character
(`\u0000`), so an event holding it fails its whole action, in every port. MySQL, MariaDB and
SQLite keep it.

## Lists

Protobuf can't tell an empty list from a missing one: both read as an empty list. In JSON, `[]`
and a missing key stay different.

## See also

- [Model events](/reference/model-event/) - how an event's payload is written, field by field
- [Streaming readers](/reference/events/streaming/) - reading events from Kafka, and what each
  format does with a value
- [Local event handler](/reference/events/local-event-handler/) - handling events in your own
  service
- [`events`](/reference/tables/events/#what-each-database-keeps) - what each database keeps
