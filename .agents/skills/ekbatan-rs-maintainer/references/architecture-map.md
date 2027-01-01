# Architecture map

A refresher; `AGENTS.md` has the full layout, one line per module.

## Crates

| crate | what it is |
| --- | --- |
| `ekbatan` | the framework: domain, persistence, repositories, actions, events, locks, jobs, migrator |
| `ekbatan-macros` | `#[model]`, `#[entity]`, `#[model_event]`, `#[repository]`, `#[action_params]`, `#[action]` |
| `ekbatan-schemagen` | the app's `schema.rs` from a database with its migrations applied (jOOQ's codegen) |
| `db-scheduler` | the port of kagkarlsson/db-scheduler, under the distributed jobs |
| `ekbatan-action-event` | readers for the events Java's Kafka Connect transforms stream (JSON, Avro, Protobuf) |
| `ekbatan-test-support` | `VirtualClock`, `ActionAssert`, `ActionSpec` / `AsyncActionSpec` |
| `wallet-example` | the framework's own test domain and its tests on real databases |
| `ekbatan-rs-examples/*` | 16 standalone apps, a blocking and an async twin of each |

## One action, end to end

1. The caller runs an action through `ActionExecutor` (blocking) or `AsyncActionExecutor`
   (`action/aio/`, the engine; the blocking one waits on it).
2. `perform()` stages models and entities on the `ActionPlan` (`action/plan.rs`) and returns.
3. The executor opens one transaction per shard touched, writes the staged rows through each
   repository's `TableRecord` SQL, with the version check, then the event log rows
   (`action/event_persister.rs`: `eventlog.events`, Java's JSON), and commits. A stale version
   or a retryable error retries the whole action.
4. The local event handler (`local_event_handler/`): the fan-out job turns events into
   `event_notifications` rows per subscribed handler; the handling job calls each handler and
   records the outcome, with backoff and expiry. Both are distributed jobs.

## Where things are decided

| topic | code | the rules it keeps |
| --- | --- | --- |
| shards | `shard.rs`, `persistence/registry.rs` | `ShardedId` is Java's `ShardedUUID` bit layout; an unknown shard goes to the default with a WARN, or fails under `Fail` |
| connections | `persistence/connect.rs`, `config/data_source.rs` | bb8 pools, opened lazily (`minimum_idle` 0), TLS, several hosts, the session in UTC on MySQL/MariaDB |
| repositories | `repository/` | the ready-made methods; reads across shards ask every shard at once, answers in shard order |
| migrations | `migration.rs`, `migration/` | Flyway 13.10.3's rules and messages, `docs/FLYWAY-LEDGER.md` |
| locks | `keyed_lock/` | Java's lock key hash; SQL (advisory lock, `GET_LOCK`, a table on SQLite) and Redis (Redisson's format) |
| jobs | `distributed_jobs/`, `db-scheduler/` | one scheduler, each job a recurring task; the app calls `stop()` |
| JSON | `json/` | Jackson's text for times, bytes, durations and numbers |
| telemetry | `telemetry.rs` | Java's span and metric names and attributes |
