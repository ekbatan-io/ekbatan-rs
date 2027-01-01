# Docs claims ledger: the learn pages

Every checkable claim on twelve pages of `docs/learn/` (and their website twins), each settled by a
run on 2027-01-01. A checkable claim is one a run can confirm or refute: a default, a limit, an
error or log text, a setting's name, what a call returns or writes, what happens on a database, a
measured number, what a command prints. Advice, design reasons and third-party behaviour are not
listed (see Judgement calls).

Not here: `complete-project-setup.md`, which a script already follows on all four databases.

## How to re-run

```bash
export CARGO_TARGET_DIR=<a target folder> CARGO_INCREMENTAL=0
cargo test -p wallet-example --test <file> -- --nocapture   # Docker for PostgreSQL, MySQL, MariaDB
cargo test -p ekbatan --lib -- <test name>
cargo test -p <example>                                      # Docker, except the SQLite examples
scripts/flyway-twins/run.sh                                  # a JDK and Docker
```

In the tables, `<file>` alone means `wallet-example/tests/<file>.rs`; unless a row says otherwise
it runs on PostgreSQL, MySQL, MariaDB and SQLite, and it passed. **(new)** marks a test this pass
added. A **probe** is a throwaway test run once and removed; its command is the same
`cargo test`, and its output is quoted in the row.

Tests this pass added or extended, all in `wallet-example/tests/`:

| file | checks |
| --- | --- |
| `action_rules.rs` | a repository write inside `perform`, a nested action, the stale-record retry and its settings, the executor's default configuration, a panic, a stale record on a second shard, an unregistered action, a type with no repository |
| `model_rows.rs` | the builder's checks, `updated_date`, events on copies and on rows read back, two events in one action, `validate` on read, soft deletion on every ready-made read, rows with no event |
| `runtime_flavors.rs` | the blocking API, blocking actions and jobs on a single- and a multi-threaded runtime, ekbatan's own runtime (SQLite: the rule is the runtime's) |
| `handler_defaults.rs` | backoff, retention, the two settings, latency with the default poll delays, what a handler is given, a renamed handler and its alias, a delivery cut off mid-call, `expired_postfailure`, handling off by default (SQLite: `local_event_handler.rs` runs the jobs on all four) |
| `keyed_lock_connections.rs` | the lock pool's size as the most locks held, not re-entrant, a blocking and an async holder on one key |
| `job_stop.rs` | `stop()` with `shutdown_max_wait`, the scheduler's defaults (SQLite) |
| `partial_commit_span.rs` | the partial-commit span attributes and log line |
| `request_cap.rs` (extended) | `ConcurrencyLimitLayer` on a router with state and without |

## The dual-write trap

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | the executor writes the event rows at every commit: a deposit's `wallets` row and its `WalletMoneyDepositedEvent` row in one transaction | `actions` (deposit: version 2 and its event row; "event log write fails: the wallet is rolled back with it") | ok |
| 2 | "an action has no way to save a business row without its event rows"; a repository's `add`/`update` write directly only "outside any action" | `action_rules` (new): a repository `add` inside `perform` is written at once, stays when the action fails, and leaves no event row | fixed page |
| 3 | an action writing to two shards is refused unless allowed | `actions` (cross-shard: `Error::CrossShard`, nothing written) | ok |

## The outbox

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | business rows and event rows commit together, or none of them | `actions` ("event log write fails: the wallet is rolled back with it") | ok |
| 2 | `deposit` refuses a non-positive amount: `Deposit amount must be positive` | `model_rows` (new), amounts 0 and -1 | ok |
| 3 | "an action cannot do one half without the other" | `action_rules` (new), as dual-write #2 | fixed page |
| 4 | an event row holds `action_name`, `action_id`, the dates, `action_params` as JSON, `model_id`, `model_type`, `event_type` (the struct name), `payload` | `actions` (create and deposit rows), `exact_event_json` | ok |
| 5 | every row of one action has the same `action_id` | `model_rows` (new: two deposits staged once, two rows, one action id); `actions` (cross-shard: both shards, one action id) | ok |
| 6 | an action with no events writes one row, model and event columns empty; saving an entity is such an action | `model_rows` (new: an entity saved, and nothing staged: one row each, `model_id`, `model_type`, `event_type`, `payload` null); `actions` ("notification (entity): ... one action row, no event") | ok |
| 7 | the table is `eventlog.events`: a schema on PostgreSQL, a database on the same server on MySQL and MariaDB, plain `events` in the app's file on SQLite; `sharding.eventlog_schema` renames it | `eventlog_schema`, including two apps on one MySQL and one MariaDB server | ok |
| 8 | the table layout and event JSON are Java's, so Java reads rows this port writes | `events_twins` (3 passed: Java and Rust run the same scenarios, rows compared) | ok |
| 9 | fan-out copies each new event with a handler into one delivery row per handler and marks it `delivered`; handling runs the handlers; each job runs once at a time across instances | `local_event_handler_ported` (happy path, zero subscribers); `distributed_jobs` ("two instances, one due slot: one run") | ok |
| 10 | Java's transforms make one Avro or Protobuf message per row; `ekbatan-action-event` reads those and Debezium's JSON | `cargo test -p ekbatan-action-event --features avro,protobuf` (json 11, avro 4, protobuf 10, docs_examples 3 passed); `streaming_twins` (6 passed, 3 ignored) | ok |
| 11 | delivery is at least once: a handler can see one event twice | `handler_defaults` (new): a delivery cut off mid-call stays `PENDING`, attempts 0, and the next round runs it with the same `event_id` | ok |
| 12 | every row of one action gets one `event_date`, the time the action finished | `model_rows` (new: `event_date == completion_date` on both rows); `actions` (`created.event_date == created.completion_date`) | ok |

