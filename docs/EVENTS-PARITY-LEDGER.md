# Events: writing and consuming them as Java does, with Python's lessons

The user's request of 2026-12-20: what state Rust is in for Avro/Protobuf/JSON, for writing events
and for consuming them, and which problems the Python port had against Java could live on in
Rust. This ledger covers writing events and consuming them (the plan's steps 1-3) and the streaming
readers (step 4, section R) and Python's other lessons (step 5, section P).

A row is done only when a run shows it. Java is Ekbatan 1.3.2 (af8bc16), run from a throwaway
clone. Python's lessons are from ekbatan-py's `docs/DRACULAS.md`, `docs/behaviour-parity/`,
`docs/parity-round-2/` and `DIVERGENCE.md`. Judgement calls go to DECISIONS-TO-REVIEW.md
("Events as Java's (EKB-0185-)").

## Steps

| step | what | status |
| --- | --- | --- |
| S0 | this ledger | done |
| S1 | the twin check: rows T1-T5 | done |
| S2 | writing events: rows W1-W12 | done |
| S3 | consuming events: rows C1-C16 | done |
| S4 | docs and website: row D1 | done |
| S5 | full `cargo test --no-fail-fast`, clippy, fmt; commits from EKB-0185, not pushed | after EKB-0197: 72 test targets, 1240 passed, 6 ignored, 4 failed, all in `local_event_handler`, which still expected the registry's old refusal words (changed in EKB-0189); fixed in EKB-0198, then 4 passed; `cargo clippy --workspace --all-targets -D warnings` and `-p ekbatan --no-default-features` clean; `cargo fmt --check` clean; EKB-0185..0199, not pushed | done |

## T. The twin check (`scripts/events-twins/`)

| row | what | proof that settles it | status |
| --- | --- | --- | --- |
| T1 | Java probes, adapted from ekbatan-py's `parity-probes/D-events`, `round2-N3` and `G-domain-model`, run from a throwaway clone on PostgreSQL, MySQL and MariaDB | `java.<db>.out`: 225 lines each, Java 1.3.2 (af8bc16) | done |
| T2 | the same scenarios in Rust, printing the same `PROBE key: value` lines | `wallet-example/tests/events_twins.rs` (`on_pg`, `on_mysql`, `on_mariadb`) | done |
| T3 | the comparison: every difference fixed or listed with its reason | in the test itself; `known-differences.txt` started with 52 lines, all but the lookup ones bugs | done |
| T4 | Java's outputs kept as fixtures; an ordinary `cargo test` compares Rust with them | `wallet-example/tests/fixtures/events-twins/`; `cargo test -p wallet-example --test events_twins`: 3 passed | done |
| T5 | `run.sh` runs it all again | a second run, same Java output | after EKB-0196, from a fresh clone (`WORK=<scratchpad>/events-twins-t5 scripts/events-twins/run.sh pg mysql mariadb`, exit 0): Java's 225 lines per database byte-identical to the fixtures; Rust the same as Java, or a listed difference, on all three | done |

## W. Writing events

| row | what (Java's behaviour) | Python's lesson | proof | status |
| --- | --- | --- | --- | --- |
| W1 | every column of an outbox row, per database | BP-B (twin) | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `w.persister.*`, `w.executor.*` (the JSON columns' formats are W4-W6) | done |
| W2 | an action that changes nothing writes one row: model, event type and payload NULL | BP-B 13 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `w.noop.rows`, `w.sentinel.*` | done |
| W3 | a cross-shard action: one `action_id` on every shard | BP-B | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `w.cross_shard.*` | done |
| W4 | bytes written as base64 (Jackson), and read back | DR 1, EKB-0290 | twin: `raw` is `"AQL/"` as Java's on pg/mysql (MariaDB: only Java's spacing, listed); `java_json::bytes_match_jackson` (1500 of Jackson's values, both ways), `java_shapes` (the macros put it on, old arrays still read); mutation: macro without it fails 2 tests | done (EKB-0192) |
| W5 | a `NaiveDateTime` written as Jackson's `ISO_LOCAL_DATE_TIME` (`.6`, not `.600`) | time kinds, EKB-0419- | twin: `localAt` `.6` as Java's; `java_json::local_date_times_match_jackson`, `local_times_match_jackson` (1500 each, both ways); `java_shapes` | done (EKB-0192) |
| W6 | a `DateTime<FixedOffset>` (Java's `OffsetDateTime`), offset zero included | BP-G | `java_json::offset_date_times_match_jackson` (1500, `Z` and offsets with seconds included, both ways); `java_shapes` (old `+00:00` still reads) | done (EKB-0192) |
| W7 | the event type is the simple type name and cannot be changed (final in Java) | DR 70 (fan-out silently missed events) | a run on SQLite before the fix: a hand-written event overriding `event_type` ("Renamed") got no notification and its handler 0 calls, a plain one 1; now only `#[model_event]` implements `AnyModelEvent` (a hidden seal); the compile-fail doc test on `AnyModelEvent` fails without the seal ("Test compiled successfully") | done (EKB-0193) |
| W8 | a model an action handed back, used in the next action: are its events written again? | DR 64 | the twin: Java and Rust both wrote them again (`w.reuse.second_action_rows: [created, first, second]`); now `[second]`, a listed difference on purpose (DECISIONS 4); `model::the_plan_hands_back_models_without_their_events`, `actions` (four databases): both fail with the old plan | done (EKB-0194) |
| W9 | two event types with one simple name in one action: refused with Java's message | BP-B | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `w.refused.simple_name_collision` | done |
| W10 | params and events must be JSON objects: Java's messages | BP-B | the twin showed Rust writing list and scalar params (`w.refused.*`); now refused, in Rust's words (listed); an event that is no object was refused already; `params_must_be_a_json_object` | done (EKB-0191) |
| W11 | Java's `BaseSingleTableJsonEventPersisterTest` cases, ported, on the four databases | port tests | `wallet-example/tests/event_persister_ported.rs`: all 11 of Java's cases by name, on PostgreSQL, MySQL, MariaDB and SQLite (4 passed); mutation: without the params rule or the collision rule it fails. Found on the way: `#[model_event]` refused the app's own `#[serde(..)]` below it (Java's `@JsonValue` case needs one); its derive now comes first, as `#[action_params]`'s | done (EKB-0195) |
| W12 | left as they are, documented: Decimal's 28 digits, `HashMap` key order, MySQL's JSON type rewriting numbers | DIV JSON limits | `reference/model-event` (the payload: the two gaps left, MySQL's doubles for Java's rows too, MariaDB's spaces in Java's rows), `learn/models-and-entities`; website twins | done (EKB-0197) |

## C. Consuming events

| row | what (Java's behaviour) | Python's lesson | proof | status |
| --- | --- | --- | --- | --- |
| C1 | fan-out: a notification is due at `event_date`; types nobody handles stay undelivered; empty-action rows are never picked | BP-D 5/19/20 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `f.*` | done |
| C2 | a notification that exists already is skipped (`ON CONFLICT DO NOTHING` / `INSERT IGNORE`), not an error | - | the twin showed the failure on all three (`d.existing`, `f.refanout`, `f.late`); `local_event_handler` fans out again: failed on all four before, passes after | done (EKB-0186) |
| C3 | fan-out reads the replica (falling back to the primary); handling reads the primary | BP-D 25 | the twin showed Rust reading the primary (`r.*`); after: Java's values on all three; decision 1 | done (EKB-0187) |
| C4 | the registry refuses: the same handler twice, an alias equal to a name, two event types with one simple name; Java's messages | bug 4, EKB-0251 | the twin showed Rust taking two types with one simple name and other words (`g.*`); after: Java's on all three; `EventHandlerRegistryBuilderTest`'s six cases ported in `handler.rs` (and two of Rust's), both mutants of the collision rule caught | done (EKB-0189) |
| C5 | the registry: handled types in registration order, subscribers, lookup by alias | BP-D 34 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `g.handled_event_types`, `g.subscribers_*`; the lookup is inside the crate (`g.lookup_*` listed), an alias's routing is C11 | done |
| C6 | backoff 30, 60, 120, 240, then 300 s | BP-D | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `b.*` | done |
| C7 | expiry before the call: `now > event_date + retention` (strict), attempts kept | BP-D 16 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `x.boundary.*` | done |
| C8 | expiry after a failure: the next retry would pass the deadline, attempts + 1; one clock reading after the batch | BP-D 18 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `x.step*`, `x.near_deadline.*`, `x.clock_after_handlers.row` | done |
| C9 | outcomes written one UPDATE per bucket, each on its own, in Java's order | BP-D 21 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `t.outcome_write_failed.*` | done |
| C10 | a row whose handler is gone is a failed attempt, with Java's message | DR 73 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `e.round*.ghost`; its log line is C13 | done |
| C11 | an alias drains rows written under the old name | BP-D | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `e.alias.*` | done |
| C12 | a batch's handlers run in parallel, blocking handlers too | SC dispatch, EKB-0204 | the twin's `c.max_concurrent_handlers`: 1 before, Java's 5 after, on all three (each delivery in a task of its own) | done (EKB-0190) |
| C13 | log lines as Java's: a handler's failure, a panic, `DISCARDED n ...` | R2-N3 | twin `n.*`: DISCARDED now as Java's (`PT24H`); a panic at ERROR and a missing handler as a failed delivery, both in Rust's words (listed: Rust names no exception class) | done (EKB-0190) |
| C14 | metric names, units and attributes | R2-N3 | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `metric.*` | done |
| C15 | Java's `BaseLocalEventHandlerIntegrationTest` scenarios, ported, on the four databases | port tests | `wallet-example/tests/local_event_handler_ported.rs`: Java's 10 scenarios by name on PostgreSQL, MySQL, MariaDB and SQLite, two shards each, plus Rust's own: three blocking handlers of one batch run at once, and a blocking handler on a current-thread runtime (fails with the old always-`block_in_place` impl: "can call blocking only when running on the multi-threaded runtime"); 5 passed, three runs in a row; mutation: judging expiry by the time before the handler ran fails the slow-handler scenario | done (EKB-0196) |
| C16 | defaults: batches 200 and 100, poll delays, job names | BP-D | twin after EKB-0187 (`events_twins`: 3 passed, none of these keys listed): `c.default_*`, `j.*` | done |

## D. Docs

| row | what | proof | status |
| --- | --- | --- | --- |
| D1 | docs and their website twins for every change a user can see | `check-twins.py`, website build and check | model-event (the seal, Java's shapes, own serde lines), action (params' shapes and the object rule), action-plan (models handed back without events), local-event-handler (registry rules, replica read, skipped duplicates, tasks per delivery, the log lines, tests), event-notifications, consuming-events, models-and-entities, blocking-and-async; `check-twins.py` 40 pages in both, `npm run build` 51 pages, `npm run check` 0 broken, `sync-examples.py --check` clean | done (EKB-0197) |

## R. Streaming readers: the `ekbatan-action-event` crate (step 4)

What Java ships for consumers (`ekbatan-action-event-json`, `-avro`, `-protobuf`) and what ekbatan-py
got as Dracula 78 (EKB-0579-0581), for Rust: read the messages Java's Kafka Connect transforms write,
and Debezium's raw rows. Java's transforms themselves run in Kafka Connect (a JVM), so they are not
ported; rows Rust writes must go through them unchanged. Python's ledger
(`ekbatan-py/docs/STREAMING-FORMATS-LEDGER.md`) records the 62 robustness inputs and every
Java-vs-Python difference already measured. Judgement calls: DECISIONS-TO-REVIEW.md, "Streaming
readers (EKB-0200-)".

| row | what | proof that settles it | status |
| --- | --- | --- | --- |
| R1 | a workspace crate `ekbatan-action-event`: JSON always on, `avro` and `protobuf` cargo features, no database crates | `cargo tree -p ekbatan-action-event --all-features` has no diesel, driver or tokio; builds with no features, each alone, and both | done (EKB-0200): the tree has none of them; the four builds pass |
| R2 | the envelope schemas are Java's byte for byte: `ActionEvent.avsc`, `ActionEvent.proto` | a test compares the crate's copies with Java's (fixtures copied from the Java clone) and `cmp` with ekbatan-py's copies | done (EKB-0200): `cmp` equal to Java's sources (af8bc16) and ekbatan-py's copies; `the_envelope_schema_is_java_s_byte_for_byte`; the hand-written Protobuf envelope checked field by field against Java's compiled `ActionEvent.desc` |
| R3 | `ActionEvent`: Java's 13 fields, typed (UUID ids, a JSON object for `action_params`, UTC instants), the payload a JSON object or the encoded bytes | the tests below read into it | done (EKB-0200) |
| R4 | JSON: Debezium's raw row, as Python's `from_row` / `from_message` (ids as text, JSON columns as objects or as strings, times as ISO-8601 or epoch microseconds, `delivered` as a boolean or 0/1 as Java's transform takes it) | unit tests; the end-to-end run's raw JSON rows (R12) | done (EKB-0200): `tests/json.rs`, 9 tests; R11 reads the rows of three databases with it; R12 reads Debezium's real messages on PostgreSQL and MySQL |
| R5 | Avro envelope: single-object encoding, the marker and the fingerprint checked before a byte is read; the messages Java's transform wrote are read whole | `event.bin` and `no-model.bin`, written by Java (ekbatan-py's fixtures) | done (EKB-0200): read whole; the envelope's fingerprint is Java's, 1367077760564417907. apache-avro's own canonical form gave 1666656450235063054 and refused every Java message, so the crate writes Java's (DECISIONS 4), the same as Java's on 15 schemas (`scripts/events-twins/streaming/canonical-form.sh`) |
| R6 | Avro payload: read with the event type's own schema, fingerprint checked; other versions given as writer schemas (Java's `addSchema`) | the same fixtures; robustness rows AP01-AP14 | done (EKB-0200): AP01-AP14 as Java, AP11 (a decimal with no bytes) refused as Java refuses it, where Python read it |
| R7 | Protobuf envelope: a hand-written prost message (no `protoc`), times exact to the nanosecond; the payload left as bytes for the app's own prost type | `event.bin`, `no-model.bin`; robustness rows PE01-PE18, PP01-PP03 | done (EKB-0200): as Java but PE03, PE12-PE14 (R8); PE15 (+789 ns) and PE16 (year 10000) read to Java's values, where Python could not |
| R8 | robustness: on the 62 inputs Java's generated classes were run on (Java's `java.out`), Rust reads what Java reads to the same values and refuses what Java refuses; every difference listed, and where Rust is closer to Java than Python | `ekbatan-action-event/tests/robustness.rs`, one case per input | done (EKB-0200): 55 of 62 as Java, with the same fingerprint numbers in refusals; 7 refused where Java's generated classes read text (AE18-AE20, PE03, PE12-PE14: an id that is not a UUID, `action_params` that is not an object; DECISIONS 1). Closer to Java than Python: AE21, PE15, PE16, AP11 |
| R9 | one error type; a refusal names the field and never repeats the value | a test with a password in `action_params` | done (EKB-0200): `a_refused_json_column_is_not_repeated_in_the_error`, and `a_refused_binary_message_never_repeats_what_it_holds` (Java's Avro and Protobuf messages with a secret, refused four ways each); a mutant that quotes the id fails it. apache-avro's own messages can print a value, so each is mapped to the crate's own words |
| R10 | mutation checks of the refusals: the marker, the fingerprint, a missing field, bad bytes | each mutant fails a test | done (EKB-0200): 12 mutants, 11 caught: the marker, a short header, any fingerprint taken, apache-avro's canonical form, the JSON required-field check gone, a Protobuf or Avro decode error ignored, wire types strict, the UUID form loosened, nanoseconds dropped, the id quoted in an error. The 12th (a default for an absent `delivered`) cannot be reached: schema resolution refuses first, which `an_envelope_from_a_schema_lacking_fields_is_refused_even_when_given` shows |
| R11 | Java's transforms on rows Rust wrote, on PostgreSQL, MySQL and MariaDB: an event with bytes, a decimal, an instant, a local date-time and an optional field; the Rust readers read what the transforms wrote | `scripts/events-twins/streaming/run.sh` | done (EKB-0201): on each database the app wrote a `WalletCreatedEvent`, two `StreamingProbeEvent`s (bytes, one empty; a decimal; an instant, one a microsecond before 1970; a local date-time; an optional field set once and empty once) and a sentinel row. Java's transforms (af8bc16, 1.3.2) wrote 3 Avro and 3 Protobuf messages per database and dropped the sentinel; the Rust readers read each envelope as the row and each payload as the event written. Recorded in `wallet-example/tests/fixtures/streaming-twins`, which a plain `cargo test` reads; a one-byte change in a recorded message fails it. Seen on the way: MySQL's JSON column keeps a number as a double, so the payload's 1.50 reads back as 1.5 there (Java writes the same column); Avro's `decimal(12,2)` gives the scale back, a Protobuf `string` holds "1.5" |
| R12 | end to end, by hand, on PostgreSQL and MySQL: Rust writes, Debezium 3.7.0.Final with Java's transform jars, Kafka; the Rust readers read the Avro, the Protobuf and the raw JSON topics | `scripts/events-twins/streaming/e2e.sh`, its output recorded here | done (EKB-0202), run 2026-12-20: Java's transform jars built in the clone (af8bc16, 1.3.2), Debezium 3.7.0.Final, Kafka 4.2.0, PostgreSQL 17 and MySQL 8.4. On each, the app migrated and wrote its events, which Debezium streamed as inserts (`op` c); Kafka held 4 raw JSON messages (3 events and the sentinel), 3 Avro and 3 Protobuf (the sentinel dropped); this port's readers read every message as the row and the event written (`e2e_read`). The messages are taken off Kafka as bytes with Kafka's own console consumer: this repo has no Kafka client, and the readers take bytes. Found on MySQL: its JSON column keeps a number as a double, and Debezium prints the double in full, so the payload's 12345678.91 reached the raw JSON topic as 12345678.9100000001490116119384765625, and the Protobuf transform's `string` field holds that text; the Avro transform gives 12345678.91 back, because Jackson reads the number as a double. PostgreSQL's raw JSON keeps the digits as written (10.50). Java's own pipeline writes the same column, so it is the same there; R11 could not show it, as MySQL's `CAST(... AS CHAR)` prints the short form |
| R13 | docs: Path B of the consuming-events guide rewritten, a reference page for the readers, website twins, the front page still true | `check-twins.py`, website build and check | done (EKB-0203): `docs/reference/events/streaming.md` and its website twin (new), Path B of `consuming-events` rewritten (B.3: the three formats, the schema names, a connector's settings), and the "ships nothing" lines in `going-to-production` and `outbox` corrected, each with its twin; the page's three examples run as `ekbatan-action-event/tests/docs_examples.rs`, on Debezium's own messages from R12 and Java's messages; check-twins 41 pages, the site builds (52 pages), its check finds no broken link; the front page's claims still hold |
| R14 | the dependency check's report runs with the new crates and finds no known vulnerability | `.github/dependency-check/report.py` run locally | done (EKB-0204): the report runs (exit 0). The new crates (apache-avro 0.23.0 and the 17 crates it brings; prost 0.14.4 was in the lock already) have no advisory. It found 9 advisories, all in the lock before this work; three were serde_json 1.0.154's, one of them a stack overflow on untrusted JSON that reaches the readers when `raw_value` is on (axum turns it on), shown by a test that crashes on 1.0.154. serde_json is now 1.0.157 (DECISIONS 13): 6 advisories left, none in a crate the readers bring (astral-tokio-tar, chrono, chrono-tz, ctutils, rustix, url) |
| R15 | full `cargo test --no-fail-fast`, clippy (workspace, and `-p ekbatan --no-default-features`), fmt; commits from EKB-0200, not pushed | the runs | done (EKB-0206), on the tree of EKB-0205: `cargo test --no-fail-fast` ran 80 test binaries, 1286 passed, 0 failed, 9 ignored (the three end-to-end steps `e2e.sh` runs, two twin runs' Rust sides, four documentation examples not meant to run); `cargo clippy --workspace --all-targets -- -D warnings` and `cargo clippy -p ekbatan --no-default-features -- -D warnings` pass; `cargo fmt --all --check` is clean; check-twins 41 pages, the site builds (52 pages), its check finds no broken link. EKB-0200..EKB-0206 on main, not pushed; the Java and Python repos untouched |

## P. Python's other lessons (step 5)

Problems the Python port had against Java that are not about events and not caused by Python
itself, checked one by one in Rust. Java's values come from runs already recorded in
`ekbatan-py/parity-probes/` (Java 1.x against real databases); a Java probe runs only where no
recorded value exists. An item an existing Rust test or ledger already proves is closed by citing
it. Judgement calls: DECISIONS-TO-REVIEW.md, "Python's other lessons (EKB-0207-)".

| row | what (Python's ref) | proof that settles it | status |
| --- | --- | --- | --- |
| P1 | lock keys as Java's: PostgreSQL's number and MySQL/MariaDB's name for `wallet:abc` and `café:1` (BP-E, DR 1) | a run reads the held lock back from `pg_locks` / `performance_schema.metadata_locks` and compares with Java's recorded `locks.java.out` | todo |
| P2 | Redis: key `ekbatan-lock:wallet:abc`, TTL = `max_hold` (DR 5) | LOCKS-LEDGER R3/R13 and `redis_locks` | todo |
| P3 | waits as Java's: a held lock tried for 0, 500, 1000 and 1500 ms gives up when Java's does (MySQL 500 ms waits a second, not nothing) (BP-E, DR 41) | the same run, elapsed time in Java's 250 ms buckets | todo |
| P4 | a lease closed twice, closed from another task, run out (`max_hold`), its session killed; the provider closed while a lease is held (BP-E, DR 37) | the same run against Java's recorded answers | todo |
| P5 | cron: Quartz day-of-week, and bug 15's cases (`6/1` in day-of-week, `1#0`, `1#7`, `L`, `7`) against cron-utils for each style Rust offers (bug 2, bug 15) | Rust's cron oracle, or a run against Java's recorded cases | todo |
| P6 | transactions: a nested block, two managers for one shard, built-in reads outside the open transaction (DR 44, BP-C 66, bug 8) | TWO-MANAGERS.md and its tests, or a run | todo |
| P7 | retries: which errors are retried, matched by exact type along the cause chain as Java's (EKB-0198) | the code and a run | todo |
| P8 | spans: `ekbatan.action.retry.count` = 0 on every execute span, also when the first attempt fails without a retry (R2-N3 #4) | a run reading the span | todo |
| P9 | errors: the stale-record message names the row as Java's; the cross-shard error's shard order and its hint (BP-A 15, BP-A 44) | a run against Java's recorded messages | todo |
| P10 | a version at `i64::MAX`: Java refuses; Rust on PostgreSQL, MySQL, MariaDB and SQLite (SQLite's integer overflow included) (BP-G 7) | a run on the four databases | todo |
| P11 | config: a nested placeholder never gives a silently wrong value; a quoted number or boolean (`pool_size: "20"`), which Spring accepts (R2-N1 #1, #2) | a run of the config reader | todo |
| P12 | ids: the UUID text forms Java reads or refuses; anywhere Rust orders UUIDs where Java's signed order would show (BP-G 52, EKB-0293) | a run and the code | todo |
| P13 | secrets: no password in any Debug, Display, log or error of config, data sources or migration results (EKB-0237) | a run with a real password, or the tests that already prove it | todo |
| P14 | docs: none of Java's own doc mistakes copied (`next_retry_at` = now; "attempts counts failures"; the retention window "before cleanup"; cross-shard rows sharing event ids) | a search of docs/ and website/ | todo |
| P15 | full `cargo test --no-fail-fast`, clippy, fmt, the website if docs changed; commits from EKB-0207, not pushed | the runs | todo |

## Later

| row | what | status |
| --- | --- | --- |
| L1 | step 4: the `ekbatan-action-event` crate (JSON, Avro, Protobuf readers) and Java's transforms on Rust-written rows | section R |
| L2 | step 5: Python's other lessons (locks, cron, transactions, retries, errors, config, Java's own doc mistakes) | section P |
