# Actions and the event log: as Java's and Python's where it matters (ledger)

Started on 2026-12-09, a mission of my own choice after the user's "start a mission by your own
choice": the core write path - `Action`, `ActionPlan`, the executor (transactions per shard,
retries on stale records, the cross-shard check), the change persister, the event log rows - set
against Java's (the reference) and Python's.

How: two read-only comparisons (Rust against Java, Rust against Python) give leads, with file and
line on both sides. A lead is not a finding. Each one is checked by running the same scenario on
both sides, or dropped; only what a run showed goes under "Changes" or "Kept". Judgement calls go
in DECISIONS-TO-REVIEW.md; only the controversial ones are reported to the user.

## Twin runs

One PostgreSQL 17 server, two databases. Java's half runs Java's own `postgres-simple` integration
module (its wallet, its create / deposit / close actions, its Flyway migrations) from a one-file
program on that module's test classpath, printed by a Gradle init script: nothing in the Java
repo changes. The clock is frozen at 2026-01-02T03:04:05.123456Z, the owner id fixed. Its tables
are column for column the Rust wallet example's (`wallets`, `eventlog.events`), so the rows
compare directly. Rust's half runs the same scenario with actions written to match Java's.

Java's rows, first run: the wallet at version 3 after create, deposit and close; every date the
frozen instant; one `eventlog.events` row per model event, each carrying the action's namespace,
name, params and dates, and a payload of the event's fields plus `modelId` and `modelName`.

## Leads