## Blocking or async?

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | every example comes as twins, the plain name blocking, `-async-` async; `axum-wallet-rest-pg` hands each request to `spawn_blocking` | `ls ekbatan-rs-examples`: 7 pairs; `spawn_blocking` in `axum-wallet-rest-pg/src/main.rs` and `web.rs` | ok |
| 2 | the blocking API in async code works on a multi-threaded runtime and panics on a single-threaded one, `#[tokio::test]` with no arguments included | `runtime_flavors` (new): the panic reads "ekbatan's blocking API was called on a single-threaded tokio runtime, where waiting would stall every task: use ekbatan::aio there, ..."; the same call on `multi_thread` returns | ok |
| 3 | `in_transaction(...)` without `.await` doesn't compile; a module importing both repository traits must say which one | compile-fail probes: `error[E0277]: the ? operator can only be applied to values that implement Try`; `error[E0034]: multiple applicable items in scope` | ok |
| 4 | a blocking `Action`, `DistributedJob` or `EventHandler` is also an async one: it registers with `AsyncActionExecutor` and runs in a `JobRegistry` an async service started | `runtime_flavors` (new: the blocking action in the async executor; the blocking job on the service's threads, none of them `ekbatan-blocking`); `local_event_handler_ported` (blocking handlers) | ok |
| 5 | "on a single-threaded one it panics too", for actions, jobs and handlers alike | `runtime_flavors` (new): the blocking action panics ("can call blocking only when running on the multi-threaded runtime"), the blocking job's every run panics and is logged, runs 0; `local_event_handler_ported::a_blocking_handler_works_on_a_current_thread_runtime`: the handler runs (`spawn_blocking`) | fixed page |
| 6 | the examples' async tests use `#[tokio::test(flavor = "multi_thread")]` | `grep` over `ekbatan-rs-examples/*async*/tests`: all 8 | ok |
| 7 | one `SqlKeyedLockProvider` serves both APIs, and a blocking and an async holder wait for each other | `keyed_lock_connections` (new) | ok |
| 8 | the table's names exist: `Db`/`AsyncDb`, `TransactionManager`/`AsyncTransactionManager`, `Lease`/`AsyncLease`, `ActionSpec`/`AsyncActionSpec`, `as_async()`, `blocking()` | probe `api_names_compile`: type-checked, compiled | ok |
| 9 | `ekbatan::blocking::runtime()` is multi-threaded; a pool made outside any runtime lives on it | `runtime_flavors` (new: flavor `MultiThread`; one more task on it once a pool is made) | ok |
| 10 | `block_on(jobs.start())` runs the jobs on ekbatan's runtime | `runtime_flavors` (new: every run on an `ekbatan-blocking` thread) | ok |
| 11 | migrations, building, starting and stopping the `JobRegistry`, `ConnectionProvider::acquire`/`close`, the event log's functions and `drain_one_round` are async only | probe `api_names_compile` (each awaited); read: `ekbatan/src/blocking.rs:18-23` re-exports no twin of them; `migration.rs:527`, `distributed_jobs/registry.rs:105,120,379`, `persistence/connection.rs:65,95`, `local_event_handler/jobs.rs:134,367` are `async fn` | ok |
| 12 | `block_on` is safe inside a blocking action, job or handler | `runtime_flavors` (new: a blocking action calling `block_on`, in the async executor and in the blocking one) | ok |

## Sagas

The probe below is `axum-wallet-saga-async-pg/tests/zz_saga_probe.rs`, run once on PostgreSQL
through the example's router.

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | three steps, with the table's actions and events; two commits when it works, three when it compensates | probe: happy path 2 actions with events; closed, missing and other-currency destinations 3 | ok |
| 2 | step 2's failure is a committed `TransferFailedEvent` on the source, not an `Err` | probe: reasons "destination wallet is CLOSED", "destination wallet not found", "currency mismatch: source=USD destination=EUR"; both handlers' deliveries `SUCCEEDED`, attempts 1 | ok |
| 3 | `POST /wallets/transfers` answers 202 with the debited source | probe: "202 Accepted; source balance in the answer 75.0000" | ok |
| 4 | "each step writes a marker row" | probe: markers `COMPLETE_TRANSFER`, `REFUND_TRANSFER` only; step 1 writes none | fixed page |
| 5 | the source's history reads TransferInitiated, TransferFailed, TransferRefunded | probe: "WalletCreatedEvent -> TransferInitiatedEvent -> TransferFailedEvent -> TransferRefundedEvent" | ok |
| 6 | every event of the workflow carries the `transfer_id` | probe: "transfer events without transferId: 0" | ok |
| 7 | the table refuses a second marker; the example's test replays steps 2 and 3 and no balance moves | `cargo test -p axum-wallet-saga-async-pg` (1 passed), `-p axum-wallet-saga-pg` (2 passed): "a replay moves nothing"; `V0004__transfer_steps.sql:7` `UNIQUE (transfer_id, step)` | ok |
| 8 | `TransferStepRepository` does not shard: its rows go to the default shard | read: `transfer_step_repository.rs:32` (no `sharding_strategy`), `ekbatan/src/repository/mod.rs:88-90` (default `NoSharding`), `:118-119` (default shard) | ok |

## Getting started

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | `deposit` returns a new wallet with its event; a non-positive amount is refused | `model_rows` (new); `cargo run -p wallet-service-pg` line 7 | ok |
| 2 | `#[model]` writes the id, state, version and dates, a getter per field, and the builder `copy()` returns | `model_rows` (new): `the_builders_have_the_pages_methods` compiles | ok |
| 3 | `perform` may take `principal: Option<&str>` between the plan and the params | `action_macro` | ok |
| 4 | a stale update rolls the whole transaction back; an event row that cannot be written rolls the wallet row back | `actions` ("stale record: retried from a new plan"; "event log write fails: the wallet is rolled back with it") | ok |
| 5 | delivery is at least once | `handler_defaults` (new), as outbox #11 | ok |
| 6 | runs on PostgreSQL, MySQL, MariaDB and SQLite; not on crates.io yet | this pass, on all four; `cargo publish --dry-run --offline -p ekbatan`: "`package.publish` must be set to `true` or a non-empty list in Cargo.toml to publish" | ok |
| 7 | `cargo run -p wallet-service-pg` needs only Docker and walks one wallet through its life | run: printed the page's lines 1 to 7, the id aside | ok |
| 8 | with no Docker at all, `axum-wallet-rest-sqlite` runs | `DOCKER_HOST=unix:///nonexistent/docker.sock`: build ok, its tests 2 passed, the binary answered `POST /wallets` with 201 and made `wallet.db`; `wallet-service-pg` does not build so ("can't start the database (is Docker running?)") | ok |

## Going to production

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | the blocking API in async code compiles, works on a multi-threaded runtime, panics on a single-threaded one | `runtime_flavors` (new), as blocking-or-async #2 | ok |
| 2 | the examples use 20 + 5 + 30 = 55 connections on one database | read: `axum-wallet-rest-async-pg/ekbatan.toml` and `axum-wallet-rest-pg/ekbatan.toml`: `primary_config` 20, `jobs_config` 5, `lock_config` 30 | ok |
| 3 | a pool opens connections only as needed | `pool_health` (`nothing_is_opened_ahead`) | ok |
| 4 | on SQLite writes wait in turn, each up to `busy_timeout` | `driver_settings` (`sqlite_busy`) | ok |
| 5 | a request waits up to `pool_timeout`, then `Error::Pool` "no database connection: timed out waiting for a connection from the pool after 5s (pool_timeout)" | `ekbatan --lib a_wait_that_runs_out_names_pool_timeout` (the text, with 300ms); `request_cap` (all 10 waited 2 s, then 503) | ok |
| 6 | `pool_timeout` is 30 seconds by default | probe (`pool_timeout` left out, a server that never answers): refused after 30.003 s, "no database connection: timed out waiting for a connection from the pool after 30s (pool_timeout)"; read `persistence/connect.rs:90` | ok |
| 7 | the examples turn `Error::Pool` into a 500 | read: `axum-wallet-rest-async-pg/src/web.rs:110-115` (no arm of its own: `_ => INTERNAL_SERVER_ERROR`) | ok |
| 8 | a keyed lock waits for the lock pool the same way; each held lock keeps a connection, so `lock_config.maximum_pool_size` is the most locks held | `keyed_lock_connections` (new): pool of 2, a third key refused with "lock 'three' could not be acquired: no database connection: ... after 1s (pool_timeout)", taken once one is released | ok |
| 9 | a job whose heartbeat is not written for 60 seconds is taken for dead and run again | `job_stop` (new: heartbeat 10s, dead after 6 missed, the scheduler's log line); `distributed_jobs` ("dead run ... revived and run once") | ok |
| 10 | `connect_timeout`, a driver setting in whole seconds, bounds one connect | `driver_settings` (a server that takes the connection and never answers is given up on); `ekbatan --lib connect_timeout_is_the_propertys_else_the_urls`; read `config/data_source.rs:495-503` (`u64`) | ok |
| 11 | `max_lifetime` is 30 minutes by default; an older connection is never lent again; one in use is closed once given back | `max_lifetime` (held past a 1s lifetime: closed when given back; unused past it: not lent again; left out, the same 1.3s hold kept); read `persistence/connect.rs:95` | ok |
| 12 | `leak_detection_threshold` logs a warning with where the connection was taken | `warnings` ("Connection leak detection triggered"); read `persistence/connect.rs:128-132` | ok |
| 13 | a cap of 4 over two routes: 6 refused at once, 4 waited; no cap: all 10 waited 2 seconds and failed; `ConcurrencyLimitLayer` refused none | `request_cap` (extended): with `ConcurrencyLimitLayer` of 4 on a router given its state, 2 refused (a count per route); on a router with no state, none, with 4 or 1. Probe over a real `axum::serve`, cap 1: with state 8 of 10 refused, without 0 of 10; `GlobalConcurrencyLimitLayer` 9 of 10 both ways | fixed page |
| 14 | each job runs once per slot across all copies | `distributed_jobs` ("two instances, 8s of a 1s job: no slot twice") | ok |
| 15 | migrating at startup with several copies is safe: one migrates, the others wait | `migration_rules` ("eight processes at once, every shard: each file ran once"; "the lock: Flyway's own, waited for") | ok |
| 16 | on MySQL and MariaDB two services keeping `eventlog` on one server would take each other's events | `eventlog_schema` (two apps on one MySQL and one MariaDB server) | ok |
| 17 | two services on one `scheduled_tasks`: one's event jobs never run, each scheduler deletes the other's jobs | `jobs_schema` | ok |
| 18 | `migrate` visits shards in config order, stops at the first failure, logs the shards done | `migration_rules` ("one target of two fails": "Stopped at ...; already migrated: [...]"); `migrations` ("a failure on the second shard: stops there and names it") | ok |
| 19 | an applied file edited, renamed or deleted is refused, and so is a new file below one applied; `repair()` records a change | `migration_rules` (renamed, gone below the newest, a new file below the newest applied, repair); `migrations` ("a file changed after it was applied: refused") | ok |
| 20 | an older release against a newer database logs a `WARN` naming the newer version, and starts | `migration_rules`: nothing applied, and "Schema ... has a version (3) that is newer than the latest available migration (1.5) !" | ok |
| 21 | "a pooler such as PgBouncer in transaction mode drops the session lock the migration relies on" | `migration_rules` (the lock): by default the lock is a transaction lock, held on another connection; a session lock only with `postgresql_transactional_lock(false)` | fixed page |
| 22 | the history is `flyway_schema_history`, row for row as Flyway keeps it, carried on both ways | `scripts/flyway-twins/run.sh` (Flyway 13.10.3 and this migrator, handed over at every step both ways: 1 passed, 108 scenario runs over the four databases) | ok |
| 23 | the history of an older release is moved on first start; its tables kept, with a row that lets its instances start but not migrate | `old_history` (4 passed) | ok |
| 24 | with `embed_migrations!`, a file added later is left out unless `build.rs` prints `cargo:rerun-if-changed=migrations` | experiment on `wallet-example` (SQLite): with the line, an added file is embedded (4 then 5 files) and a removed one dropped; without it, the added file is not (4) | ok |
| 25 | TLS is rustls; no OpenSSL; Mozilla's roots built in; the system's store not read | `cargo tree -p ekbatan --all-features -e normal -i openssl-sys` (and `native-tls`): not in the tree; `rustls-native-certs` only through the optional `redis` crate, not the database drivers; read `persistence/connect.rs:2137` (`webpki_roots`) | ok |
| 26 | the TLS table (`sslmode` names, defaults `prefer`/`preferred`, `require`/`required`, `verify-full`/`verify_identity`, `sslrootcert`/`sslca`) and "the default encrypts without checking the certificate" | `tls` (7 passed: PostgreSQL encrypted by default and with `require`, `verify-full` refusing a self-signed certificate, `sslrootcert`; MySQL and MariaDB over TLS 1.3 by default and with `required`) | ok |
| 27 | MySQL 8.4 with TLS off: "Migrations refuse that key, as Java's drivers do by default, so ... they can fail" | `tls`: "MySQL 8.4, migrations: as the app's - in without TLS at the first login"; read `ekbatan/ekbatan-core/src/test/resources/io/ekbatan/core/config/driver-settings.tsv:100,372` (Java's drivers' `allowPublicKeyRetrieval`) | fixed page |
| 28 | passwords are never printed; every `data_source_properties` value is treated as a secret | `ekbatan --lib debug_never_shows_the_password` (a property's value hidden too), `a_url_never_carries_a_login_or_a_secret`; `ekbatan/tests/config.rs` (`no_error_shows_the_password_in_any_format`) | ok |
| 29 | ekbatan installs no signal handler; every example that runs until stopped waits for SIGTERM and Ctrl-C | `grep tokio::signal ekbatan/src`: none; 14 example mains wait for `SignalKind::terminate` and `ctrl_c`; the 2 that don't (`wallet-service-pg`, `-async-pg`) run to their end; `axum-wallet-rest-sqlite` stopped by SIGTERM ran its stop (row 33) | ok |
| 30 | `jobs.stop()` waits `shutdown_max_wait`, cancels, waits as long again | `job_stop` (new, `PT1S`): an async job stopped in about 1s, a blocking one in about 2s; "Letting running executions finish. Will wait up to 2xPT1S." | ok |
| 31 | `shutdown_max_wait` is 30 minutes unless set | `axum-wallet-rest-sqlite` run with no setting, stopped: "Will wait up to 2xPT30M." | ok |
| 32 | a heartbeat every 10 seconds, dead after 6 missed | `job_stop` (new: `EKBATAN_HEARTBEAT_INTERVAL` 10s, `DEFAULT_MISSED_HEARTBEATS_LIMIT` 6; the log "Creating scheduler with configuration: threads=1, pollInterval=10s, heartbeat=10s, ...") | ok |
| 33 | the event jobs end on their own when the registry stops | `axum-wallet-rest-sqlite` run: "Stopping JobRegistry", both event jobs "execution finished", "JobRegistry stopped", within 0.11s | ok |
| 34 | a handler in the middle of a delivery finishes, or is cut off and delivered again | `handler_defaults` (new), as outbox #11 | ok |
| 35 | a blocking handler past its limit runs on, ignored | `handler_timeout` ("past its limit a call is given up on and its batch saved", blocking and async) | ok |
| 36 | OpenTelemetry's API only; nothing until an SDK is installed | `cargo tree -p ekbatan -e normal -i opentelemetry_sdk`: not a dependency | ok |
| 37 | the span and metric names are Java's | `telemetry`; read Java `ActionExecutor.java:81,192`, `EventHandlingJob.java:81-102` | ok |
| 38 | the spans (scope `io.ekbatan.core`: execute with name, principal, outcome, retry count; perform, persist, transaction per shard, event persist, repository; `ERROR` with the error) and the metrics (scope `io.ekbatan.events.localeventhandler`, five names, `handled` by outcome and handler) | `telemetry` | ok |
| 39 | the examples log with `tracing-subscriber` and `RUST_LOG` | `grep`: all 14 example mains | ok |
| 40 | `expired_postfailure` only after failing for the whole retention window, 7 days by default | `handler_defaults` (new: with a 1-hour window, given up on in its last try before the window ends, counted once under `expired_postfailure`, each earlier failure under `failed_retry`; the 7 days: an event 7 days 5 minutes old is `EXPIRED`, one 6 days 23 hours 55 minutes old is handled) | ok |
| 41 | `CRITICAL: Cross-shard action ... PARTIALLY COMMITTED!` and `ekbatan.shard.partial_commit_failure` | `partial_commit_span` (new); `partial_commit`; `logs` | ok |
| 42 | the framework's time columns: `TIMESTAMP` (PostgreSQL), `DATETIME(6)` (MySQL, MariaDB), UTC text (SQLite); the examples' databases run with `TZ: UTC` | read the examples' `V0001__eventlog.sql` for each database; `TZ: UTC` in all 14 `compose.yaml`; `dbs-zone` tests (13 passed) | ok |
| 43 | not on crates.io yet | as getting-started #6 | ok |
| 44 | no Kafka client, no Avro or Protobuf encoding in the service | `cargo tree -p ekbatan --all-features -e normal`: no `rdkafka`, `apache-avro`, `prost` | ok |
| 45 | the Redis lock takes one server or a primary with replicas, not Cluster or Sentinel | `redis_locks` was not run here; read `keyed_lock/redis.rs:109-110` and `Cargo.toml:108-114` (no `cluster` or `sentinel` feature) | ok |
| 46 | keyed locks are not re-entrant | `keyed_lock_connections` (new: the holder asking again gets `None`) | ok |
| 47 | `Schedules::daily` and `cron` follow the machine's zone (`TZ`, else the system's); `*_in_zone(ZoneId::utc())` does not | probe, one process per setting: `TZ` unset gives the system's zone, `TZ=Asia/Tokyo` Asia/Tokyo, `TZ=UTC` UTC; `daily_in_zone`/`cron_in_zone(utc)` UTC in each | ok |
| 48 | a changed daily or cron schedule moves the next run at start; a fixed delay only ever earlier | `cargo test -p db-scheduler --lib check_for_new_execution_time` (daily moved both ways; 24h delay: not moved, 1 min: moved earlier) | ok |
| 49 | no sharding strategy of your own | probe `api_names_compile`: a `match` on `ShardingStrategy` with only `NoSharding` and `EmbeddedBits` compiles outside the crate | ok |
| 50 | a panic in a job or handler counts as a failure: the job's next slot is scheduled, the delivery retried | `job_panic` ("a panicking job runs again"; "a panicking handler: its delivery is Failed, attempts 1, retried later") | ok |

## Models and entities

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | a model has dates (`created_date` required); an entity has none | `model_rows` (new); compile-fail probe: `no method named created_date found for struct NotificationBuilder` | ok |
| 2 | `create_wallet` sets version 1 and attaches the creation event | `actions` (create); `wallet-service-pg` run line 2 ("version 1") | ok |
| 3 | `close` on a closed wallet: no event, still staged, written at the next version, an action row with no event | `actions` ("close twice": version 4, "one WalletClosedEvent, and one action row with no event") | ok |
| 4 | a getter per field (`balance()` gives `&Decimal`); the fields become private; `Clone`, `Debug`, `PartialEq` | `model_rows` (new) compile check; `wallet-example` doc test `compile_fail` (`E0616`) | ok |
| 5 | equality ignores attached events: a wallet read back equals the one written | `shard_reads` (`assert_eq!(found, [here, there])`, `here` built with its creation event) | ok |
| 6 | the builder's methods: `id`, `state`, `version`, `with_initial_version`, `increase_version`, `copy_base` on both; dates and events on a model only | `model_rows` (new) compile check; the compile-fail probe of #1 | ok |
| 7 | `build()`: a missing field is `Error::Invalid` naming it (`balance cannot be null`); version below 1 refused; dates cut to microseconds; `updated_date` defaults to `created_date` | `model_rows` (new) | ok |
| 8 | `updated_date` is not moved on update | `model_rows` (new: after a deposit, the same `updated_date`) | ok |
| 9 | `copy()` keeps events: `deposit(a)?.deposit(b)?` carries two; a wallet read back carries none | `model_rows` (new; and the two events written by one action) | ok |
| 10 | `#[model_event]` derives `Clone`, `Debug`, serde with camelCase names | `model_rows` (new: `an_event_is_serde_with_camel_case_names`) | ok |
| 11 | `validate` runs last, on a new value, on a change and on a row read back | `model_rows` (new: a change to a blank recipient refused; a row inserted with one refused when read) | ok |
| 12 | setting a field in place does not compile | `wallet-example` doc test `compile_fail` (`E0616`) | ok |
| 13 | the event's `model_id` and `model_type` come from the model it is attached to | `actions` (event rows' `model_id`, `model_type`) | ok |
| 14 | two event structs with one name are refused when the second is written | `event_persister_ported` (`should_reject_different_event_classes_with_same_simple_name`) | ok |
| 15 | the payload: `modelId`, `modelName`, then the fields in order, camelCase, decimals as JSON numbers with their digits, UUIDs and `Instant`s as text; Java's bytes | `exact_event_json`; `events_twins` | ok |
| 16 | MySQL's event log columns are text because its `JSON` type reads `10.00` back as `10.0` | `mysql_json_column` | ok |
| 17 | bytes, `NaiveDateTime`, `NaiveTime`, `DateTime<FixedOffset>` and durations (`PT1.5S`) are written as Java writes them | `duration_events`; `events_twins` | ok |
| 18 | every update carries `WHERE version = ?`; `Error::StaleRecord` rolls back the action, which runs once more | `actions` (stale record); `action_rules` (new: run twice) | ok |
| 19 | the framework takes no row locks; the REST examples take a keyed lock for deposits | read: `FOR UPDATE` appears in `ekbatan/src` only in the migrator's history-table code (`migration/database/*.rs`); `axum-wallet-rest-async-pg/src/web.rs:4-6,151` | ok |
| 20 | `ShardedId::generate(shard)` packs the shard; reads route by the id alone | `shard_reads`; `ekbatan --lib an_id_keeps_its_shard_in_javas_layout` | ok |
| 21 | the compiler keeps a wallet id and a notification id apart | compile-fail probe: `error[E0308]: mismatched types` (`Id<Notification>` for `&ShardedId<Wallet>`) | ok |
| 22 | the ready-made reads leave out `DELETED` rows; a query of your own does not | `model_rows` (new: `find_by_id`, `get_by_id` (`NotFound`), `exists_by_id`, `find_all_by_ids`, `find_all`, `count`, `count_where`, `find_all_where`, `exists_where`, `find_one_where`; a query of its own returns it) | ok |
| 23 | there is no `delete` on a repository | compile-fail probe: `no method named delete found for reference &WalletRepository` | ok |
| 24 | states are written in capitals (`OPENED`); `GenericState` is `Active`/`Deleted` | `axum-wallet-rest-sqlite` run (`"state":"OPENED"`); read `ekbatan/src/domain/state.rs:8-17` (`ACTIVE`, `DELETED`) | ok |

## Adding a shard

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | the single-database example and its two-database twin differ by `ekbatan.toml`, `compose.yaml` and the test; no action, endpoint or model changed (the forced type and join aside) | `diff -r` of `axum-wallet-rest-async-pg` and `axum-wallet-rest-async-sharded-pg`: besides those, the crate's own name (`Cargo.toml`, `main.rs`, doc-test paths), the READMEs, and the forced type (`currency.rs`, `build.rs`, the repository's mapping) and the join query | ok |
| 2 | the shard is 14 bits of a version 7 UUID, in Java's layout | `ekbatan --lib an_id_keeps_its_shard_in_javas_layout`, `reads_the_shard_of_an_id_built_by_hand_the_way_java_builds_it`; read Java `ShardedUUID.java:11-16` | ok |
| 3 | `#[repository]` with no option is `NoSharding`: every row on the default shard | `repository_macro`; read `ekbatan-macros/src/lib.rs:1181` | ok |
| 4 | the blocking twin holds the same settings in YAML | read: `axum-wallet-rest-sharded-pg/ekbatan.yaml` and `axum-wallet-rest-async-sharded-pg/ekbatan.toml`, the same values | ok |
| 5 | the jobs and locks stay on the default shard; the Mexico member needs only `primary_config` | read the two files above; `cargo test -p axum-wallet-rest-async-sharded-pg` (2 passed) | ok |
| 6 | the migration visits both databases in config order and stops at the first failure, naming the shards done | as going-to-production #18 | ok |
| 7 | each database keeps its own event log; an event goes to the database of its row | `actions` ("wallet and WalletCreatedEvent row commit together on the wallet's shard"); the sharded example's test | ok |
| 8 | `"shardGroup": 1`; the row and its event only on the Mexico database; later calls find it by the id | `cargo test -p axum-wallet-rest-async-sharded-pg` (checks where each row landed) | ok |
| 9 | reads by id ask one database; `find_all`, `find_all_where`, `count_where`, `find_one_where` ask every shard at once, answers in shard order | `shard_reads` ("first shard first") | ok |
| 10 | a cross-shard action is refused with `Error::CrossShard` before anything is written | `actions` | ok |
| 11 | allowed: one transaction per shard; a failure rolls back its own; an error log naming them; the three span attributes | `partial_commit_span` (new: `partial_commit_failure` true, `committed_shards` "[0/0]", `failed_shard` "1/0"); `logs` | ok |
| 12 | group 0 to 255, member 0 to 63; `new` with a member above 63 stops the build; `of` returns an error | `ekbatan --lib coordinates_are_checked_as_javas_are`; compile-fail probe: `error[E0080]: evaluation panicked: member must be 0 or 63 or between them` | ok |
| 13 | `ShardingStrategy` is a closed list of two | as going-to-production #49 | ok |
| 14 | `unknown_shard_policy`: `USE_DEFAULT_SHARD` by default, `FAIL` refuses with `Error::UnknownShard` | `ekbatan --lib an_unconfigured_shard_goes_to_the_default_by_default`, `an_unconfigured_shard_is_refused_under_fail`; `ekbatan/tests/config.rs` (the default, `FAIL` read); `logs` ("an unknown shard: routed to the default") | ok |

