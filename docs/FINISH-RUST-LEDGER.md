# Finishing the open items: the Rust part

The user approved group 1 of `docs/OPEN-ITEMS.md` on 2026-12-26 ("do as you said"). This ledger
covers the Rust items of that group: 2, 4, 8, 9, 11, 14 and 21. Items 3, 7 and 15 are the user's to
decide afterwards and are not touched here; where a page describes them, it says what happens
today. Each row is settled by a run.

| # | Item | Status | Proof | Commit |
|---|---|---|---|---|
| 11 | serde off the withdrawn 1.0.229 | done | see below | EKB-0260 |
| 2 | NaN and Infinity as Java writes them | done | see below | EKB-0261..0263 |
| 4 | a payload read into the app's own type, exactly | done | see below | EKB-0264 |
| 8 | "Types across ports" page | done | see below | EKB-0265 |
| 9 | delete the one upgrading note | done | see below | EKB-0266 |
| 14 | Pulsar: expected to work, not tested | nothing to change in Rust | see below | EKB-0267 |
| 21 | worry 5 marked fixed | done | see below | EKB-0267 |
| 10 (Rust) | number fields read text as Jackson does (coordinator's follow-up) | done | see below | EKB-0268, EKB-0269 |

Item 11 was done first: it changes the lockfile, so every later run builds on it once.

## 11. Withdrawn versions in Cargo.lock

- Every registry package in `Cargo.lock` (421) checked against the crates.io index: two were
  withdrawn, `serde` 1.0.229 (with `serde_core` and `serde_derive`, published together) and
  `pin-project-lite` 0.2.17 (0.2.15 to 0.2.18 are all withdrawn).
- Moved to `serde` 1.0.230 (the root `Cargo.toml` pinned 1.0.229 as its minimum) and
  `pin-project-lite` 0.2.19, the newest of each that is not withdrawn. Nothing else changed.
- Checked: the same index check finds none withdrawn; `cargo clippy --workspace --all-targets
  -- -D warnings` passes; the library's, the macros' and the event reader's own tests pass, and the
  Java-shape tests (`java_json`, `java_shapes`, `java_durations`).

## 2. NaN and the infinities

- **What Java does** (floats twin, Java Ekbatan af8bc16 in a throwaway clone, Ekbatan's own path:
  the app's mapper `valueToTree`, the JSON column's mapper writes; read back by `readTree` then
  `treeToValue`): writes `"NaN"`, `"Infinity"`, `"-Infinity"` for `double`, `Double`, `float` and
  `Float`, any NaN as `"NaN"`; reads those, `"+Infinity"`, `"INF"`, `"-INF"` and `"+INF"`, and
  refuses `"nan"`, `"Inf"`, `" NaN"` and the like. Python (`_java_double`) writes the same three.
- **Built:** `ekbatan::json::float`, put on `f64`, `f32` and their `Option`s by `#[model_event]` and
  `#[action_params]`. It writes Java's three texts and reads Jackson's seven; other text is refused
  without quoting it, as before.
- **Found on the way, fixed:** Rust's double and float writer differed from Java's
  `Double.toString` / `Float.toString` in two rare cases: a tie between two shortest decimals (Java
  takes the even one: the float `-172042.125` is `-172042.12`), and a one-digit shortest form (Java
  writes the nearest two digits: `Double.MIN_VALUE` is `4.9E-324`, not `5.0E-324`).
- **Proof** (`scripts/floats-twins/run.sh [--record] [--many]`, `ekbatan/tests/java_floats.rs`):
  - Rust writes Java's text for all 46 cases (11 values in each of 4 kinds, and two nulls), and for
    3,998 more values by their bits, through Ekbatan's Jackson path; and Python's text for its 12;
  - of 44 inputs read into 4 kinds (176 reads), Rust matches Java on all but the 26 listed as known
    differences (text read as a number, empty text as null, `-0.0` as `0.0`: decision 2 and 3);
  - Java reads all 46 texts Rust wrote as the same values (`-0.0` as `0.0`, as it reads its own);
    Python reads all 46 as the same values;
  - the deep run: 1,996,727 random doubles and floats, Rust's text equal to JDK 25's.
- **Through the outbox** (`wallet-example/tests/float_events.rs`): on PostgreSQL, MySQL, MariaDB and
  SQLite the row holds Java's text (byte for byte; jsonb in its own layout), each handler's copy is
  the row, and an async and a blocking handler are given `NaN inf -inf Some(NaN) None 0.1`; the
  params' `-Infinity` reads back.
- **Through Java's transforms** (`scripts/events-twins/streaming/run.sh`, a `MeasuredProbeEvent`
  with NaN and one with finite numbers, on PostgreSQL, MySQL and MariaDB): Protobuf carries both, a
  Java consumer reads `ratio=NaN peak=Infinity low=-Infinity maybe=NaN`, and Rust's prost type
  reads the same; Avro carries the finite one and refuses the NaN one: "Field
  'wallet.streaming.avro.MeasuredProbeEvent.ratio' is declared DOUBLE so it needs a number, but
  the payload has a STRING ("NaN")." The row is the text Java writes, so a Java app's NaN event is
  refused the same way: Avro has no text for NaN.
- **Regression proof:** with the macro's `f64 | f32` line switched off, the macro tests fail (2),
  the rows hold `null`, the streaming twin's row check fails on all three databases, Java's Avro
  transform refuses with another message ("is null but the schema declares DOUBLE"), and its
  Protobuf transform writes `0.0` for every one of them without a word: a Java consumer reads
  `ratio=0.0 peak=0.0 low=0.0 maybe=null`.

## 4. The payload into the app's own type