From the two comparisons (J = against Java, P = against Python; the reports' numbers). Where the
two name the same thing, one row carries both. "Run" means a probe run on both sides
(`wallet-example/tests/zz_probe.rs` and one-file Java programs on Java's test classpaths, none
committed).

| Lead | What the reading said | Outcome |
| --- | --- | --- |
| J1, P12 | params are checked before the transactions, Java checks inside each | kept (AK2) |
| J2 | payload key order on MariaDB, where JSON is text | run; kept (AK3) |
| J3 | a sharded id holding a non-version-7 UUID routes differently | run; kept (AK4); Java side reported |
| J4, P4 | `model_id` / `model_type` come from the row, not the event | kept (AK5) |
| J5 | sub-microsecond digits of the default clock | kept (AK6) |
| J6 | a unit or tuple struct event fails when the action runs | run: confirmed, A4 |
| J7, P6 | a generic action's name comes out as `Wallet>` | run: confirmed, A3 |
| J8, P10, P13, P14, P31 | error types and texts | kept (AK7) |
| J9 | a retry can be keyed only on whole Rust error types | kept (AK8) |
| J10, J11, P19 | a cancel or a panic after a shard committed leaves no trace | run: confirmed, A2 |
| J12, P18 | a blocking action on a single-threaded runtime panics | kept (AK9) |
| J13, P29 | no transaction logs; a failed rollback is silent | run: confirmed, A5 |
| J14, P20 | an unknown shard falls back to the default without a warning | run: confirmed, A5 |
| J15, P27 | shards written as `ShardIdentifier { group: 0, member: 0 }` in logs | run: confirmed, A5 |
| J16, P23, P24, P26, P28 | log wording | run: confirmed where the words differ, A5 |
| J17, P30 | no `retry` span event | run: Java adds `retry` {retry.count, retry.exception} to the execute span; A6 |
| J18, P8 | no custom sharding strategy | kept (AK10) |
| J19-J22 | non-UUID ids, the persister's inputs, language-forced shapes | kept (AK11) |
| P1 | Python stores `{}` for no params, Rust refuses | Rust is Java's (AK12) |
| P2 | params keys follow serde: snake_case unless the app renames them | checked: Java writes its field names (camelCase), Python converts to Java's spelling, Rust wrote serde's; since EKB-0091 `#[action_params]` makes Rust's camelCase, and params without it don't compile; A7 |
| P3 | bytes, local date-times, map order, big decimals in JSON | kept: DECISIONS actions item 7 |
| P5 | an event with its own `model_id` field writes `modelId` twice | run: PostgreSQL and MySQL keep the event's value in place of the wallet's id, MariaDB stores the key twice; fixed in A4 |
| P7 | Rust writes every column | kept: Java's `toRecord` sets every column too; NULL is written as NULL |
| P9 | a batch update matching more rows than expected is retried | Rust is Java's: Java's `updateAllNoResult` raises its stale error on any mismatch |
| P11 | the cross-shard refusal names the first two shards met | Rust is Java's; Python's sorted pair reported |
| P15, P16 | registering twice: the last one wins | Rust is Java's |
| P17, P21, P25 | builder rules, retry policy order, "completed in" timed on the injected clock | Rust is Java's |
| P22 | log targets are module paths, not Java's logger names | kept (AK13) |
| P "large" | one INSERT for all rows; PostgreSQL and MySQL cap the values per statement | run: confirmed, A1 |
| P "events carried" | `next_version` keeps the row's events | run: Java's `nextVersion()` keeps them too; all three alike |
| P "NULL batch" | a PostgreSQL batch update with a column NULL in every row | run: fine on all three (typed binds); kept |

## Changes

| ID | Finding (from a run) | Re-check before fixing | Fix | Status | Evidence |
| --- | --- | --- | --- | --- | --- |
| A1 | An action adding 6000 or 9000 wallets fails on all three databases: PostgreSQL "error encoding message to server", MySQL and MariaDB "Prepared statement contains too many placeholders". Java's same action writes all 15000 wallets and their events. | The rows go in one multi-row INSERT (wallets and event rows alike); tokio-postgres counts a statement's values in a u16 (at most 65535), MySQL and MariaDB cap placeholders at 65535. jOOQ inlines the values when a statement would pass the limit. | Split a batch into statements under the limit, run one after another on the db given: inside the caller's transaction (an action's always) all or nothing with it, outside one each commits as it runs. First done inside a transaction or savepoint of the framework's own (EKB-0081); the user rejected that on 2026-12-12, removed in EKB-0090 | done (EKB-0081, EKB-0090) | probe `bulk`; Java `ProbeBulk`; `large_batches.rs` on the three databases (fails without the split: the original errors; outside a transaction a failed second statement keeps exactly the first's rows, inside one the rollback keeps none) |
| A2 | A cross-shard action cancelled after its first shard committed: GLOBAL keeps its wallet, MEXICO has none, and nothing is logged (no CRITICAL line, no error, no span flag). | The commit loop handles only `Err`; a dropped future or a panic skips it. Java catches every `Throwable` there; there is no cancelling a Java call midway. | A guard in the loop that, when dropped before the loop ends with a shard committed, logs Java's CRITICAL line and sets the span flags | done (EKB-0082) | probe J10; `partial_commit.rs` (a panic and a dropped call on the second shard, three databases; no alarm without the guard) |
| A3 | `Echo<Wallet>` is stored as `action_name = "Wallet>"` and logged as "Executing Wallet>"; Java's `EchoAction<T>` is stored as `EchoAction`. | `action_name` takes the text after the last `::` of the full type name, generic arguments included. Events can't be generic (the macro refuses). | Cut the generic arguments before taking the last segment | done (EKB-0083) | probe J7; Java `ProbeJava`; unit test; `actions.rs` runs `Echo<Wallet>` on the three databases (fails on the old rule) |
| A4 | `#[model_event] struct WalletPingedEvent;` compiles, and every action that emits it fails with "event must serialize to a JSON object". | A unit struct serializes to `null`, a tuple struct to a value or a list; the event log needs an object. Java's events are always objects (`modelId`, `modelName`). | Refuse unit and tuple structs at compile time, with a hint to write `{}`; refuse a field written as `modelId`/`modelName` at compile time, and any other way such a key gets in when the payload is built (P5) | done (EKB-0084) | probe J6, probe P5; four `compile_fail` doctests (each compiles without the check); payload unit tests; `actions.rs` runs a flattened `modelId` on the three databases: refused, nothing written (written without the check) |
| A5 | No transaction logs, no warning for an unknown shard, shards written as `ShardIdentifier { group: 0, member: 0 }`; Java logs DEBUG "Transaction started / committed [shard=(0,0)]", WARN "Transaction rolled back [shard=(0,0)]: StaleRecordException", WARN "Shard ShardIdentifier(2, 0) is not registered, routing to default ShardIdentifier(0, 0) [registered=[ShardIdentifier(0, 0)]]", and "Resolved 1 entity types across 1 shards [shards=[ShardIdentifier(0, 0)]]". | DECISIONS actions item 9 promises logs "at Java's levels and words". | Java's lines, levels and shard text | done (EKB-0085) | probes J13, J14; Java `ProbeJava`, `ProbeSharded`; `logs.rs` checks every line on the three databases, a connection killed mid-transaction included (fails on the old library) |
| A6 | A retried action's `ekbatan.action.execute` span has no event per retry. Java's (`ProbeRetry`, default config) has `retry` with `retry.count=1`, `retry.exception="StaleRecordException"`. | Java's `Retry` adds it on `Span.current()`, the execute span. | Add the event: `retry.count`, and `retry.exception` named as the retry log line names it (`StaleRecord`, or the `RetryOn::error` type's simple name) | done (EKB-0086) | Java `ProbeRetry`; `telemetry.rs` checks the event on the three databases (fails without it) |
| A7 | An action's params are written with serde's keys: `owner_id` unless the app adds `#[serde(rename_all = "camelCase")]`. Java writes `ownerId` (its field names), Python converts `owner_id` to `ownerId`. | After serializing, the framework can't tell struct fields from map keys; renaming would break the app's own `Deserialize`. | First kept the keys the app's (EKB-0087). Reversed by the user on 2026-12-12: params must carry `#[action_params]`, which adds serde's camelCase rule; both `Action` traits require it, so params without it don't compile (DECISIONS) | done (EKB-0091) | `ownerId` stored and read back on PostgreSQL, MySQL, MariaDB (`tests/actions.rs`); every example, test and doc action uses the macro; compile_fail doctests for each refusal |
| A8 | Every action repeated `type Params`, `type Result` and a `_principal: Option<&str>` it never read, and 49 of them a `new()` that only moved its arguments into fields. | The user's design (2026-12-12): `#[action]` on the impl block holding `perform`, the trait picked by `fn` or `async fn`, the principal optional, struct literals for building actions, the clock a field the caller sets | `#[ekbatan::action]`; the 74 actions in the examples, the wallet example and its tests converted (two hand-written impls kept as tests); fields `pub`; docs and website (DECISIONS) | done (EKB-0092..0094) | 11 macro unit tests, each failing with its check switched off; 8 `compile_fail` doctests; `action_macro.rs`: the principal under both specs and through the executor on PostgreSQL, a blocking and an async action writing through the executor |