## Actions

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | `perform` does not write; the executor opens the transaction after it returns | `action_rules` (new: a panic writes nothing); `actions` | ok |
| 2 | an error or a panic in `perform` leaves nothing to roll back | `action_rules` (new: the panic reaches the caller, no wallet, no row) | ok |
| 3 | on a stale record the whole action runs again from a fresh plan, reading the row again | `actions` ("retried from a new plan by default") | ok |
| 4 | `plan.add` returns the object unchanged; `plan.update` at its next version | read `action/plan.rs:25-44`; `model_rows` (new: version 2, then 3) | ok |
| 5 | `#[action]` writes `Action` for a `fn`, `AsyncAction` for an `async fn`; a blocking action runs in either executor | `action_macro`; `runtime_flavors` (new) | ok |
| 6 | params are a JSON object with camelCase keys; `#[action_params]` required; `{}` fine; a unit or tuple struct, an enum or `()` doesn't compile | `actions` ("params: written with Java's camelCase keys"); `ekbatan` doc tests (`action/params.rs`, 8 `compile_fail`) | ok |
| 7 | an unregistered action fails when run; so does staging a type with no repository | `action_rules` (new): `Error::Invalid("No action registered for class Unregistered")`; "No repository found for entity type: Notification." | ok |
| 8 | one id staged twice in one action is an error | `actions` ("one row staged twice: refused") | ok |
| 9 | two changes made on the model, staged once | `model_rows` (new: two events, one row change, version 3) | ok |
| 10 | an action must be `Send + Sync` | compile-fail probe: `Cell<u32> cannot be shared between threads safely` | ok |
| 11 | `Error::action(...)` and `action_error::<T>()`; `get_by_id` on a missing row is `Error::NotFound` | `actions` (`gave_up.action_error::<Flaky>()`); `model_rows` (new: `NotFound`) | ok |
| 12 | a stale record runs once more after 100 ms | `action_rules` (new: two tries, 100 ms to 1 s apart; measured 104 to 168 ms) | ok |
| 13 | `max_retries` counts retries; 0 or `no_retry()` turns it off | `action_rules` (new: 0 retries 1 try, 3 retries 4 tries, `no_retry` 1) | ok |
| 14 | `RetryOn::error::<E>()` matches that exact type anywhere in the chain of causes | `ekbatan --lib a_policy_matches_its_exact_type_anywhere_along_the_cause_chain`; `actions` ("app error: retried by type") | ok |
| 15 | `with_retry` replaces an earlier policy for the same kind, the default included | `action_rules` (new: one policy left, 4 tries) | ok |
| 16 | `default_execution_configuration(...)` sets every call's configuration | `action_rules` (new: with `no_retry` there, a stale action runs once) | ok |
| 17 | a repository's `add` inside `perform` is outside the transaction, kept on failure, no event | `action_rules` (new) | ok |
| 18 | an action run inside `perform` commits on its own, first, and stays if the outer one fails | `action_rules` (new: its wallet and event stay, no row for the outer) | ok |
| 19 | the blocking executor inside async code panics on a single-threaded runtime | `runtime_flavors` (new) | ok |
| 20 | two shards: `Error::CrossShard` naming two of them, before anything is written | `actions`; read `error.rs:33-36` (`first`, `second`) | ok |
| 21 | allowed: each shard commits on its own, a failure rolls back its own, logged as an error | `partial_commit`; `partial_commit_span` (new) | ok |
| 22 | a stale record on a later shard reruns the whole action, the committed part included | `action_rules` (new: run twice, the first shard's wallet written twice) | ok |

## Consuming events

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | fan-out writes one delivery row per handler and marks the event `delivered`; events with no handler are left | `local_event_handler_ported` (happy path; `zero_subscribers_for_event_type_leaves_events_available_for_later_fanout`) | ok |
| 2 | both jobs are distributed jobs: one instance runs each at a time, another takes over | `distributed_jobs` ("two instances, one due slot: one run"; "dead run ... revived") | ok |
| 3 | handling is off until `local_event_handler.handling.enabled` is true | `handler_defaults` (new) | ok |
| 4 | without it, every event is still written, `delivered = false` | `local_event_handler_ported` (events undelivered until fan-out) | ok |
| 5 | an `Err` is retried later | `local_event_handler_ported` (`flaky_handler_is_retried_until_it_succeeds`) | ok |
| 6 | `event_id` is the same on every retry | `handler_defaults` (new) | ok |
| 7 | the envelope carries the event, `event_id`, `action_name`, `action_params` as JSON text, `model_id`, `model_type`, `namespace` and the dates | `handler_defaults` (new: `a_handler_is_given_the_event_and_the_action_it_came_from`) | ok |
| 8 | a changed `name()` leaves the old rows failing until they expire; `aliases()` finds them | `handler_defaults` (new: `FAILED`, attempts 1, "No handler registered with name: old-name"; with the alias, the same `event_id` delivered) | ok |
| 9 | an alias only finds old rows; new rows use the new name | `ekbatan --lib with_handler_resolves_aliases_without_using_them_for_fanout` | ok |
| 10 | a name or alias used twice is refused when the registry is built | `ekbatan --lib with_handler_rejects_alias_that_duplicates_canonical_name`, `..._alias_collision_with_existing_lookup_name`, `..._name_collision_with_existing_alias` | ok |
| 11 | "within a poll interval (one second by default)" the handler runs | `handler_defaults` (new): from commit to handler 0.08 to 1.85 s (both jobs poll every second) | fixed page |
| 12 | the states `PENDING`, `SUCCEEDED`, `FAILED` (an `Err` or past the time limit), `EXPIRED` | `local_event_handler_ported`; `handler_timeout` | ok |
| 13 | retries wait 30 s, doubling, up to 5 minutes, until the retention window ends | `handler_defaults` (new: 30, 60, 120, 240, 300, 300, 300) | ok |
| 14 | the two limits are the settings `handling_max_backoff_cap` and `handling_retention_window` | `handler_defaults` (new: `PT1M` gives 30, 60, 60, 60; `PT2H` expires the row after two hours) | ok |
| 15 | the handlers of one batch run together, blocking ones too | `local_event_handler_ported` (`blocking_handlers_of_one_batch_run_side_by_side`) | ok |
| 16 | a panic is a failed delivery, retried; the rest of the batch is recorded | `job_panic`; `local_event_handler_ported` (`an_error_from_one_handler_does_not_discard_the_rest_of_its_batch`) | ok |
| 17 | each call has a time limit, 1 minute unless set; past it failed and retried; a handler's own `timeout()` wins | probe: a stuck async handler given up after 60.003 s, row `FAILED`, attempts 1, "timed out after PT1M"; `handler_timeout` ("a handler's own limit wins") | ok |
| 18 | an event type nobody handles is never fanned out; added later, old events are fanned out, those past retention expired | `local_event_handler_ported` (zero subscribers; `event_past_retention_is_expired_without_invoking_handler`) | ok |
| 19 | rows with no event: `model_id`, `event_type`, `payload` null | `model_rows` (new) | ok |
| 20 | Java's transforms skip updates and rows with no event | read Java `OutboxRecords.java:106-107` (only `op` `c` and `r`), `OutboxToAvroTransform.java:191-193` (no `event_type`: dropped) | ok |
| 21 | the readers: `ActionEvent::from_message`, `from_avro` with `read_avro_payload` and `record_to_json`, `from_protobuf` | `ekbatan-action-event` tests (json, avro, protobuf, docs_examples) | ok |
| 22 | Avro record `<namespace>.avro.<EventType>`; Protobuf package `<namespace>.proto`; the Avro settings' names | read Java `OutboxToAvroTransform.java:48-49,61`, `OutboxToProtobufTransform.java:72,181`; the class's package `io.ekbatan.events.streaming.debeziumsmt.avro` | ok |
| 23 | a replayed saga step: the unique marker refuses the second, its credit rolls back | as sagas #7 | ok |
| 24 | a handler can run another action through the executor | `local_event_handler_ported` (`widget_handler_chains_into_note_action_and_note_handler_writes_audit_entry`) | ok |
| 25 | `axum-wallet-rest-async-pg` and `job-worker-pg` run the handler end to end, with a test that waits for its rows | `cargo test -p axum-wallet-rest-async-pg` (2 passed), `-p job-worker-pg` (passed) | ok |

## Wiring a service

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | `${VAR:-default}` fills in; `${VAR}` missing is an error; a quoted TOML placeholder reads as a number | `ekbatan/tests/config.rs` (`environment_variables_fill_in_with_defaults_and_escapes`, `a_fallback_is_used_when_the_variable_is_unset_or_empty`, `toml_placeholders_fill_numbers_and_flags_as_their_type`) | ok |
| 2 | "`url` is `postgres://`, `mysql://`, `mariadb://` or `sqlite://`... No other form is read" | probe (a config file per URL): `postgresql://` read as PostgreSQL too; `jdbc:postgresql://`, `pg://` and `host=... dbname=...` refused | fixed page |
| 3 | JDBC URLs refused; a URL with a login or a secret refused | `ekbatan/tests/config.rs` (`a_jdbc_url_in_a_file_is_refused_naming_rusts_form`, `any_other_url_in_a_file_is_refused_listing_the_forms_read`); `ekbatan --lib a_url_never_carries_a_login_or_a_secret` | ok |
| 4 | keys in camelCase, kebab-case or snake_case; an unknown key is an error naming it | `ekbatan/tests/config.rs` (`kebab_snake_and_camel_keys_are_one_key`, `mistakes_are_named_by_path_never_by_value`) | ok |
| 5 | YAML or JSON too, by the extension | `ekbatan/tests/config.rs` (`a_json_file_is_read`, the YAML cases); `config_file` | ok |
| 6 | migrations by Flyway's names and rules, on the app's connections | `migrations` ("Java's files applied on both shards") | ok |
| 7 | shards migrated in turn; the first failure stops, the log names those done | as going-to-production #18 | ok |
| 8 | an applied file edited, renamed or deleted is refused; `repair()` | as going-to-production #19 | ok |
| 9 | the database is locked while migrated: one migrates, the others wait | as going-to-production #15 | ok |
| 10 | `build.rs` and `cargo:rerun-if-changed=migrations` | as going-to-production #24 | ok |
| 11 | the MySQL and MariaDB examples name `wallet_eventlog`; `V0000` creates it, `V0001` puts the tables in it | read the examples' `migrations/` and `ekbatan.toml` | ok |
| 12 | `from_sharding_config` opens no connection yet | `pool_health` (`nothing_is_opened_ahead`) | ok |
| 13 | an unregistered action fails with `Error::Invalid("No action registered for class ...")` | `action_rules` (new) | ok |
| 14 | the namespace is dot-separated names of letters, digits and underscores; a hyphen and an empty one refused | `ekbatan --lib namespace_is_dot_separated_identifiers`; probe: a name starting with a digit refused (`1wallet`, `example.1wallet`); `actions` ("hyphenated namespace: refused") | fixed page (each name starts with a letter or underscore) |
| 15 | the examples' jobs pool is 5, the lock pool 30 | as going-to-production #2 | ok |
| 16 | the event jobs use the primary pools | read `local_event_handler/jobs.rs:381` (`database_registry.primary(shard)`) | ok |
| 17 | `jobs.start()` writes a row per job, then checks each has its row: a missing table or a read-only pool fails it | `distributed_jobs` ("table gone: start() failed"; "a pool that may only read: start() failed, naming the job") | ok |
| 18 | two services on one `scheduled_tasks`: one's events are never handled | `jobs_schema` | ok |
| 19 | ekbatan installs no signal handler; both examples wait for SIGTERM or Ctrl-C | as going-to-production #29 | ok |
| 20 | `shutdown_max_wait` 30 minutes unless set; `stop()` waits, cancels, waits again; a cancelled slot runs again once its heartbeat is a minute old | as going-to-production #30 to #32; `distributed_jobs` (dead run) | ok |
| 21 | the examples don't close the lock and jobs pools; a `ConnectionProvider` clone shares its pool | read `axum-wallet-rest-async-pg/src/app.rs:138-140`, `job-worker-pg/src/app.rs:124-126`, `persistence/connection.rs:11-13` | ok |
| 22 | a dropped lease is released; `max_hold` frees a lock never released; `try_acquire` gives `None` when the key stayed taken | `keyed_locks` ("dropped lease: lock freed"; "never released: freed by max_hold"; the waiter times out) | ok |

## Your first action

| # | claim (short) | proof | result |
| --- | --- | --- | --- |
| 1 | `model_id` and `model_type` come from the wallet the event is attached to | `actions` | ok |
| 2 | the params are saved on the same row, as JSON | `actions` (params written and read back) | ok |
| 3 | times are stored as given, never shifted | `dbs-zone` tests (13 passed) | ok |
| 4 | `build.rs` starts a throwaway database in Docker; building needs Docker, not on SQLite | `DOCKER_HOST` pointing nowhere: `wallet-service-pg`'s build script fails ("can't start the database (is Docker running?)"), `axum-wallet-rest-sqlite` builds | ok |
| 5 | the generated file is not committed, and is made again when a migration changes | `git ls-files`: each `src/schema.rs` is the 4-line `include_schema!` stub; the build script prints `cargo:rerun-if-changed=migrations` (its output in the failed build above) | ok |
| 6 | the repository's ready-made methods, for both APIs | `model_rows` (new); probe `api_names_compile` | ok |
| 7 | a row that cannot make a valid model is refused when read | `model_rows` (new) | ok |
| 8 | `ApiError`: `NotFound` 404, `Invalid` 422, a stale record 409 | `cargo test -p axum-wallet-rest-async-pg` (422 and 404); read `src/web.rs:111-113` | ok |
| 9 | `cargo run -p wallet-service-pg` prints the seven lines shown | as getting-started #7 | ok |
| 10 | the balance reads back `35.5000`: the column is `DECIMAL(19, 4)` | the run above; the migration | ok |
| 11 | three actions, three rows; the refused deposit left none; the version up by one with each change | `cargo test -p wallet-service-pg` (2 passed: version 3 after three changes, the refusal's text); `action_rules` (new: a failed action leaves no row of its own) | ok |
| 12 | the test support runs `perform` on a fresh plan and writes nothing; `execute_err`, `assert_fails_with` | `action_spec` | ok |
| 13 | each example has a test; it needs Docker, except on SQLite | the examples' tests above; `axum-wallet-rest-sqlite`'s with no Docker | ok |

## Counts

213 claims checked: 203 ok, 10 fixed page, 0 fixed code, 0 for the user.

## For the user

None.

## Judgement calls

- **Third-party behaviour is not listed.** PgBouncer dropping session locks, SQLite's `wal` mode
  over a network file system, Debezium's topic names and `skipped.operations`, Kubernetes' 30
  seconds, tokio's runtime waiting for blocking threads at exit, and the Java drivers' default for
  `allowPublicKeyRetrieval` are facts about other software. The pages' wording of them was left
  as it is. The alternative, running each (a PgBouncer, a network file system), was out of
  proportion.
- **`ConcurrencyLimitLayer`: both router shapes measured, both written.** The page said none was
  refused. That holds only for a router with no state; the examples' shape (`with_state`, then
  the layer) keeps a count per route. The page now gives both numbers. The alternative, one
  sentence about the examples' shape only, would leave the stateless case unexplained.
- **The outbox's "an action cannot do one half without the other"** was fixed along with the
  dual-write page's sentence, though it can be read as a statement about staging only: both now
  say the same thing, and neither contradicts `actions.md`.
- **The namespace rule** was fixed on the page, not in the code: the code's rule (each name
  starts with a letter or underscore) is a package name's, which is what the namespace becomes.
- **The sharded twin's differences** were counted as ok: the extra ones are the crate's own name,
  the README, and the forced type and join query the page names in its parenthesis.
- **`e2e.sh`** (the whole Debezium and Kafka pipeline) was not run; `streaming_twins` and the
  reader crate's tests ran instead, and the transforms' names and settings were read in Java.
- **Probes not kept**: the 60-second handler limit and the 30-second pool wait (too slow for the
  suite; `handler_timeout` and `a_wait_that_runs_out_names_pool_timeout` cover the rule with short
  settings), the schedule zones (one process per `TZ`), the names check (the docs-check crate now
  checks every `ekbatan::` path the pages' snippets name), the config-file URL forms (`ekbatan/tests/config.rs` already
  covers the refusals), and the compile-fail probes.
- **Kept tests on SQLite only** where the rule does not depend on the database and another test
  already runs it on all four (`handler_defaults`, `runtime_flavors`, `job_stop`); the rest run on
  all four.
- **"Every snippet on this page comes from an example"** was not counted as a claim: the snippets
  are trimmed from the examples' code, not copied line for line.