- **Built:** `ekbatan_action_event::tree_to_value::<T>(&JsonObject)`, named after Jackson's
  `treeToValue`, which Java's consumers call (Java's readers have no method of their own). It reads
  the object from its text, so no number passes through a fixed-size integer on the way. Its error
  names the field (`items[1].amount`) and the kind of value, never the value.
- **Proof** (`ekbatan-action-event/tests/tree_to_value.rs`, 5 tests):
  - `serde_json::from_value` refuses `12345678901234567890123456790` for a `Decimal` ("invalid
    type: integer ... as u128, expected a Decimal"); `tree_to_value` reads it into a `Decimal`, a
    `u128`, an `i128` (negative), an `Option<Decimal>`, and 50 decimals into a `Number`;
  - the same from a JSON row (objects, and Debezium's text columns), from Java's Avro message and
    from Java's Protobuf message (`fixtures/streaming/exact-numbers`, their `action_params` given
    the number);
  - 8 refusals, each naming the field and never holding the value (a password-like text, an
    11-digit number); one is a type's own message (rust_decimal on `1e40`), replaced by the kind.
- **Docs:** the streaming page and its website twin have a "Your own type" section, its code run
  by `docs_examples.rs` on Debezium's PostgreSQL and MySQL messages; the consuming-events guide
  names it.

## 8. Types across ports

- **Built:** `docs/reference/events/types-across-ports.md` and its website twin
  (`website/src/pages/reference/events/types-across-ports.mdx`), for new users: a short list (what
  changes, what to do), then numbers, times, durations, text and lists. It states what happens
  today for long decimals in Rust and very long numbers in Java (items 3 and 7), the offset in Java
  (item 5, one line: the Jackson setting), zone names (item 26: store the name in a text field), NaN
  and the infinities as text (refused by the Avro transform), durations as `PT...` text, and "carry
  the number as text" for every digit.
- Linked from the reference index, the streaming page (numbers section and see also), the local
  event handler page, the model events page and the consuming-events guide, each with its twin.
  The model events page also gained the float facts of item 2 (`"NaN"` text, the `float` module,
  what a float reads).
- **Checked:** `check-twins.py` 42 pages in both; the website builds (53 pages); `npm run check`:
  every class resolves, 46 internal targets, 0 broken. Each fact on the page comes from a recorded
  run: the types check and long-decimal run (`docs/OPEN-ITEMS.md`), the floats and streaming twins
  (item 2), `tree_to_value`'s tests (item 4), the durations twin (EKB-0253..0258).

## 9. The upgrading note

- Deleted "Upgrading from a version without the limit" from the handler time limit section of
  `docs/reference/events/local-event-handler.md` and its website twin: Rust was never published,
  so nobody is upgrading. What it said for everyone (a handler's own `timeout()`, `handler_timeout`,
  the switch) is already in the section above it.
- **Checked:** no "upgrading" note is left in Rust's learn or reference pages, docs or website
  (searched); the section reads the same in both twins (diffed); the website builds and its link
  check passes.

## 14. Pulsar

- Rust's docs, website, crates and examples never name Pulsar: a search of the whole repository
  (build output left out) finds it only in `docs/WORRIES.md`, `docs/OPEN-ITEMS.md` and the ledgers.
  The streaming page names Kafka only. So nothing to reword here; worry 6 in `docs/WORRIES.md` now
  says so, and that the wording lives in Java's and Python's pages (the other helpers' items).

## 21. Worry 5

- `docs/WORRIES.md`, worry 5: its heading says fixed 2026-12-26, and a first paragraph says what
  was built (a time limit per handler call, `PT1M` unless set, a switch, a handler's own
  `timeout()`), that runs prove it in each port and the twin lines agree, the commits per port, and
  points at `docs/HANDLER-TIMEOUT-LEDGER.md`; the worry as raised stays below it, as worry 1 does.

## Follow-up: number fields read text as Jackson does

Asked by the coordinator on 2026-12-27: the user's rule for item 10 is "match Java"; ekbatan-py
did it in EKB-0646 (f1721112), checked against 270 answers from Jackson 3.1.8.

- **Built:** `ekbatan::json::number` (it replaces item 2's `float` module), put by
  `#[model_event]` and `#[action_params]` on `i8` to `i128`, `u8` to `u128`, `f32`, `f64`,
  `Decimal` and their `Option`s. It writes as before (NaN and the infinities as Java's text) and
  reads what Jackson reads into the Java twin: text holding a number, a whole-number field
  cutting a fraction toward zero, each Java type's own range rule at the edges, NaN texts for
  doubles, empty text and `"null"` as no value.
- **Inputs:** ekbatan-py's 54 values and its recorded answers (copied as
  `ekbatan/tests/fixtures/python.jackson-numbers.txt`), plus 103 values for Rust's types (range
  edges, fractions at the edges, other digits, `"null"`, double rounding), read by Jackson into
  all 14 of Java's number types in the throwaway clone (`scripts/numbers-twins/run.sh`): 2,198
  answers. The fresh run gives the same 270 answers ekbatan-py recorded.
- **Proof** (`ekbatan/tests/java_numbers.rs`): 4,082 reads (26 Rust types, 157 values) all give
  Jackson's answer, 103 of them different on purpose (byte wraps 12, `-0.0` 4, no value in a
  bare field 35, 28 digits 52); ekbatan-py's recording: 324 reads, all Jackson's. The floats
  twin's known differences shrank from 11 to 1 (the number `-0.0`). With the macro's line
  switched off, 1,040 of the 4,082 and 84 of the 324 differ.
- **Also checked:** the library's unit tests (316), the Java-shape tests, and the wallet example's
  event tests on all four databases (exact numbers, exact event JSON, events twins, float events,
  hand-written event, local event handler, durations, streaming twins).
