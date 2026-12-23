# Exact numbers in events: ledger

The user's request (2026-12-23): fix Java so no step on an event's path reads its numbers as doubles,
then check Python for the same problem, then Rust, on every database. Their rule: a simple, general
fix that isn't fragile, not one special case per type.

## The rule

An event's JSON is written once as text. Nothing between the writer and the app's own event class
reads its numbers in a way that can change them. JSON carries only text, numbers, true/false and
null, and text passes every step unchanged, so numbers are the only thing to watch.

## The awkward event (the same values in every port)

| Field | Value | Why |
|---|---|---|
| trailing zero | `120.50` | a double gives `120.5` |
| 18 decimals | `0.123456789012345678` | a double keeps about 17 digits |
| 50 decimals | `3.14159265358979323846264338327950288419716939937510` | far past a double |
| 60 digits | `123456789012345678901234567890.123456789012345678901234567890` | far past a double, both sides of the point |
| tiny | `0.0000001` (Java writes `1E-7`) | exponent form |
| negative | `-0.01` | sign |
| huge whole number | `1180591620717411303424` (2^70) | past a 64-bit integer |
| largest long | `9223372036854775807` | edge of a 64-bit integer |
| a double | `0.1` | an app's own `double` still round-trips |
| text | Persian `سلام`, emoji `🙂`, quotes, backslash, newline, `\u0001` | text must pass unchanged |

Known limits, written down rather than changed:
- PostgreSQL's `jsonb` stores `1E+3` as `1000` (same value; Java's `equals` differs, `compareTo` doesn't), and sorts keys and adds spaces.
- PostgreSQL's `jsonb` refuses `\u0000` inside text (loud error, the action fails).
- Jackson refuses to read a number longer than 1,000 characters (loud error).
- A Protobuf `double` field, or a Rust `Decimal` (28 digits), loses digits because the app chose that type.

## Java (working tree, uncommitted; the user's to commit)

