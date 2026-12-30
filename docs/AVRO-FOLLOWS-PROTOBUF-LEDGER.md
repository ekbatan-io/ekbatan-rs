# Avro follows Protobuf: ledger (Java's transforms, read by all three ports)

Asked by the user on 2026-12-27, after "what if we change the avro style to follow the protobuf
model?": Java's Avro Kafka Connect transform (`OutboxToAvroTransform`, payload conversion in
`JsonToAvro`) takes the payload's JSON the way the Protobuf transform (`JsonFormat.parser()
.ignoringUnknownFields()`) does, for the cases below. Each row is settled only by a run.

Why: a Java event keeps `BigDecimal amount`. When its decimal places have a limit, the `.avsc`
says `decimal` with precision and scale. When they have no limit, the `.avsc` says `string`, and
the field receives the number's text, as a Protobuf `string` field already does. Java 1.3.2's Avro
transform refuses a number in a `string` field.

## Decisions

1. **A JSON number in an Avro `string` field becomes the number's text, every digit**, the same
   text the Protobuf transform puts into a proto `string` field for the same payload (Protobuf's
   Gson-based parser keeps the number's own text).
2. **A union with a number branch and a `string` branch still picks the number branch** for a
   JSON number. `["null","string"]` with a number gets the text.
3. **Item 28:** a `double` or `float` field takes exactly the special texts Protobuf takes for
   them (run: which ones), nothing more.
4. **Item 29:** a `null` in a number field: run Protobuf with `optional double` and with
   `google.protobuf.DoubleValue`. If one keeps it missing, document it; no code change. If neither
   does, report back; no change to the transform.
5. **Survey only:** every other place where the two transforms treat the same payload
   differently is listed below and in the report. No behaviour change for those.

## How each row is proven

- **Twin check:** `scripts/java-checks/avro-follows-protobuf/run.sh` sends the same payloads
  through both of Java's transforms (the working tree, uncommitted work included) and diffs what
  each one's message holds. Its case list is `scripts/java-checks/avro-follows-protobuf/cases.tsv`.
- **Java tests:** `JsonToAvroTest`, `OutboxToAvroTransformTest`, and the real Debezium test in
  `ekbatan-integration-tests/event-pipeline/debezium-kafka-avro-smt`.
- **Readers:** a message Java's Avro transform wrote with decimals in `string` fields and NaN and
  Infinity doubles, read by ekbatan-py's and this repo's Avro readers.

## Item 1 and 2: a number in a `string` field

All rows: twin run (`run.sh`), before = the Java repo's last commit, c8047ed (which, like 1.3.2,
refuses a number in a `string` field), after = the working tree with the change. "refused" before always said `is declared STRING so it needs a
string, but the payload has a NUMBER`.

| # | case | Protobuf gives | Avro before | Avro after |
|---|---|---|---|---|
| 1.1 | `120.50` (trailing zero) | `"120.50"` | refused | `"120.50"` |
| 1.2 | 60 digits | the 60 digits | refused | the same |
| 1.3 | 300 digits | the 300 digits | refused | the same |
| 1.4 | `1E-7` | `"1E-7"` | refused | `"1E-7"` |
| 1.5 | `1e5` | `"1e5"` | refused | `"1e5"` |
| 1.6 | `0.0000001` (PostgreSQL's jsonb text for `1E-7`) | `"0.0000001"` | refused | `"0.0000001"` |
| 1.7 | `1.0E10` (Java's text for a big double) | `"1.0E10"` | refused | `"1.0E10"` |
| 1.8 | `-0.01` | `"-0.01"` | refused | `"-0.01"` |
| 1.9 | `-0` | `"-0"` | refused | `"-0"` |
| 1.10 | whole number past 64 bits | `"1180591620717411303424"` | refused | the same |
| 1.11 | `Long.MAX_VALUE` | `"9223372036854775807"` | refused | the same |
| 1.12 | `0` | `"0"` | refused | `"0"` |
| 1.13 | `1E+2` | `"1E+2"` | refused | `"1E+2"` |
| 1.14 | `-1.0E-10` | `"-1.0E-10"` | refused | `"-1.0E-10"` |
| 1.15 | text `"77.10"` | `"77.10"` | `"77.10"` | `"77.10"` |
| 2.1 | `["null","string"]` (Protobuf `optional string`) with `42.10` | `"42.10"` | refused | `"42.10"` |
| 2.2 | `["null","long","string"]` with `42` | no twin | `42` (long) | `42` (long) |
| 2.3 | `["null","string","long"]` with `42` | no twin | `42` (long) | `42` (long), no warning |
| 2.4 | `["null","string","double"]` with `1.5` | no twin | `1.5` (double) | `1.5` (double), no warning |
| 2.5 | `["null","double","string"]` with text `"NaN"` | no twin | `"NaN"` (text) | `"NaN"` (text), no warning |
| 2.6 | `["null","string","long"]` with text `"ORDER-123"` | no twin | text | text |
| 2.7 | `["null","string",decimal(10,2)]` with `12.5` | no twin | the decimal | the decimal |
| 2.8 | `["null","double","string"]` with text `"Infinity"` | no twin | text | text |
| 2.9 | `["null","long","double"]` with text `"NaN"` | no twin | refused | NaN (double) |

**The exponent edges match, no plain-form fallback was needed.** Jackson's tree keeps a number's
value but not its text (`1e5` came back as `1E+5`, `0.0000001` as `1E-7`, as the "before" refusals
quote them), so `BigDecimal.toString()` would have differed from Protobuf on 1.5, 1.6, 1.7 and 1.9.
The Avro transform now reads the payload tree with a small reader of its own (`WrittenNumbers`)
whose number nodes keep the text they were written with; everything else is read as Jackson reads a
tree. Case 1.6 matters most: on PostgreSQL every exponent arrives written out (`0.0000001`).

Also proven: the existing Avro fixture (`exact-numbers/avro/awkward.bin`, decimals in `decimal`
fields) comes out byte for byte the same from the changed transform.

## Item 28: NaN and Infinity

| # | case | Protobuf | Avro before | Avro after |
|---|---|---|---|---|
| 28.1-28.3 | `double` with `"NaN"`, `"Infinity"`, `"-Infinity"` | NaN, Infinity, -Infinity | refused | the same as Protobuf |
| 28.4-28.6 | `float` with the same three | NaN, Infinity, -Infinity | refused | the same as Protobuf |
| 28.7-28.14 | `"nan"`, `"+Infinity"`, `"Inf"`, `"-NaN"`, `"infinity"`, `" NaN"` (double), `"nan"`, `"+Infinity"` (float) | refused | refused | refused |
| 28.15-28.16 | `["null","double"]` / `optional double` with `"NaN"`, `"-Infinity"` | NaN, -Infinity | refused | the same as Protobuf |
| 28.17 | `double` with `0.1` | 0.1 | 0.1 | 0.1 |

Protobuf takes exactly the three texts Jackson writes (its source compares with `equals`), so Avro
takes exactly those three. Any other text in a `double` or `float` is still refused, with a message
naming the three.

## Item 29: `null` in a number field

| # | case | Protobuf | Avro |
|---|---|---|---|
| 29.1 | plain `double` with `null` | `0.0` | refused (no null branch) |
| 29.2 | `optional double` with `null` | missing (not set) | `["null","double"]`: null |
| 29.3 | `google.protobuf.DoubleValue` with `null` | missing (not set) | null |
| 29.4 | `optional double`, field left out | missing | null (the default) |
| 29.5 | `DoubleValue`, field left out | missing | null |
| 29.6 | plain `double`, field left out | `0.0` | refused (no default) |
| 29.7-29.8 | `optional double` / `DoubleValue` with `2.5` | 2.5 | 2.5 |
| 29.9 | `optional double` with `0` | 0.0, set | 0.0 |

**Outcome:** both `optional double` and `DoubleValue` keep a null missing, so no code change; the
Protobuf docs say to declare a number that can be null as `optional` (or a wrapper type). The plain
`double` writing `0.0` is proto3's own rule: a field without `optional` has no "missing".

## Item 4: survey, other differences (no change)

The twin run's 88 cases: 55 must match and do, 8 are Avro-only union cases and behave as expected,
and 25 are known differences, listed here. None was changed.

| # | payload, field | Avro transform | Protobuf transform |
|---|---|---|---|
| S.1-S.3 | a number as text (`"42"`, `"1.5"`, `"7"`) in a long, double, int | refused | takes it as the number |
| S.4 | `"true"` in a boolean | refused | `true` |
| S.5 | `true` in a string | refused | `"true"` |
| S.6-S.7 | `1.5` in an int, `2.5` in a long | was **cut to `1` and `2`, silently**; refused since item 32 | refused |
| S.11 | `1e400` in a double | was Infinity; refused since item 32 | refused (out of range) |
| S.12 | `3.5e38` in a float | was Infinity; refused since item 32 | refused (out of range) |
| S.14 | `null` in a string | refused (no null branch) | `""` |
| S.15 | `null` in a long | refused | `0` |
| S.16 | a string field left out | refused (no default) | `""` |
| S.17 | an enum given by its number (`1`) | refused | the value numbered 1 |
| S.18 | an enum name the schema lacks | refused | was **the first value, silently** (unknown names were skipped); refused since 2026-12-30 (EVENT-FIELDS-LEDGER.md item 6), so the two now match |
| S.21 | URL-safe base64 (`-_8=`) in bytes | refused | decoded |
| S.22 | base64 without its padding | refused | decoded |
| S.23 | `theValue` for a field named `the_value` | refused (missing field) | taken (Protobuf's JSON name) |
| S.24 | both `the_value` and `theValue` | takes `the_value`, drops the other with a warning | refused ("already been set") |
| S.26 | `["x"]` (a list of one text) in a string | refused | `"x"` |
| S.28 | a number of 1,001 characters in a string | refused (Jackson's 1,000-character limit) | its text |
| S.29 | `NaN` without quotes (not JSON) | refused | NaN |
| S.30 | single quotes (not JSON) | refused | taken |
| S.33 | a time as a number in a timestamp | taken as the schema's unit | refused (needs RFC 3339 text) |

The same in both (checked): `1.0` in an int, `1e2` in a long, past the largest long (refused), `-0.0`
in a double (both `0.0`), an enum name, standard base64, the same key twice (the last wins), an
object in a string (refused), a UTC time and a time with an offset, empty text in a double
(refused), `1` in a boolean (refused), a whole number past 64 bits in a double, a key the schema
lacks (dropped), text after the JSON (ignored). Since 2026-12-30 also an enum name the schema
lacks (S.18), one in the wrong case (S.39), `true` (S.40) and `1.5` (S.41) where an enum goes:
all refused by both. The run then counts 92 cases: 63 must match, 20 known differences, 9 Avro
only; 0 not as expected.

S.6-S.7 and S.11-S.12 changed a value without an error; item 32 (below) made both transforms refuse
them. Of the rest, none loses data on Avro's side; they either refuse or are shapes Ekbatan's writers
never produce (S.29, S.30) or that only a hand-written payload has.

## Results

- **Java (uncommitted):** `JsonToAvro` (a number in a `string` field is its text; NaN and Infinity
  text in `double`/`float`; a union prefers the branch that takes the value as it is),
  `WrittenNumbers` (new), `OutboxToAvroTransform.PAYLOAD_READER` uses it. Tests: Avro transform
  module 84 of 84, Protobuf transform module 26 of 26.
- **Twin check:** `scripts/java-checks/avro-follows-protobuf/run.sh`, 88 cases. Before (a clean
  clone of the Java repo at c8047ed, `JAVA_REPO=<clone>`): 24 not as expected, exactly the cases
  this work changes (1.1-1.14, 2.1, 2.9, 28.1-28.6, 28.15, 28.16), the other 64 as listed. After
  (the working tree): 88 of 88 as expected.
- **Readers:** ekbatan-py EKB-0659 and this repo's EKB-0278 read Java's `avro-text` message
  (decimals in `string` fields, 300 decimal places, NaN, Infinity, -Infinity) as written.
- **Real Debezium run (PostgreSQL, Kafka, Debezium Connect, Docker):** the awkward event gained
  `unlimitedDecimal` (300 decimal places) and `notANumber` (NaN). The Avro test's schema declares
  them `string` and `double`; the Protobuf test's `.proto` declares them `string` and `double` too.
  Avro 4 of 4, Protobuf 4 of 4, JSON 7 of 7 (the JSON test compares every value of the event,
  the two new ones included). Both binary formats deliver the same 300-decimal text and NaN.

## Item 32: a number that doesn't fit (done, user's request for improvements, 2026-12-27)

- **Rule:** a number that doesn't fit an Avro field is refused, naming the field, never cut: a
  fraction in an `int`, `long`, timestamp or date, a value past an `int`'s or `long`'s range, and a
  number past a `float`'s or `double`'s range. Whole values written with a fraction or an exponent
  (`1.0`, `1e2`, `1.0E10`) pass. Only the texts `"Infinity"` and `"-Infinity"` mean Infinity.
- **Java (uncommitted):** `JsonToAvro.whole(...)` (BigDecimal `intValueExact` / `longValueExact`)
  for int, long, timestamps given as numbers and dates; a range check in `floating(...)` and the
  `float` case. New `JsonToAvroTest.WholeNumbers`, 17 cases.
- **Runs:** Avro transform module 101 of 101. Twin check 89 of 89: S.6, S.7, S.11, S.12 now `same`
  (both refuse), new Avro-only case 32.1 (`1.5` in `["null","int","double"]` is the double `1.5`;
  before, the int branch could take it as `1`).
