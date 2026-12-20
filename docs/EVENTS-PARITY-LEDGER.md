# Events: writing and consuming them as Java does, with Python's lessons

The user's request of 2026-12-20: what state Rust is in for Avro/Protobuf/JSON, for writing events
and for consuming them, and which problems the Python port had against Java could live on in
Rust. This ledger covers writing events and consuming them (the plan's steps 1-3); the streaming
readers (step 4) and Python's other lessons (step 5) are later rows.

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

## Later

| row | what | status |
| --- | --- | --- |
| L1 | step 4: the `ekbatan-action-event` crate (JSON, Avro, Protobuf readers) and Java's transforms on Rust-written rows | later |
| L2 | step 5: Python's other lessons (locks, cron, transactions, retries, errors, config, Java's own doc mistakes) | later |