| # | Place | Today | Status |
|---|---|---|---|
| J1 | event columns on PostgreSQL and MariaDB (`JSONBObjectNodeConverter`, `JSONObjectNodeConverter`): `new ObjectMapper()` | doubles: handler gets `120.5`, digits past 17 lost | DONE 2026-12-23: new `ExactJsonMapper` (`USE_BIG_DECIMAL_FOR_FLOATS`) behind all five JSON converters (Object/Array, JSON/JSONB, Text); converter tests 10/10 x4 + Text 9/9; reverting it fails them and the awkward persister/handler tests on all 3 DBs. Limit: `-0.0` in a double field reads back `0.0` (run) |
| J2 | Avro transform (`OutboxToAvroTransform.java:85`, plain Jackson 2 mapper, `readTree` at :226) | doubles before `JsonToAvro`'s scale check: `0.123456789012345678` becomes `0.123456789012345680`, silently | DONE: `PAYLOAD_READER` reads decimals exactly (and keeps trailing zeros); `decimal(18,18)` exact, `decimal(17,17)` refused "without rounding"; OutboxToAvroTransformTest 26/26; reverting fails 3 tests with `0.123456789012345680` |
| J3 | Protobuf transform (`JsonFormat`, Gson keeps a number's text) | exact into `string` fields (run 2026-12-23) | DONE, no code change: unit test + PG pipeline test show every digit in `string` fields; a `double` field keeps ~17 digits |
| J4 | consumer JSON reader (`action-event/json` `ActionEvent`, `ObjectNode payload`): parsed by the consumer's mapper | doubles unless the consumer's mapper reads decimals exactly | DONE: `ExactObjectNodeDeserializer` on the builder's `payload`/`actionParams` (exact with a plain `new ObjectMapper()`, 7/7; reverting fails). Hand-mapping Debezium's string payload still needs the consumer's own `USE_BIG_DECIMAL_FOR_FLOATS`: documented, worked example (`RetryingEventConsumer`) fixed, reverting it fails the PG JSON pipeline test |
| J5 | the awkward event through every step on PostgreSQL, MySQL, MariaDB: stored row, notification copy, handler, raw JSON topic, Avro, Protobuf, consumer reader | | DONE: stored row + notification copy + handler on PG/MySQL/MariaDB (persister 13/15/13, handler 11/13/11); Debezium: MySQL + MariaDB Protobuf (exact strings, `1E-7` kept), PG JSON consumer, PG Avro (every decimal), PG Protobuf (`0.0000001`); text exact everywhere. Stored text: MySQL byte for byte, MariaDB spaces, PG sorted keys/spaces/exponent written out |
| J6 | docs and website: exact numbers, the known limits | | DONE: events + event-notifications table pages, streaming page (new "Numbers arrive exactly"), local event handler page, all with website twins; AGENTS.md converter note. Limits listed: PG `\u0000` refused, Jackson 1,000-char numbers, double ~17 digits, `-0.0`, PG exponent text |

## Python (committed by me, not pushed)

| # | Place | Status |
|---|---|---|
| P1 | audit every step: serialiser, the four databases, handler, JSON/Avro/Protobuf readers | DONE 2026-12-23, by runs: nothing loses a number. Writer gives Java's text (`120.50`, `1E-7`, 2^70 whole); stored row exact on MySQL/MariaDB/SQLite byte for byte, PG jsonb every digit (keys sorted, spaces, `1E-7` as `0.0000001`); copy = row text; handler's typed event and `action_params` exact (sync/async, both handler kinds, psycopg_async too); `from_message` exact; Avro (decimal with the schema's scale) and Protobuf (string fields) exact on messages Java's FIXED transforms wrote from Python's text (probe in a throwaway clone of the Java working tree). App `json_column()` exact except on MySQL, whose JSON type gives doubles (2^70 too). Gap: the consumer docs used plain `json.loads` (floats) |
| P2 | fix what the audit finds | DONE: no library change needed; the consumer examples now parse with `json.loads(value, parse_float=Decimal)`, and the streaming, events-table and model pages (+ website twins) say numbers arrive exactly, with the limits (ekbatan-py EKB-0636). `-0.0` in a float field: Python keeps it, Java's working tree now gives `0.0` (logged, not in DIVERGENCE: Java unreleased) |
| P3 | the awkward event through every step on all four databases | DONE (ekbatan-py EKB-0635): `test_exact_numbers.py` 48 runs pass (PG jsonb text, `\u0000` refused on PG and kept elsewhere, MySQL JSON-type app column as its limit); `test_streaming_exact_numbers.py` 3 pass on Java-written Avro/Protobuf. A float reader (`_json.loads` without `parse_float`) fails 40 of 48 runs and all 3 unit tests |

## Rust (committed by me, not pushed)

| # | Place | Status |
|---|---|---|
| R1 | audit every step: serialiser, the four databases, handler, JSON/Avro/Protobuf readers | DONE 2026-12-23, by runs. Writer (`ekbatan::json`): Java's and Python's text byte for byte (`120.50`, `1E-7`, 2^70 whole, `0.1`). Rows: MySQL, MariaDB, SQLite byte for byte; PostgreSQL every digit in jsonb's layout (`1E-7` as `0.0000001`), `\u0000` refused. Notification copies byte for byte; async and blocking handlers given every value; `action_params` handed over as text. All exact already, because `ekbatan`'s build has serde_json's `arbitrary_precision` (through rust_decimal's `serde-arbitrary-precision`). **Lossy:** `ekbatan-action-event` built on its own has no `arbitrary_precision`: JSON rows (both Debezium forms) and the Avro/Protobuf envelopes' `action_params` gave `120.5`, `0.12345678901234568`, `3.141592653589793`, `1.2345678901234568e+29`, `1.1805916207174113e+21`. Avro payload decimals and Protobuf `string` fields exact. App JSON columns (`serde_json::Value`) go through the same serde_json, feature on: not run through a database here. A `Decimal` field rounds past 28 digits (the app's type, a limit) |
| R2 | fix what the audit finds | DONE (EKB-0228): `ekbatan-action-event` turns on `arbitrary_precision` itself; `ekbatan` says it explicitly instead of only through rust_decimal. A consumer reading into rust_decimal needs its `serde-with-arbitrary-precision`, or gets `invalid type: map` (an error, not a lost digit): DECISIONS, Streaming readers item 14 |
| R3 | the awkward event through every step on all four databases | DONE (EKB-0228): `wallet-example/tests/exact_numbers.rs` 5/5 (PG, MySQL, MariaDB, SQLite + the 28-digit `Decimal` limit); `ekbatan-action-event/tests/exact_numbers.rs` 6/6 on Python's Java-written fixtures (JSON row both forms, Avro, Protobuf). Regression: the crate without the feature fails 5 of 6; with the feature off everywhere the database test fails on SQLite and PostgreSQL (`120.5` written). Docs: tables/events (What each database keeps), events/streaming (Numbers arrive exactly, serde_json's features), model-event, consuming-events, with twins (EKB-0229) |
