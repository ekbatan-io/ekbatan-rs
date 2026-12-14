# Ledger

## Done (from the design sketch, tested on PostgreSQL 17, MySQL 8.4, MariaDB 11.8)

- Connections like Java: `DataSourceConfig`, `ConnectionProvider` (a bb8 pool of Diesel
  connections since EKB-0045, lazy like Hikari's `initializationFailTimeout = -1`), `Connection` (held; drop returns it, `evict` closes it),
  `Transaction` (a connection with `BEGIN`; dropped unended, its connection is closed),
  `TransactionManager` (primary + secondary pools per shard), `DatabaseRegistry`.
- `Db` (jOOQ's `DSLContext`): runs Diesel queries (typed against schemagen's `table!`s) on a pool
  or a held connection: `load`, `get_result`, `get_optional`, `execute`, and `with_connection` for
  a statement that differs by database (`ON CONFLICT DO NOTHING` / `INSERT IGNORE`, `RETURNING`).
  UUIDs go to MySQL/MariaDB as text (`DbUuid`). (sea-query until EKB-0045.)
- `Repository` (was `ModelRepository`): selectors `db`, `dbs`, `readonly_db`, `readonly_dbs`, `tx_db`,
  `tx_db_else_db` (refuses a transaction on another shard), and Java's methods with Java's SQL:
  `add` / `add_all` (one multi-row INSERT; `RETURNING` on PostgreSQL and MariaDB, the model as
  given on MySQL), `update` (version check; `RETURNING` on PostgreSQL, `next_version` on
  MySQL/MariaDB), `update_all` (ONE statement: `UPDATE ... FROM (VALUES ...)` on PostgreSQL,
  `UPDATE ... JOIN (SELECT ... UNION ALL ...)` on MySQL/MariaDB), the `_no_result` variants,
  `find_by_id`, `get_by_id`, `find_all_by_ids` (per shard; `= ANY(?)` on PostgreSQL),
  `find_all`, `exists_by_id`, `count`, `count_where`, `find_one_where`, `find_all_where`,
  `exists_where`; a private `not_deleted()` like Java's. Batches on two shards are refused
  (`CrossShard`).
- `UnknownShardPolicy` (`UseDefaultShard`, the default, or `Fail`), as in Java and Python;
  `effective_shard`, also used by `tx_db`.
- `ShardedId` in Java's bit layout; `DbUuid`.
- Model layer (item 2): `Model` / `Entity` / `Persistable` / `ModelEvent`, `ModelBase` and
  `EntityBase` (id, state, version, dates; events on models, left out of equality), their
  builders (Java's "x cannot be null" errors, dates cut to microseconds, `updated_date` defaults
  to `created_date`); `Id<M>` and `ShardedId<M>`; `GenericState`. Macros in `ekbatan-macros`:
  `#[model]` / `#[entity]` (adds `base`, writes `<Name>Builder`, `copy()`, `next_version()`,
  an optional `validate = path`), `#[model_event(Model)]` (serde, Java's camelCase names).
  `ShardingStrategy` (`NoSharding`, the default: one shard, `dbs()` = default only;
  `EmbeddedBits`), and `ShardKey` resolves through it. One `Repository` trait serves models and
  entities (Java's `ModelRepository` / `EntityRepository` differ only in the persistable).
- Actions (item 3): `Action` (plan passed in), `ActionPlan` / `PersistableChanges` (one row
  staged once), `ActionRegistry`, `RepositoryRegistry` (type-erased dispatch to each type's
  repository), `ActionExecutor` (fresh plan per attempt, group by shard, refuse cross-shard
  unless allowed, one transaction per shard with the event rows, partial-commit alarm, retries
  by `RetryOn`), `ExecutionConfiguration` / `RetryConfig`, Java's namespace rule. Test support:
  `ActionSpec`, `ActionAssert`. Example: Java's four actions.
- Event log (item 4): `EventPersister`, `SingleTableJsonEventPersister` (one row per event, one
  row with no event when none), `EventEntity`, `EventEntityRepository` on `eventlog.events`;
  `ekbatan::json` writes params and payloads as Jackson does (numbers in Java's forms), checked
  against Java's recorded output; `Id` / `ShardedId` as `{"id":...,"value":...}`.
- Migrations (item 5): `migration::Migrator` (Java's `FlywayMigrator`) on sqlx's migrator:
  Flyway file names, per-shard targets, no-transaction files, `embed_migrations!`. Example:
  Java's migration files per database; tests migrate with it. Since EKB-0069 the framework
  decides what runs, as Flyway does: Flyway's checks, older releases, repeatable migrations,
  `repair()`, and the lock on MariaDB (docs/MIGRATOR-LEDGER.md). Since A2 (EKB-0103..,
  2026-12-13) it is Flyway 13.10.3 on the app's own drivers: Flyway's history table, checks,
  commands, lock and messages, the old history moved over on first start, sqlx gone
  (docs/FLYWAY-LEDGER.md). The messages keep Flyway's words only where they are true here: the
  builder's setting names, `Database: postgres://********`, no "Environment" line (the user's
  direction, 2026-12-13; EKB-0144..0145).
- Code generation (item 6): `ekbatan-schemagen` from `build.rs` (Docker, migrations, reflect,
  write `$OUT_DIR/schema.rs`), `ekbatan::include_schema!()`, `ForcedType`. The example's schema
  is generated now.
- Configs (item 7): `ShardingConfig` / `ShardGroupConfig` / `ShardMemberConfig`,
  `EkbatanConfig` (Java's `ekbatan:` section from a YAML, TOML or JSON file or a parsed tree,
  `${VAR}`), `DataSourceConfig::from_url` (`from_jdbc_url` before EKB-0141), `dataSourceProperties` (named as sqlx named them, kept since A2), Java's
  checks, `DatabaseRegistry::from_sharding_config`, `Migrator::targets`.
- Distributed jobs and keyed locks (item 9): `distributed_jobs` (`JobRegistry` on the
  `db-scheduler` crate, as Java's on db-scheduler: each job a recurring task on
  `scheduled_tasks`, db-scheduler's schedules and `ExecutionContext`; `build_manual` for tests;
  `JobsConfig`), `keyed_lock` (in-process, PostgreSQL advisory, MySQL/MariaDB `GET_LOCK`, and
  Redis behind the `redis` feature since EKB-0076, the same lock as Java's and Python's since
  EKB-0077). The first version had its own claim code; db-scheduler port layer 13
  replaced it (`db-scheduler/docs/LAYER-13.md`). Since EKB-0074 the locks match Java and Python
  where it matters: a pooled connection never holds a lock, PostgreSQL's timeout read by its code,
  MySQL's short waits asked once, Java's argument checks, `Error::Lock`, logged release failures
  (docs/LOCKS-LEDGER.md).
- Local event handler (item 8): `EventHandler` / `EventEnvelope` / `EventHandlerRegistry`,
  `EventFanoutJob`, `EventHandlingJob` (backoff, retention, expiry),
  `EventNotificationRepository` on `eventlog.event_notifications`, `LocalEventHandlerConfig`.
- Wallet example: schema (hand-written, as schemagen would write it), repository with custom
  queries, tests on the three databases; connection experiments.

## Plan

Java (`../ekbatan`) is the reference; Python (`../ekbatan-py`) shows how a port settled each
question. One item at a time; each is tested (on PostgreSQL, MySQL and MariaDB when it touches
the database), linted, and committed before the next starts.

| # | Item | Java / Python reference | Status |
|---|---|---|---|
| 1 | Clock: `Clock`, `SystemClock`, `VirtualClock` (frozen / skewed / real time); UTC, microseconds | `ekbatan-test-support` `VirtualClock`; py `clock.py`, `time.py` | done (EKB-0005) |
| 2 | Model layer: `Model` / `Entity`, builders, `ModelEvent`; the `#[model]`, `#[entity]`, `#[model_event]` macros; entities; sharding strategies (`NoShardingStrategy`, embedded bits) | `domain/`, `repository/`, `shard/`; py `domain.py`, `repository.py`, `sharding.py` | done (EKB-0006) |
| 3 | Actions: `Action`, `ActionPlan`, `ActionExecutor` (persist plan and events in one transaction per shard, retries on stale records, cross-shard check), `ActionRegistry`; action test support (`ActionSpec` / `ActionAssert`) | `action/`, `ekbatan-test-support`; py `action/`, `testing.py` | done (EKB-0007) |
| 4 | Events: event log tables, `EventPersister` (single-table JSON), event serialization byte-compatible with Java's | `action/persister/event`, `ekbatan-action-event-json`; py `events/`, `_json.py` | done (EKB-0007) |
| 5 | Migrations: framework tables per database, the app's own migrations | Flyway; py `migrations.py` (yoyo) | done (EKB-0008; as Flyway decides, EKB-0069) |
| 6 | Code generation: schemagen from a test database with the migrations applied | jOOQ codegen; py `schemagen/` | done (EKB-0009) |
| 7 | Configs: config files, data-source properties, sharding config, credentials redaction | `config/`; py `config.py`, `config_files.py` | done (EKB-0011); as good as Java's and Python's (EKB-0095, EKB-0096; `docs/DB-CONFIG-LEDGER.md`); YAML and TOML files (EKB-0097, EKB-0098); the URL under `url`, as Python's (EKB-0138..0140); Rust's URL forms alone, `sqlite://` for SQLite, `from_url`, no `driverClassName` (EKB-0141..0143) |
| 8 | Local event handler: listen to our own events | `ekbatan-events/local-event-handler`; py `events/` | done (EKB-0014) |
| 9 | Distributed jobs and keyed locks (locks on a held `Connection`, own pool) | `ekbatan-distributed-jobs`, `concurrent/`; py `distributedjobs/`, `locks/` | done (EKB-0012, EKB-0013; on the db-scheduler crate since EKB-0066; locks as Java's and Python's, EKB-0074; Redis lock, EKB-0076, sharing Java's and Python's lock since EKB-0077) |
| 9b | Blocking and async APIs side by side: `ekbatan::blocking` (`Action`, `ActionExecutor`, `Repository`, `Db`, `Transaction`, locks, jobs, handlers, `ActionSpec`) and `ekbatan::aio` (`Async*`) | py sync API and `ekbatan.aio` | done (EKB-0015..0017) |
| 10 | OpenTelemetry tracing and metrics | `TRACER` spans; py `_tracing.py`, `_metrics.py` | done (EKB-0019) |
| 11 | Example apps (`ekbatan-rs-examples`), web framework integration | `ekbatan-examples`; `ekbatan-py-examples` | done (EKB-0022..0027) |
| 12 | Docs, website, GitHub Actions (CI on the three databases, dependency checks, release) | `docs/`, `website/`, `.github/` in both | in progress (see below) |
| 13 | The database layer on Diesel: typed queries like jOOQ's, no Hibernate-like behaviour (the user's decision, 2026-12-05) | jOOQ | done: switch (EKB-0045), docs (EKB-0046), the full check (step 10, CI all green, EKB-0080); ledger `docs/DIESEL-REWRITE.md` |

## Differences from Java to keep in mind

- MariaDB UPDATE has no `RETURNING`, so `update` there gives back `next_version()` (Java's
  jOOQ path asks for `RETURNING`).
- `find_all_by_ids` on MariaDB uses `IN (...)` (Java checks only MySQL; jOOQ rewrites the rest).
- `#[repository]` (EKB-0036) gives a repository its databases, as Java's `super(...)` call does;
  the row mapping (`from_record` / `to_record`) stays hand-written, as in Java's subclasses.
- A config file gives a datasource's URL under `url`, as Python's does, not Java's `jdbcUrl`,
  which is refused (the user's decision, 2026-12-13; EKB-0138..0140).
- Only Rust's URL forms are read, in code and in files: `postgres://` (or `postgresql://`),
  `mysql://`, `mariadb://`, `sqlite://<path>`, and in code PostgreSQL's `key=value` string. A JDBC
  URL is refused as the Java port's form, as Python refuses it, and Java's `driverClassName` as
  an unknown key. A Java `ekbatan:` section loads once its datasources are Rust's: `url` for
  `jdbcUrl`, `postgres://` for `jdbc:postgresql://`, no `driverClassName` (the user's decisions,
  2026-12-13; EKB-0141..0143).
- Placeholders are the shell's, as Docker Compose reads them: `${NAME}`, and `${NAME:-fallback}`
  with the fallback used when the variable is unset or empty. Spring's `${NAME:fallback}`, which
  Java reads, is refused with a message naming the shell's form (the user's decision,
  2026-12-14; EKB-0148..0150).
- Judgement calls for the user are in `docs/DECISIONS-TO-REVIEW.md`.

## Item 11: examples (ledger)

Standalone apps under `ekbatan-rs-examples/`, each its own crate importing only `ekbatan` and
what its `Cargo.toml` names; workspace members but not default members (they share the lock
file, so the 2-week pins hold for them, while `cargo test` at the root stays the framework's).
Web framework: axum. Each example: README, migrations, `ekbatan.toml` (`ekbatan.yaml` in
`axum-wallet-rest-sharded-pg`), schema generated in `build.rs`, and a test against real
databases.

| # | Example | Status |
|---|---|---|
| 11a | `axum-wallet-rest-pg`: REST service (async), keyed lock on deposit, event handler -> notification | done (EKB-0022) |
| 11b | `axum-wallet-rest-mysql`, `axum-wallet-rest-mariadb`: the same, per database, written by `sync-examples.py` | done (EKB-0022) |
| 11c | `axum-wallet-rest-sharded-pg`: two PostgreSQL servers, `MX` wallets on the Mexico shard, routing by id (Java's example; neither Java's nor Python's has a transfer endpoint) | done (EKB-0023) |
| 11d | `axum-wallet-saga-pg`: transfer as three event-chained steps, compensation, 202 | done (EKB-0024) |
| 11e | `job-worker-pg`: no HTTP, blocking jobs once per slot, clean shutdown | done (EKB-0025) |
| 11f | `wallet-service-blocking-pg`: start here, blocking API, plain `fn main` | done (EKB-0026) |
| 11g | `ekbatan-rs-examples/README.md` and a check that the per-database copies stay identical | done (EKB-0022, EKB-0027) |
| 11h | All 14 on `ekbatan.toml` (the user's choice, 2026-12-12), read with `EkbatanConfig::load`, the settings matched to the Java and Python twins and commented; each test reads the same file and checks its driver setting on a live connection; the wallet-service examples got a file too (DECISIONS-TO-REVIEW.md, "The examples read `ekbatan.toml`") | done (EKB-0100) |
| 11i | One example in YAML (the user's choice, 2026-12-12): `axum-wallet-rest-sharded-pg` reads `ekbatan.yaml`, laid out as Java's `application.yml`, with the same settings as its async twin's `ekbatan.toml` (DECISIONS-TO-REVIEW.md, "One example reads `ekbatan.yaml`") | done (EKB-0102) |

## Item 12: docs, website, GitHub (ledger)

The user's choices (2026-11-04): a public repo `ekbatan-io/ekbatan-rs`; a website with Astro,
like Python's; no release workflow yet.

| # | Piece | Status |
|---|---|---|
| 12a | Public repo, CI (lint, tests on the three databases, every example) | repo created and pushed (EKB-0028) |
| 12b | Website scaffold: Python's Astro project (same stack, its pinned npm versions), rebranded for Rust | done (EKB-0035) |
| 12c | Content: each topic as a `docs/` page and its website page, written together, from the Rust code | done (EKB-0035): 12 Learn + 27 Reference pages, each with its `docs/` twin |
| 12d | Deploy workflow (GitHub Pages; turning Pages on is a repo setting: ask) | written (EKB-0035); Pages not turned on yet |
| 12e | Dependency-check workflow (2-week rule, advisories) | done (EKB-0030); runs weekly on GitHub, green on 2026-12-08 |