## Kept (checked)

| ID | What stays | Evidence |
| --- | --- | --- |
| AK1 | create, deposit and close write Java's rows: the wallet row, and each `eventlog.events` row column for column (namespace, action name and params - a wallet id's `{"id", "value"}` shape included - dates, model id and type, event type, payload, `delivered`) | twin run 1 on PostgreSQL 17, ids replaced by placeholders: every column the same |
| AK2 | An action's params are turned into JSON and checked once, before any shard's transaction; Java does it inside each shard's transaction | Same outcome either way (refused, nothing written): Java fails on the first shard, before any commit. Code: `serialize_action_params` runs before the shard loop |
| AK3 | On MariaDB, where `payload` is text, keys stay in the order written: Rust's `modelId`, `modelName`, then the fields as declared; Java's in Jackson's order (alphabetical for an event without a `@JsonCreator`) | Run J2. A JSON object's keys have no order for any reader, and PostgreSQL and MySQL store both alike (AK1) |
| AK4 | A sharded id from a UUID that isn't version 7 goes to the default shard; Java's `ShardedUUID.from(uuid)` reads shard bits from any version, so a random UUID can land on a registered shard | Run J3. Rust's rule is the safer one, and the same as Java's own `resolveShardIdentifierById`. Java's side reported to the user |
| AK5 | An event row's `model_id` and `model_type` come from the model the event is attached to; a Java event holds `modelId` and `modelName` itself | The rows are the same (AK1); an event can't name another model, and since A4 one that writes those keys itself is refused |
| AK6 | The default clock cuts to whole microseconds before the executor dates the event rows; Java's `Clock.systemUTC()` may carry nanoseconds, which the database cuts or rounds when storing | At most one microsecond apart, and only on an OS clock with nanoseconds. Models cut to microseconds in both (Java's `Model` constructor, Rust's builder), so a model reads back equal in both |
| AK7 | Error types and texts are Rust's own: `Error` variants, each naming the Java exception it stands for | A language's own error API. Since A5 the log lines name the variant where Java names the exception class |
| AK8 | A retry is keyed on a whole Rust error type (`RetryOn::error::<E>()`) or on stale records; Java's on an exception class and its subclasses | Rust has no subclasses: an app wanting one retry for a family of errors gives them one enum |
| AK9 | The blocking API panics on a current-thread tokio runtime, with a message naming the fix | Rust's rule for blocking inside async code (as `reqwest::blocking`); documented in blocking-and-async |
| AK10 | No custom sharding strategy: only `EmbeddedBits` and `NoSharding` | Decided and documented (sharding: There are no custom strategies) |
| AK11 | Ids are UUIDs (`ModelId` gives a `Uuid`: `Id`, `ShardedId`), where Java's `Persistable` takes any `Comparable` id; the event persister takes text and slices; one `base` field holds what Java's base classes hold | Shapes the language forces, or decided with the domain types; code: `domain/mod.rs` `ModelId`, Java `Persistable<ID extends Comparable<?>>` |
| AK12 | Params that aren't a JSON object (a unit struct is `null`) are refused; Python stores `{}` | Rust is Java's: Java refuses them too |
| AK13 | Log targets are module paths (`ekbatan::action::aio::executor`), not Java's logger names | `tracing`'s convention: one filter on `ekbatan` covers them all; the table in observability lists each target |

## Open (small, not run yet)

- transaction-manager says "A failed `COMMIT` is followed by a `ROLLBACK`". Diesel-async 0.10.1
  sends that `ROLLBACK` only when a statement in the transaction had already failed. In the
  PostgreSQL run of a failed `COMMIT` (`logs.rs`) the outcome was the same: nothing committed,
  the connection kept and working. Reword after a MySQL and MariaDB run.

## For the other ports (reported, not changed here)

- **Java**: `ShardedUUID.from(uuid).resolveShardIdentifier()` reads shard bits from a version-4
  UUID, so a random id can route to a registered shard without a word (AK4, run J3).
- **Python**: `DIVERGENCE.md` (lines 1046-1050) says Java's `nextVersion()` drops the model's
  events; a run shows Java keeps them, as Rust and Python do ("events carried").
- **Python**: its cross-shard refusal names a sorted pair of shards, where Java and Rust name the
  first two met (P11); and it treats a bulk update matching more rows than expected differently
  from Java, which raises its stale error on any mismatch (P9).

## Log

- 2026-12-09: ledger opened; the two comparisons started.
- 2026-12-09: twin run 1 (create, deposit, close): Java's and Rust's rows the same (AK1).
- 2026-12-10: both comparisons in; leads listed. Probes run on both sides: A1-A5 confirmed; P9,
  P11, P15-P17, P21, P25 found to be Java's behaviour already; "events carried" is all three
  ports' behaviour (Java's `nextVersion()` keeps the events: run).
- 2026-12-10: A2-A7 done (EKB-0082..0087); A2-A6 each checked on the three databases and
  failing without its fix, A7 a docs decision; kept rows AK2-AK13 written; Java run `ProbeRetry` confirmed Java's retry event
  and log lines; Rust already refuses a namespace with a hyphen, as Java does.
- 2026-12-10: final checks: full workspace suite (examples included) 914 passed, 0 failed;
  clippy and fmt clean; website built (50 pages); examples sync check passes.
- 2026-12-12: A7 reversed by the user: `#[action_params]` forced on params (EKB-0091). `ownerId`
  stored and read back on the three databases, failing without the macro's camelCase; whole
  workspace (examples included) 923 passed, 0 failed; clippy and fmt clean; website built
  (50 pages); examples sync check passes.
- 2026-12-12: A8 `#[action]`, the user's design (EKB-0092..0094): 74 actions converted, 49
  `new()`s gone; 11 macro unit tests, each failing with its check switched off; whole workspace
  (examples included) 946 passed, 0 failed, 4 ignored; clippy (`-D warnings`) and fmt clean;
  every example binary built; examples sync check passes; website built (50 pages), its class,
  link and twin checks pass.
