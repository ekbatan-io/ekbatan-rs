# Decisions to review

Judgement calls made while porting, for the user to confirm or overturn. Newest last.

## Items 3-4: actions and the event log (2026-11-03)

1. **The plan is a parameter.** Java binds `ActionPlan` in a `ScopedValue` and actions call
   `plan()`. Rust has no ScopedValue, so `perform(&self, plan: &mut ActionPlan, principal,
   params)`. Same for test support: `ActionSpec` hands a fresh plan in.
2. **Principal is `Option<&str>`** (Java's `Principal`, used only for `getName()`; Python uses
   `str | None` too).
3. **Errors and retry keys.** Java retries by exact exception class over the cause chain. Here
   a failure is `ekbatan::Error`; an app's own error goes in `Error::Action(Box<dyn Error>)`
   (`Error::action(e)`). `RetryOn::stale_record()` covers `StaleRecord` and `StaleRecords`
   (Java has one `StaleRecordException`); `RetryOn::error::<E>()` matches an `E` in the
   `source()` chain, outermost first, as Java walks causes.
4. **An event doesn't hold `modelId` / `modelName`.** Java's event constructor takes them; here
   the event log takes them from the model the event is attached to, and writes them first in
   the payload, as Java's JSON has them. Byte-for-byte the same payload; a Rust event struct is
   just its own fields.
5. **Staging the same row twice** returns `Error::Unexpected` with Java's message (Java throws
   `IllegalStateException`). `plan.add/update` return `Result`.
6. **Params are serialized once per attempt, before the transactions**, and refused if not a
   JSON object; Java checks inside each shard's transaction. Same outcome, earlier.
7. **JSON text matches Jackson's** for what was measured against Java's recorded output
   (`ekbatan/tests/fixtures`, from ekbatan-py's probe): 6000 doubles, 2008 decimals, 3000
   instants, and the probe event, byte for byte. Known gaps, left as they are:
   - `NaiveDateTime` (Java's `LocalDateTime`): chrono writes `.600`, Jackson `.6`. Use
     `Instant` (UTC everywhere).
   - Maps keep insertion order only if the app uses an ordered map (`IndexMap`); `HashMap`
     order is random, `BTreeMap` sorted.
   - Bytes: serde writes an array of numbers, Jackson base64.
   - Decimals with more than 28 digits or a negative scale (`1E+3`) can't be held by
     `rust_decimal`.
   - MySQL's JSON type stores numbers as doubles (`10.00` comes back `10.0`), so since EKB-0225
     the event log's columns are text there (Streaming readers, item 12); every database now keeps
     the digits.
8. **Decimal as a JSON number** needs rust_decimal's `serde-float` + `serde-arbitrary-precision`
   (exact, not a float), which turns on serde_json's `arbitrary_precision` for the whole build.
9. **Logging uses `tracing`** (already in the build through sqlx), at Java's levels and words.

## Item 5: migrations (2026-11-03)

1. **sqlx's migrator does the work** (agreed with the user), behind Java's `FlywayMigrator`
   shape: `Migrator::builder().with_targets(..).locations(..).migrate()`, one target per shard,
   stop at the first failure and log which targets were already migrated.
2. **Java's file names** (`V0001__eventlog.sql`), so Java's migration files copy over as they
   are. Only whole-number versions (sqlx keeps one integer): `V1_1__` / `V1.1__` are refused,
   as are repeatable (`R__`) and undo (`U`) files. (Changed 2026-12-08: repeatable files run; see
   "Migrations as Java's and Python's".)
3. **History table is sqlx's `_sqlx_migrations`**, not Flyway's `flyway_schema_history`: a
   database migrated by Java's Flyway is not seen as migrated here, and the other way round.
4. **Outside a transaction:** sqlx's first-line marker `-- no-transaction`, and Flyway's
   `V0005__x.sql.conf` with `executeInTransaction=false`; both work.
5. **`embed_migrations!("migrations/postgres")`** builds the files into the binary (with their
   `.sql.conf`), so an app ships without a migrations folder. The default location, as Java's
   `classpath:db/migration`, is the `migrations` folder.
6. **Tests now run one server per shard for MySQL/MariaDB**: their `eventlog` is a database per
   server, so two shards in one server would both try to create `eventlog.events` (Java's MySQL
   examples are unsharded). PostgreSQL keeps one server with a database per shard.

## Item 6: code generation (2026-11-03)

1. **Runs in the app's `build.rs`** (`ekbatan-schemagen`), as Java's Gradle build runs jOOQ's
   codegen: a Testcontainers database, ekbatan's `Migrator` into it, `information_schema`
   read, `$OUT_DIR/schema.rs` written, pulled in with `ekbatan::include_schema!()`. Not
   committed; regenerated when a migration folder changes (cargo `rerun-if-changed`), so
   **building the example needs Docker**, as Java's does. An IDE that runs build scripts
   (rust-analyzer) will start a container when the migrations change.
2. **Type rules follow Java's builds**: a MySQL/MariaDB `CHAR(36)` is a UUID (`DbUuid`) only on
   `id` and `*_id` columns (Java's forced type); MariaDB's `UUID` and PostgreSQL's `uuid` are
   always. Timestamps stay `NaiveDateTime` in the record (Java's records use `Instant`); the
   repository converts, as before. Project rules: `ForcedType` (regex on `table.column` and on
   the database type, both matched whole), as jOOQ's.
3. **JSON columns are refused for now** (no Rust type mapped; a `ForcedType` can name one).
   Java maps them to a Jackson tree.
4. **Left out**: `_sqlx_migrations`, `scheduled_tasks`, `flyway_schema_history`, and anything
   outside the default schema (so `eventlog.*`). `Table` / `TableRecord` are written only for
   tables with `id`, `version` and `state`; others get the column enum and the row struct.
5. **Proof**: the example's migrations give byte-identical modules from PostgreSQL, MySQL and
   MariaDB (`ekbatan-schemagen/tests/generate.rs`), equal to the schema that was hand-written
   before. The example generates from PostgreSQL.
6. The schemagen test starts the three databases one after another: started together on one
   runtime, MySQL's container timed out twice (alone it is ready in about 5s).

## Immutable models and entities (2026-11-03, asked by the user)

1. `#[model]` / `#[entity]` make the struct's own fields private and add a getter per field,
   with the field's declared visibility, returning a reference: `wallet.balance()` is a
   `&Decimal`. A value changes only through `copy()...build()`, as Java's `final` fields.
2. Inside the model's own module the fields are still reachable (Rust's privacy is per
   module); the module's methods take `&self`, so they can't change them either.
3. Proven by `compile_fail` doc tests on `Wallet` (assigning a field, reaching `base`) next to
   a positive one that differs only in that line.

## Item 7: configs (2026-11-03)

1. **Java's layout and keys** for the `ekbatan:` section (`namespace`, `sharding` with groups,
   members and named `configs`, `jdbcUrl`, `maximumPoolSize`, ...), kebab-case, snake_case or
   camelCase, with Spring's `${VAR}` / `${VAR:default}` / `$${`. Java's sharded example config
   reads as is (`ekbatan/tests/config.rs`). *(Overturned for the URL's key on 2026-12-13: it is
   `url`, and Java's file loads once its `jdbcUrl` is renamed; see "The URL's key is `url`".
   Later that day for its URLs and `driverClassName` too; see "Only Rust's URL forms". And on
   2026-12-14 for the placeholders, now the shell's `${NAME:-fallback}`; see "Placeholders in
   the shell's form".)*
2. **Which file formats: settled 2026-12-12, YAML and TOML beside JSON** (the user's choice; see
   "Config files in YAML and TOML" below). Before that: No YAML or TOML reader is in the build, and
   picking one is a new dependency. Today: a JSON file (`EkbatanConfig::load_json`), or any
   format the app parses into a `serde_json::Value` (`EkbatanConfig::from_tree`). Java's files are
   YAML; candidates: `serde_yaml` is archived; `serde_yaml_ng`, `serde_norway` and `yaml-rust2`
   are maintained forks/successors; `toml` is the standard TOML reader.
3. **`jdbcUrl` stays Java's** (`jdbc:postgresql://`, `jdbc:mysql://`, `jdbc:mariadb://`; sqlx's
   `postgres://` / `mysql://` too); the dialect comes from it, its query parameters become
   `dataSourceProperties`, and a login in it is refused, as Java's `JdbcUrlCredentials`.
   *(The key is `url` since 2026-12-13, the values read as before; see "The URL's key is
   `url`". Overturned later that day: only Rust's forms are read, and a JDBC URL is refused as
   the Java port's form; see "Only Rust's URL forms".)*
4. **`dataSourceProperties` are sqlx's names**, not the JDBC drivers': only names sqlx reads
   are accepted (`POSTGRES_PROPERTIES`, `MYSQL_PROPERTIES`), anything else refused by name.
   sqlx's PostgreSQL driver logs the value of a URL parameter it doesn't know, and Java treats
   every value as a secret. So Java's `ApplicationName` must be written `application_name`.
   *(Replaced 2026-12-13: every name goes to the driver; see "Driver settings go to the
   driver".)*
5. **Accepted and unused**: `driverClassName` (sqlx picks the driver from the URL) and
   `leakDetectionThreshold` (checked as Java checks it; sqlx has no leak detection), so Java's
   config files load unchanged. *(Since 2026-12-12 leak detection works: see "Database configs
   like Java's and Python's" below. Since 2026-12-13 `driverClassName` is refused as any unknown
   key is, as in Python; see "Only Rust's URL forms".)*
6. **Checks added beyond Java's**: the default shard must be a configured one; a group or a
   member twice is refused. `DataSourceConfig::validate` now runs when a pool is built.
7. `jobs` and `local-event-handler` are kept as read; items 8 and 9 read them. *(Since
   2026-12-12 their variables are filled in when the file is read, as Java and Python do.)*

## Item 9a: distributed jobs (2026-11-03)

1. **Our own scheduler, db-scheduler's way** (the user chose this over apalis; no Rust crate runs
   on PostgreSQL, MySQL *and* MariaDB with a once-per-slot claim). Kept db-scheduler's
   `scheduled_tasks` layout because it is proven and Java's example migrations have it - not to
   share it with Java (no sharing with Java is ever wanted).
2. **How it works**: one row per job; a claim is one `UPDATE ... WHERE version = ?`; heartbeats
   every 10s (Java's `EKBATAN_HEARTBEAT_INTERVAL`); dead after 6 missed (60s), then revived to
   run now; completion recorded only if the row is still the one this instance claimed.
3. **Schedules**: fixed delay, daily (UTC times), disabled. No cron (as the Python port).
4. **Proof**: two instances on one database, a 1s job for 8s: 8 runs, no slot twice, on all
   three databases (`wallet-example/tests/distributed_jobs.rs`), plus failure counting, dead
   revival, takeover (stale result not recorded, `fraction_dead` > 0.5), shutdown waiting for a
   running job, a missing table failing `start()`.
5. **Shutdown waits once** for `shutdown_max_wait` (Java's db-scheduler waits up to twice), then
   aborts the execution; its row is revived later, as after a crash.
6. A recurring job's row keeps its stored next time when its schedule changes between deploys
   (db-scheduler can reschedule on change; not done here).

## Item 9b: keyed locks (2026-11-03)

1. Java's `KeyedLockProvider` with leases and a `max_hold` watchdog: in-process (tokio mutex
   per key), PostgreSQL (`pg_advisory_lock` / `pg_try_advisory_lock`, `SET lock_timeout` for a
   bounded wait), MySQL and MariaDB (`GET_LOCK` / `RELEASE_LOCK`). Keys hashed as Java's
   `LockKeyHash` (first 8 bytes of SHA-256; hex for MySQL lock names). One
   `SqlKeyedLockProvider`, with Java's three names as aliases. (2026-12-08: the in-process one is
   kept on purpose although Java and Python dropped theirs; see "Keyed locks as Java's and
   Python's", item 1.)
2. **Not re-entrant.** Java's leases are re-entrant per thread; an async task has no thread of
   its own. Taking a key the same task holds waits like any other caller.
3. **Cancellation**: an acquire dropped mid-wait closes its connection (rather than returning it
   to the pool), so a lock the database grants late dies with the session.
4. A lease dropped without `release()` is released in the background. (2026-12-08: on a thread
   with no runtime, by closing its connection; see "Keyed locks as Java's and Python's", item 2.)
5. No Redis provider (Java has `ekbatan-keyed-lock-redis`): would be a new dependency; ask.
   (2026-12-08: the user asked for it; built, see "The Redis keyed lock provider".)

## Item 8: local event handler (2026-11-03)

1. Java's design as is: `EventFanoutJob` (undelivered events -> one `event_notifications` row
   per handler, events marked delivered, one transaction per shard) and `EventHandlingJob`
   (handlers run on due rows; backoff 30s doubling, capped at 5 min; retention window 7 days,
   expiring before a run or after a failure), both distributed jobs looping until the
   registry stops. Java's defaults for poll delays and batch sizes.
2. **A handler names its event type in Rust's type system** (`type Event = ...`) instead of
   Java's `eventType()` returning a class; the payload is read with serde, so the payload's
   `modelId` / `modelName` keys are ignored by the event struct (they are on the envelope).
3. **`ExecutionContext` gained `is_shutting_down()` and `sleep()`** (Java's
   `getSchedulerState().isShuttingDown()`), so looping jobs end when the registry stops.
4. A handler error is logged and retried. **Corrected 2026-11-04:** a handler that panics is
   now caught too and treated as a failed delivery (backoff, then expiry), as Java catches
   `Throwable`. This note used to say a panic stays uncaught and "the scheduler runs it again on
   its next slot"; that was wrong: an uncaught panic left the job marked running on its instance
   for good, with its heartbeat keeping the claim alive, so it never ran again until a restart.
   Found by a docs agent reading the code; proven by `wallet-example/tests/job_panic.rs` (the job
   ran once in 10 seconds instead of every 200 ms). Fixed for any job, too: a job that panics is
   a failed run, and its next slot is scheduled.
5. No metrics yet (Java counts fan-out and handling in OpenTelemetry): item 10.
6. `LocalEventHandlerConfig` reads `ekbatan.local-event-handler` (Java's keys; ISO-8601
   durations); `handling.enabled` is off unless set, as in Java. Wiring the jobs into a
   `JobRegistry` is the app's (Java's DI does it); the example shows it.

## Blocking and async APIs side by side (2026-11-04)

The user chose to wrap the async code (not a second, synchronous database driver), then
Python's naming, then explicit folders for both sides: `blocking` and `aio`.

1. **Where things are.** One folder per topic, as Java's packages (`domain`, `config`,
   `persistence`, `repository`, `action`, `keyed_lock`, `distributed_jobs`,
   `local_event_handler`, `json`). Inside a topic the two kinds sit side by side, as redis-rs
   keeps `aio` next to its sync code: `<topic>/blocking` and `<topic>/aio` (a file, or a folder
   when it holds more than one type). `ekbatan::blocking` and `ekbatan::aio` gather them, so an
   app imports from one explicit place; the twins are reachable only there. Test support:
   `ekbatan_test_support::blocking::ActionSpec` and `aio::AsyncActionSpec`.
   Public paths that moved: `RepositoryRegistry` is in `ekbatan::repository` (Java's package);
   the rest are also re-exported at the crate root as before.
2. **Why `blocking`, not `sync`**: Rust's usual word (`reqwest::blocking`, tokio's
   `spawn_blocking`); `sync` reads as `std::sync` (locks, `Arc`) and the `Sync` marker. `aio`
   is Python's name and redis-rs's. (`ekbatan::async` is impossible: a reserved word.)
3. **Names inside `blocking` are plain, `aio` ones carry `Async`**, as in Python, where the sync
   names are unprefixed.
4. **`AbstractRepository` (Java's name) is what a repository implements**: types, `registry`,
   `from_record`, `to_record`, `sharding_strategy`. `blocking::Repository` and
   `aio::AsyncRepository` are given to every `AbstractRepository`, so one repository serves
   both. A module that imports both method traits must say which one it means.
5. **Shared types with methods for both sides**: `DatabaseRegistry` (`primary`, `secondary`,
   `primaries`, `secondaries`, `close`) and `TransactionManager` (`begin`, `in_transaction`)
   have blocking methods (written in `blocking/`); `.as_async()` gives `AsyncDatabaseRegistry`
   / `AsyncTransactionManager` (Python's names) with the `.await` versions.
6. **One copy of every rule.** The async code is the engine; the blocking API waits on it. A
   blocking `Action`, `DistributedJob` or `EventHandler` *is* an async one too (blanket impls),
   so it registers in the same registries and runs in the same executor and jobs. The blocking
   `ActionExecutor` runs async actions too.
7. **Its own tokio runtime** (`blocking::runtime()`, multi-threaded, made on first use). A pool
   made outside any runtime is put on it. Blocking code inside an action, job or handler steps
   off the runtime thread (`block_in_place`) before waiting.
8. **Not for async code**: called from inside an async function the blocking API blocks that
   thread, and on a single-threaded runtime it panics, as `reqwest::blocking` does. Documented,
   not guarded.
9. **Still async only, run with `blocking::block_on(...)` from blocking code**: migrations
   (`Migrator::migrate`), `JobRegistry::start` / `stop`, `ConnectionProvider::acquire` /
   `close`, the event log and notification repositories' functions, and the event jobs'
   `drain_one_round`. Not the request path (Python's `aio` draws the same line). Say if you want
   blocking twins for any.
10. **The wallet example stays async** (`AsyncAction`, `AsyncRepository`), as it was written;
    `wallet-example/tests/blocking.rs` shows the blocking API end to end.
11. Always compiled; no cargo feature (it adds no dependency).

## Item 10: OpenTelemetry (2026-11-04)

1. **Java's telemetry, name for name**: spans under scope `io.ekbatan.core`
   (`ekbatan.action.execute` / `.perform` / `.persist`, `ekbatan.transaction`,
   `ekbatan.event.persist`, `ekbatan.repository` on batch inserts and updates) with Java's
   attributes, and the local event handler's five metrics under
   `io.ekbatan.events.localeventhandler` (`ekbatan.events.fanned_out`,
   `.notifications_created`, `.handled`, `.handler.duration`, `.delivery.lag`) with Java's
   `outcome` / `handler` values. A failed span gets status `ERROR` and an exception event. The
   list is in `ekbatan/src/telemetry.rs`.
2. **OpenTelemetry's API directly, not `tracing` spans.** Many Rust apps trace with the
   `tracing` crate and bridge to OpenTelemetry; that would make the span names and attributes
   depend on the bridge. Using the API (as Java and Python do) keeps them exact and needs no
   bridge. Logs stay on `tracing`. Say if you would rather have `tracing` spans.
3. **Only the API is a dependency** (`opentelemetry` 0.33.1, released 2026-10-09, so past the
   2-week rule; nothing else entered the lock file). It does nothing until the app installs an
   SDK, like Java's `GlobalOpenTelemetry`. The SDK (`opentelemetry_sdk` 0.33.1) is only a test
   dependency, with in-memory exporters.
4. **`ekbatan.action.retry.count` is set once, with the final count.** Java overwrites it per
   attempt; the Rust SDK keeps every value set, so per-attempt setting would export duplicates.
5. Instruments are asked for each time they are used, so a provider the app installs after
   building the jobs still counts (Java's are static).
6. The instrumentation scope version is the crate's version (Java uses its artifact's).
7. Tested on the three databases (`wallet-example/tests/telemetry.rs`): names, attributes,
   nesting, error status, retries (from a blocking action), cross-shard, both
   `in_transaction`s, and all five metrics. Not tested: the partial-commit attributes (they need
   a shard to fail after another committed); they are set next to the existing alarm log.

## Sharding: the last gaps to Java (2026-11-04)

Sharding itself was built with items 2-3 and 7 (`ShardIdentifier`, `ShardedId` in Java's
`ShardedUUID` bit layout, `NoSharding` / `EmbeddedBits`, `DatabaseRegistry` over many shards,
`UnknownShardPolicy`, the cross-shard refusal, one transaction per shard, scatter-gather reads,
`ShardingConfig`), tested on two shards on the three databases. A class-by-class check against
Java's `io.ekbatan.core.shard` found these missing, now added:

1. `ShardIdentifier::of(group, member)`, which refuses group > 255 or member > 63 at run time
   (Java's `of`), and `MIN_GROUP` / `MAX_GROUP` / `MIN_MEMBER` / `MAX_MEMBER`.
2. `ShardedId::instant()`: when the id was generated (Java's `ShardedUUID.instant()`).
3. `DatabaseRegistry::builder()` (`with_database`, `with_default_database`,
   `with_unknown_shard_policy`; the default is implicit with one database), plus
   `default_transaction_manager()` and `all_transaction_managers()`.
4. **Fix**: `unknownShardPolicy` in config now reads as Java's `UnknownShardPolicy.from` does:
   case, `_` and `-` ignored, blank is `USE_DEFAULT_SHARD`. Before, only `USE_DEFAULT_SHARD` and
   `FAIL` were accepted, so a config Java reads could fail here. (`FromStr` on
   `UnknownShardPolicy`.)

Not ported: Java's `ShardAwareId` interface (Rust's `ShardKey` trait plays its part).

## TLS via rustls (2026-11-04, the user's choice)

Found while building the MySQL example: sqlx was built with `tls-none`, so a password login to
MySQL 8.4 (its default `caching_sha2_password` needs TLS or an RSA exchange) failed, and no
database that requires TLS could be reached. Java gets both from its drivers (Connector/J and
MariaDB Connector/J encrypt by default); Python's PyMySQL does RSA through `cryptography`. The
user chose TLS via rustls.

1. sqlx's `tls-rustls` (ring, Mozilla's root certificates built in; no OpenSSL, no OS trust
   store). Every crate it needs was already in the lock file, at releases past the 2-week rule.
2. Settings as before, now honoured: `sslmode`, `sslrootcert`, `sslcert`, `sslkey` (PostgreSQL)
   and `sslmode`, `sslca`, `sslcert`, `sslkey` (MySQL, MariaDB) in `dataSourceProperties`.
   sqlx's defaults stay: `prefer` / `PREFERRED`, so TLS is used when the server offers it,
   without checking the certificate; `verify-full` / `VERIFY_IDENTITY` checks it.
3. No `mysql-rsa`: the `rsa` crate carries an unfixed advisory (RUSTSEC-2023-0071). So on
   MySQL 8.4+ with TLS turned off, a password's *first* login is refused; once the server has
   cached the password (after any TLS login), a plain login gets in. Tested.
4. Tested on the three databases (`wallet-example/tests/tls.rs`): password logins over TLSv1.3
   on MySQL 8.4 and MariaDB 11.8; PostgreSQL with TLS on encrypts under `require` and `prefer`,
   and `verify-full` refuses a self-signed certificate. No password appears in any error.

Also fixed in the same commit: EKB-0015's bulk rename had turned `Error::Action` (an app's own
error) into `Error::AsyncAction`; it is `Error::Action` again.

## Item 11: examples (2026-11-04)

1. **axum** for the HTTP examples: the usual Rust choice (from the tokio team). 0.8.9, past
   the 2-week rule; it and its crates were already in the lock file.
2. **Where they live**: `ekbatan-rs-examples/<name>`, each its own crate. Members of the root
   workspace (one lock file, so the 2-week pins cover them) but not default members: `cargo
   test` at the root stays the framework's; an example builds with `-p <name>`.
3. **The set** (Rust has one build tool, so no build-tool axis as Java and Python have):
   `axum-wallet-rest-{pg,mysql,mariadb}` (async), `axum-wallet-rest-sharded-pg`,
   `axum-wallet-saga-pg`, `job-worker-pg` (blocking), and `wallet-service-blocking-pg` (to
   come). The blocking API is shown by the worker and the start-here service, rather than a
   blocking twin of every HTTP example (Python has async twins of all of its).
4. **The MySQL and MariaDB copies are written** from the PostgreSQL one by
   `ekbatan-rs-examples/sync-examples.py` (`--check` fails when they drift), as Python's
   examples are. Only the URL scheme, the migrations, the schema generator's database and the
   test container differ; a copy's `migrations/` is its own.
5. **Logins in tests**: the MySQL and MariaDB examples log in as `wallet` with a password (an
   `init.sql` grants it every database, as Java's examples do, since the first migration
   creates `eventlog`). That is the path TLS (EKB-0021) opened.
6. **The sharded example follows Java's**: one wallet per shard, rows checked on each database.
   Neither Java's nor Python's sharded example has a transfer endpoint; the "cross-shard
   transfer answered 422" line in Python's examples index matches no code.
7. **Logging**: the examples print `tracing` logs with `tracing-subscriber` (0.3.23, March
   2026; its five new crates all past the 2-week rule), `info` by default with sqlx's
   "already exists" notices quieted. A dependency of the examples only, not of `ekbatan`.
8. **Framework change found by the worker**: "Job '…' execution started/finished" was logged at
   INFO on every run, flooding the log for a 2-second job; now DEBUG, as db-scheduler logs it.
   **Replaced 2026-12-06** (db-scheduler port, layer 13, item 11): INFO again, as Java and
   ekbatan-py log them.
9. **The worker polls every second** (`ekbatan.jobs.pollingInterval: PT1S`): a job runs when it
   is due *and* the scheduler polls, so with the default 10s a 2-second job runs about every
   10 seconds. Java's example keeps 10s; its README's "every 2s" is true only of the schedule.

## `#[repository]` (2026-12-03, the user's design)

1. **The user writes the mapping; the annotation writes the plumbing.** `#[repository]` /
   `#[repository(sharding = EmbeddedBits)]` on the struct adds the `database_registry:
   Arc<DatabaseRegistry>` field, `new(database_registry, <own fields in order>)`, and the
   `RepositoryDatabases` impl. `impl AbstractRepository` (record type, `from_record`,
   `to_record`) stays hand-written, so every type and line of the mapping is in the user's code
   and one click away.
2. **Trait split**: `AbstractRepository: RepositoryDatabases`. One trait can have only one impl
   block, so the macro-written part (`database_registry()`, `sharding_strategy()`) is its own
   trait. `registry()` is renamed `database_registry()`, Java's field name, so it isn't confused
   with `RepositoryRegistry`.
3. **Why a repository holds the `DatabaseRegistry` at all**: as in Java (`super(...,
   databaseRegistry, ...)`) and Python, every read and write needs the pools, the default
   shard, the transaction managers and the unknown-shard policy, also outside actions (a GET
   endpoint, a job). `RepositoryRegistry` is the executor's separate map of type -> repository.
4. **Kept as it was, after weighing the options with the user**: `type Persistable` / `type
   Record` stay in the impl (Rust allows one impl per trait; the signatures already name both;
   plain code jumps and errors best); no `type Table` line (the record already names its table,
   and Rust can't default an associated type, so it would be required everywhere); the generated
   schema keeps `Wallets` / `WalletsRecord` (shortest in queries, Java's names; per-table
   modules would only lengthen column references).
5. **Limits**, refused at compile time with the macro's own message: a tuple struct, a generic
   struct, an unknown option, a sharding other than `EmbeddedBits` / `NoSharding`, a field of the
   struct's own named `database_registry`. Tested: `wallet-example/tests/repository_macro.rs`
   and `compile_fail` doc tests on `RepositoryDatabases`. Write `RepositoryDatabases` by hand for
   anything else, such as a constructor of your own.

## Diesel (2026-12-05, the user's decision; plan in DIESEL-REWRITE.md)

1. **Why Diesel, not SeaORM.** The user wants jOOQ-style typing and no Hibernate-like behaviour, and accepted a
   rewrite. Compiled against our tables, Diesel rejects every wrong value type (an integer for a DECIMAL
   included), a UUID column compared with a BIGINT column, and a column of a table not in the query; SeaORM 2.0
   checks only the kind of value and leaves column-to-column comparisons untyped. Diesel's source has no hooks,
   cascades, lazy loading, session or change tracking; SeaORM's ActiveModel side has hooks and nested saves.
2. **The spike** (real PostgreSQL / MySQL / MariaDB, the example's migrations): one async multi-connection picked
   at runtime; own UUID and DECIMAL types; add / find_by_id / update-with-version / typed find_all_where
   generated per table; transaction rollback; join. Findings: Diesel's boxed conditions aren't `Send` (so
   `*_where` takes a generic condition); MariaDB needs a `mariadb://` URL; `diesel_derives` must match `diesel`.
3. **Versions:** diesel 2.4.1, diesel_derives 2.4.1, diesel-async 0.10.1, released 2026-12-04; the user set the
   2-week rule aside for now.
4. **Migrations stay on sqlx's migration engine.** Replacing a vetted subsystem is not mine to decide (the
   ekbatan-py migrator rewrite was reverted), and the history table stays the same. So sqlx remains, for the
   migrator and schemagen's build-time schema reading only; every query at runtime goes through Diesel.
5. **Schema naming follows Diesel:** `table!` modules (`wallets::table`, `wallets::balance`) replace the `Wallets`
   enum; `WalletsRecord` keeps its name. Diesel's queries need its `table!` types.
6. **Records keep `DbUuid` and `Decimal`.** `DbUuid` gets its own Diesel SQL type (PostgreSQL `uuid`, MySQL
   `CHAR(36)`, MariaDB `UUID`); `Decimal` gets the multi-connection impls for reading and comparing. Inserting
   and updating on the multi-connection need each database's own impl, which rust_decimal lacks for MariaDB
   (and Rust's rules forbid adding), so the generated per-table code binds decimals as `DbDecimal` (found in
   step 2). Either way `from_record` / `to_record` don't change.
7. **The ready-made methods' table-specific code is generated** by schemagen per table (an impl of the record's
   trait); the library's methods stay generic over it. So `impl AbstractRepository` doesn't change, and no
   method needs Diesel's long generic bounds in user code.
8. **Pools: bb8** (diesel-async's `AsyncDieselConnectionManager<AnyConnection>`): it has HikariCP's options
   (minimum idle, idle timeout, connection timeout) that the config keys already name.
9. **MySQL logins without TLS: needs your review (security).** mysql_async, diesel-async's only MySQL driver,
   does MySQL's RSA password exchange on an unencrypted connection: when MySQL 8.4 asks for a full login
   (`caching_sha2_password`, before the server has cached the password), it asks the server for its public
   key and encrypts the password with it. It always does this; no setting turns it off. So with TLS off
   (`sslmode=disabled`, or `PREFERRED` against a server without TLS), a password's first login now works;
   under sqlx it was refused ("TLS via rustls", item 3). Java's drivers do this only with
   `allowPublicKeyRetrieval=true`, off by default, because on an unencrypted link a fake server can send its
   own key and read the password. Not affected: its RSA code is mysql_common's own (`num-bigint`), so the
   `rsa` crate's advisory is not in the tree (`cargo tree -i rsa` finds nothing); TLS logins and MariaDB
   (no `caching_sha2_password` by default) are unchanged. Options: (a) keep it (TLS stays on by default);
   (b) refuse every password login on an unencrypted MySQL connection unless `allowPublicKeyRetrieval=true`
   is set, which also refuses logins Java allows (a cached password, a `mysql_native_password` user), since
   the login exchange inside mysql_async can't be seen; (c) ask mysql_async for a setting. For now (a);
   `tls.rs` tests what happens. Migrations still connect through sqlx, which refuses the exchange as
   Java's drivers do by default: with TLS off they log in only once the server has the password cached,
   which a server restart forgets (`tls.rs` shows both; added 2026-12-08). Turning on sqlx's `mysql-rsa`
   feature would let them in, but brings the `rsa` crate and its advisory, so it is left off.
10. **Column types Diesel's all-database connection can't carry.** It knows only the SQL types all three
    databases share. So schemagen now maps PostgreSQL's `timestamp with time zone` to `ekbatan::DbInstant`
    (the wrapper the framework's own tables use; `.0` is the `DateTime<Utc>`), where sqlx read a plain
    `DateTime<Utc>`. MySQL's and MariaDB's `TINYINT` (other than `TINYINT(1)`, still `bool`) and unsigned
    integers now stop the build naming the column and asking for a ForcedType, as an unknown type does,
    instead of writing code that can't compile. The other way would be to read them as the next wider
    signed type (`TINYINT` as `i16`, `INT UNSIGNED` as `i64`, ...), not tried on MySQL yet. Tested:
    `ekbatan-schemagen/tests/generate.rs` (and the generated code compiled against ekbatan).

11. **The pool's connection check: Java's half-second rule** (the user's decision, 2026-12-06). A connection given
    back within half a second is lent with no `SELECT 1`; one unused longer is checked; one its driver knows is
    broken is thrown away on return and before lending. The drivers' checks were missing because Diesel derives
    an empty pool check for multi-connections (its blocking twin, for r2d2, delegates to each connection):
    worth reporting to Diesel. Left as in Java: a connection the server closes within half a second of its
    last use can fail one query.

## Examples by setup (2026-12-05, the user's request; plan in EXAMPLES-MATRIX.md)

1. **Python's grid, built once:** the REST service per database (PostgreSQL, MySQL, MariaDB) in a blocking and an
   async twin; sharded, saga, job worker and the start-here service on PostgreSQL, each with a twin: 14
   examples. Cargo is the only build tool, so Python's build axis collapses.
2. **Names as Python's:** a plain name is the blocking API, `-async-` the async one. So today's async
   `axum-wallet-rest-pg` becomes `axum-wallet-rest-async-pg`, and `wallet-service-blocking-pg` becomes
   `wallet-service-pg`. (The other way, plain = async and `-blocking-` for the rest, would read more like a
   Rust project; the ports would then differ.)
3. **One web framework, axum.** A second one (actix-web) would double the grid, as Java's three DI frameworks
   do; not done.
4. **No Oracle example:** ekbatan-rs supports PostgreSQL, MySQL and MariaDB only (Diesel has no Oracle backend
   of its own), as Java's and Python's examples do.
5. **Each example holds its own setup only.** The repositories have Java's examples' queries; the test-bed
   queries (group by, top N, an insert with a branch per database, ...) stay in `wallet-example`, which is the
   framework's test domain, as Python keeps `tests/fixtures` apart from its examples. Kept beyond Java's set:
   the join (`find_all_notifying`), because the user asked for it in the REST service (EKB-0038).
6. **The blocking REST service runs each request's work in `spawn_blocking`**: axum is async only, and that is
   how blocking code runs under it (Python's sync FastAPI uses a thread pool the same way). The app is built
   before the HTTP runtime starts, so its pools live on the blocking API's runtime.

## Two transaction managers (2026-12-06, the user's request; plan in TWO-MANAGERS.md)

1. **The user's choice: separate blocking and async types**, to stop mistakes such as a blocking
   `in_transaction` in async code. Python's names: `TransactionManager` / `DatabaseRegistry` (blocking) and
   `aio::AsyncTransactionManager` / `aio::AsyncDatabaseRegistry` (async), each with only its own kind of
   methods. Unlike Python (one pool per driver, so per kind), both kinds share **one set of pools**; they are two
   handles over the same `Arc`. `as_async()` / `blocking()` switch; `From` goes both ways. Proved: a doc test
   that the blocking `in_transaction` doesn't compile on the async manager; a unit test that the conversions
   share one `Arc`; `repository_macro.rs` closes the pools through one registry and sees them closed through
   the other.
2. **Repositories, executors and the event handler's jobs keep the async registry** and take either
   (`impl Into<AsyncDatabaseRegistry>`). So `#[repository]`'s field (`#[repository]` item 1 above) is now
   `database_registry: AsyncDatabaseRegistry`, and `RepositoryDatabases::database_registry()` returns it. Its
   methods need `.await`, so blocking code can't misuse it. The other way, a blocking and an async kind of
   each repository, would double every repository for no safety gain: a repository already has both kinds of
   methods, and the import picks one.
3. **No `Arc` around a registry any more.** A registry and a manager are cheap handles (an `Arc` inside), so
   `Arc<DatabaseRegistry>` became `DatabaseRegistry` everywhere: library, tests, the 14 examples, the docs.
   Breaking, like the rest of this change; nothing is published yet.
4. **`as_async()` now gives an owned registry, not a borrowed view.** So `registry.as_async().primary(shard)`
   no longer compiles: the `AsyncDb` would borrow a value dropped at the end of the line, and the compiler says
   so. Hold the async registry in a variable, or call `registry.primary(shard)?.into_async()`. A borrowed
   `&AsyncDatabaseRegistry` was possible only with an `unsafe` cast between the two types; not done.
5. **`transaction_manager(shard)`, `default_transaction_manager()` and `all_transaction_managers()` return
   managers by value** (cheap clones), not references.
6. **`with_unknown_shard_policy` copies on write**: a registry that is shared gets its own copy of the shard
   list with the new policy; the pools stay shared.
7. **`DatabaseRegistry` and `TransactionManager` stay at the crate root** (Java's names), not moved into
   `ekbatan::blocking`; the async ones are in `ekbatan::aio`, as every async name is.

## db-scheduler port, layer 1: schedules (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **Cron times come from the `croner` crate, not from a port of cron-utils.** The user asked whether a crate
   would do; after the measurements they said to continue as I judged. croner is pinned (`=5.0.1`): its
   parser options are its API, and a minor version could change what a pattern means. What croner lacks or
   reads differently is handled in front of it: `cron.rs` reads each pattern the way cron-utils does and
   hands croner plain value lists; `L-n`, the 100-year limit and QUARTZ's 2099 are done around it. Dropped:
   porting cron-utils itself. `tests/cron_oracle.rs` holds the result to 131,914 answers the real cron-utils
   gave; every difference is a named, checked kind, listed in PORTING.md "Cron".
2. **Patterns Java silently misreads are refused, with the reason**: backwards ranges outside the day of week
   (`22-2`, which Java reads as 22), specials inside lists of days of the month (`L,15`, which Java reads as
   the 15th), malformed pieces (`1-5/2/3`, `+5`, `15WW`, ...). The pattern is checked when the task is made,
   so the refusal names the task and the piece; Java would run the task at times nobody wrote.
3. **Pieces that can never match are refused** (`L-31`, `n#0`, `n#6` and up, CRON4J day 0, both day fields
   `?`); Java accepts them and the task never runs. Fields that only happen never to meet
   (`0 0 0 29 2 MON#1`) still give NEVER, as Java's own test expects.
4. **On clock changes, croner's rules are kept.** A time the clocks skip runs when they reach the new time
   (Java skips that day); the times that exist on that day run (Java also skips those in the hour of the
   change, e.g. Lord Howe's 02:45); a pattern sparser than hourly runs on both passes of a repeated hour
   (Java once); in Chatham a fixed time in the repeated hour takes the first pass (Java the second).
   Matching Java would mean copying cron-utils' hour stepping, for behaviour that loses runs.
5. **`nW` on a month-end Sunday is the Friday before** (croner, and Quartz's rule); Java keeps the Sunday.
   `29W`-`31W` skip months without that day, where Java throws.
6. **No fraction is carried** from a run that ended mid-second (Java gives 13:00:01.300; here 13:00:01).
7. **The Java answers are stored in full** (the gaps between consecutive times, gzipped: 1.2 MB for the six
   suites), not as a digest as in ekbatan-py, so a failure shows the times. They are regenerated only with
   Java (`scripts/cron-oracle/generate_fixtures.py`; `--check` compares).
8. **Smaller differences** (PORTING.md table): `Schedule` returns `Result`; `DisabledSchedule::is_deterministic`
   is `false`; `FixedDelay` refuses zero in every constructor; `SystemClock` truncates to microseconds;
   `SettableClock` starts at 2024-01-01 12:00 UTC.

## db-scheduler port, layer 2: the task model (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **A `TaskInstance` holds its data, not a supplier.** Java (and ekbatan-py) keep a supplier so a fetched
   row is deserialized only when its data is read. Here an `Execution` carries the stored bytes
   (`TaskInstance<Option<Vec<u8>>>`) and a task turns them into its type only for the executions it runs,
   which gives the same saving without a closure in every instance. Dropped: the supplier constructors and
   Python's three supplier tests (n/a in TEST-LEDGER).
2. **Two Java runtime checks are compile-time checks.** Building an instance without data needs the data
   type to have a default (Java gives null); `scheduled_according_to_data` needs the data type to carry a
   schedule (`ScheduleAndData`; Java throws when called). Both are proven by doc tests that must fail to
   compile with the expected error code.
3. **Java's `SchedulableInstance.Builder` is not a second type**: `TaskInstanceBuilder` has the same three
   methods (`data`, `priority`, `scheduled_to`) plus `build`. One builder instead of two that differ only in
   their last call.
4. **The deprecated `TaskWithDataDescriptor` and `TaskWithoutDataDescriptor` are not ported.**
   `SimpleTaskDescriptor::<T>` and `SimpleTaskDescriptor::<()>` do what they did. ekbatan-py kept them;
   a new crate has no old callers.
5. **`PlainScheduleAndData::new(schedule)` has no data type** (`D = ()`); data that may be missing is
   `of(schedule, Some(x))` with an `Option` type. Its text writes the data in its `Debug` form (Java uses
   `toString()`), since data types rarely implement `Display`.

## db-scheduler port, layer 3: handlers (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **Task data goes through `serde_json::Value`.** The handlers write new data, so the serializer's shape
   was settled now (layer 5 adds schedules in data). The type serializes into a `Value` with serde, and the
   `Serializer` trait turns `Value`s into bytes and back. That keeps the trait object-safe
   (`Arc<dyn Serializer>`, as Java's builder takes any serializer) with no new dependency, and a custom
   serializer (compressed, encrypted) only deals in `Value`s. Dropped: `erased-serde` (a new dependency, and
   a custom serializer would be much harder to write); making the scheduler generic over a format. The cost:
   one extra conversion, numbers wider than 64 bits refused, and JSON keys written sorted (Jackson keeps
   field order; ekbatan-py sorts too). Null data is NULL both ways.
2. **Handlers are async and return `Result`**, as boxed futures (`BoxFuture`, as ekbatan's own traits). A
   closure becomes a handler through `handler_fn(...)`, not through a blanket impl: Rust infers a closure's
   signature only from a direct `Fn` bound, and a blanket impl would clash with the `Arc`/`Box` impls.
3. **"Now" is the scheduler's clock** in `ReviveDeadExecution` (the time the death was found) and in
   `OnCompleteReplace` (the operations' clock), where Java reads the system clock. As ekbatan-py: otherwise a
   test clock cannot move them.
4. **Java's `thenRemove(listener)` also logs its warning** after telling the listener (the default listener
   is attached one call further in). Kept as Java does; ekbatan-py only tells the listener.
5. **`MaxRetriesBuilder` without a retry behaviour does not compile** (Java throws when the final handler is
   given). The deprecated `MaxRetriesFailureHandler` is not ported (as the deprecated descriptors in layer 2).
6. **The failure count stops at `i32::MAX`** (Java's `int` wraps to negative). Found by a test: the Rust
   code panicked there in debug builds.
7. **Interfaces from later layers came forward, partly**: `TaskRepository` with the three statements a
   handler runs (one `reschedule` taking a `RescheduleUpdate`, which is what Java's two shorter forms build),
   `SchedulerListener` with `on_execution_scheduled` (its methods do nothing unless overridden, so the rest
   can be added), and `Serializer` with `JsonSerializer`. Each grows in its own layer.
8. **`ExecutionOperations::task_instance()` reads the data only when asked**, as Java's supplier does, so a
   dead execution whose data no longer reads can still be revived or cancelled.


## db-scheduler port, layer 4: tasks (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **Scheduling on startup moves to layer 8**, with the client it runs through (`ScheduleOnStartup`,
   `ScheduleOnceOnStartup`, `ScheduleRecurringOnStartup`, and the builders' `initialData`,
   `doNotScheduleOnStartup`, `scheduleOnStartup`). ekbatan-py passes a small client interface into the
   startup code; in Rust the client's typed methods cannot sit behind `dyn`, so the startup code is written
   with the real client. The six startup tests in `test_tasks.py` wait in the ledger as todo.
2. **`RecurringTask::schedulable_instance` uses the task's default priority** (HIGH unless set), where Java
   uses MEDIUM. Java's own `OneTimeTask` and `CustomTask` use the default priority there, and Java's
   `AbstractTaskTest` says an instance gets it. ekbatan-py kept MEDIUM so its rows match Java's; this port
   shares nothing with Java at run time, so that reason does not apply. Dropped: keeping Java's MEDIUM.
3. **A task's body runs async, or on tokio's blocking threads** (`execute` / `execute_blocking`, also
   `execute_stateful` / `execute_stateful_blocking`). tokio became a normal dependency (it was a test one);
   the scheduler will run on it anyway. A panic in a blocking body comes back as a panic, so the executor
   (layer 9) treats both kinds alike. The body takes the instance by value (`'static` futures, no borrows to
   manage); dropped: passing `&TaskInstance`, which forces boxed futures with lifetimes on every user.
4. **After a plain run, `RecurringTaskWithPersistentSchedule` reads the schedule again from the execution's
   stored bytes**, since the body took the instance. The alternative, keeping a copy, needs `T: Clone` on
   every such task. Same answer, one more read of the data per run.
5. **Builders take any schedule form** through a small `IntoSchedule` trait: a schedule, an `Arc` of one, or
   the `Box<dyn Schedule>` that parsing a schedule string gives. The handlers that take a schedule
   (`OnCompleteReschedule`, `OnFailureReschedule`) take it the same way now. Dropped: `Arc<dyn Schedule>`
   only, which makes every caller write `Arc::new(...)`.
6. **A blank task name is accepted**, as Java does. ekbatan-py refuses one ("the name is the primary key
   half of every row"); here refusing would make every builder's `execute` return a `Result` for a rare
   mistake. Easy to add if wanted.
7. **`PersistentCronSchedule` reads its pattern when made** (and when read back from a row), where Java
   reads it each time the schedule is asked for. A bad pattern is found at once instead of failing every
   run. Its stored form keeps Java's field names (`cronPattern`, `zoneId`, `data`).
8. **Stable rustdoc does not check a must-not-compile doc test's error code.** Found when a new test
   carried E0599 for an E0277 error and still passed. `RUSTC_BOOTSTRAP=1 cargo test -p db-scheduler --doc`
   makes rustdoc check the codes; it is now in PORTING.md's verification steps. The four earlier tests had
   the right codes, and each of the six was compiled by hand to see it fails for the reason it states.
   Dropped: the `trybuild` crate (a new dependency, with compiler-version-specific expected output).

## db-scheduler port, layer 5: the serializer (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **One JSON form for schedules kept in data: Gson's** (`{"type": "cron" | "fixedDelay" | "daily", ...}`,
   a fixed delay in milliseconds), as ekbatan-py keeps them. Java's Jackson writes durations in seconds;
   nothing else reads these rows, so one form is enough. Unknown fields are ignored (as Java's Jackson
   setup); a concrete schedule type reads only its own kind, and the tag is required.
2. **Daily times are written as ISO `HH:MM:SS`** (with a fraction if any), where Gson writes the machine's
   locale short form and drops the seconds. `HH:MM` is read as well.
3. **A fixed delay with a fraction of a millisecond is refused when written**, where Gson drops the
   fraction: a value read back is the one written, or there is an error.
4. **`Box<dyn Schedule>` is the "any schedule" type for data** (through `Serialize for dyn Schedule` and
   `Deserialize for Box<dyn Schedule>`), and `PlainScheduleAndData<Box<dyn Schedule>, D>` is a
   `ScheduleAndData`. A `DisabledSchedule` or a schedule of your own is refused when written, with the
   reason (the cron pattern `-` pauses one). `Arc<dyn Schedule>` is not offered for data: Rust's rules let
   this crate add reading only for `Box`. Dropped: an enum of the three schedules (one more type to learn,
   where `Box<dyn Schedule>` is the type every user already has).
5. **Scheduling by the schedule in data no longer needs `T: Clone`**: a schedulable instance reads its time
   from its own data when asked (a plain function, no capture). Needed for item 4 (a box of the trait cannot
   be cloned); it only relaxes the bounds layers 2 and 4 had.
6. **The fallback serializer also falls back when the bytes read but not into the type asked for**, as
   Java's does (it catches any failure of `deserialize(class, bytes)`). Since Rust reads in two steps (bytes
   to JSON value, then value to the type), the trait got a `fallback_deserializer()` hook, which
   `deserialize_data` asks after the typed step fails. Bonus: a fallback can upgrade old shapes of data (a
   test renames a field). The fallback's error stands when both fail, as in Java.
7. **Decimal and UUID tests (ekbatan-py) are n/a**: Rust's standard library has neither; the crates that add
   them bring their own serde forms.
8. **The tests' log capture moved to a shared `test_support` module**, for the later layers that check logs.

## db-scheduler port, layer 6: the repository (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **Statements are Java's SQL, as text through `diesel::sql_query`**, so the table name can be chosen
   when the program runs (Java's `tableName`; Java's `CustomTableNameTest`). The name must be an identifier,
   perhaps with a schema (`app.jobs`), which keeps the text safe to build. Dropped: Diesel's typed `table!`,
   which fixes the name when compiling.
2. **Java's names are kept**: `JdbcTaskRepository`, `JdbcCustomization`, module `jdbc`, as ekbatan-py keeps
   them. Dropped: `DieselTaskRepository`.
3. **`JdbcCustomization` is a closed enum** of the three databases: PostgreSQL (claims in one statement, or
   with the generic transaction when told), MySQL before 8, MySQL 8 and later, MariaDB. No
   `persistTimestampInUTC` switch, no `setInstant`/`getInstant`: times are always written and read as UTC,
   so Java's UTC warnings are gone. MariaDB's lock-and-fetch stays off, as in Java and ekbatan-py.
4. **Priority is always written and read.** Java writes it only when ordering by priority and reads 0
   otherwise. A NULL priority reads as MEDIUM (ekbatan-py's choice; Java reads 0). A priority outside
   SMALLINT is refused with an IllegalArgument error, before any statement.
5. **`replace` writes the new instance's priority**; Java keeps the old row's.
6. **`create_batch` is all or nothing**: one transaction, multi-row INSERTs of 1000 rows each. Java's log
   line and its `FailedToScheduleBatch` message are kept. Dropped: Java's JDBC batch, which can leave part
   of a batch written.
7. **The summary counts with `COUNT(CASE ...)`**, because MySQL's `SUM` gives a DECIMAL, and is ordered by
   task name. Same numbers as Java's `SUM`.
8. **The repository has no serializer**: data goes in and comes out as bytes; a task reads them into its
   type. Java's `task_data_should_be_deserialized_once_and_shared...` test is n/a.
9. **The shipped schema files use `datetime(6)` on MySQL and MariaDB**, as Java's current files do (they
   sit in Java's test resources at e2c911b). **For layer 13:** ekbatan-rs's own migrations use
   `TIMESTAMP(6)`, copied from an older db-scheduler file. The repository works on them (tested), but a
   `TIMESTAMP` ends in 2038, so Java's year-2500 case fails there. Decide then: move ekbatan-rs's
   migrations to `DATETIME(6)`, or keep them.
10. **Two requirements on a lent connection**, written on `DataSource`: it reports the rows a statement
    found, not only those it changed (the heartbeat's UPDATE can match a row and change nothing), and, on
    MySQL and MariaDB with `TIMESTAMP` columns, its session is in UTC. diesel-async's connections meet
    both. **For layer 13:** ekbatan-rs's own MySQL connections (`connect.rs`) do not ask for found rows, so
    lending them needs that option set.
11. **The crate has its own pool** (`PooledDataSource`, bb8 over diesel-async), with Hikari's half-second
    rule (a connection idle longer is checked before it is lent). A failed connect fails the call at once
    with the database's reason: bb8 alone only reports a time-out after 30 seconds, and the unit test
    caught it; the fix is ekbatan-rs's own (`connect.rs`). The URL and the password are never shown.
    **No TLS options yet**: deferred, since ekbatan lends its own pools (which have TLS) and the tests need
    none.
12. **`picked_by` is cut to 50 characters**, where Java cuts 50 UTF-16 units: the column counts characters.
13. **Listings return a `Vec`**, where Java hands rows to a `Consumer`; `get_scheduled_executions_for_task`
    replaces Java's overload. A listing is bounded by its filter's limit.
14. **`ScheduledExecutionsFilter::limit` returns a `Result`**: zero is an error, not a panic.
15. **`ExecutionTimeAndId` got Java's cursor form** (`to_encoded_string`, `from_encoded_string`), found
    missing while filling in the test ledger. It also reads back a cursor before 1970 and one with a line
    break in its id, which Java's pattern cannot. New direct dependency: `base64` 0.23, already built for
    the PostgreSQL driver. Dropped: base64 written by hand.
16. **A `schema::statements(database, table)` helper**, not in Java: the table for each database, with
    the table and index names changed for another name. The tests use it; so can users.
17. **Autodetection asks when the repository is built**: `JdbcCustomization::autodetect` runs
    `SELECT VERSION()` on MySQL and MariaDB, with Java's log lines; `for_database` is the pure part. A
    MySQL version that cannot be read counts as 8 or later (ekbatan-py's rule).
18. **Layers 6 and 7 were built together**: the repository resolves every row it reads.
19. **The database tests**: one test per database (PostgreSQL 17, MySQL 8.4, MySQL 26.7 - the current one
    ekbatan-py tests, changeable by `DB_SCHEDULER_MYSQL_CURRENT_TAG` - and MariaDB 11.8), each case on a
    table of its own, every failing case listed together. Java's mocked failures became real ones: a
    CHECK constraint, stale versions, and a table without its key for "two rows matched". Java's JVM-zone
    tests became round trips with the database session in another zone. One mutation was run by hand: with
    `pick`'s version check removed, a case fails.
20. **tokio got two features**: `sync` (the pool's connect-failure signal) and, for tests only, `time`.

## db-scheduler port, layer 7: resolution (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **Two tasks with one name are refused** when the resolver is made, as Java's `toMap` refuses them;
   `add_task` replaces, as Java's `put`.
2. **The unresolved names are kept sorted**, so lists and logs come out in the same order each time. Java
   keeps them in a hash map.
3. **`AnyTask`, Java's `Task<?>`, is a struct** made by `AnyTask::of(task)`. Dropped: having users box a
   trait object themselves.
4. **`on_scheduler_event` and `SchedulerEventType` came with this layer**, since the resolver raises
   `UnresolvedTask`; the other listener callbacks wait for layer 11.
5. **A poisoned lock is used as it is**: the maps hold plain data, and a panic elsewhere must not stop
   resolving.

## db-scheduler port, layer 8: the client (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **`SchedulerClient` is one struct**, where Java has an interface and `StandardSchedulerClient`. Its methods
   take each task's data type, which a trait object cannot offer, and layer 4 item 1 already settled that
   the startup code takes the real client. `SchedulerClient::new(repository, serializer, listeners, clock)`
   is public, so a client can sit over any repository. Dropped: a trait with a byte-level core and typed
   extension methods (two types to learn for the same thing).
2. **Overloads became named methods**: `schedule_if_not_exists` / `schedule_if_not_exists_schedulable`,
   `schedule` / `schedule_schedulable`, `reschedule` / `reschedule_with_data` / `reschedule_schedulable`,
   `schedule_batch` / `schedule_batch_schedulable` and their `_in_chunks` forms (Java's stream overloads,
   100 at a time). Instances are taken by reference, so the caller keeps them.
3. **Not ported: Java's two deprecated `schedule` forms** (`schedule_if_not_exists` does it and returns what
   they drop) **and `ScheduleOptions.defaultOptions()`**, whose missing policy fails only when the row is
   already there. ekbatan-py keeps both. Easy to add if wanted.
4. **`ScheduledExecution` is untyped and carries the stored bytes**: `data::<T>()` reads them,
   `raw_data()` gives them. Java's `DataClassMismatchException` and `MissingRawDataException` cannot happen,
   so `Error::DataClassMismatch` and `Error::MissingRawData` (layer 2) were removed. A type the bytes do not
   read into is an `Error::Serialization`, as a task gets. Dropped: `ScheduledExecution<T>` with the type
   fixed at fetch time (no gain: the bytes are read on demand either way).
5. **A batch holds one data type.** Mixed tasks go in one batch with their data as `serde_json::Value`
   (tested). Dropped: a type-erased instance type for batches.
6. **Java's `enablePriority()` comment is wrong**: it says listings come in priority order; Java's listing
   orders by time, and only fetching due executions uses priority. The port does what Java's code does, and
   its comment says so. Found by a test written from Java's comment.
7. **Rescheduling with data that serializes to null leaves the data**, as Java's null new data does (so
   `WHEN_EXISTS_RESCHEDULE` with an instance without data keeps the row's data). Tested.
8. **A recurring task with data and no `initial_data` starts with NULL data**, as Java's null. A data type
   that refuses null (`i32`) then fails each run until data is set; the builder's doc says to give
   `initial_data` or use `Option`. Dropped: requiring `initial_data` by type (a type-state builder for a rare
   case).
9. **`ClientEvent` is ported as data**: Java defines it and raises it nowhere; ekbatan-py keeps it too.
10. **`SchedulerName` moves to layer 10**, with the scheduler that names itself (the hostname needs a way to
    read it: decided there). The client's name is `SchedulerClient::NAME` ("SchedulerClient").
11. **`OnStartup` is a trait of its own**, as Java's interface, implemented by the recurring and custom
    tasks; which tasks the scheduler starts (Java's `startTasks`, typed `Task & OnStartup`) comes with layer
    10.
12. **The database test harness moved to `db_tests.rs`**, shared by the repository's and the client's cases,
    so the four containers start once for both. `DB_SCHEDULER_CASE=<name>` still runs one case.
13. **Java's client tests run the scheduled work with a manual scheduler**; until layer 12 the cases check
    the rows the client wrote (marked partial in the test ledger). The startup cases use the real client
    on the four databases where ekbatan-py uses a fake one, so a refused cancel is a really running row.
14. **One untested path**: `schedule(..., WHEN_EXISTS_RESCHEDULE)` finding the row gone between the refused
    insert and the read (Java's "must have been processed and deleted" warning). It needs a repository that
    fails on cue; left for layer 12, whose tests may want one anyway.
15. **A flaky test fixed at its cause**: with exactly one log capture live, tracing decides a callsite's
    interest by asking the subscriber of the thread that first reaches it; a test thread with none caches
    "never", and the capture misses the line (a resolver test failed about one run in four once the client's
    database cases captured logs too). The tests now set a global subscriber that logs nothing and answers
    "sometimes", so each event asks its own thread's subscriber. Twelve full runs after the fix, all clean.

## db-scheduler port, layer 9: execution (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **Each execution is a tokio task; a semaphore with one permit per thread caps how many run at once.**
   Java runs them on a fixed thread pool. tokio is already the runtime, and a body that blocks is meant to
   use `execute_blocking` (layer 4 item 3). Dropped: a pool of OS threads of the crate's own.
2. **A stop is Java's two steps: wait up to `shutdown_max_wait`, then cancel and wait as long again.**
   Cancelling (tokio's abort) stands for Java's interrupt: it takes effect at the task's next `.await`. A
   body that blocks without one cannot be cancelled, as a Java body that ignores interrupts; the stop's
   warning names it. Tested both ways, with a real blocking body.
3. **Work cancelled by a stop, queued or running, still runs its callback and is counted done.** Java's
   `shutdownNow` drops queued work without running its `finally`, so Java's in-flight count stays up and
   the batch is never counted down. Nothing reads them after a stop, so this only makes the numbers right.
4. **Work handed over once stopping is refused with `Error::IllegalState`**, as Java's pool refuses it
   (`RejectedExecutionException`). A panic in the callback after a run is caught and logged ("Unhandled
   exception after an execution. Will keep running."): it runs in a drop, where a second panic during a
   panicking run's unwinding would abort the process. Java lets it escape into the pool's thread.
5. **`Executor::new(0, ..)` is refused** ("The executor needs at least one thread"); Java's pool would
   refuse it too, with its own message.
6. **The data is read before the body runs**; data that does not read fails the run, and the failure
   handler decides what next (retry in five minutes for a one-time task). Java reads it when the body asks,
   so a body that never reads its data would not fail there. The body takes a typed instance (layer 4), so
   the data must be read first.
7. **Interceptors see the stored bytes** (`TaskInstance<TaskData>`) **and return an `AnyCompletionHandler`**,
   so one chain serves tasks of every data type. A handler built for another data type than the task's is a
   completion error, logged with Java's "Failed while completing execution" message (tested). Dropped:
   generic interceptors per data type (each task would need its own chain).
8. **A body that returns `Err` is logged with Java's "Unhandled exception" prefix, a panic with its "Error"
   prefix** (Java's `RuntimeException` versus any other `Throwable`). `describe` gives `'message'`, or
   `panic: 'message'`; Java adds the exception's class name, which Rust cannot read from a `dyn Error`.
   The failure handler sees a panic's cause as `panicked: message`.
9. **The failure logger logs under the target `db_scheduler::scheduler`**, Java's `Scheduler` logger. With
   the stack trace on, the cause follows the line, then one `Caused by:` line per source in its chain.
10. **When the failure handler itself fails, its error is added to Java's message**: "(The failure handler
    failed with '...'.)". Java passes it as the log line's exception, which tracing has no place for.
11. **A pick that fails with a database error is logged at error level** ("Failed to pick due execution
    ...; it is left for a later fetch."), **with no listener event.** In Java the exception escapes the work
    into the pool's thread, which prints it. Either way each fetched execution is its own piece of work, so
    the others are still tried, and the row stays due for a later fetch.
12. **The batch asks for the next fetch at most once**, even when executions finish at the same moment: the
    countdown reads the value its own decrement left, and the "asked" flag is claimed before asking. Java
    reads the count again after the decrement and sets the flag after asking, so two threads can both ask;
    its comment (and ekbatan-py's) calls that harmless, since the waiter they wake serializes it. Exact is
    as cheap here. Tested from 8 threads with a slow ask; the old order fails that test. Generations are a
    `u64`.
13. **API shape.** The poll strategies, the executor and `ExecutePicked` are crate-private: only the
    scheduler (layer 10) runs them. What they share is one `ExecutionDependencies` bundle, where Java passes
    each class the same ten fields. `PollingStrategyConfig`'s fields are private with getters, and its type
    field is `polling_type` (`type` is a Rust keyword). `ExecutionContext::new` takes all four of Java's
    parts (scheduler state, execution, client, currently executing). `CurrentlyExecuting::heartbeat_state()`
    returns a copy, since the state sits behind a lock. `HeartbeatState` drops Java's start time, which
    nothing reads. `missed_heartbeats_limit` is a `u32`. `CurrentlyExecuting::duration()` is zero if the
    clock went back. An execution's id in the executor is a counted-up `u64`, where Java uses a random UUID.
    The long-stop hint names the Rust method (`execution_context.scheduler_state().is_shutting_down()`).
14. **Pulled forward from layers 10 and 11**, because running one execution needs them: `SchedulerState`
    and `SettableSchedulerState`, `HeartbeatConfig`, `HeartbeatState`, `CurrentlyExecuting`,
    `ExecutionInterceptor` and `ExecutionChain`, `ConfigurableLogger` and `LogLevel`, and the listeners'
    other callbacks (`on_execution_start`, `_complete`, `_dead`, `_failed_heartbeat`,
    `on_candidate_event`). Until the scheduler exists (layer 10), the poll and executor modules allow dead
    code outside tests; layer 10 removes that.
15. **tokio's `time` feature is now on** (the stop's waits use `tokio::time::timeout`), with `sync` as before.
16. **`await_termination` answers whether everything handed over has finished**, stopped or not; Java's needs
    a shutdown first. Only the tests and the scheduler's stop call it, after stopping.
17. **ekbatan-py's own thread pool (`test_pool.py`) is mostly n/a here**: its daemon threads, thread names,
    growth and `os.fork` handling have no Rust counterpart. What does carry over (the cap, refusal after
    stop, cancelling queued work, stopping twice or from two places at once) is tested on the executor.

## db-scheduler port, layer 10: the scheduler (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **The host name comes from `whoami`** (`SchedulerName::Hostname`), with Java's dummy name
   `failed.hostname.lookup` when it cannot be read and Java's warning when the lookup takes over a second.
   `whoami` was already built, for the PostgreSQL driver; no new download.
2. **The polling loop asks whether it is stopping before it waits** (ekbatan-py's), so a stop that comes
   during a poll ends the loop at once, even if its wake-up was missed. Java waits once more. So Java's
   RunUntilShutdownTest counts two waits, and the port's one.
3. **The "work scheduled for now" listener is in the listener list from the start.** Java registers it after
   building the scheduler. It needs only the state and the waiter, and it still acts only once the
   scheduler has started and is not stopping, as in Java. Times are compared in whole milliseconds, as in
   Java.
4. **A polling interval of zero, a heartbeat interval of zero, and zero threads are refused when building.**
   Java accepts the first two. A zero poll is a loop that queries without pause (ekbatan-py measured
   ~10,000 polls a second). With a zero heartbeat, Java's loop fails to start. Negative values cannot be
   written in Rust (`Duration`, `usize`). A zero shutdown wait and a zero grace period for unknown tasks
   stay allowed, as in ekbatan-py.
5. **The builder warns when the pool cannot outnumber the threads.** This is ekbatan-py's measured hazard:
   tasks holding every connection leave the heartbeat none, and another instance runs the work again.
   - A new `DataSource::max_connections()` (default `None`) reports the size. The crate's pool returns its
     size.
   - The warning says to use at least threads + 3 connections, or to give the scheduler its own pool.
   - It is a warning, not an error: tasks that hold no connection are fine with fewer.
   - The hazard and the fix are both tested on all four databases.
6. **`start()` and `stop()` each act once.** A second `start()`, or a `start()` after `stop()`, only logs
   a warning (Java would start its loops again). A second `stop()` logs Java's warning.
7. **Stopping wakes the polling loop rather than interrupting it.** A poll in progress gets Java's one
   second to finish handing its picks to the executor, then it is cancelled. Java's stop order is kept:
   first the polling loop, then the executions (up to `shutdown_max_wait`, then cancelled), then the
   heartbeats. So a running execution keeps its row alive until it ends; a test checks this.
8. **Dropping a running scheduler without `stop()` stops its loops, without waiting.** The loops hold the
   scheduler's insides, so after the drop nothing else could stop them. Java's threads would keep running.
   A warning says so.
9. **One repository serves the scheduler and its client.** Java builds two that differ only in
   `commitWhenAutocommitDisabled`, which is not ported: Diesel runs a statement outside a transaction in
   autocommit. Java's NoAutocommitTest becomes "the start task's row is seen from another connection once
   `start()` returns".
10. **Not ported from the builder:**
    - `executorService`, `dueExecutor` and `housekeeperExecutor`: the crate has no thread pools of its own.
    - `registerShutdownHook`: Rust has no shutdown hooks; the application calls `stop()`.
    - `commitWhenAutocommitDisabled`: see item 9.
    - `alwaysPersistTimestampInUTC`: times are always written and read as UTC, with no switch (layer 6).
    - `statsRegistry` came with layer 11, as `stats_registry`. `THREAD_PREFIX` names no threads here.
11. **A blocking task body cannot be cancelled.** When the stop gives up on one, a warning names its
    execution (ekbatan-py names it too), and a runtime that shuts down waits for it. An async body is
    cancelled at its next `.await`. Both cases are tested.
12. **The two housekeeping loops are tokio tasks that a stop signal ends.** The heartbeat loop runs every
    heartbeat interval; the dead-execution check runs every two. A stop ends their wait at once. Each pass
    catches a panic and logs it, so one bad listener or handler cannot end a loop. The same goes for the
    polling loop, each start task, and each dead-execution handler.
13. **Every failure in a log line is written one way:** `('message')`, or `(panic: 'message')` for a panic.
    That is the crate's `describe`, Java's `ExceptionUtils.describe` without the class name.
14. **`register_scheduler_listener` adds a listener to a built scheduler** (Java's
    `registerSchedulerListener`). Every part of the scheduler shares one listener list, so the scheduler
    keeps one extra listener at the end of the list, and it passes each event to whatever was registered.
    That keeps Java's order (registered ones last, in order) and leaves the list type as it was. It is
    meant for before `start()`, like Java's (whose list is a plain `ArrayList`).
15. **The "no implementation for a dead execution" branch is kept, untested.** The repository drops rows it
    cannot resolve before the check sees them, and the known tasks never change after building, so it
    cannot happen. Java keeps it as a guard; so does the port.
16. **The start tasks schedule without telling any listener.** That is Java's behaviour: it gives them a
    client of their own. A run that reschedules does tell the listeners, as in Java.
17. **Test choices:**
    - **ExecutorPoolTest** allows 30 s, not Java's 1.1 s: half the one-minute poll interval. With four
      databases tested at once beside the heavy cases, 200 runs on MySQL took 1.103 s in one full run
      and 6.6 s in another (load average 28 on ten cores), which broke a first limit of 5 s; alone,
      about 0.7 s, writing the rows included. Anything under the minute proves that no run waited for
      the next poll. The cost: a run that is slow but does not wait for a poll goes unnoticed.
    - **The cluster tests** write 10,000 executions 100 at a time, not one at a time. Since layer 11 they
      count through a stats registry, as Java's do (a listener before).
    - **SchedulerClientTest's "schedule from a running task"** runs on a real scheduler. Java uses its
      manual scheduler.
    - **The tests that drive Java's manual scheduler** wait for layer 12: eight of SchedulerTest, and
      DeadExecutionsTest, DeleteUnresolvedTest, DisabledCronTaskTest, DynamicRecurringTaskTest,
      MaxRetriesFailureHandlerTest, RecurringTaskScheduleTest and one CompatibilityTest.
    - **MssqlClusterTest** is n/a: SQL Server is not ported.
    - **Deleting unknown tasks' rows with a zero grace period** needs "more than zero" to pass (Java's
      `>`), so that case waits 5 ms first.
18. **The database test harness takes a list of cases** (`DB_SCHEDULER_CASE=a,b,c`) and prints each
    case's time with `--nocapture`.
19. **Kept from Java, though it may surprise: an unknown task's grace period counts from the row's own
    scheduled time**, not from when the name was first found missing. So a row that was due long ago is
    deleted at the first check after its name goes unknown, even with the default fourteen days. The
    port keeps Java's rule; changing it would mean the time the name was first seen. A fault check found
    the first version of the case could not tell the difference (its row was nine months old). It now
    schedules at the current time, and a second case checks that nothing is deleted before the grace
    period ends.
20. **A failure seen once and not explained.** In one of 13 full runs, the cluster case on MySQL 8.4
    (two schedulers, lock-and-fetch, 10,000 runs) counted 238 unexpected errors. Every run still
    happened exactly once. It did not come back in 6 rounds of the four cluster cases on all four
    databases, nor in 8 more full runs. Throughout those, a watcher read MySQL's record of its latest
    deadlock (checked by causing one on purpose) and its connection and prepared-statement counters:
    no deadlock, and the counters stayed far below their limits. The case now prints the first error
    lines it logged when the count is not zero, so the next failure names its cause. Two suspects,
    neither shown: (a) a failed connect wakes every caller waiting for a connection with that failure
    (on purpose since layer 6, so a database that is down fails at once, not after 30 s); (b) in this
    case a completion that fails to delete its row only logs; the row is then found dead, and handling
    it can fail again at every check. Java runs its cluster tests only on PostgreSQL and SQL Server.

## db-scheduler port: the older ledger rows (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

The rows of ekbatan-py's Quartz, oracle, error and persistent-cron tests, and two small ones, that no
layer had mapped.

1. **`Error::task_name()` and `Error::instance_id()` added.** They are Java's getters on
   `TaskInstanceException`, which the not-found, currently-executing and execution exceptions
   extend. With one error enum, they let a caller handle every error about one task instance in one
   place, as Java's `catch (TaskInstanceException e)` does; None for any other error. Java's
   `ExecutionException.getVersion()` was not added: only the `TaskInstance` variant has a version,
   and it is a field there.
2. **ekbatan-py's Quartz tests where this port differs from Java** (the table in PORTING.md, "Cron")
   check this port's answer and say what Java does. ekbatan-py refuses `31W`; this port skips the
   months without a 31st, as written down in layer 1.
3. **What croner is given is pinned for QUARTZ**, as ekbatan-py pins croniter's input: the
   day-of-week numbers, the specials, the steps written out. A change to how fields are handed over
   breaks it even when the times stay right.
4. **The oracle's coverage guard** pins floors under the current counts of each kind of Java answer,
   per style: more than 10,000 with times, more than 8,000 refused, at least 50 that end, and more
   than 300 where Java throws in the styles that have `W`. Case files written again with fewer
   cases of a kind fail it.

## db-scheduler port, layer 11: the stats registry (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **OpenTelemetry in place of Micrometer.** Java's `MicrometerStatsRegistry` is
   `OpenTelemetryStatsRegistry`, on the meter the user gives it: OpenTelemetry is what the rest of
   ekbatan-rs reports metrics to (ekbatan-py ported no registry; ekbatan reports no job metrics).
   It keeps Java's four metrics, their names, descriptions and `task` and `result` attributes.
2. **`opentelemetry` is a plain dependency of the crate**, the version the workspace already pins.
   Java's Micrometer dependency is optional; the matching Rust choice would be a cargo feature,
   off unless asked for. Not done: one more build to test, and ekbatan, which will use this crate,
   depends on OpenTelemetry anyway. `opentelemetry_sdk` is only for tests.
3. **How Java's meters map:**
   - the timer is a histogram in seconds (`s`, the unit Micrometer reports a timer in), with
     OpenTelemetry's default buckets, as ekbatan's own histograms; a view can change them;
   - the gauges have no unit, as in Java, so an exporter keeps Java's names;
   - the histogram records whole milliseconds, as Java's `record(toMillis(), MILLISECONDS)` does,
     and the last-run gauge every nanosecond, as Java's `toNanos() / 1E9`;
   - the expected tasks' counters start at zero (an add of zero), as Java's counters exist from the
     start. Their histogram cannot: it starts with the first run, where Java's timer reports a count
     of zero.
4. **Java's three `register` methods are `register_scheduler_event`, `register_candidate_event`
   and `register_execution_event`**: Rust has no overloading. Every method does nothing unless
   overridden, which is what Java's `DefaultStatsRegistry` is for; `DefaultStatsRegistry` is also
   Java's `NOOP`, the builder's registry unless another is given.
5. **No null registry.** Java's adapter takes null and counts nothing, and its builder adds no
   adapter for a null registry. Here the adapter always has a registry, and the builder always adds
   it; the default counts nothing.
6. **A layer 10 fix: the resolver now tells the listeners registered after the build.** Java's
   builder, resolver and scheduler share one list, so a listener registered later hears the
   resolver's `UNRESOLVED_TASK`; the builder here gave the resolver a copy of the list without
   them. Found while placing the registry's adapter, which goes after the listeners given to the
   builder and before those registered later, as in Java. Tested without a database.
7. **The cluster tests count through a stats registry**, Java's `SimpleStatsRegistry`, as Java's do;
   they counted through a listener before.

## db-scheduler port, layer 12: the manual scheduler (2026-12-06, the user's request; plan in db-scheduler/docs/PORTING.md)

1. **How the executions run.** Java's manual scheduler hands each execution to a
   `DirectExecutorService`, which runs it there and then, on the calling thread. Here handing
   work over cannot wait for it (the executor takes it without awaiting), so the manual
   scheduler's executor holds the work, and the poll runs it, in order, before it reports
   `RAN_EXECUTE_DUE`. What is picked, what runs and the order of the events are Java's (tested:
   fetching picks each execution at its turn, lock-and-fetch picks them all first, the poll is
   reported after its runs). The alternative, making handing work over await, would change both
   polling strategies for every scheduler.
2. **The builder's listeners hear the scheduler too.** In Java, the manual builder's listeners
   reach only the resolver (they hear an unknown task, nothing else), and the manual scheduler
   tells only its stats registry. Here they hear everything, as on a real scheduler, and as
   ekbatan-py's do: a test that adds a listener expects to hear the runs, and Java's
   `List.of(new StatsRegistryAdapter(...))` looks like an accident. The alternative: Java's
   exactly.
3. **A settable clock unless one is given** (2024-01-01 12:00 UTC, the `SettableClock` default).
   Java's builder has none until given, and fails where it is first used; ekbatan-py's gives one.
   Only a settable clock is taken, as Java's signature says (a doc test shows another does not
   compile).
4. **`ManualScheduler::start` marks the scheduler started**, as ekbatan-py's does; Java's runs the
   start tasks and leaves it not started. Its state then reads as a started scheduler's would.
5. **It derefs to the `Scheduler`** (Java's extends it), so all of the scheduler's methods are
   there. Java's `start()` override is reached however it is called; a deref is not, so the
   scheduler's own `start()`, called on a manual scheduler, is refused with a warning (it would
   start loops whose work nothing runs). No other type in the crate derefs; the alternative is a
   `scheduler()` accessor.
6. **It is in the crate itself, always compiled**, as Java ships it in its main jar. The
   alternative: a cargo feature, off unless asked for.
7. **Only the settings its build uses.** Java's manual builder inherits every setter of the real
   one, and its build ignores the polling interval, immediate execution, the missed-heartbeats
   limit, the shutdown wait and the failure logging. Here the manual builder has the clock, start
   tasks, stats registry, listeners, interceptors, polling strategy, table name, customization,
   serializer, priority, unresolved grace period, heartbeat interval and threads, each tested.
8. **After a stop it still takes work**, as Java's direct executor does: a poll then fetches,
   and each execution is skipped at its turn, the scheduler shutting down (tested). A real
   scheduler's executor refuses work once stopped, as before.
9. **A panic that escapes a held run is logged and the next one runs.** Nothing escapes a run in
   practice (a run's panics are its failures), as in Java, where an exception escaping would reach
   the caller of `runAnyDueExecutions`.
10. **Java's SchedulerTest calls `executeDue()` on the manual scheduler**; here
    `run_any_due_executions()` (the poll itself is not public), which does the same for a manual
    scheduler.
11. **The test rows waiting for this layer are done**: the client cases of SchedulerClientTest now
    run what they schedule on a manual scheduler, as Java's do; DeleteUnresolvedTest moves a
    manual scheduler's clock 30 days, as Java's; ekbatan-py's built-client case runs its row with
    one. Java's random retry limit (1 to 9) is tried at 1, 5 and 9.

## db-scheduler port, layer 13: the distributed jobs on the crate (2026-12-06, the user's request; plan in db-scheduler/docs/LAYER-13.md)

`ekbatan::distributed_jobs` now runs on the `db-scheduler` crate, as Java's ekbatan runs on
db-scheduler: a `JobRegistry` is one `Scheduler`, each job a recurring task. The earlier claim
code (`store.rs`, `schedule.rs`, `context.rs`) is gone.

**Settled (2026-12-06).** The user chose item 1 (a column type that lasts past 2038: done, EKB-0067)
and asked me to settle the rest myself and tell them only the controversial ones. Changed: 11 (job
runs logged at INFO, as Java and ekbatan-py log them), 13 (`missed_heartbeats_limit` and `clock`
removed, as neither Java nor ekbatan-py has them on the registry), 23 (job metrics on by default;
the user asked why they were off, and the only reason was Java). Kept as written: the rest. The
one controversial item, told to the user: 14 (no shutdown hook).

1. **Decided by the user: `DATETIME(6)`** in ekbatan-rs's own `scheduled_tasks` migrations on MySQL
   and MariaDB (the wallet example's and the examples'), as in db-scheduler's current schema and
   ekbatan's own rule for time columns; good until 9999. A jobs test now runs the scheduler on a
   clock in the year 2500 on all four databases. What I had chose, kept here for the record:
   **`TIMESTAMP(6)` stays** in ekbatan-rs's own `scheduled_tasks` migrations (layer 6, item 9).
   Java's ekbatan examples ship the same file, on purpose ("db-scheduler owns the schema", their
   comment says). It ends in 2038, as Java's does, and needs the jobs pool's MySQL sessions in
   UTC, ekbatan's default. The alternative: `DATETIME(6)`, as db-scheduler's current files.
2. **Every MySQL and MariaDB connection now counts the rows an UPDATE finds, not only those it
   changes** (`client_found_rows` in `connect.rs`; layer 6, item 10). PostgreSQL, Java's drivers
   and diesel-async's own connections already count this way, and the scheduler's heartbeat needs
   it (it can write the time already there). It applies to the whole framework, not only the
   jobs pool, so every count means the same on all three databases; the full suite passes with
   it. Proven by turning it off and on (`diesel_framework_types.rs`). The alternative: set it only
   on the jobs pool.
3. **`Error::Scheduler(db_scheduler::Error)`**, a new variant, for what the scheduler refuses or
   fails at (a missed-heartbeats limit below 4, ...). The alternative: fold those into
   `Error::Config` / `Error::Unexpected` as text, losing the type.
4. **`ConnectionProvider` is the scheduler's `DataSource`**, publicly, with a new `max_size()`
   (the pool's `maximum_pool_size`, which the scheduler's pool-size warning reads). So any ekbatan
   pool can back a db-scheduler `Scheduler` directly. The alternative: a private adapter.
5. **A job's `schedule()` returns `Result<impl IntoSchedule, Error>`**: any of db-scheduler's
   schedules, boxed ones from `Schedules::parse_schedule` too. The `Result` stands for Java's
   `schedule()` throwing: a cron pattern that does not parse fails `build()`, naming the job
   (Java refuses a null schedule there). The alternative: return the schedule bare and check
   elsewhere.
6. **A job gets db-scheduler's `ExecutionContext`, as Java's does; ekbatan-rs's own context is
   gone.** This changes the job API: `ctx.is_shutting_down()` is now
   `ctx.scheduler_state().is_shutting_down()`, `ctx.heartbeat_state()` is
   `ctx.currently_executing().heartbeat_state()`, `ctx.execution_time()` is
   `ctx.execution().execution_time()`, and `ctx.sleep(d)` (a sleep that woke on stop) has no
   counterpart. The event jobs now wait in 100 ms steps, checking for a stop between them
   (tested: two jobs waiting on a 30-second delay see `stop()` within 100 ms). This replaces the
   earlier item "`ExecutionContext` gained `is_shutting_down()` and `sleep()`" (local event
   handler, item 3). The alternative: wrap db-scheduler's context in an ekbatan one that keeps
   `sleep`.
7. **`JobRegistryBuilder::build()` is async**, as the crate's `SchedulerBuilder::build` is; from
   blocking code, `block_on(jobs.build())`. The examples and docs say so.
8. **Each job's name and schedule are asked once, at `build()`** (Java's), not when the job is
   added. A blank name's error names the job's type (`std::any::type_name`), as Java names the
   class.
9. **Errors.** The builder's checks give `Error::Config` (Java throws `IllegalArgumentException`
   or `NullPointerException`); the check in `start()` gives `Error::Unexpected` (Java's
   `IllegalStateException`), with Java's two messages ("could not verify ..." and "N of M job(s)
   were not registered ..."). When that check fails the scheduler is left running, as in Java;
   the docs tell the caller to `stop()` it. The alternative: stop it before returning the error.
10. **The database type is set from the pool's dialect** (PostgreSQL, MySQL 8 and later,
    MariaDB), so `build()` opens no connection (Java's `jdbcCustomizationFor(url)`). MySQL before
    8 is never assumed: ekbatan supports 8 and later. Java's and ekbatan-py's "unknown database"
    fallback cannot happen here (three dialects), so there is none.
11. **Changed: a job's start and end are logged at INFO, as Java and ekbatan-py log them**, and as
    the rule of the first section says (Java's levels). This replaces the examples' item 8 below,
    which had moved them to DEBUG. What I had first written: **A job's start and end are logged at
    DEBUG; Java logs them at INFO.** Kept from the earlier
    Rust code: a job on a one-second delay would write two INFO lines a second. A failure is
    logged at ERROR with its error, and a panic at ERROR with its message and then carried on, so
    the scheduler records the run as failed. The alternative: Java's INFO.
12. **`build_manual(clock)` and `ManualJobRegistry`** (ekbatan-py's; Java's tests use db-scheduler's
    `TestHelper` directly): a registry on a manual scheduler. It does not use the polling
    interval, the shutdown wait, the missed-heartbeats limit, `clock` or the customizer (the
    manual builder is another type). The alternative: a second customizer for the manual builder.
13. **Changed: `missed_heartbeats_limit` and `clock` are removed** from the registry's builder, as
    neither Java's nor ekbatan-py's has them; `customize_scheduler` sets both on the scheduler
    (tested: the year-2500 clock above is given that way). `with_jobs` stays (Java's). What I had
    first written: **`missed_heartbeats_limit`, `clock` and `with_jobs` stay** from the earlier Rust builder.
    Java has `withJobs`, reaches the limit through `customizeScheduler`, and has no clock setting.
    Kept because they existed and are tested (the clock: a scheduler ten years ahead writes and
    runs its first slot then). The alternative: drop the two Java lacks.
14. **Kept, and the one controversial item (told to the user). No shutdown hook**, as before this layer: the app calls `stop()`; the examples do on Ctrl-C
    (and SIGTERM in the worker). Java's registry adds a JVM shutdown hook unless told not to
    (`registerShutdownHook(false)`), and ekbatan-py's takes SIGTERM where nothing else handles it.
    The alternative: a `register_shutdown_hook` that stops the registry on SIGTERM and Ctrl-C.
15. **`ekbatan` re-exports the crate** (`ekbatan::db_scheduler`), and `distributed_jobs`
    re-exports what a job needs (the schedules, `ExecutionContext`, `HeartbeatState`,
    `Scheduler`, `SchedulerBuilder`, `SettableClock`, `ZoneId`, `ManualScheduler`), so an app needs
    no db-scheduler dependency of its own. The alternative: apps depend on the crate.
16. **As many threads as jobs** (Java's `threads(jobs.size())`). ekbatan-py's `workers(n)` is not
    added: `customize_scheduler(|b| b.threads(n))` does the same (tested).
17. **`Schedules::daily` and `Schedules::cron` follow the machine's zone** (db-scheduler's and
    Java's rule); ekbatan-rs's earlier `Schedule::daily` was UTC. The docs recommend the
    `_in_zone` forms with `ZoneId::utc()`, and `ZoneId` is re-exported. The alternative: an
    ekbatan-only helper that defaults to UTC.
18. **Two row rules change with db-scheduler's**: a changed schedule now applies when an
    instance starts (a daily or cron job moves to the new time; a fixed delay only ever moves
    earlier), where the earlier code waited for the next run; and a job switched off (disabled
    schedule) has its row deleted at start, where the earlier code left it (tested). A row whose
    job is gone is deleted after 14 days unknown to a running instance. Docs updated.
19. **`JobsConfig` gives Java's messages** ("ekbatan.jobs.polling-interval must be positive, but
    was PT0S. ... tight loop."), reads negative durations (`PT-1S`) to refuse them with those
    messages, and treats a null value as unset (Java's `Optional.ofNullable`). Before, a negative
    value was "not an ISO-8601 duration" and a null was refused.
20. **The crate's `SchedulerBuilder` `Debug` now shows the database type and the shutdown wait**,
    so a test can see what the registry set (Java's test reads the field by reflection).
21. **The wallet-example test helper can start the newest MySQL** (`start_current_mysql`, 26.7),
    and the jobs test runs on all four servers; the other wallet-example tests stay on three.
22. **The "no row" case uses a real read-only database user** (`jobs_reader`, a fixed test
    password, inside the throwaway test container, never printed), where ekbatan-py uses a stand-in
    scheduler: its write fails and its read works, which is the case to catch.
23. **Changed: job metrics are on by default**, under ekbatan's meter (scope
    `io.ekbatan.distributedjobs`): db-scheduler's `OpenTelemetryStatsRegistry`, made when a
    registry's first run finishes, so a meter provider installed after building is still used.
    Like the rest of ekbatan's telemetry, it records nothing until the app installs an SDK. An
    app's own stats registry, set through `customize_scheduler`, replaces it; `build_manual` has
    none (tested: `job_metrics.rs`). Java's ekbatan reports no job metrics; the only reason I had
    for off was that. What I had first written: **job metrics stay off unless asked for.**

## Migrations as Java's and Python's (2026-12-08, the user's request; plan in MIGRATOR-LEDGER.md)

The user agreed C1, C2, C2a, C4, C5, C5a, C5b, C6, C7 and C7a, and kept K1-K8. C3 (files in
folders, `.SQL` in capitals) is not done: the user wasn't sure it is useful (settled 2026-12-08,
when the user asked for such decisions to be made without them: dropped). sqlx still runs each file; the framework now decides what runs, as Flyway does in Java
and ekbatan-py's helper does in Python.

1. **A newer release's repeatable migrations are left alone** (C7a, taken further than agreed;
   settled 2026-12-08: kept, for the reason below). Agreed was: one a newer release *added* is warned about, not refused.
   I also leave alone one a newer release *changed*, *marked deleted*, or *failed* on: the older
   release warns and does not apply its own text over it. Flyway (and so Java and Python) would
   apply the older text, as it can't tell. Why: during a rolling deploy or a rollback the newer
   release's code is still running, and its view or function is the one it was written for; an
   added column is something older code copes with, a column taken away from under newer code is
   not. How: each `_ekbatan_migrations` row records the newest numbered version of the release
   that wrote it (`newest_version`). The limit: two releases with the same numbered files can't
   be told apart, and each applies its own text over the other's. The other choice is Flyway's:
   always apply this release's text.
2. **Renaming an applied file is now refused** (`DescriptionMismatch`), as Flyway and ekbatan-py
   refuse it; sqlx ignored the name. It wasn't in the list as such (settled 2026-12-08: kept). `repair()` records the new
   name.
3. **Found and fixed: the migration lock was never taken on MariaDB.** sqlx asks for it with
   `GET_LOCK(name, -1)`; MariaDB refuses -1 (NULL, warning 1411) and sqlx ignores the answer. So
   two instances starting together could run one file twice (seen in the test: "Duplicate
   entry"). Now the framework takes it itself, `GET_LOCK(name, 10)` in a loop, on sqlx's own lock
   name, logging once that it waits. This was so since EKB-0008.
4. **Found and fixed while checking T1: the app's PostgreSQL connections dropped an `sslmode`
   written into the URL.** `?sslmode=require` on a server without TLS connected unencrypted
   (measured: `pg_stat_ssl.ssl = false`); the URL's value now counts, and a property wins over it,
   as with sqlx, libpq and Java's driver. Also for migrations, two of sqlx's own meanings now
   follow the app's connections: `allow` tries TLS first, and `require` with `sslrootcert` checks
   the chain. MySQL logins without TLS: see Diesel item 9.
5. **A file marked deleted moves out of `_sqlx_migrations`** into a `DELETE` row in
   `_ekbatan_migrations`. sqlx's table has the version as its key and no place for a mark, and so
   it keeps holding exactly the files the release has, which a plain sqlx migrator then agrees
   with. Put back, such a file is below the newest version, so it is refused.
6. **A failed row counts towards the current version** (`initial_version`), as Flyway counts it.
7. **Failed rows are what sqlx writes**: none on PostgreSQL (the file and its row roll back
   together, or, outside a transaction, the row is written only after the file), one on MySQL and
   MariaDB when a schema change had committed. MySQL and MariaDB run every file in a transaction,
   marked or not, as sqlx does there.
8. **Old checksums still match.** The checksum is now taken over the text with Windows line
   endings and a byte-order mark taken out (C4). A history written before, from a checkout with
   either, still matches: those forms of the file are accepted too.
9. **The error changed shape.** `Error::Migration { target, source: MigrationError }`, with
   `Validate(problems)`, `Failed { migration, kept_as_failed, source }` and `Database { step,
   source }`; it prints as `<target>: <what went wrong>`. Every problem with the files is listed
   at once, each with what to do, as Flyway's validate lists them.
10. **Smaller ones.** `_ekbatan_migrations` is made only when first needed, and `repair()` on a
    database never migrated creates nothing. Its `execution_time` is in nanoseconds, as sqlx's.
    A row type it doesn't know (one a newer release might add) is warned about and skipped.
    Repeatable files run in Java's string order of their descriptions, as Flyway's; two with one
    description are refused with Flyway's message. A lock wait has no time limit, as before.
11. **`embed_migrations!` and new files** (T2): a macro can't make Cargo watch a folder, so a file
    added is picked up only with a `cargo:rerun-if-changed` line in `build.rs`. Documented; the
    wallet example's build script now watches its MySQL and MariaDB folders.

## Keyed locks as Java's and Python's (2026-12-08, the user's request; plan in LOCKS-LEDGER.md)

The user asked for these decisions to be made here, with each finding and each fix re-checked by a
run before the fix.

1. **The in-process provider stays**, though Java and Python removed theirs (no use in the
   framework; a fake serves tests better). In Rust an app can't build an `AsyncLease` (its
   constructor is private, compile error E0624), so it can't write a fake provider; the in-process
   one is the database-free stand-in for tests. Its docs say so.
2. **A lock's connection goes back to the pool only after a clean unlock.** Found: a lease dropped
   on a thread with no runtime (all three databases) and a `release()` cancelled part way
   (PostgreSQL) left the lock held by a pooled connection, so no other instance got the key until
   the pool closed that connection. The old comment said the database freed the lock; it didn't.
   Now any other path closes the connection, inside ekbatan's runtime when none is current (bb8
   may open a replacement in the background, which needs one).
3. **PostgreSQL's lock timeout is read by its code, 55P03**, as Java and Python read it. It was
   read by its English message, so on a server answering in another language a timed-out wait was
   an error and `acquire` failed after its first 5 s. A comment said Diesel hides the code; Diesel
   2.4 gives it (`sqlstate()`, checked on an English and a German server). My first idea, a PL/pgSQL
   block raising a message of ours, was dropped for it.
4. **The round given all the time left ends the wait.** MySQL rounds a GET_LOCK wait to the
   nearest second, and Rust asked again until the clock ran out: a 300 ms try sent about 295
   statements. Now MySQL's rounding happens once, as with Java and Python (300 ms gives up at once,
   700 ms waits a second). The other choice, rounding up so it never gives up early, would wait
   longer than `max_wait`.
5. **A wait too long to count (`Duration::MAX`) is no limit**, like `acquire`; it panicked
   ("overflow when adding duration to instant"). tokio's `timeout` treats it the same way.
6. **A blank key and a zero `max_hold` are refused** (`Error::Invalid`), as Java and Python refuse
   them, before any connection is taken; in the in-process provider too.
7. **`Error::Lock { key, source }`** for a failing lock backend (Java's `LockAcquisitionException`,
   Python's `LockAcquisitionError`), in place of `Error::Unexpected(text)`, which lost the cause.
   It prints as before: `lock '<key>' could not be acquired: <cause>`.
8. **Failed releases are logged**, as in Java and Python but in Rust's wording: ERROR when the
   unlock fails, WARN when the database says the lock was no longer held, WARN when PostgreSQL's
   `lock_timeout` can't be set back (that connection is then closed, not reused).
9. **Found while re-checking 3: a timed-out wait whose `lock_timeout` reset failed went back to the
   pool with the wait's timeout still set on it.** Now it is closed, as Java closes it. No test:
   the reset can't be made to fail on a live connection.
10. **Still no Redis provider** (Java and Python have one): it needs the `redis` crate, so it waits
    for the user (item 9b.5). (The user asked for it the same day: see the next section.)

## The Redis keyed lock provider (2026-12-08, the user's request; plan in LOCKS-LEDGER.md)

"do the redis as well, it's important". Settled here, each with its reason; Java's behaviour
throughout, measured on Redis 8.12 and Valkey 9.2.

1. **Redisson's layout, shared with Java and Python** - the user's call (2026-12-08): "sharing
   should be possible, so use the java python format". (First built as a plain string with a
   token, on "sharing is not a goal"; Java and Python already shared one lock, Python writing
   Redisson's layout byte for byte, and Rust's string would have made a Java or Python client get
   WRONGTYPE instead of waiting.) A held lock is a hash at `ekbatan-lock:<key>`, one field
   `<provider id>:<n>` counting 1, `PEXPIRE` = `max_hold`; a release runs Redisson's unlock
   script verbatim (latch key included) and publishes `0` on `redisson_lock__channel:{<key>}`,
   with Redisson's brace rule for keys holding a `{`. Checked against Redisson 4.8.0, the version
   Java pins, by the scripts' SHA-1 taken from its source (Python's copy is identical; its comment
   still names 3.39.0, unchanged since). The SQL locks were already shared: Java turns keys into
   the same numbers.
1a. **The lock script is Redisson's but for one branch.** Redisson counts an owner that already
   holds the key up again (a re-entry), and sends its lock script without retrying, since a
   re-sent try would count twice. Rust re-sends after a lost answer (item 5), and its leases never
   re-enter, so an owner already in the hash can only be its own re-sent try: it renews the expiry
   and counts as taken, without counting up. Seen failing with Redisson's script verbatim: an
   acquire whose two tries both ran (their answers timed out) counted its owner twice, and its
   give-back left the key held. What is stored stays Redisson's.
2. **The `redis` feature, and `ekbatan::redis`**: opt-in, as Java's separate module; the client
   crate re-exported, as Java's `api` dependency on Redisson. redis 1.8.4, the newest stable (two
   days old; the two-week rule is suspended), with tokio, its reconnecting connection, scripts, and
   TLS on rustls with Mozilla's roots: one rustls, one crypto backend (`ring`), checked.
3. **`Error::Lock`'s `source` is now any error** (`Box<dyn Error + Send + Sync>`), as Java's
   `Throwable` cause: an ekbatan `Error` from the SQL provider, a `redis::RedisError` from the
   Redis one; reaching the SQL cause takes `downcast_ref::<Error>()`. It was `Box<Error>` since
   EKB-0074, not pushed.
4. **Redisson's numbers for timeouts and reconnection**: 3 seconds for an answer (redis's own is
   500 ms) and 3 reconnection attempts (redis's 6, with growing pauses, kept every lock call
   waiting 9.5 s while Redis was down, measured; now 1.2 s). `connection_config()` takes the
   app's own.
5. **A script is sent once more after a dropped connection or a timeout.** Both scripts are safe
   to repeat: the lock by item 1a, the unlock by Redisson's latch, which answers a repeat with the
   first answer. This is what
   carries a provider over a Redis restart, and over a runtime that ended: the first command on
   the dead connection fails, the second goes through the reconnected one (seen failing without
   it).
6. **Anything given up part way gives the key back**: an acquire cancelled, or failing because its
   answer was lost (a timeout, a connection dropped while it waited), sends its owner's release
   in the background (Python does this for a cancellation). One refused outright (a refused
   connection, a wrong password, an error reply) sent nothing and gives nothing back, so a Redis
   that is down doesn't add a WARN to every failed call. One out of reach (the network down)
   still does: redis gives the same "timed out" for a connection never made and an answer never
   received, and giving back when unsure is the safe side. A lease dropped with no runtime is
   released on ekbatan's own runtime (the SQL provider closes its connection instead). Each seen
   failing when broken: no give-back, none after a lost answer, one after a refusal, no release
   without a runtime.
7. **At `max_hold` nothing is sent**, as in Java and Python: the expiry, which is `max_hold`, has
   freed the key. Checked by counting the scripts Redis ran.
8. **Java's log levels**: a release finding its token gone DEBUG, a failed release ERROR; a failed
   give-back WARN. No metric: Java has none (Python added one).
9. **One connection per waiter while it waits**, as Python; Redisson shares a few among all
   waiters. Simpler, and documented: a thousand waiters are a thousand connections.
10. **One server only: no Redis Cluster, no Sentinel**, which Java's Redisson takes and Python
    doesn't; and no Redlock, as in Java. Documented. Cluster support would need redis's cluster
    client and another way to listen for releases.
11. **The ACL list in the docs is tested**, with a user holding exactly that list, on keys with and
    without a `{`. Redisson's unlock script takes the channel as one of its keys, so the channel
    needs a key pattern as well as a channel pattern (found by that test: NOPERM). Java's and
    Python's providers need the same list.
12. **TLS is tested on Valkey**: its image has `openssl` to make a certificate at start-up, and
    Redis's doesn't; the client side is the same code either way.
13. **Sharing is tested two ways.** In the suite, a client running Redisson 4.8.0's own scripts
    and listening on its channel waits for Rust's leases and wakes Rust's waiters, both ways, and
    a key with a `{` gets Redisson's channel name (seen failing with another message or channel
    name). Outside it, once: Java's provider and Python's provider against the same Redis as
    Rust's (LOCKS-LEDGER R13).

## A connection whose query lost it is never lent again (2026-12-09, from CI's failure after EKB-0077)

CI failed on `pool_health.rs` step 2 on PostgreSQL: a connection the server had just closed was lent
again. Settled here, each with its reason; the log is in DIESEL-REWRITE.md.

1. **HikariCP's rule, as the docs already promise "the way Java's HikariCP does it".** A query that
   fails because its connection is gone marks the connection broken, and the pool throws it away
   when it comes back: the driver lost it, or the SQLSTATE is class 08, `0A000`, `01002` or
   `57P01`-`57P03` (HikariCP 7.1.0's list, read from its class file). Left out: two codes only
   Sybase sends, and three vendor error numbers, which Diesel doesn't pass on.
2. **`0A000` kept**, as in Java, though it also means a plain unsupported statement: the cost is one
   new connection after such an error.
3. **No log line.** HikariCP logs a WARN when it marks a connection broken. The Rust pool logs
   nothing anywhere, and the caller already gets the error.
4. **Tested without luck:** step 2b raises "connection gone" on a healthy connection; without the
   rule it fails on all three databases every time. The race itself was measured once outside the
   suite: 31 of 300 kills lent the dead connection again without the rule, 0 of 300 with it.
5. **Where the rule runs: every query through `Db` / `AsyncDb`** (repositories, actions, the event
   writers, the app's own queries). Not the job scheduler's own queries: the db-scheduler crate runs
   them on the connection it is lent, in eight places, so ekbatan never sees their errors. Left so:
   on PostgreSQL the race costs at most one more failed query, after which the driver knows and the
   connection is thrown away; hooking it in means a change to the crate's `LentConnection`. (The
   SQL keyed lock throws its connection away after any error already.)


## A batch too big for one statement (2026-12-10, from ACTIONS-LEDGER.md A1)

An action adding 6000 wallets failed on all three databases (PostgreSQL "error encoding message to
server", MySQL and MariaDB "Prepared statement contains too many placeholders"); Java's same action
writes them. Settled here:

1. **Split, as the values allow.** One statement carries at most 65535 values on all three
   databases (PostgreSQL's wire protocol counts them in 16 bits; MySQL and MariaDB cap
   placeholders there). A batch with more is written in statements of
   `rows_per_statement(columns)` rows, in order. Java's jOOQ instead writes the values into the
   SQL text past its limit; Diesel has no such mode, and building SQL text from values is what
   bound values exist to avoid.
2. **No transaction of the framework's own: changed on 2026-12-12 at the user's word.** The
   statements first ran in a transaction of their own, or in a savepoint when one was open (an
   action's), to stay all or nothing as one statement is. The user rejected that: the framework
   must not open a transaction or a savepoint the caller can't see. They now run one after another
   on the db they were given. Inside the caller's transaction they join it, so an action's batch is
   still all or nothing; outside one each commits as it runs, and a failed statement leaves the
   ones before it saved. The docs say to pass a transaction when a large batch must be all or
   nothing. A batch that is small enough is still one statement, as before.
3. **Split by the count of values only, not by bytes.** MySQL refuses a statement over
   `max_allowed_packet` (64 MB by default; MariaDB's is 16 MB), so 5041 event rows of 3 KB each
   could still fail there. Java's one statement would hit that sooner; left.
4. **Where:** the four ready-made batch writes (`add_all`, `add_all_no_result`, `update_all`,
   `update_all_no_result`), the event rows, and the local event handler's notification rows.
   `TableRecord` has a new `COLUMNS` constant, which schemagen writes; a hand-written
   `TableRecord` must add it.
5. **A stale row in a split update:** the counts of the statements are added up and checked as one
   statement's count. Without a transaction (`update_all_no_result(None, ..)`), the other rows
   stay written and the stale error is raised, as Java's one statement does outside a transaction.

## The partial-commit alarm on a panic or a dropped call (2026-12-10, from ACTIONS-LEDGER.md A2)

A cross-shard call cancelled after its first shard committed kept that shard's rows and logged
nothing; the docs said so. Java catches every `Throwable` there and raises its CRITICAL line.

1. **A guard in the loop over the shards raises the same line**, with Java's words, when the loop
   stops without returning: on a panic (the error reads "Panic: the call panicked before this
   shard committed") or when the caller drops the call ("Cancelled: the call was dropped before
   this shard committed"). The span flags
   are set as for an error.
2. **Only for a partial commit.** A call stopped before any shard committed leaves nothing written
   (the open transaction's connection is thrown away and the database rolls it back), so nothing
   is logged for it, as before; a cancelled request is common and not an error.
3. **Dropped during a `COMMIT`:** the shard may have committed. The line still names it as the one
   that failed: the executor can't know, and the line's job is to make someone look.

## An event's shape (2026-12-10, from ACTIONS-LEDGER.md A4 and lead P5)

1. **A unit or tuple struct is refused at compile time.** It used to compile and fail every
   action that emitted it ("event must serialize to a JSON object"). The message says to write
   `{}` for an event with no fields.
2. **A field written as `modelId` or `modelName` is refused at compile time.** A run showed the
   damage: PostgreSQL and MySQL kept the event's value in place of the model's id; MariaDB stored
   the key twice. The macro reads serde's `rename` and `skip` on the field, so a `model_id` field
   given another key is fine. Java can't have it: its event class holds `modelId` itself.
3. **Any other way such a key gets in is refused when the payload is built**, with
   `Error::Invalid`, and the shard rolls back: a `#[serde(flatten)]` field, a container attribute,
   a hand-written `to_json`. It costs one more parse of the event's JSON, which allocates nothing;
   only top-level keys count. Not chosen: letting the model's value win (or the event's), which
   drops the other without a word.

## Log lines in Java's words (2026-12-10, from ACTIONS-LEDGER.md A5)

1. **Transactions log Java's four lines**: `Transaction started` and `Transaction committed` at
   DEBUG; `Transaction rolled back [shard=(0,0)]: <kind>` at WARN when an error ended it (a failed
   `COMMIT` included, as Java's catch covers it); `Evicting connection from pool - rollback failed
   ...` at WARN when the rollback failed too (`commit failed` when a failed `COMMIT` left the
   connection broken: Diesel doesn't always follow one with a `ROLLBACK`). A `rollback()` called on purpose, which Java has no
   form of, logs `Transaction rolled back` at DEBUG without a kind: nothing failed.
2. **Shards in log lines are Java's text**: `ShardIdentifier`'s `Debug` is now Java's
   `toString()`, `ShardIdentifier(1, 0)`, so lists print as Java's do; the transaction lines use
   Java's `[shard=(1,0)]`. `Display` stays `1/0`: it is documented, and error messages and span
   attributes use it. Not chosen: changing `Display`, which changes documented errors and the span
   values dashboards read.
3. **An error's kind stands in for Java's exception class**: the variant's name (`StaleRecord`,
   `Database`, `Action`), in the rolled-back, failed and `CRITICAL` lines. An app's own error is
   `Action`: the boxed error's type has no name at run time. The retry line names what matched:
   `StaleRecord`, or the simple name of `RetryOn::error::<E>()`'s type, as Java names the class
   (it gave the full path before).
4. **An unknown shard routed to the default logs a WARN each time**, as Java's `effectiveShard`
   does. A deployment that sees it often and means it can raise that target's level.
5. **"Resolved N entity types"** counts the plan's model and entity types, as Java's
   `plan.changes().size()`.
6. **After a failed rollback the framework marks the connection broken itself**, so it is thrown
   away whatever Diesel's own state says.
7. **A panic or a dropped call in the shard loop** is named `Panic` or `Cancelled` in the
   `CRITICAL` line.

## An action's params keep serde's keys (2026-12-10, from ACTIONS-LEDGER.md A7)

> Superseded on 2026-12-12 by the user's decision below: params are camelCase, forced by
> `#[action_params]`.

1. **The framework doesn't rename params keys.** Java writes its field names (`ownerId`) and
   Python converts `owner_id` to `ownerId`, but once Rust params are JSON the framework can't tell
   a struct's fields from a map's keys, and a renamed key would no longer read back through the
   app's own `Deserialize`. The docs say to put `#[serde(rename_all = "camelCase")]` on params, as
   all the examples do. Not chosen: a `#[action_params]` macro, which is that same one line in a
   new place.

## An action's params are camelCase, forced by `#[action_params]` (2026-12-12, the user's decision)

The user asked for params to be written in camelCase whatever the app writes, as Java's are and
as events already are, while nothing is released and no row is stored yet. Reverses A7's "docs
only".

1. **At compile time, not by renaming JSON keys.** `#[action_params]` puts serde's
   `rename_all = "camelCase"` on the struct, so the params are written and read back by the same
   rule. Renaming keys after the params are JSON can't tell the struct's fields from a map's keys
   and can't be undone: a map key `userId` would be written `userId` and read back `user_id`, the
   app's data changed.
2. **Forced.** Both `Action` traits require `ActionParams`, which the macro implements; params
   without it don't compile, with a message naming the macro (`#[diagnostic::on_unimplemented]`).
   The trait is public and documented (as `AnyModelEvent` is), so nothing stops a hand-written
   `impl`; the docs say not to.
3. **The macro derives `Clone`, `Debug`, `Serialize` and `Deserialize`**, as `#[model_event]`
   does, and refuses a `#[derive]` of any of them with a message saying so (the compiler would
   otherwise report conflicting implementations).
4. **Refused shapes, as `#[model_event]` refuses them:** a unit struct, a tuple struct and an enum
   (Java's params are records: a JSON object), with a hint to write `{}`. `()` doesn't implement
   the trait, so it's refused at compile time too; it used to fail when the action ran (`null`).
   The run-time check that params are a JSON object stays, for a custom `Serialize`.
5. **Refused serde container options:** a `rename_all` (or `rename_all_fields`) of the params' own,
   and `transparent`, `into`, `from`, `try_from`, which write or read another type's JSON in place
   of the fields. serde refuses a second `rename_all` and the compiler a second `derive(Clone)` by
   themselves (their compile_fail doctests fail with the macro's checks taken out too); the
   macro's checks give those a message that says why. The `transparent` doctest compiles with the
   check taken out (run).
6. **Generic params are allowed** (`#[model_event]` refuses generics because of its
   `ModelEvent<Model>` impl; params have no such impl). Other serde options
   (`deny_unknown_fields`, `default`, field `rename`s) are the app's: the macro puts its derive
   and serde line before the app's attributes, so a `#[serde(deny_unknown_fields)]` below it
   compiles (doctest).
7. **A struct nested in the params keeps its own serde rules**, as one nested in an event does:
   it needs its own `rename_all = "camelCase"`. The docs say so.
8. **Left alone: `#[model_event]` adds its derive after the app's attributes**, so a container
   `#[serde(deny_unknown_fields)]` below it doesn't compile ("derive helper attribute is used
   before it is introduced"; run on 2026-12-12). Not part of this change; the same one-line
   reorder would fix it.

## `#[action]` writes an action's trait impl (2026-12-12, the user's design; ACTIONS-LEDGER.md A8)

The user's design: `#[ekbatan::action]` on the action's own `impl` block holding `perform`; a
plain `fn` makes `impl Action`, an `async fn` makes `impl AsyncAction`; `type Params` comes from
`params: &P`, `type Result` from `Result<R, _>`; the principal is optional; both traits stay
public and unchanged; actions are built with struct literals, so no `new()`; the clock stays a
field the caller sets. Settled here:

1. **Other methods in the `#[action]` block are allowed.** They are written back as an inherent
   `impl` with the block's attributes and generics. The examples' helpers (`resolve_shard`,
   `fail_on_source`) moved into their action's `#[action]` block, after `perform`: one block per
   action. Leaving them in a block of their own would compile just as well.
2. **Generic actions work.** The impl's generics and `where` clause go on both impls
   (`#[action] impl<T: 'static> Echo<T>`; `tests/actions.rs` runs `Echo<Wallet>` on the three
   databases).
3. **Each refusal points at the user's own code.** It is a `syn::Error` spanned on the receiver,
   the parameter or the return type at fault, and says what `perform` should look like. Six of
   the eight refused shapes would fail without the macro too, but with the trait's mismatch
   errors (E0050, E0053), or a misleading one: a swapped plan and params gives "`ActionPlan` is
   not action params" (run, with an unchecked macro). So their `compile_fail` doctests can't
   notice a lost check. The macro crate's unit tests check each message instead, and each fails
   with its check switched off (11 checks, run one at a time).
4. **Two hand-written impls are kept as tests, labelled.** `SyncDeposit` (`tests/blocking.rs`,
   `impl Action`) and `DoesNothing` (`tests/actions.rs`, `impl AsyncAction`). The `ekbatan`
   crate's own registry tests (`Plain`, `Echo`) stay hand-written too, because of item 5.
5. **The generated code names `::ekbatan::blocking::Action` and `::ekbatan::aio::AsyncAction`,**
   as the other macros name `::ekbatan`. So the `ekbatan` crate's own unit tests can't use it, as
   they can't use `#[action_params]`. No `extern crate self as ekbatan`.
6. **What `perform` may look like.**
   - Accepted: `Result<R, E>`, and a one-argument alias `Result<R>`, whose first argument is the
     result.
   - `pub fn perform` is accepted, and the `pub` dropped: a trait method has none.
   - Refused: `self: &Self` (write `&self`); a `const`, `unsafe` or `extern` `perform`; generics
     on `perform` itself (put them on the impl); `Self::Params` or `Self::Result` in the
     signature (the associated type would name itself).
   - A principal of a type other than `Option<..>` is refused. A plan of the wrong type gets the
     compiler's own mismatch error, on the user's line.
7. **The macro is named `action`, like the module `ekbatan::action`.** Macros and modules live
   apart, so `use ekbatan::{action, ..}` brings both, and `action::ActionPlan` still means the
   module. A scope with its own `action` item can't take that import: `mod action {}` plus
   `use ekbatan::action;` fails with E0255 (run). The reference page says to write
   `#[ekbatan::action]` there. The wallet example's root has `mod action;`, but its action files,
   where the macro is used, have no `action` of their own. A test file's own `macro_rules! action`
   (`tests/logs.rs`) compiled next to `#[action]`, but was renamed `staging_action!` so readers
   don't mix the two up.
8. **syn's `full` feature is turned on for `ekbatan-macros`,** to parse an `impl` block. syn was
   already a dependency; nothing new was downloaded, and `Cargo.lock` is unchanged.
9. **Struct literals.** The 49 `new()`s that only moved their arguments into fields are gone,
   and those fields are `pub`. Registrations are struct literals:
   `WalletCreateAction { clock: Arc::new(SystemClock) }`. A constructor that does more would stay
   (none in the repo).
10. **A `perform` that leaves the principal out is still handed it, and ignores it.** The
    executor's log line and its `ekbatan.action.principal` span attribute carry it either way.

## Database configs like Java's and Python's (2026-12-12, asked by the user; docs/DB-CONFIG-LEDGER.md)

The ledger has 67 rows; 21 gaps were closed. The calls made on the way:

1. **On PostgreSQL the app reads libpq's environment and `~/.pgpass`, as the migrator always did
   (C31).** sqlx, under the migrator, fills what the config leaves out from `PGUSER`,
   `PGPASSWORD`, `PGSSLMODE`, `PGSSLROOTCERT`, `PGAPPNAME`, `PGOPTIONS` ... and `.pgpass`;
   tokio-postgres, under the app, read none of them. So one config could log in one way for
   migrations and another for the app (a `PGSSLMODE=require` on the machine encrypted only the
   migrations). The app now reads them the same way, in sqlx's order, with sqlx's `.pgpass`
   rules (the Linux-only permission check included), so the two agree; the config and the URL
   still win. The other way to make them agree - stop sqlx reading them - is not open: sqlx
   reads them when its options are made, and some (the password, `PGOPTIONS`, the root
   certificate) can be added to there but not cleared. psql and Python (libpq) read them too.
2. **With no username, MySQL and MariaDB log in as the operating-system user, on both paths
   (C67).** Before, the app sent an empty user name and the migrator logged in as `root`
   (sqlx's default): two different users from one config. The OS user is what the `mysql`
   client and PyMySQL use, and what PostgreSQL's drivers use (after `PGUSER`). `root` was
   dropped because a config that silently logs in as root is the worse surprise. A WARN says so
   as each pool and the migrator start (Java's `DataSources` warns too). `whoami` became a
   direct dependency for this: tokio-postgres and sqlx already built it, nothing was downloaded.
3. **A URL with several hosts is refused (C4); failover is not built.** tokio-postgres reads
   several hosts but sqlx reads one, so such a URL connected the app and failed the migrations.
   Java's drivers' other forms (`jdbc:mysql:aurora://`, `jdbc:mariadb:sequential://`,
   `jdbc:postgresql:db`) are refused by name, with the form that is read (C3).
   **Lifted on PostgreSQL by the user's decision of 2026-12-13 ("Several hosts, and no login in
   a connection string").**
4. **Every URL is checked for a login and for secrets, however the config was made (C32-C35).**
   Before, only `from_jdbc_url` checked for `user@`, and a `?password=` in a URL built with
   `DataSourceConfig::new` was printed by `Debug` and used by tokio-postgres (probe P1). Now
   `validate` - which every pool and the migrator run - refuses a login before `@` and a
   login or secret in the query with Java's `JdbcUrlCredentials` names and message, and `Debug`
   hides every query value. An empty `//@host` is no login, as in Java.
5. **Three driver settings were added; the allowlist stays (C23-C26).** `connect_timeout` (all
   three databases), `options` (PostgreSQL) and `init_command` (MySQL, MariaDB): the ones Python
   has and Rust lacked that both drivers can honour alike. Each reaches the app's and the
   migrator's connections. Names stay checked against a list: the values feed two drivers
   (Diesel's and sqlx's), so a name passed through unread on one of them would mean different
   things on the two. *(Replaced 2026-12-13, once A2 left one driver: every name goes to the
   driver; see "Driver settings go to the driver".)*
6. **`connect_timeout` bounds the whole connect - TCP, TLS and the login - on both paths,** by a
   timer around it. tokio-postgres' own `connect_timeout` covers only the TCP connect, and sqlx
   has none, so neither driver's own was used.
7. **`%XX` in a JDBC URL's settings is decoded; a `+` stays a `+` (C27).** MySQL's Connector/J
   keeps `+` too, which `timezone=+05:30` needs; pgjdbc alone turns it into a space. Text that
   is not UTF-8 after decoding is kept as written.
8. **Leak detection works (C17).** Hikari's behaviour: a WARN with a backtrace of where the
   connection was taken, an INFO "(unleaked)" when it comes back; nothing is closed. The
   backtrace is captured on every lend while the threshold is set, which costs a little per
   borrow; with it unset (the default) nothing is captured. Java config files that set
   `leakDetectionThreshold` now get these warnings, as they do in Java.
9. **Two spellings of one key, two names for one config, and a blank config name are refused
   (C42, C43, C55),** as Python refuses them. Before, the first in byte order won without a
   word. Spring (Java) merges them; refusing is the safer of the two ports' behaviours.
10. **Variables are filled in under `jobs` and `local-event-handler` too (C61),** as in Java and
    Python, so a batch size or `handling.enabled` may arrive as text and is read as a number or
    a flag.
11. **Left as they are:** `sslpassword` (C29, an encrypted client key: needs a new crate),
    `statement-cache-capacity` without a size (C30), `driverClassName` ignored (C9),
    `config_for("")` (C44), one dialect per member (C46), `sharding` optional (C53). The
    reasons are in the ledger rows. File formats (C49, C50): built after the user chose YAML
    and TOML, in the next section.

## Config files in YAML and TOML (2026-12-12, the user's choice; DB-CONFIG-LEDGER.md C49, C50)

`EkbatanConfig::load(path)` reads `.yaml`/`.yml`, `.toml` or `.json` by the extension, as
Python's `config_files.py` picks the format; each file becomes the JSON tree `from_tree` reads.

1. **YAML is read by `serde-saphyr` 3.0.0, not `yaml-rust2` 0.13.2.** Both were run on Java's
   sharded `application.yml`, on the repo's 13 JSON configs, and on placeholders, typing and
   broken files. Both read every file unchanged and leave `${VAR}`, `${VAR:default}` and `$${`
   as text. They differ in what a Java user meets:
   - merge keys (`<<: *pool`), which Spring applies: serde-saphyr applies them; yaml-rust2 keeps
     a literal `<<` key, which the reader then refuses as unknown;
   - text that looks like a number: serde-saphyr can keep `000123` as written; yaml-rust2 reads
     it as 123, and a big whole number as a float, with no way to change either;
   - a few lines of aliases expanding to millions of nodes: serde-saphyr stops at its budget;
     yaml-rust2 expands them;
   - serde-saphyr gives the line and column apart from the message, so the quoted line can be
     left out; it reads straight into `serde_json::Value`, where yaml-rust2 needs a conversion.

   Against it: 3.0.0 is six days old and its parser crate is younger still (next item), and it
   brings 11 crates (`annotate-snippets`, `anstyle`, `arraydeque`, `core_detect`, `encoding_rs`,
   `encoding_rs_io`, `granit-parser`, `multiversion_no_op`, `serde-saphyr`, `simdutf8`,
   `unicode-width`). `serde_yaml_ng` and `serde_norway` were not probed: the brief named these
   two.
2. **Its parser, `granit-parser`, is held at 3.0.1**, the release serde-saphyr 3.0.0 came out
   with; 3.1.0 was published today and only adds a way to resume after an error, which nothing
   here uses.
3. **serde-saphyr's options:** no snippet of the file in a message (the line may hold a
   password; the probe showed the snippet otherwise), only `true`/`false` as booleans, numbers
   with a leading zero kept as text, a key given twice refused, merge keys applied, its alias
   budget left on. Several documents in one file are refused (`---`): Spring reads them as
   profiles, which ekbatan has no notion of. An empty file has no `ekbatan` section.
4. **`yes`, `on` and `0123` stay text.** A YAML 1.1 reader takes `yes` and `on` as true and
   `0123` as 83 (measured with PyYAML 6.0.3). Here `enabled: yes` is refused by name ("must be
   true or false") rather than read as true, and `password: 0123` is the password `0123`. The
   docs tell users to quote passwords anyway: `12.50` and `0x1F` are numbers in YAML 1.2 and come
   back as `12.5` and `31` (measured).
5. **TOML is read by `toml` 1.2.3**, through `toml::Table`: a date or time becomes its text and
   a float with no JSON number (an infinity) its TOML text, which the key's own check refuses.
   The crate's message quotes the line, so only the line and column, worked out from its byte
   offset, are kept. It adds 3 crates (`toml`, `serde_spanned`, `toml_writer`); its parser and
   date crates were already built for `proc-macro-crate`, and move up a patch release
   (`toml_parser` 1.1.5 to 1.1.7, `toml_datetime` 1.1.2 to 1.1.3).
6. **Both readers are always built, not features.** Python's PyYAML is a required dependency
   too, and a feature would make `load` refuse a format depending on how ekbatan was built.
7. **`load_json` is unchanged**: it reads JSON whatever the file's name, with the same messages,
   and now goes through the same code as `load`.
8. **INI and properties are not read.** Python reads INI, Java's DI frameworks read properties;
   neither was asked for.

## The examples read `ekbatan.toml` (2026-12-12, the user's choice: "preferably toml")

All 14 examples read an `ekbatan.toml` with `EkbatanConfig::load`; `ekbatan.json` is gone. Each
test reads the same file, with its containers' addresses in the placeholders, and checks on a live
connection that the file's driver setting took effect. The settings follow the Java and Python
twins, with comments saying what each is for.

1. **Keys are spelled as the twins spell them:** camelCase (`jdbcUrl`, `maximumPoolSize`,
   `dataSourceProperties`), and `local-event-handler` in kebab-case. TOML takes
   `local-event-handler` as a plain key. The reader accepts any of the three spellings; the files
   show Java's, so a setting can be carried between the ports as it is.
2. **Numbers and flags are plain TOML values; only addresses and logins are placeholders.** A
   placeholder in TOML is always quoted text. Filled in, it is read as the key's type:
   `maximumPoolSize = "${POOL_SIZE:-20}"` gives the number 20, and a value that is not one is
   refused with the key's path and without the value (`ekbatan/tests/config.rs`,
   `toml_placeholders_fill_numbers_and_flags_as_their_type`). The twins' files have fixed sizes
   too.
3. **Pool sizes are Java's: 20 for requests, 5 for jobs, 30 for locks.** The keys are Java's and
   the JSON files had these sizes. Python's twins have 10, 8 and 5.
4. **A request waits at most 5 seconds for a connection** (`connectionTimeout = 5000`, request
   pool only): Python's `poolTimeout: 5`. Java's files leave Hikari's 30 seconds, which is the
   Rust pool's (bb8's) default too.
5. **The lock pools say `leakDetectionThreshold = 0`**, as Java's do. 0 (off) is the default
   already; it is written out so a copied file keeps leak detection off where a connection is
   held on purpose.
6. **No time-zone setting.** Python's twins set `options: -c TimeZone=UTC` (PostgreSQL) and
   `time_zone = '+00:00'` (MySQL, MariaDB); Java's set none. In Rust every session is in UTC
   without one. Measured today on PostgreSQL: with the database's default set to `Asia/Tehran`,
   the app's and the migrator's sessions both read `UTC`, even with
   `options = "-c TimeZone=Asia/Tokyo"`. MySQL and MariaDB sessions read `+00:00`
   (`wallet-example/tests/tls.rs`, `diesel_framework_types.rs`). The files' comments say so;
   `docs/reference/multi-database.md` and `connecting.md` now say it for PostgreSQL too.
7. **MySQL and MariaDB set `init_command = "SET SESSION innodb_lock_wait_timeout = 10"`**: the
   twins' setting (Java's `sessionVariables`, Python's `init_command`), in place of the JSON
   files' `collation`, which neither twin had. The test reads it back as 10. PostgreSQL keeps
   `application_name = "wallet-service"`, the twins' value, in every example.
8. **The sharded examples give Mexico only a `primaryConfig`.** Java's and Python's give each
   shard all three pools, but the Rust wiring builds the jobs and the locks on the default shard
   only, so Mexico's `jobsConfig` and `lockConfig` would never be read. The JSON files had them,
   and the sharding page said they were unused.
9. **The plain REST, saga and worker examples keep one database.** Java's plain REST and worker
   files, and Python's, configure a second shard (Mexico); both twins' saga has one. Here each
   has one database, as its JSON file had: a second shard needs a second server in its compose
   file and its test, and `axum-wallet-rest-sharded-pg` already shows two.
10. **Names follow the twins:** the saga's namespace is `example.wallet.saga` and its group and
    member are `default`; the worker's namespace is `example.wallet.worker`. The JSON files had
    `example.wallet` and `global` for both.
11. **The worker polls every second** (`pollingInterval = "PT1S"`), as its JSON file did; both
    twins show 10 seconds. Its stipend job is due every 2 seconds, and with 10 it would run about
    every 10, as its README explains.
12. **The wallet-service examples got a config file.** `main` reads the `ekbatan.toml` beside
    the crate's `Cargo.toml` (`EKBATAN_CONFIG` overrides it), as its README runs
    `cargo run -p` from anywhere; the other examples read it from the folder they start in, as
    their READMEs `cd` there first. With `DATABASE_URL` set the file is read as it is. Without
    it, the throwaway PostgreSQL's address and login go in through `load_with_env`'s lookup, not
    `std::env::set_var`, which is `unsafe` in Rust 2024 because other threads may be reading the
    environment. The story takes the `EkbatanConfig` (its sharding and namespace) instead of a
    `DataSourceConfig`. The file has no event-handling section: the story runs no jobs.

## One example reads `ekbatan.yaml` (2026-12-12, the user's choice)

`axum-wallet-rest-sharded-pg` reads `ekbatan.yaml`, laid out as Java's `application.yml`; the
other 13 keep `ekbatan.toml`. Its async twin, `axum-wallet-rest-async-sharded-pg`, has the same
settings in TOML, so the two formats can be read side by side.

1. **One example, not a YAML copy of all 14.** A copy would differ by one file, double the
   examples' build and test time in CI and on disk, and make every later change twice. Java and
   Python copy a project only when the build tool changes the whole project (Gradle or Maven;
   pip, poetry or uv), never for a config format.
2. **The settings are the TOML file's, unchanged.** Both files were parsed and compared: the same
   tree. YAML needs no quotes around the `${...}` placeholders here; none sits inside `{ }`.

## A2: one driver, sqlx gone, the migrator as Flyway 13.10.3 (2026-12-13)

The ledger is `docs/FLYWAY-LEDGER.md`; these are the calls made on the way.

1. **Structured per database like Flyway, so SQLite (Diesel's fourth database) can be added as
   one piece.** Each database's SQL and behaviour sits in one file
   (`ekbatan/src/migration/database/postgres.rs`, `.../mysql.rs`, MySQL and MariaDB together as
   in Flyway's `flyway-mysql`): creating the history table, the lock and unlock, whether DDL runs
   inside a transaction, how a failed migration is recorded, type names, which statements can't
   run in a transaction, and reading the catalog for schemagen. Shared code reaches them through
   one small internal trait. No layer for a database that isn't there, and nothing of it is
   public.
2. **Flyway's tests come from Flyway 4.2.0.** Flyway's public repository has had no tests since
   4.2.0 (2017): every tag from 5.0.0 to 13.10.3 was checked with `gh api`, and none has a
   `src/test`. The cases ported are 4.2.0's where 13.10.3's code still behaves the same (read in
   its sources); where 13.10.3 changed (a message, a pattern setting replacing four booleans)
   the test follows 13.10.3 and says so. Each ported test names the test it came from.
3. **Flyway's outside, not its inside (the user's limit, 2026-12-13).** What a Flyway user sees
   is matched: file names and versions, every value written to `flyway_schema_history`
   (checksums included), what runs and in which order, what is refused and repaired, the lock,
   the commands and their results, the messages. Flyway's own machinery is not copied: no SQL
   parser, no JDBC layer, no config or plugin system. The parser ported in EKB-0104 was taken
   out again and replaced by a simple splitter (semicolons outside quotes, comments and `$tag$`
   bodies; MySQL's `DELIMITER`). Where Flyway's result came from its parser, the simple way
   gives the same result for ordinary files, and the ledger marks the row "differs by design":
   - PostgreSQL's `BEGIN ATOMIC ... END` bodies, and MySQL's `BEGIN ... END` bodies written
     without `DELIMITER`, are cut at their semicolons (Flyway's parser keeps them whole). Write
     them in `$$` (PostgreSQL) or with `DELIMITER` (MySQL), as most such files already are.
   - Statements PostgreSQL can't run in a transaction are found by their first words, from
     Flyway's own list (`CREATE INDEX CONCURRENTLY`, `VACUUM`, `ALTER SYSTEM`, ...).
   - A placeholder error names the placeholder's own line and column; Flyway's names where the
     statement starts.
   - A MySQL or MariaDB warning has no SQL state in its line (`(SQL State:  - Error Code:
     1050)`): the server sends none with a warning, and Connector/J's state comes from a table of
     its own. MariaDB's driver puts `(conn=N) ` before server messages; that isn't copied.
   - Database errors are written as PostgreSQL's JDBC driver writes them (`ERROR: ...` with
     `Detail:`, `Hint:`, `Position:`, `Where:` lines) so the `Message` line reads the same.
   - A transaction on MySQL and MariaDB is `SET autocommit=0` ... `COMMIT`, which is what
     Connector/J does under Flyway's `setAutoCommit(false)`.
4. **Flyway's messages word for word, even where they name Flyway's settings**
   (`baselineOnMigrate`, `'lockRetryCount'`, `'validateMigrationNaming'`, `'createSchemas'`,
   `-ignoreMigrationPatterns`, `-outOfOrder`): each has a builder method of the same meaning
   (`baseline_on_migrate`, ...), and a search for the message finds Flyway's help. Changed only
   where a message points at something ekbatan-rs doesn't have: "specify one using the
   'defaultSchema' property" became "Set a default schema for the connection (the database in
   the URL)."; PostgreSQL's empty search path names the connection's `search_path` instead of
   JDBC's `currentSchema`; "Run Flyway with -X option to see the actual statement" became
   "Enable DEBUG logging for ekbatan::migration to see the actual statement" (the statement is
   shown when DEBUG is on, as Flyway shows it with `-X`). *(Overturned on 2026-12-13: a message
   names the builder's setting, `set 'baseline_on_migrate' to true`; see "The migrator's
   messages say what is true here".)*
5. **The log is Flyway's lines at Flyway's levels**, under `ekbatan::migration`, inside Java
   Ekbatan's span (`ekbatanShard`, `ekbatanTarget`) and between its "Migrating X" and "X is at
   version V (n applied)" lines, starting with Flyway's "Environment: default" and "Database:
   jdbc:postgresql:******** (PostgreSQL 17.12)" (corrected, see 21). Left out: the
   database-version support lines (see 22). Flyway prints no banner through its API. Nothing at
   INFO while waiting for the lock, as in Flyway. *(Overturned on 2026-12-13 for those two
   lines: no "Environment" line, and "Database: postgres://********"; see "The migrator's
   messages say what is true here".)*
6. **`outputQueryResults` is built** (on by default, as in Flyway): a query in a migration logs
   Flyway's ASCII table at INFO. Flyway users see those tables; it is a few lines.
7. **The session a migration runs in is the app's** (A2's first point): the time zone is UTC
   and the character set UTF-8, and on MySQL and MariaDB the app's `sql_mode` additions
   (`PIPES_AS_CONCAT`, `NO_ENGINE_SUBSTITUTION`) apply, as they did under sqlx. Two things a
   Flyway user could see: PostgreSQL's `installed_on` is written in UTC (Flyway writes the JVM's
   local time; the column has no zone), and `||` joins text in a MySQL migration. Both were so
   before A2.
8. **`createSchemas` creates the one schema the history lives in** (Flyway creates every schema
   in `schemas`; ekbatan-rs has only the connection's), with Flyway's marker row.
9. **Creating the history table, tried 10 times as Flyway does, gives the lock back between
   tries.** Flyway retries inside its lock, but on PostgreSQL a failed statement has already
   ended that transaction's use; the outcome is the same.
10. **Left out as rare and large**: the lock fallback for Galera and Percona XtraDB clusters
    (`wsrep_on`, needs such a cluster to test), Flyway's callbacks, Java migrations, undo, clean,
    and every Teams-only feature. Each is a ledger row with its reason.
11. **The results are Flyway's**: `MigrationResult` has Flyway's `initialSchemaVersion`,
    `targetSchemaVersion` and `migrations` (versions as written, `1.1`), and `repair`,
    `baseline`, `validate` and `info` return Flyway's results. There is no `warnings` list on a
    migrate result: Flyway's open-source edition never fills it.
12. **The rules test runs with DEBUG on**, so a failed statement's text is checked in its
    error; the hint shown without DEBUG is checked by a unit test.
13. **`COPY ... FROM STDIN` with its data in the file runs, as in Flyway**: the lines after it,
    up to `\.`, are the data (Flyway's rule), sent with tokio-postgres's COPY. It worked under
    sqlx too, so refusing it would have broken files that ran before.
14. **sqlx's `-- no-transaction` first line still takes a file out of its transaction**, as the
    releases before read it (a setting that only existed for sqlx is kept). Flyway reads the
    line as a comment and would run the file in a transaction; a `.sql.conf` setting wins over
    the line. A file with `CREATE INDEX CONCURRENTLY` no longer needs it: that statement is
    found on its own, as Flyway finds it.
15. **The old history is moved by the first `migrate`, `repair` or `baseline`, and kept.** The
    rows go to `flyway_schema_history` as Flyway would have written them; the old tables stay,
    with one row added to `_sqlx_migrations`, a successful migration at version
    9223372036854775807. The release before reads it as applied by a newer release: an
    instance of it still starts when it has nothing to apply (as during a rolling deploy), with
    a warning naming the row, and refuses a numbered migration it would apply. Checked by
    running that release (EKB-0102) itself after the move. A failed row at version -1 was the
    first idea, but it would stop every instance of the release before from starting during a
    rolling deploy. Left open: a release before this one with a repeatable migration whose text
    this database never ran would still run it; it can only be a build never deployed here.
16. **A numbered migration whose file changed after it was applied stops the move**, as it
    stopped the releases before; `repair` moves the history recording the file as it is now.
    Flyway's `validate` accepts an empty checksum, so moving such a row without a checksum
    would hide the edit for good. A gone file, a repeatable migration's earlier text and a
    failed row's edited file are moved without a checksum: Flyway reports the missing file,
    runs the repeatable again and `repair` removes the failed row, as before.
17. **A deleted version's applied row carries the time of the repair that marked it**: the
    history before kept no other; it shows in `info`'s order, which is by rank.
18. **`locations` given none reads the default location, as Java's `FlywayMigrator` does** (its
    `normalizeLocations`), and a blank one is refused with Java's message ("locations cannot
    contain blank values"). Flyway itself would read no location; the release before refused an
    empty list. Found by the ported `FlywayMediumTest.noLocations`. `Migrator` is Java's
    `FlywayMigrator`, so its builder follows Java's.
19. **Settings and refusals that came from sqlx are kept, each with its true reason now.**
    `statement-cache-capacity` (sqlx's name) still turns the app connections' statement cache off
    with `0`; the migrator sends no prepared statements, as Flyway sends its statements as text.
    A URL naming several hosts is still refused: the reason given was that sqlx read one host;
    now it is that moving to another host when one is down is not built. Allowing it would be a
    new feature, so it is left for you to ask for. **Asked for the same day, on PostgreSQL
    ("Several hosts, and no login in a connection string").**
20. **The check against the release before runs locally, not in CI.** `scripts/old-release-check.sh`
    builds that release (commit e49cf37) and runs `wallet-example/tests/old_history.rs` with it
    writing the old history itself, and starting again after the move, as during a rolling
    deploy. CI runs the same test with the old tables written by the test itself, which the
    script checks are the same, row for row, as the ones that release writes. That release can't
    change, and the test checks the exact row the move adds, so CI still catches any change on
    this side; building a second copy of the framework in CI would add minutes and find nothing
    more.
21. **Flyway's "Environment" and "Database" lines are logged** (ledger M25). Item 5 first left
    the "Database:" line out because a URL can hold a password. The twin runs showed the reason
    was wrong: Flyway hides everything after the URL's scheme (`jdbc:postgresql:********`), so
    the line names no host, login or password. Both lines now start every command once
    connected, as in Flyway. ekbatan-rs writes the line from the scheme and the server's
    version, never from the URL; `password_never_shown` runs the migrator with a real password
    and checks every line. *(Overturned on 2026-12-13: the "Environment" line is gone and the
    "Database:" line shows Rust's scheme, `postgres://********`; see "The migrator's messages
    say what is true here".)*
22. **Flyway's database-version support lines are left out** (ledger M26): the refusal of very
    old servers (below PostgreSQL 9.0, MySQL 5.1, MariaDB 5.1), INFO "... is outside of Redgate
    community support" (below PostgreSQL 10, MySQL 8.0, MariaDB 10.3) and WARN "Using ... which
    is newer than the version Flyway has been verified with" (above PostgreSQL 18, MySQL 9.4,
    MariaDB 12.3). They speak of Redgate's support and of the versions Redgate tested Flyway
    with, which say nothing true about ekbatan-rs. On the versions Ekbatan supports, Flyway logs
    none of them either.
23. **Settings are read when Flyway reads them** (ledger S39). A `target`, an ignore pattern or
    a baseline version that can't be read was refused before connecting, by every command.
    Flyway 13 reads each one only when a command needs it: `info` with a bad pattern runs, and
    `migrate` with a bad baseline version runs unless it baselines. The twin runs measured where
    each command reads each one (`refused_settings`, 21 steps), and ekbatan-rs now does the
    same: Flyway's error, after the "Environment" and "Database" lines. A missing schema (an
    empty `search_path`, a MySQL URL naming no database) is refused the same way, after those
    two lines (`no_schema_at_all`). *(Since 2026-12-13 after the "Database" line alone; see
    "The migrator's messages say what is true here".)* Visible to an app: these come back as
    `Error::Migration` (Flyway's error for that target) where they were `Error::Config`. The two
    refusals Java's `FlywayMigrator` makes itself (no target, a blank location) stay
    `Error::Config`, before anything connects.
24. **Two differences kept on purpose** (ledger R24, L10). R24: Flyway names a duplicate
    version's two files in the order of a hash set, which changes from one start of Java to the
    next; ekbatan-rs names them in one fixed order. L10: real Flyway never finishes a `CREATE
    INDEX CONCURRENTLY` file under its default PostgreSQL lock (the index waits for the view of
    the data that Flyway's prepared queries leave open in the transaction that lock keeps open;
    measured); ekbatan-rs, whose queries go as plain text, runs it. Copying a hang or a random
    order would help no one. The docs say to use `postgresql_transactional_lock(false)` when
    Flyway may run the same files; under it both run them.
25. **The twin runs run in CI** (`.github/workflows/flyway-twins.yml`) when the migrator, the
    connection code, the twin runs or `Cargo.lock` change, and on demand; not on every push,
    since a full run takes about 5 minutes and only proves something when those change.
    Flyway's jars and the JDBC drivers come from Maven Central, each checked against a pinned
    SHA-256. Every action ref was checked with `gh api` (`actions/checkout@v7`,
    `actions/setup-java@v6`, `Swatinem/rust-cache@v2.9.3`). The job has not run yet: downloads
    aren't allowed on this machine, so its download path was run with a stand-in for `curl` that
    serves the same jars from the local caches (the URLs, the checksum check and the reuse of
    fetched jars all ran; a changed jar was refused). Its first real run is the next push that
    touches those files.

## SQLite as the fourth database (2026-12-13, the user's request; plan in SQLITE-LEDGER.md)

The user: "diesel is the baseline ... just the dbs that diesel support are important". SQLite is
now supported in every part of the framework, as PostgreSQL, MySQL and MariaDB are. Items marked
**(open)** are the ones worth a look; the rest follow from SQLite itself or from Java.

1. **SQLite is compiled in** (`libsqlite3-sys` through Diesel's `sqlite` feature, `bundled`,
   SQLite 3.54.1; the user approved the crate). One known version everywhere, nothing to install.
   Ubuntu 24.04's own SQLite (3.45.1) is older than `libsqlite3-sys` accepts, so CI could not use
   the system one anyway.
2. **The URL is `jdbc:sqlite:<path>` and nothing else (open).** `:memory:`, `file:` URIs, the
   `sqlite:` scheme and any username or password are refused, each with its reason. An
   in-memory database belongs to one connection, and Ekbatan opens several to one database (its
   pools, the migrator): each would get an empty database of its own, so `:memory:` could only
   ever half-work. Tests use a file in a temporary folder instead. ekbatan-py refuses a login on
   SQLite the same way. *(Overturned for the form on 2026-12-13: the URL is `sqlite://<path>`,
   sqlx's and Diesel's form, and `jdbc:sqlite:` is refused; the other refusals stay. See "Only
   Rust's URL forms".)*
3. **SQLite's `dataSourceProperties`**: `busy_timeout` (5000 ms unless set), `journal_mode` (WAL
   unless set), `synchronous`, `foreign_keys` (on unless set), `cache_size`, and Ekbatan's
   `statement-cache-capacity`; names as the SQLite JDBC driver spells them. Any other name is
   refused. The PostgreSQL and MySQL lists are unchanged. WAL lets readers read while one
   writes; foreign keys on is what most apps expect (SQLite's own default is off).
   *(Replaced 2026-12-13: any other PRAGMA SQLite knows is run too; see "Driver settings go to
   the driver".)*
4. **Every transaction starts `BEGIN IMMEDIATE`.** SQLite's plain `BEGIN` waits for nothing: a
   transaction that reads first and writes later fails at once with "database is locked" when
   another writer got in between, whatever `busy_timeout` says. `BEGIN IMMEDIATE` takes the write
   lock up front and waits for it. A write that still waits too long fails with "database is
   locked"; it is not retried behind the app's back.
   How (open): Ekbatan's SQLite connection wraps Diesel's own and implements Diesel's
   `Connection` trait, which needs Diesel's feature
   `i-implement-a-third-party-backend-and-opt-into-breaking-changes`. That is where `BEGIN`
   becomes `BEGIN IMMEDIATE` and the event log's names lose their `eventlog.` (item 7). The cost:
   Diesel may change that trait in a minor release, so a Diesel upgrade can mean changes there.
   Diesel stays pinned (`=2.4.1`); the SQLite tests fail if the wrapper stops doing either.
5. **Money is text (open).** A `DECIMAL` column on SQLite turns the value into a float past 15
   digits, so money would lose cents. Money goes in a column declared
   `DECIMAL_TEXT(19,4) COLLATE decimal`: SQLite keeps it as text, every digit as written, and the
   `decimal` collation (registered on every Ekbatan connection) compares it by value
   (`'9.5' < '10'`). A float found in such a column is refused, never rounded; `SUM` is done in
   Rust. schemagen refuses a plain `DECIMAL` and says what to write. A tool opening the file
   without the collation can't use the money columns' indexes; `register_decimal_collation` is
   public for that.
6. **Times are UTC text** (`2026-12-13 10:15:30.123456`), as Diesel writes a time on SQLite:
   never shifted, and it sorts and compares as time (the fraction is left-aligned).
7. **The event log lives in the app's own file**, as `events` and `event_notifications`.
   SQLite has no schema to hold it, and an attached file would not commit together with the
   app's rows in WAL mode. Ekbatan's SQL still names `eventlog.events`; the SQLite connection
   drops the prefix.
8. **Keyed locks are rows (open).** SQLite has no lock a session holds, so a lock is a row in
   `keyed_locks` (the key's hash, its owner, when it runs out), as the Redis provider keeps a key.
   The table is the app's: it adds `SQLITE_KEYED_LOCKS_TABLE` to its migrations, as the jobs
   table is added. A holder that dies keeps the key until `max_hold` runs out. Found while
   testing: a wait given up in the middle of taking the row could leave the row behind until
   `max_hold`; such a wait now deletes its row in the background (regression test failed 3 of 3
   runs without the fix).
9. **Jobs run as Java's `SqliteJdbcCustomization`**: fetch, then pick each by its version (no
   lock-and-fetch, SQLite has no `SELECT ... FOR UPDATE`), on Java's `sqlite_tables.sql`.
10. **The migrator takes SQLite's write lock for each migration and waits for it as long as it
    takes (open).** Flyway takes no lock on SQLite at all ("No concurrent migration supported").
    Here two app instances starting at once on one file is ordinary, so each migration runs
    under `BEGIN IMMEDIATE`, asked for again every 100 ms, as Flyway's MySQL lock waits; the
    history is read again under the lock, so no file runs twice. What is left, as with Flyway:
    between a non-transactional file's statements (`PRAGMA foreign_keys`) and its history row
    another migrator could get in and run that file again. The same history rows result either
    way.
11. **No old-history conversion on SQLite**: no release before this one ran on SQLite, so there
    is no `_sqlx_migrations` of Ekbatan's to convert; such a table is an ordinary table.
12. **An error never evicts a SQLite connection** from the pool, as HikariCP with xerial (whose
    errors carry no SQL state) never does. Tested: after a failed query and after a query cut
    off, the same connection answers.
13. **Left out**, with reasons in the ledger: Flyway's own parse errors for a stray `END` or a
    body never closed (SQLite's "incomplete input" comes instead, and the file is rolled back);
    Flyway's `noDriverCrashIssue746` test (`:memory:` with a login, refused by item 2); a
    db-scheduler table in another schema (another schema is an attached file, one connection's
    own).
14. **The Flyway twins run on SQLite**, Flyway on `org.xerial:sqlite-jdbc` 3.55.0.0 (approved by
    the user on 2026-12-13; `classpath.sh` pins its SHA-256, and CI fetches it). All 26
    scenarios that apply to SQLite are the same as Flyway's, alone and handed over both ways.
    The first run found two differences, settled by the user's rule (what a Flyway user would
    notice is matched; what only Flyway's own code would notice is not copied):
    - "Unable to rollback transaction", which Flyway logs on SQLite after a file outside a
      transaction fails, carried the error's details in the line; Flyway logs the line alone,
      the error beside it. Matched: the line alone, the error as the event's fields, and the
      same for Flyway's other lines logged with an error (FLYWAY-LEDGER Q13).
    - Flyway words a placeholder with no value a second way for its own `${flyway:database}`,
      which has no value on SQLite; where the error is placed was already allowed (P19), and
      the twin now reads both wordings.
    The difference allowed on SQLite alone: each tool reports its own SQLite library's version
    on the `Database:` line (Q7).
15. **The work is committed in nine layers, EKB-0113 to EKB-0121, with three groupings (open).**
    Each layer builds and passes its own tests at its commit. The order and the groupings:
    - **Connections, column types and the migrator are one commit (EKB-0113).** Once Diesel's
      multi-connection (`AnyConnection`) has a SQLite variant, every column type has to read and
      write SQLite, or nothing compiles. The migrator is there too, with the wallet example's
      test harness: every SQLite test in `wallet-example` starts by migrating, and the harness
      and the migrator's tests hold 55 SQLite arms in matches on the dialect, which a separate
      migrator commit would have needed as 55 throwaway arms.
    - **The code schemagen generates gets its two SQLite arms in EKB-0113**, for the same reason
      as the column types, and so does the bulk UPDATE's SQL builder its SQLite form (it
      matches on the dialect); schemagen reading SQLite is its own commit (EKB-0114), the rest
      of the repositories theirs (EKB-0115).
    - **The scheduler (EKB-0116) comes before the event log and outbox (EKB-0117)**: the local
      event handler runs on the distributed jobs.

    Where a later layer's code matches on the new variant, the commits before it hold a
    temporary arm that refuses SQLite with an error ("... doesn't run on SQLite yet"), or
    `unreachable!` behind such a refusal: the event log's two INSERTs, the job registry, the
    keyed locks, the wallet example's INSERT that skips a duplicate, schemagen's three matches
    before it reads SQLite, and four test matches. The layer that adds the real code replaces
    its arm. Three tests take an earlier form the same way: `large_batches` passes the dialect
    to the batch size from EKB-0115 on; schemagen's test of the tables it leaves out writes the
    lock table's SQL out until EKB-0118 gives it as a constant; and in EKB-0116 the distributed
    jobs' SQLite run skips its one scenario that runs an action, whose events SQLite's event log
    takes only from EKB-0117 (the other 17 scenarios run).

## Driver settings go to the driver (2026-12-13, the user's request; DB-CONFIG-LEDGER.md C23, C68-C77)

The fixed lists of `dataSourceProperties` names were kept so a setting would mean the same on
two drivers, the app's and sqlx's. Since A2 the migrator connects through the app's own code,
so that reason is gone. As in Java and Python, every name now goes to the driver, which reads it
or refuses it. Code in EKB-0122 to EKB-0124, docs in EKB-0125.

1. **The driver is asked when the config is checked.** On PostgreSQL, MySQL and MariaDB the
   driver parses a URL holding the setting - no connection is made - so a name or a value it
   can't read is refused at start-up, as the lists refused it, not at the first connection. The
   message names the setting, never the value: mysql_async's own message repeats the value.
   SQLite checks its values only when a connection opens; the message names the PRAGMA only.
2. **How each driver gets them.** tokio-postgres keeps its by-name setter private, so the
   settings are added to the URL's query (or a `key=value` connection string), after the URL's
   own: the driver reads the later one, so a property still wins. mysql_async reads URL
   parameters the same way. SQLite has no driver between Diesel and itself: its settings are
   its PRAGMAs.
3. **SQLite: any PRAGMA this SQLite knows (`PRAGMA pragma_list`), not sqlite-jdbc's list.**
   sqlite-jdbc's list is a Java driver's (3.55.0.0 misspells two names, `fullsync` and
   `empty_result_callback`, and skips unknown names in silence); Python passes its settings to
   `sqlite3.connect`, whose arguments are not PRAGMAs. In Rust SQLite is the driver. Names are
   in lower case, as `pragma_list` gives them: SQLite takes any case, but a second spelling
   would slip past the refusals below. Today's six names are read by Ekbatan as before.
   **Replaced by the user's decision the same day: any letter case ("Only Java's refusals").**
4. **SQLite runs `page_size`, `encoding` and `auto_vacuum` first.** A config file gives its
   settings in name order (the reader's map is sorted), so `auto_vacuum`, which writes a new
   file, ran before `page_size` and the page size was lost (the test read 4096, not 8192). Now
   those three, then the others as given, then Ekbatan's `journal_mode` and the rest.
5. **Refused because they would do nothing or work against Ekbatan**, each saying what to set
   (**replaced by the user's decision the same day: each goes to the driver, the docs warn -
   "Only Java's refusals"**):
   - PostgreSQL `dbname`, `host`, `hostaddr`, `port`: the URL says where to connect. Two places
     saying it could disagree, and logs, `Debug` and the layout show the URL.
   - mysql_async's pool settings (`pool_min`, `pool_max`, `inactive_connection_ttl`,
     `ttl_check_interval`, `conn_ttl`, `abs_conn_ttl`, `abs_conn_ttl_jitter`,
     `reset_connection`, `wait_timeout`): Ekbatan has its own pool. Run: `wait_timeout=600`
     left the server's `@@wait_timeout` at 28800 on MySQL and MariaDB.
   - SQLite `defer_foreign_keys` (run: back to 0 after the first COMMIT), `full_column_names`
     (run: a read by column name failed), `read_uncommitted` (shared cache only),
     `empty_result_callbacks` (`sqlite3_exec` only), `schema_version` (hides schema changes),
     `temp_store_directory` (not thread-safe), and the 19 PRAGMAs that only report.
6. **Overlaps: Ekbatan's own name wins, the driver's is refused** (**replaced the same day: the
   driver's goes to it and wins where it is given - "Only Java's refusals"**). `stmt_cache_size` for
   `statement-cache-capacity` (mysql_async's cache must stay off: EKB-0122), and mysql_async's
   TLS switches (`require_ssl`, `verify_ca`, `verify_identity`, `built_in_roots`) for `sslmode`,
   `sslca`, `sslcert`, `sslkey`. The refused names are refused in the URL's query too.
7. **Passed although they change how things behave**, as Python's `autocommit` and
   `client_flag`, which the user kept. `client_found_rows=false` (MySQL, MariaDB) now wins over
   Ekbatan's `true`; before, a URL's was overridden in silence. With it, an UPDATE that writes
   the value already there counts 0, which the jobs' heartbeat can do. Also SQLite's
   `count_changes` (run: migrations and the repository still work), `query_only`,
   `locking_mode`, `writable_schema`, `ignore_check_constraints`, and PostgreSQL's
   `target_session_attrs` (run: `read-only` refuses a primary).
8. **`channel_binding` is refused, not built** (**replaced the same day: it goes to
   tokio-postgres, whose refusal of every login with `require` Ekbatan explains - "Only Java's
   refusals"**). tokio-postgres-rustls gives tokio-postgres
   nothing to bind the login to, so `require` failed every connection, while psql bound against
   the same server. Fixing it means depending on tokio-rustls directly: a new crate, for the user.
9. **Every PostgreSQL TLS connection names its protocol (ALPN `postgresql`)**, as libpq 17
   does: PostgreSQL 17 takes `sslnegotiation=direct` only from a client that names it (run:
   "connection closed" without it), and ignores the name otherwise (every TLS test passes).
10. **A file's `true` and `false` are `1` and `0` on PostgreSQL**: tokio-postgres reads
    `keepalives` as a number, as libpq does, and refuses `true`. The others get `true`/`false`.
11. **The examples are unchanged.** Their Java and Python twins set only settings Rust took
    before (`application_name`, `options`, `init_command`, `synchronous`).
12. **`POSTGRES_PROPERTIES`, `MYSQL_PROPERTIES` and `SQLITE_PROPERTIES` keep their names**, now
    meaning the names Ekbatan reads itself. The new tables of refused names are private.

Bugs found on the way, each with a test that failed without its fix:

- **mysql_async's statement cache (EKB-0122).** Full at 32, it closed the oldest statement on
  the server while Diesel's own cache still held it: the 33rd distinct statement on one
  connection, then the first again, failed with "Unknown prepared statement handler". Turned
  off, as diesel-async's own connections have it.
- **A PostgreSQL URL's `sslmode=verify-full`, `verify-ca` or `allow` (EKB-0124)** was "not a
  PostgreSQL URL tokio-postgres can read", and its `sslrootcert`, `sslcert`, `sslkey` likewise:
  tokio-postgres reads three of the modes and none of the files. Ekbatan now reads all of them
  from the URL, as libpq does, a property winning.
- **`sslnegotiation=direct`** needed the ALPN name (item 9), in EKB-0123 with the setting.


## Only Java's refusals (2026-12-13, the user's decision; DB-CONFIG-LEDGER.md C35, C68, C72, C73, C76, C78-C81)

The user, on the 27 names Rust refused on its own judgment (items 3, 5, 6 and 8 above): "i
really don't like you to overstep your powers". Decided: Rust refuses only what Java refuses -
`user` and `password` in any letter case, a blank name; a missing value stays refused by the file
readers - and every other name goes to the driver, or runs as a PRAGMA on SQLite. Where a setting
can hurt, the docs warn, from runs ("Settings to know about" in `connecting.md`). The checks that
only repeat the driver's own refusal (a name or value it can't read) stay.

What each formerly refused name was measured to do (`driver_properties.rs`, `tls.rs`; PostgreSQL
17, MySQL 8.4, MariaDB 11.8, SQLite 3.54; app and migrator alike):

- PostgreSQL `dbname`, `host`, `hostaddr`, `port`: reach the property's server and database, past
  a URL host that doesn't exist and a wrong port; two hosts in `host` are tried in turn.
- `channel_binding`: `require` refuses every login, with TLS on and without ("server did not use
  channel binding"); `prefer` and `disable` log in.
- mysql_async's pool settings and `reset_connection`: nothing - three connections held at once
  with `pool_min` 0 and `pool_max` 1; a connection idle past every timer (1 s each) is the same
  one, its session variable kept. `pool_max` 5 alone is refused, by mysql_async's own rule.
- `wait_timeout`: nothing - the server's stays 28800 on both; `init_command` sets it.
- `stmt_cache_size` 2: the first statement fails once a connection has run three ("Unknown
  prepared statement handler").
- `require_ssl` alone refuses the servers' own certificates; with `verify_ca=false`, TLS 1.3;
  `require_ssl=false`, or `verify_ca` without it, connects without TLS.
- SQLite `defer_foreign_keys`: off on every connection (SQLite ends it with each transaction,
  the PRAGMA's own too); `read_uncommitted`, `empty_result_callbacks`: set, change nothing;
  `full_column_names`: a column selected by name reads as `table.column`, so by-name reads fail -
  db-scheduler's summary by task fails 3 of its 267 SQLite cases; `SELECT *` and `AS` are
  untouched; `schema_version`: written into the header; `temp_store_directory`: a folder that
  exists is taken, one that doesn't fails the connection; the report-only PRAGMAs run, unread.

Judgement calls:

1. **PostgreSQL: a property's `host`, `hostaddr` or `port` replaces the URL's**, as libpq reads
   them and as every other property wins. tokio-postgres alone adds a second host after the
   URL's (tried after it), and a second port fails every connection ("invalid number of ports").
   So where a property gives `host` or `port`, the URL's address is moved into the query, less
   what the property replaces. Not taken: refusing `host` and `port` beside a URL host (a
   refusal of Ekbatan's own again), or tokio-postgres's adding (the URL's host would be tried
   first, the property's only after it fails).
2. **A `host` property lists hosts as libpq does, `db1,db2`.** tokio-postgres reads a URL's
   `host=` as one host but splits a `key=value` string's on commas, as libpq; Ekbatan adds the
   setting to the URL, so it gives each host a `host=` of its own. Not taken: one host named
   `db1,db2`, which no DNS finds.
3. **Several hosts: refused in the URL (C4), passed in the `host` setting.** The URL rule is
   older and was left for you to lift ("Allowing it would be a new feature"); the setting is the
   driver's, which tries each host when a connection is made (measured, app and migrator). The
   two now disagree: lift C4, or refuse several hosts in the setting too. Not decided here.
   **Decided by the user the same day: C4 lifted on PostgreSQL ("Several hosts, and no login in
   a connection string").**
4. **MySQL, MariaDB TLS: `sslmode` or mysql_async's switches, never both.** Each replaces the
   other; refused with a message naming both. With a switch given, TLS is as mysql_async reads
   it - none unless `require_ssl=true`, so Ekbatan's `preferred` default no longer applies, and
   `verify_ca` alone turns TLS off (documented) - with `sslca`, `sslcert`, `sslkey` added.
   `built_in_roots` goes with either. Not taken: merging `sslmode` with the switches, refusing
   only contradictions (many combinations, each a judgment), or keeping `preferred` when only
   `verify_*` is given (mysql_async reads that as no TLS).
5. **mysql_async is asked about all the settings at once**, URL's and properties', as the
   connection hands them over: it reads `pool_min` against `pool_max`. One at a time,
   `pool_min: 200` with `pool_max: 300` was refused. The message names the settings, never the
   values (mysql_async's own repeats them).
6. **SQLite names are lower-cased before they reach SQLite**: SQLite reads them alike, and
   db-scheduler's connection setup takes lower-case names and runs `page_size`, `encoding` and
   `auto_vacuum` first by name. Ekbatan's own names count in any case too (`Journal_Mode` is
   `journal_mode`, so its value wins over the WAL default). `statement-cache-capacity`, not a
   PRAGMA, is read as written, as on the other databases.
7. **`channel_binding=require` is passed, and its refusal explained.** It never works here:
   tokio-postgres-rustls 0.13 hands tokio-postgres no hash of the server's certificate (it
   parses the certificate as its inner part and fails), so tokio-postgres binds nothing and says
   the server did not use binding. Ekbatan adds, after that message, that no login binds over
   its TLS. Not taken: refusing `require` when the config is checked (a refusal Java doesn't
   make), or fixing binding (needs tokio-rustls directly, a new crate).
8. **What Ekbatan sets itself gives way to a setting given, in a property or the URL**:
   `stmt_cache_size` (Ekbatan's `0`), `client_found_rows` (Ekbatan's `true`), and `prefer_socket`
   beside `socket` (Ekbatan forced `true`, which mysql_async doesn't read when a socket is set).
9. **Test output names settings, never their values**, the `tls.rs` and `driver_properties.rs`
   lines included; a few older lines that printed values read back were changed too.

Found while measuring, not changed:

- **On MySQL and MariaDB the host name is always checked.** mysql_async 0.37 skips the name check
  (`verify_identity=false`, and Ekbatan's own `sslmode=verify_ca`) only when rustls's error text
  contains "NotValidForName"; rustls 0.23.46 says "certificate not valid for name" instead. A
  certificate without the host's name is refused even with its CA trusted (measured on MySQL
  8.4). `sslmode=VERIFY_CA` has acted as `VERIFY_IDENTITY`. Fixing it needs a mysql_async
  change, or a certificate check of Ekbatan's own. Documented in `connecting.md`, TLS.
- **`integrity_check` reads a quoted value as a table's name**: every PRAGMA's value goes quoted,
  so `integrity_check: 1` is refused by SQLite as a table that doesn't exist. Documented.

Found while measuring, changed:

- **A PostgreSQL `key=value` connection string given as the URL was printed whole by `Debug`**,
  a `password=` in it included (run: `host=db ... password=<a password>` shown as written). Its
  values are now hidden as a URL's query values are (`debug_hides_every_value_of_a_connection_string`).
  Not changed, for you: such a string's `user=` and `password=` still pass the config check,
  where a URL's are refused (C32, C34) - refusing them would be one more refusal. **Decided by
  the user the same day: refused, as a URL's are (C82; the next section).**

## Several hosts, and no login in a connection string (2026-12-13, the user's decision; DB-CONFIG-LEDGER.md C3, C4, C24, C34, C35, C82-C84)

The two points "Only Java's refusals" left open, decided by the user: Java accepts several hosts
(`jdbc:postgresql://h1:5432,h2:5433/app?targetServerType=primary` and `jdbc:mysql://h1:3306,h2:3307/app`
pass its config check), and refuses a JDBC URL whose text carries a login
(`JdbcUrlCredentials`). So:

- **PostgreSQL: a URL naming several hosts is accepted** in every form read
  (`jdbc:postgresql://h1:p1,h2:p2/db`, `postgres://`, a `key=value` string). The app, the
  migrator and the distributed jobs try each in turn, as with the `host` setting, and what
  Ekbatan derives from the host works per host: the certificate name (`verify-full`), the
  `.pgpass` line, the migrator's connections and db-scheduler's. **MySQL and MariaDB keep
  refusing several hosts**, and the message now gives the true reason: mysql_async reads one host
  from a URL (`h1,h2` as the name of one host, `h1:3306,h2:3307` not at all: measured).
- **A PostgreSQL `key=value` connection string's `user` and `password` are refused**, as a URL's,
  pointing to `username` and `password`; its secrets (`sslpassword`, `password2` ...) too, by
  Java's names and message.

What each form did, before and after (measured, `validate` and tokio-postgres's own reading):

| form | before | after |
| --- | --- | --- |
| `jdbc:postgresql://h1:5432,h2:5433/app`, `postgres://h1:5432,h2:5433/app`, `postgresql://h1,h2/app` | refused ("Ekbatan for Rust connects to one") | accepted, each host tried in turn |
| `host=h1,h2 port=5432,5433 dbname=app` | accepted, tokio-postgres's own loop (`.pgpass` from the first host for all) | accepted, Ekbatan's loop, each host its own `.pgpass` line |
| `jdbc:mysql://h1:3306,h2:3307/app`, `jdbc:mariadb://h1,h2/app`, `mysql://h1,h2/app` | refused ("Ekbatan for Rust connects to one") | refused, mysql_async's reason |
| `app:secret@db` userinfo, `?user=`, `?password=`, `?PassWord=`, `?sslpassword=` (PostgreSQL, MySQL, MariaDB, `jdbc:` or not) | refused | refused, unchanged |
| `host=db user=app password=secret`, `password = 'a b'`, `USER=app`, `sslpassword=`, `password2=` | accepted (tokio-postgres logged in with `user` and `password`; `USER=` it refused as unreadable) | refused, the word named, never the value |
| `host=db password=''` | accepted | accepted: a word with no value carries nothing, as in Java |
| `postgres://db/x?application_name=a:secret@b` | accepted; tokio-postgres read user `db/x?application_name=a`, a password, and the host `b` | accepted; the `@` is part of the value, the host `db` |
| `host=db user=app password=secret =x` (a word tokio-postgres stops reading at), `host=db password= secret` | accepted; tokio-postgres read the login before the stop, and `secret` as the password | refused |
| `host=db application_name=a://b password=secret` | accepted, and `Debug` printed `secret` (read as a URL) | refused |
| `mysql://address=(host=db)(user=app)(password=secret)/x`, `postgres://db;password=secret/x`, `postgres://db/x;sslpassword=secret`, `mysql://db/x;Password=secret` | accepted; no driver read them as the login, but `Debug` printed `secret` | refused, as Java refuses them; `Debug` hides them |
| `mysql://(host=db,password=secret)/x` | refused as several hosts; `Debug` printed `secret` | refused for the password (one host, its settings in parentheses); `Debug` hides it |
| `postgres://db/x?tunnel=jdbc:mysql://app:secret@h/y` (a URL inside another) | accepted (`Debug` hid the value) | refused, as Java refuses it |
| `postgres://db/x#password=secret` | accepted; `Debug` printed `secret` | accepted, as by Java (no setting there); `Debug` hides the `#` part |

mysql_async reads a login only from the userinfo, which was already refused; it reads no query
parameter as the login or a secret (its list checked). The new MySQL and MariaDB refusals are in
the places only Java read (the `address=(...)`, `(host=...)` and `;` rows): the text carried a
secret there, and `Debug` printed it.

Judgement calls:

1. **Ekbatan tries the hosts itself, giving tokio-postgres one host at a time.** tokio-postgres's
   own loop takes one password for every host, so each host's own `.pgpass` line (as libpq looks
   one up for each) needs a config of its own. The host's port and address are paired as
   tokio-postgres pairs them, `load_balance_hosts=random` shuffles the order (with the standard
   library's random seed: no crate added), and `target_session_attrs` is still checked by
   tokio-postgres on each host. Not taken: tokio-postgres's loop with the first host's `.pgpass`
   line for all (a password for the wrong server sent to the others; measured: refused). Since
   EKB-0131 the lookup followed the `host` setting, but for its first host only.
2. **`connect_timeout` bounds each host's try** (TCP, TLS, login and Ekbatan's set-up), as
   libpq's applies to each host. Not taken: one limit for the whole connect, which ends at the
   first host that never answers. Without `connect_timeout`, such a host is waited on, as with
   libpq: the docs say to set it with several hosts (measured: the caller's wait ends at
   `connection_timeout`, the second host never tried).
3. **Every host failing, the error gives each host's reason, naming the host by its place**:
   `host 1 - ...; host 2 - ...`. A host's name can be a `host` setting's value or a `key=value`
   string's, which `Debug` hides and no message may print. One host keeps the driver's own
   message, as before. Not taken: the hosts' names (clearer, but a value printed), or
   tokio-postgres's way, the last host's error alone.
4. **Lists tokio-postgres refuses go to it whole**, so it refuses them when connecting, with its
   own message, as before (`host=a,b port=1,2,3`: "invalid number of ports"). Not taken:
   refusing them at the config check with a message of Ekbatan's (an earlier refusal Java does
   not make).
5. **A URL's `host=db1,db2` lists hosts**, as libpq reads it; tokio-postgres alone read it as one
   host named `db1,db2`, which no DNS finds. As judgement call 2 of "Only Java's refusals" did for
   the `host` setting.
6. **An `@` after the host part goes to tokio-postgres as `%40`.** tokio-postgres ends a login at
   the first `@` anywhere in a URL, so `?application_name=me@work` sent it to a host `work` with a
   user made of the URL's start - and the config check, reading the login before the host part
   as Java does, let a `?x=a:secret@b` through. libpq and Java's driver read the `@` as part of
   the value. Not taken: refusing such URLs, which Java accepts.
7. **PGHOST, PGPORT and PGHOSTADDR stay one host each**, as before: a list in them is not split.
   libpq splits them; nothing asked for it, and the config and URL win over them anyway.
8. **A `key=value` string's words are matched as Java matches a URL's settings**: in any letter
   case, each named once; a quoted value counts as a value, `''` as none. They are read on past
   what tokio-postgres stops at (a word with no name: it ignores the rest) or refuses (a word with
   no `=`, an open quote): it reads the login before such a word, and Java reads a URL's text, not
   what its driver makes of it. Such a string still goes to tokio-postgres as before, whole.
   Not taken: reading only what tokio-postgres reads (a login after the stop would pass).
9. **The MySQL several-hosts message says what mysql_async does** (`db1,db2` taken as one host's
   name, `db1:3306,db2:3307` unreadable), measured with mysql_async 0.37.1, instead of "failover
   is not built". Java's drivers' other forms (C3) now name the form read for each database:
   `jdbc:postgresql://` with several hosts separated by commas, `jdbc:mysql://` with one.
10. **Java's reader is ported whole for the URL's text**: a login before an `@` for each host of a
    list, MySQL's host settings in parentheses, `;` settings after the host part or in the path,
    and a URL held inside another (`jdbc:` to the next `jdbc:`). No driver here reads those
    places as the login - mysql_async took `address=(host=db)(password=...)` for a host's name -
    but the text carried the secret and `Debug` printed it. Not taken: hiding them in `Debug`
    only, and accepting the URL (a refusal less than Java's, the value kept in a logged URL).
11. **A PostgreSQL URL and a `key=value` string are told apart as tokio-postgres tells them**: a
    URL starts `postgres://` or `postgresql://`. `Debug` and the check used to treat any text with
    `://` as a URL, so `host=db application_name=a://b password=...` was read as a URL - its
    `password` passed and `Debug` showed it.

Found while checking, changed (each in the table above; 10 and 11 are the judgement calls):

- **A login after a word tokio-postgres stops at passed** (`host=db user=a password=b =x`: it
  reads the login, then stops), and so did one in the places only Java read (10), or in a
  `key=value` string holding `://` (11) - `Debug` printing the last two.
- **"Migrations, with `sslmode=disabled`, do not take the key" (`connecting.md`) was out of
  date.** It described sqlx, before A2. Run on MySQL 8.4 (`tls.rs`,
  `mysql_password_login_over_tls`): a user the server had not seen yet logs in through the
  migrator without TLS, the password encrypted with the server's key, as through the app. The
  paragraph and the "one difference" sentence before it were removed; the `sslmode=disabled`
  item now says it holds for both.

## SQLite: the switch to WAL waits `busy_timeout` (2026-12-13, SQLITE-LEDGER.md T7)

CI's `migration_rules` `on_sqlite` failed once, in `several_at_once` (eight migrators starting on
new files at the same moment): one connection got "database is locked" while being set up.
SQLite refuses the switch of a new file to WAL at once, without `busy_timeout`'s wait, when
waiting could deadlock: each connection holds a read lock and wants the file to itself. Eight
connections opening one new file at once, 200 times: 39 of 1,600 failed, all within 2 seconds.

Setting a connection up now tries each PRAGMA again while SQLite answers "database is locked",
for up to `busy_timeout`, then fails as before. This reverses T7, where the connection failed at
once "as SQLite does" when another program was writing a file not yet in WAL: that connection now
waits up to `busy_timeout` too, and goes on if the other program is done by then. The other way
was to keep failing at once and change only the test, so that it switched the files to WAL
before starting the eight; it was not taken, because several app processes starting on a new
file would then still fail now and then. Transactions are untouched: nothing retries a writer
that waited `busy_timeout`.

## The URL's key is `url` (2026-12-13, the user's decision; DB-CONFIG-LEDGER.md C49, C85)

The user: "only url, like python". A config file gives a datasource's URL under `url`, as Ekbatan
for Python does. Java's `jdbcUrl`, in any spelling (`jdbcUrl`, `jdbc-url`, `jdbc_url`), is no
longer a key: it is refused as any unknown key is, the message listing `url` among the known
keys, with no hint of its own. A datasource with no URL is refused with `...url is required`.
The URLs are read as before: `postgres://`, `postgresql://`, `mysql://`, `mariadb://`, Java's
`jdbc:postgresql://`, `jdbc:mysql://` and `jdbc:mariadb://`, and `jdbc:sqlite:`. The code API is
unchanged (`DataSourceConfig { url, .. }`, `DataSourceConfig::from_jdbc_url`), and so are the
other keys and their spellings. *(Later that day the URLs became Rust's forms alone and
`from_jdbc_url` became `from_url`; see "Only Rust's URL forms".)* The messages that named `jdbcUrl` (`validate`'s "is required",
the driver's refusals of a URL or its settings) name `url` now.

This overturns "Item 7: configs" points 1 and 3 for this one key: a Java `ekbatan:` section no
longer loads as it is; its URL key must be renamed `url`. For the same reason, point 5's "so
Java's config files load unchanged" and point 1 of "The examples read `ekbatan.toml`" ("a setting
can be carried between the ports as it is") no longer hold for this key. `driverClassName` is
left as it was, accepted and unused: the user will be asked about it. The tests are in
DB-CONFIG-LEDGER.md C85. *(The user decided later that day: `driverClassName` is refused as any
unknown key; see "Only Rust's URL forms".)*

Judgement calls:

1. **Docs, website pages and example files show Rust's own URL forms under `url`**
   (`postgres://`, `mysql://`, `mariadb://`), not `jdbc:postgresql://` and the like: the user's
   reason for the change was "we are in rust"; the code form already uses the plain forms
   (`DataSourceConfig::new(Dialect::Postgres, "postgres://db:5432/wallet", 20)`); and a `jdbc:`
   value pasted from Java still loads. SQLite stays `jdbc:sqlite:<path>`, the only form Rust
   reads for it. The examples' tests fill their placeholders (`DATABASE_URL`,
   `GLOBAL_DATABASE_URL`, `MEXICO_DATABASE_URL`) in the same forms, `sync-examples.py` writes
   them, and the dialect pages say what a config file takes in the same way. Not taken: keeping
   Java's `jdbc:` forms in what the docs and examples show. *(Overturned for SQLite on
   2026-12-13: its form is `sqlite://<path>`, and a `jdbc:` value no longer loads; see "Only
   Rust's URL forms".)*
2. **The framework's own file tests keep writing Java's `jdbc:` URLs, now under `url`**
   (`wallet-example/tests/common/mod.rs` `read_from_files`, `config_file.rs`): a JDBC value from
   a file stays tested against the real databases, while the examples test Rust's forms. Not
   taken: moving them to Rust's forms too, which would leave the JDBC values tested by unit tests
   only. *(Overturned on 2026-12-13: a JDBC value is refused now, so the file tests write Rust's
   forms and the refusals have tests of their own; see "Only Rust's URL forms".)*
3. **The Java fixtures stay Java's files as they are** (`ekbatan/tests/fixtures/java_sharded.yml`
   and `.toml`): the test reads each as it is and expects the refusal, then renames the key in
   its text and reads that. Not taken: renaming the key in the fixtures, which would stop testing
   Java's file as it is.

## Only Rust's URL forms (2026-12-13, the user's decisions; DB-CONFIG-LEDGER.md C9, C86)

The user rejected copying Java's config forms: "we are in rust". Until then Rust read Java's forms
so that a Java service's config would load unchanged; that was our call, never the user's.
Python's port is the model: it reads its own URL forms and refuses a JDBC URL as "the Java
port's form". The user's four decisions:

1. **Only Rust's URL forms are read, an allow-list**, in code and in config files: `postgres://`,
   `postgresql://`, PostgreSQL's `key=value` string where it was read before
   (`DataSourceConfig::new`), `mysql://`, `mariadb://` and `sqlite://`. Anything else is refused
   with a message that lists the forms read and shows nothing of the URL past its scheme. A JDBC
   URL (`jdbc:postgresql://`, `jdbc:mysql://`, `jdbc:mariadb://`, `jdbc:sqlite:`,
   `jdbc:mysql:aurora://`, `jdbc:mariadb:sequential://` or any other) gets a message of its own,
   as in Python, naming the form for its database: "The URL is a JDBC URL (jdbc:mysql://...),
   which is the Java port's form. Here a MySQL URL is written mysql://host:3306/db, with the
   login in username and password."
2. **SQLite's form is `sqlite://<path>`**, what sqlx and Diesel read: `sqlite://wallet.db` is
   `wallet.db` in the working directory, `sqlite:///var/data/wallet.db` the full path. The other
   rules about what may follow it stay.
3. **`DataSourceConfig::from_jdbc_url` is renamed `from_url`**, with no alias (the crate is
   unpublished).
4. **`driverClassName` is no longer a key**: a file that sets it is refused by the message any
   unknown key gets, as in Python.

What they overturn: Item 7 point 3 ("`jdbcUrl` stays Java's", and the JDBC forms read) and
point 5 for `driverClassName`; point 2 of "SQLite as the fourth database" ("The URL is
`jdbc:sqlite:<path>` and nothing else"); judgement calls 1 (SQLite staying `jdbc:sqlite:`) and 2
(the file tests keeping `jdbc:` values) of "The URL's key is `url`"; and keeping
`from_jdbc_url`. Each has a pointer here. Java's sharded fixtures stay Java's files: the test
reads each as it is and expects it refused, then shows that its URL key, its JDBC URLs and its
`driverClassName` are each refused on their own, and reads it once all three are changed. Kept
on purpose: the migrator's Flyway log line (`Database: jdbc:postgresql:********`; *changed later
that day to `Database: postgres://********`, see "The migrator's messages say what is true
here"*), the Flyway twin harness's JDBC URLs (real Flyway is a Java program), and
db-scheduler's `jdbc` module, the name of Java's package.

Judgement calls:

1. **`validate` checks the URL's form before the login in it.** A URL of a form not read is
   refused for that, whatever else it holds, the order `from_url` reads in; the JDBC message
   says where the login goes anyway. Not taken: the login first, which would name a login inside
   a URL that is refused either way.
2. **PostgreSQL's `key=value` string is read where it was: `DataSourceConfig::new` with
   `Dialect::Postgres`.** `validate` takes text with no `scheme://` as one when it holds a
   `keyword=value` word; one tokio-postgres can't read in full still goes to it, which refuses it
   with its own reason when connecting, as before. `from_url` and files don't read it: nothing in
   it names the database. Not taken: a full parse in `validate`, which would refuse strings
   tokio-postgres reads (the driver decides what it reads).
3. **`DataSourceConfig::new` refuses a URL of another database than its dialect**
   (`Dialect::Postgres` with `mysql://`, `Dialect::MySql` with `mariadb://`), saying both. The
   allow-list names a database for each form, and Java and Python take the database from the URL
   alone, so the two can't disagree there. MariaDB takes `mysql://` too: its driver's scheme, and
   what `from_url` keeps. Not taken: any of the forms for any dialect, which would leave the
   mistake to the first connection, or let `Dialect::MySql` run on a `mariadb://` URL.
4. **`from_url` keeps the URL it kept before**: `postgresql://` as `postgres://`, `mariadb://` as
   `mysql://` (the dialect says MariaDB), the query moved to `data_source_properties`. Code that
   reads `config.url` sees what it saw. For `DataSourceConfig::new(Dialect::MariaDb,
   "mariadb://...")`, the connection code hands mysql_async `mysql://`, the one scheme it reads.
   Not taken: keeping `mariadb://` in the URL kept.
5. **A form's scheme is matched exactly, in lowercase, as the docs and the drivers write it**
   (`POSTGRES://` is refused, naming its scheme); `jdbc:` is spotted in any letter case, so
   `JDBC:PostgreSQL://` gets the Java port's message. Not taken: any letter case for the five
   forms, which tokio-postgres and Diesel's SQLite would not read.
6. **A JDBC URL names the one form a file reads for its database**: `postgres://host:5432/db`
   for PostgreSQL (not the `key=value` string), `mariadb://host:3306/db` for MariaDB (not
   `mysql://`). A JDBC URL nearly always comes from a Java file, where neither of the others
   applies. One of a database not read here (`jdbc:oracle:`, `jdbc:sqlserver:`) lists every
   form. Not taken: listing every form for every JDBC URL.
7. **`sqlite:` without `//` has a message of its own**: "The URL starts 'sqlite:' without '//'",
   with SQLite's form. It is sqlx's other spelling and an easy slip. Not taken: the message for
   a URL with no scheme.
8. **Only a plain word is shown as a scheme.** Text before `://` holding a space, `@`, `:` or
   `=` counts as no scheme, so none of it is shown: a password could be there. A JDBC URL shows
   `jdbc:<words>://...` or `jdbc:<word>:...` only when made of plain words. Not taken: showing
   whatever comes before `://`.
9. **The login check still reads a URL held inside another's setting from its `jdbc:`**
   (`?tunnel=jdbc:mysql://app:secret@...`): Java's `JdbcUrlCredentials` rule, a refusal of a
   login where a value could carry one. Not taken: dropping it with the JDBC forms, which would
   let that login through and into the logs.
10. **The changed wallet-example step runs on MariaDB in `mariadb://`** (`driver_settings.rs`
    step 1): the app's and the migrator's connections go through the new mapping on a real
    server. Not taken: every MariaDB test's server URL in `mariadb://`, which would break
    `old_history.rs`: it runs the release before, which can't read `mariadb://` in code.

## The migrator's messages say what is true here (2026-12-13, the user's direction; FLYWAY-LEDGER.md W)

The user: "the migrator should not be similar to Flyway at all cost, okey? it should reflect
correct things, not blindly following my previous commands when it doesn't fit". Then, on the
plan, "go ahead". Only text changed, and only where it was wrong for ekbatan-rs; what runs, what
is refused and what is written to the history table are as before. Where Flyway's wording is
true here it stays, so a search still finds Flyway's help.

What changed (ledger W1-W9, each with Flyway's text and ours):

1. The `Database:` line shows the scheme of Rust's URL form, from the dialect and never from the
   URL: `Database: postgres://******** (PostgreSQL 17.12)` (`mysql://`, `mariadb://`,
   `sqlite://`). Nothing after the scheme is printed.
2. Flyway's `Environment: default` line is gone: ekbatan-rs has no environments.
   `${flyway:environment}` still holds `default`.
3. Messages that named Flyway's settings or command-line flags name the builder's:
   `'validate_migration_naming'`, `'create_schemas'`, `'baseline_on_migrate'`,
   `'out_of_order'`, `'ignore_migration_patterns'`, `'lock_retry_count'`; "Even though Flyway is
   configured not to create any schemas" says "the migrator".
4. "All configured schemas are empty ... Check the Schemas parameter" names the one schema and
   the connection: `Schema "public" is empty; ... Check the connection's schema ...`.
5. The settings table logged when no migration is found uses the builder's names.
6. A placeholder error no longer links Flyway's page on its parser's limits.
7. An unknown history type no longer suggests "a required extension JAR on the classpath".
8. `shouldExecute` no longer says "Upgrade required ... by OSS".
9. SQLite's DEBUG lock line says the write lock is taken, where Flyway's says no lock is.

What it overturns: A2 point 4 (Flyway's messages word for word, even where they name Flyway's
settings), point 5 (the log starting with Flyway's "Environment" and "Database:
jdbc:postgresql:" lines) and point 21 (both lines as Flyway's); also the `Database:` line "kept on
purpose" in "Only Rust's URL forms". Each has a pointer. A2 point 23 only loses the
"Environment" line from its wording.

The twin runs allow each change by name (W1-W6 in `flyway_twins.rs`, each taking Flyway's text
to ours); everything else is still compared word for word. Run from the local jars: all 108
scenario runs on the four databases the same, alone and handed over both ways, each of W1-W6
seen, and no difference outside the allowed ones.

Judgement calls:

1. **A setting is named by its builder method in single quotes, Flyway's sentence kept around
   it**: `set 'out_of_order' to true` for `set -outOfOrder=true`, `set 'baseline_on_migrate' to
   true` for `set baselineOnMigrate to true`. Flyway quotes its own names the same way
   (`'createSchemas'`), so one form fits every message, and the words around stay Flyway's for
   anyone searching its help. Not taken: the call form `.out_of_order(true)`, which reads as code
   in a log line and changes more words.
2. **The settings table drops `callbackLocations` and calls Flyway's `workingDirectory` "working
   directory"**; a folder shows as given, without Flyway's `filesystem:`. ekbatan-rs runs no
   callbacks, so the row was always empty; the working directory is what a relative folder is
   read against, which is what the table is for, but it is the process's, not a setting. Not
   taken: keeping an empty `callbackLocations` row, or dropping the working directory row.
3. **"All configured schemas are empty" names the schema**: `Schema "public" is empty`, quoted as
   "Found non-empty schema(s) "public"" quotes it, and "Check the connection's schema". There is
   no `schemas` setting; the name shows which schema the connection points at. Not taken: "The
   schema is empty", without the name.
4. **"Flyway's schema history table" stays in that line**, as do `<< Flyway Baseline >>`, the
   MySQL lock's `Flyway-<hash>` and the `${flyway:...}` placeholders: the table is Flyway's,
   written for Flyway to read, and these are values in the database, not Flyway speaking. Not
   taken: "the schema history table".
5. **The placeholder error loses its link to Flyway's parser limitations, and nothing replaces
   it**: the page lists limits of a parser ekbatan-rs doesn't run (A2 point 3), and the error
   says what is wrong without it. Not taken: keeping the link.
6. **The unknown-type error loses its second sentence, and nothing replaces it**: ekbatan-rs has
   no extensions to be missing, and naming another cause would be a guess Flyway doesn't make.
   Not taken: a hint of our own, such as the row having been written by another tool.
7. **`shouldExecute` keeps "a Flyway Teams feature"**: "shouldExecute is not supported: a Flyway
   Teams feature, not built in ekbatan-rs." The edition is where the key comes from, which says
   why it is refused; only "Upgrade required" and "by OSS", which offer an upgrade that doesn't
   exist here, went. Not taken: dropping the edition too.
8. **SQLite's DEBUG lock line is replaced by one saying what happens, at the same place and
   level**: `Locked "main"."flyway_schema_history" with SQLite's write lock on the file (BEGIN
   IMMEDIATE): a concurrent migration waits for it.` Someone reading DEBUG sees the lock taken
   where Flyway's line would tell them there is none. Not taken: removing the line.
9. **Flyway's help links stay** (validation rules and ignore patterns, an invalid pattern,
   baseline on migrate, the lock's retries, rebaselining, the history's schema): each page
   explains a rule or setting ekbatan-rs follows, and the docs' Settings table gives each Flyway
   name's builder method. Not taken: dropping them as Redgate's pages.
10. **A transaction that can't begin says "Unable to begin transaction"** (changed the same
    day, on review: the first pass kept Flyway's "Unable to commit transaction" there, because
    Flyway's template titles both alike. A failed begin is not a failed commit, so the copy
    said something false, which is what this section removes). A failed commit keeps "Unable to
    commit transaction", and SQLite keeps "Unable to rollback transaction" with "database in
    auto-commit mode", both true. Only a broken connection reaches a failed begin, so no test
    does.

## Placeholders in the shell's form (2026-12-14)

The user's decision, after a report showed that a Rust developer's `${DB_PASSWORD:-}` loaded
the password `-` with no error: "okey, if the second one is the standard way, then change to the
standard way for rust". It overturns Item 7's Spring placeholders (`${VAR:default}`). Code and
tests in EKB-0148, the examples in EKB-0149, docs and website in EKB-0150; the `$$` rule (item
5) in EKB-0151 and EKB-0152.

1. **Only `${NAME}` and `${NAME:-fallback}`**, the two forms shell scripts and Docker Compose
   files use for a value and a fallback. Spring's `${NAME:fallback}` is refused, with a message
   saying to write `${NAME:-fallback}`: read as before, a file mixing the two would silently get
   fallbacks starting with `-`, the mistake this removes. Not taken: reading both forms.
2. **The fallback is used when the variable is unset or empty**, as `:-` means in the shell and
   in Compose. `${NAME}` alone keeps an empty value, as the shell does. Not taken: Spring's rule,
   which keeps an empty variable even when a fallback is given.
3. **An unset `${NAME}` without a fallback still stops the load**, naming the variable, as
   before. Compose gives the empty string and a warning; a missing password or URL should stop
   the start instead. Not taken: Compose's empty string.
4. **The shell's other forms are refused** (`${NAME-x}`, `${NAME:?x}`, `${NAME:+x}`,
   `${NAME:=x}`), with a message naming the two forms read, and so is a name that is not
   letters, digits and `_`, starting with a letter or `_` (Compose's rule). Nothing needs them,
   and before, each was looked up as a variable with a strange name. Not taken: reading them.
5. **`$$` is one literal `$`**, as in Docker Compose, OpenTelemetry's config spec, Vector and
   shellexpand (changed the same day, after the check in item 8: the first pass kept the old
   rule, where only `$${` meant `${`, so that a `$$` written in a value stayed two; every
   standard checked reads `$$` as `$`). A variable's filled-in value is never read again, so a
   `$$` there stays two, and a fallback is plain text, so `${A:-${B}}` does not nest as in
   Compose. Not taken: `$${` alone.
6. **No message shows the fallback**, only the variable's name and `...`: a fallback can be a
   development password.
7. **Python is unchanged**: it still reads Spring's form, as Java does. Whether it follows is
   the user's call. Item 8 found Spring's form rare in Python, and ekbatan-py open to the same
   mistake: with the variables unset, `${NS:-wallet}` loads the namespace `-wallet` and
   `${PW:-}` the password `-`, with no error (run on 2026-12-14).
8. **Checked before pushing** (the user: "investigate thoroughly before pushing ... best
   practices for rust ... for python as well"). Run here: bash, Docker Compose 5.8.1,
   python-dotenv 1.2.4, ekbatan-py. Read: the specs, docs and source named below. Downloads are
   crates.io totals and pypistats' last month, both on 2026-12-14.
   - **The shell** (bash): `${X:-x}` takes the fallback when `X` is unset or empty, `${X-x}`
     only when unset. **Docker Compose**: the same; an unset `${X}` is a warning and blank;
     Spring's `${X:x}` is refused ("invalid interpolation format"); `$$` is `$` (its docs).
   - **OpenTelemetry's config spec** (its SDKs' config-file format; the Python SDK documents it):
     `${NAME}` and `${NAME:-x}` (unset or empty), `$$` is `$`, any other form an error, names
     `[A-Za-z_][A-Za-z0-9_]*`, values only, typed after filling, never read again: the rules
     here. Two differences: an unset `${NAME}` is empty there (an error here, as in Vector,
     Quickwit, shellexpand and OpenTelemetry's own Python SDK), and `${env:NAME}` is read there.
   - **Rust**: Vector reads `${X}`, `$X`, `:-` (unset or empty), `-`, `:?`, `?`; an unset
     variable is an error since 0.38, and since 0.57 filling is off unless turned on, with a
     secrets store recommended. Quickwit: `${X}`, `${X:-x}`, unset an error. shellexpand
     (81M): `${X:-x}`, `$X`, `$$`; the fallback only when unset, keeping an empty value. subst
     (18M) reads Spring's `${X:x}`. dotenvy (247M, Diesel's and sqlx's
     `.env`): `${X}`, no fallbacks. config (140M) and figment (53M) have no placeholders:
     environment variables override keys by name instead.
   - **Python**: python-dotenv (803M a month): `${X:-x}`, the fallback only when unset, an
     unset `${X}` empty, `$$` kept, Spring's form left as text. pydantic-settings (554M): no
     placeholders, environment variables override fields by name. OmegaConf (43M):
     `${oc.env:X,x}`. MkDocs' pyyaml-env-tag (17M): `!ENV [X, x]`. expandvars (3.3M): the
     shell's forms. pyaml-env (155K): Spring's `${X:x}`. piny (18K): `${X:-x}`. The standard
     library's configparser reads `${section:option}` as another section's option.
   - So: the shell's form is what Rust and Python tools use; Spring's form is the JVM's
     (Spring, Quarkus, Micronaut) and rare elsewhere. The empty-or-unset rule is the shell's,
     Compose's and OpenTelemetry's, though shellexpand and python-dotenv use the fallback only
     when unset.

## Durations in ISO-8601 (EKB-0153-)

The user's decision of 2026-12-15, for every port: "i like the things other than the `driver
settings` to be iso in all of the projects ... all of the projects and all of the docs and all of
the examples and all of the websites". Every duration Ekbatan reads from a file is ISO-8601 text
(`PT30S`, `PT10M`, `P7D`); driver settings keep the driver's own unit. It settles item 2 of the
2026-12-14 report on Java habits in the config, the three duration styles: the pool's whole
milliseconds, ISO-8601 for `jobs` and `local-event-handler`, and whole seconds for
`connect_timeout`. The ledger is `ISO-DURATIONS-LEDGER.md`; the ledger in EKB-0153, code and
tests in EKB-0154, the examples in EKB-0155, docs, website and these records in EKB-0156.

1. **One reader for all ten settings: Java's `Duration.parse`, ported to the letter.** The old
   reader went through floating point: it read `P1.5D`, `PT1.5M` and `PT1e3S`, which Java
   refuses, refused `PT0,5S` and `-PT0S`, which Java reads, and lost the nanoseconds of large
   values. Now: whole numbers, Java's checks on each number, product and sum, Java's own parse
   tests (TCKDuration) ported, and a twin run, `scripts/duration-twins/run.sh`: 400,587 inputs
   through both, the same results (Java 25.0.1, 2026-12-15). Not taken: keeping the old reader,
   which rounds and reads what Java refuses.
2. **Java's quirk is kept: `P9Dt` is 9 days.** Java refuses a `T` with nothing after it only when
   it is a capital (its check compares with `'T'`); the twin run found it. Reading it is harmless
   and keeps the two readers the same on every input. Not taken: refusing `P9Dt`, a difference
   from Java for nothing.
3. **The space around a value is stripped**, as the old reader did, and as Jackson's `Duration`
   reading does in Java: a value filled in from an environment variable can carry some. Not
   taken: refusing it, as `Duration.parse` alone does.
4. **A bare number is refused for the pool's three timeouts, `0` included.** Every example wrote
   `leakDetectionThreshold = 0`, and `0` means the same in any unit, but one rule with no
   exception is easier to state and to check; the message for leak detection names `PT0S` for
   off. Not taken: letting a bare `0` through.
5. **Only a real number gets the "it used to mean milliseconds" hint**: a number of the file's
   own (`600000`, `1.5`), or text of digits with at most a sign or a decimal point (`"600000"`,
   `"-5"`, `".5"`). Anything else (`5s`, `10m`, `abc`, `"1e3"`) gets the plain "must be an
   ISO-8601 duration such as PT10M": `5s` is what people will try, and a word about numbers
   would mislead (the coordinator's rule for all ports, from the Python port's work). Not
   taken: counting text in scientific notation as a number; no one writes a timeout that way.
6. **No message shows the value; the hint gives a fixed example** ("600000 is PT10M", "30000 is
   PT30S"), as every datasource message keeps values out: a placeholder can fill in a secret by
   mistake. Not taken: converting the number written, which would show it.
7. **A zero `idleTimeout` or `connectionTimeout` is refused, by name, in
   `DataSourceConfig::validate`.** bb8 panics on either (run with the check taken out:
   "idle_timeout must be greater than zero!", "connection_timeout must be non-zero"). The panic
   was there before (`idleTimeout = 0`); ISO-8601 makes `PT0S` an obvious thing to try. Code
   that sets a zero gets the same error. Not taken: Hikari's meanings (0 is "never retire idle
   connections", 0 is "wait forever"), new behaviour nobody asked for; nor leaving the panic.
8. **A negative duration is refused for the pool** ("cannot be negative"): Java's `Duration`
   reads one, a pool cannot use it. `jobs` and the event handler keep their own rules (positive,
   or not negative for `shutdownMaxWait`).
9. **Less than a millisecond is read for the pool too** (`PT0.0005S`): the pool takes a
   `Duration`, which holds nanoseconds exactly, so nothing is rounded. Not taken: refusing it,
   which only a pool holding whole milliseconds needs.
10. **A blank value stays refused** (`"${IDLE_TIMEOUT:-}"` with the variable unset), as it was
    for all ten settings. Not taken: reading a blank as unset, a change nobody asked for here.
11. **The leak detection message says "at least 2 seconds (PT2S)"**, not "2000 ms"; the rule is
    unchanged. The `jobs` and event handler messages are unchanged: they already refused a
    number and named the key.
12. **The twin run is a script, not a CI job.** It needs a JDK and runs in seconds; the ported
    Java tests run on every build, and the reader rarely changes. Not taken: a workflow like the
    Flyway twins'.
13. **Earlier records keep their millisecond values** (items 4 and 5 of the examples' section
    above, `DB-CONFIG-LEDGER.md` C12, C13 and C17, `DIESEL-REWRITE.md`): they record what was
    decided then. This section supersedes them.

## The pool's wait is `pool_timeout` (EKB-0171-)

The user's decision of 2026-12-16: `DataSourceConfig`'s `connection_timeout`, how long a caller
waits for a connection from the pool, is `pool_timeout`, Python's name; Java's Ekbatan gets
`poolTimeout` at the same time. The old key, in any spelling (HikariCP's `connectionTimeout`
too), is refused with a message naming `pool_timeout`; the value rule is unchanged (any duration
above zero); `connect_timeout`, the driver setting, is untouched. Code and tests in EKB-0171, the
examples in EKB-0172, docs, website and this section in EKB-0173.

1. **The old key's message**: "...primary_config.connection_timeout means nothing here; rename
   it to pool_timeout, the wait for a connection from the pool". It opens as any unknown key's
   does, says what to do, and says what the setting is, so someone bringing HikariCP's
   `connectionTimeout` knows it is the same wait. It is checked before the other keys, so it is
   given also when `pool_timeout` is written beside it. Not taken: the plain unknown-key
   message, which lists `pool_timeout` among the keys without saying it is the same setting.
2. **A wait that runs out names the setting and the wait** (left to me by the user): "timed out
   waiting for a connection from the pool after 5s (pool_timeout)", as a connect that runs out
   says "connecting timed out after 1s (connect_timeout)". The wait is shown as Rust prints a
   `Duration` (`30s`, `500ms`, `1.5s`): any duration above zero is allowed, and whole seconds
   would show 500 ms as `0s`. After a failed connect it ends "; the last connect failed:
   <reason>", where it was "(the last connect failed: <reason>)". To name a wait left out, the
   pool is now always given one, 30 seconds by default, as bb8's own default: nothing else
   changes. Not taken: leaving the message as it was, which named no setting.
3. **The bare-number hint stays for `pool_timeout`**: "a bare number is refused (it used to mean
   milliseconds: 30000 is PT30S)". This key never read a number here, but an old file's
   `connection_timeout = 5000`, renamed, is the case the hint is for. ekbatan-py's
   `pool_timeout: 30` meant seconds before its 0.3.0; anyone copying that is still told to write
   `PT30S`. Not taken: dropping the hint for this one key.

## A connection's age limit is `max_lifetime` (EKB-0175-)

The user's decision of 2026-12-18 ("add to both of them"): `DataSourceConfig` gets
`max_lifetime`, how old a connection may get before the pool closes it and opens a fresh one,
and Java's Ekbatan gets `maxLifetime` at the same time (HikariCP's name; Python already has it as
`pool_recycle`). It was fixed at bb8's 30 minutes here, and at HikariCP's 30 minutes in Java;
HikariCP's README strongly recommends setting it below any limit the database or network puts on
connections. Code and tests in EKB-0175, docs, website, ledgers and this section in EKB-0176;
item 5 changed in EKB-0177 (code, live test) and EKB-0178 (docs).

1. **Left out, it is 30 minutes, given to bb8 all the same** (`MAX_LIFETIME`), as `pool_timeout`
   is: the documented value is the one used whatever bb8's default becomes.
2. **Zero is refused**, saying how to write "no limit": "max_lifetime must be more than zero
   (left out, it is 30 minutes); for practically no limit, write a long one, such as P30D". bb8
   0.9.1 panics on zero, and the pools disagree on what it means: no limit in HikariCP, a new
   connection on every use in SQLAlchemy 2.1.9 (both measured). Not taken: zero for "no limit",
   HikariCP's reading, which Python's port reads the opposite way.
3. **No floor.** HikariCP's minimum is 30 seconds (it quietly uses 30 minutes for less); no
   HikariCP runs here, so any duration above zero is taken, as with leak detection (EKB-0169).
4. **No random shortening.** HikariCP takes up to a quarter off each connection's lifetime so
   connections opened together don't all close together; bb8 has nothing of the kind, and none
   is added. The docs say connections opened together are replaced together.
5. **A connection past its lifetime is never lent: HikariCP's rule, copied like the half-second
   rule** (EKB-0177, changed the same day, before any release). bb8 0.9.1 checks the age only
   when a connection is given back and at its clean-up every 30 seconds, so on its own it lends
   an unused connection past its lifetime until then (EKB-0175's live test showed it on the four
   databases). HikariCP never does: its end-of-life task closes an idle connection on time, and
   `getConnection` drops one marked evicted. Ekbatan's check before lending
   (`ConnectionManager::is_valid`) already adds HikariCP's half-second rule and broken-connection
   rules on top of bb8, so it now refuses a connection whose age has reached `max_lifetime`,
   first and with no round trip; bb8 throws it away and lends another. The live test shows it on
   the four databases, also for a connection given back within the last half second, and fails
   if the check is removed or moved after the half-second rule (both tried). So the docs give
   HikariCP's advice: a few seconds below any limit the database or network puts on
   connections, plus the longest a connection is held. Left as in bb8: an unused connection past
   its lifetime is closed at the next clean-up, up to 30 seconds late, but never lent meanwhile.
   Not taken: leaving bb8's behaviour and advising 30 seconds more (EKB-0176's first version).
6. **A bare number's message for this key says only that it is refused**: "...max_lifetime must
   be an ISO-8601 duration such as PT30M; a bare number is refused". The key is newer than the
   change to ISO-8601, so "it used to mean milliseconds" would be untrue; Java's message for its
   new `poolTimeout` is worded the same way.
7. **No builder method.** `DataSourceConfig` has none: code sets its public fields
   (`max_lifetime: Some(Duration::from_secs(600))`, `..DataSourceConfig::new(...)`), and one
   method for this field alone would be the only one.

## Several hosts: connecting goes where libpq's goes (EKB-0179-)

The user's decision of 2026-12-18 ("yes"), after the same cases were run through libpq 18
(psycopg's), tokio-postgres's own loop and Ekbatan's: fix two gaps in Ekbatan's walk over the
hosts, and make a server that is reached but refuses the login stop it, as libpq does. Gap 1:
`connect_timeout` written in the URL was not Ekbatan's limit, so a server that never answers was
waited on for good. Gap 2: one limit for a host name, where libpq gives each of its addresses
one, so a name whose first address never answers had its second never tried. After the fix,
Ekbatan ends where libpq ends in 27 of the 28 cases (item 4 is the other). Code and tests in
EKB-0179; docs, website, ledger and this section in EKB-0180.

1. **"Stop" is every failure after a server is reached, not only a refused login**: a wrong
   password, no such database, too many clients, the server hanging up, no TLS where TLS is
   required, a TLS handshake that fails under `require` or `verify-*`, a certificate that fails
   the name check, and a failure in Ekbatan's own set-up after the login. libpq 18 stops on each
   (ran). Not taken: stopping on a refused login alone, which leaves Ekbatan going on where
   libpq stops. One older test changed with it: in `tls.rs`, hosts `localhost,127.0.0.1` under
   `verify-full` reached the server as `127.0.0.1` after `localhost` failed the name check;
   libpq 18 stops at `localhost` (ran), and Ekbatan now does too. The test now shows both orders.
2. **A server starting up (57P03), or of the kind `target_session_attrs` doesn't want, sends
   the walk to the next host, passing over the name's other addresses**, as libpq does (ran: it
   went to the next host, not to the name's second address).
3. **TLS failing under `sslmode=prefer` moves on** to the next address, then the next host.
   libpq tries the same server again without TLS; tokio-postgres falls back only when the server
   says no to TLS, not when the handshake fails. Moving on ends, like libpq's retry, on a server
   that works, if another one does. In the docs as a difference from libpq.
4. **A port that answers with something that is not PostgreSQL**: libpq stops at once ("expected
   authentication request from server"); here the try waits for `connect_timeout`, then the walk
   moves on, because tokio-postgres reads the bytes as the start of a longer message and waits
   for the rest. Left to the driver: when it can tell ("unexpected message from server"), it is
   a stop, as in libpq. In the docs as a difference from libpq.
5. **One limit, Ekbatan's.** The configs given to tokio-postgres carry no `connect_timeout`, so
   Ekbatan's timer is the only one: TCP, TLS and the login together, and one message when it
   runs out, "connecting timed out after 2s (connect_timeout)". Not taken: leaving
   tokio-postgres's too, which bounds only reaching the server, with a message of its own.
6. **A setting wins over the URL's, `0` included**, as every setting replaces the URL's of the
   same name (C78): `connect_timeout=0` as a setting is no limit even when the URL says 5. The
   URL's own is read as tokio-postgres reads it: whole seconds, zero or less no limit, as libpq.
7. **Ekbatan looks the addresses up**, as tokio-postgres did (`tokio::net::lookup_host`), each
   time it connects, so a name that moves is followed; each address goes to the driver as
   `hostaddr`, the host's name kept for the certificate check and `.pgpass`. A host given with
   its own `hostaddr`, or a socket directory, is one try, as before. With
   `load_balance_hosts=random` the addresses are shuffled too, as libpq and tokio-postgres
   shuffle them. A failed lookup is a host not reached: the next host.
8. **The messages name a host by its place, an address by its place among its name's** ("host
   2, address 1 of 2"), never by its name or number, the existing rule for hosts. A walk a server
   ended says so: "connecting stopped at host 1: its server was reached but the connection
   failed, so the host after it was not tried (as with libpq): host 1 - ...". Not taken: "the
   server turned the connection down", untrue when it is Ekbatan's side that refuses the
   server's certificate.

## MySQL and MariaDB: several hosts (EKB-0181-)

The user's decision of 2026-12-18 ("yes"): MySQL and MariaDB get several hosts in one URL, as
PostgreSQL has them, starting from what Java's two drivers do (MySQL Connector/J 26.10.0 and
MariaDB Connector/J 4.0.0, the versions Ekbatan Java uses), measured case by case on MySQL 8.4,
MariaDB 11.8 and fake servers, then run again beside Ekbatan: `docs/MYSQL-HOSTS-LEDGER.md`.
Items 1 and 4 are the ones to look at; the rest follow from them or from the PostgreSQL work.

1. **Where the walk goes after a try fails: the rule of Java's drivers when they fail over**
   (Connector/J after the first host, MariaDB Connector/J's `sequential:` form everywhere). A
   server not reached: the name's next address, then the next host. A server reached that failed
   before it answered the login (it hung up, it is not MySQL, TLS failed or is missing where
   required, a certificate failed the check): the next host. A server's "not now" (SQLSTATE class
   `08`: too many connections, shutting down): the next host. Any other answer (a wrong password,
   no such database), or Ekbatan's own session set-up failing: the walk stops there. **To look at:** Java's default forms differ - Connector/J goes
   on past any error at the first host, and MariaDB's plain `jdbc:mariadb://h1,h2` past any error
   anywhere. Taken anyway: a refused login is an answer from a server that is up; replicas share
   their accounts, so the next one refuses too, and going on hides the real error behind the
   last host's. It is also PostgreSQL's rule (libpq's), so the two read alike.
2. **An answer that came without its state has the state of its code**, from MySQL's own table as
   Connector/J carries it (24 codes in class `08`: 1040, 1053, the network errors ...). Measured:
   a real server with every slot taken, the admin's too, sends "Too many connections" in place of
   its greeting with no state; mysql_async then says HY000. Connector/J takes 08004 from the code
   and goes on; MariaDB's plain form goes on; MariaDB's `sequential:` form stops
   (`SQLException[HY000/1040]`), while the same error during the login (08004) sends all three
   on. Taken: on, as two of the three, and as the error means. A state the server did send wins.
3. **MySQL's offline mode (3032, HY000) sends the walk on**: the server turns away all but its
   admins for now, as PostgreSQL's "starting up" (57P03), which libpq passes over. Connector/J
   goes on past it at the first host only (any error there); after it, HY000 stops it.
4. **A pool that writes passes over a server that only reads, by default, when the URL names
   several hosts.** After connecting, `SELECT @@global.read_only, @@global.innodb_read_only`;
   either on, the connection is closed and the next host tried. On for the app's pools
   (`ConnectionProvider::from_config`), the migrator and the jobs; off for a shard's
   `secondary_config` (`ConnectionProvider::replica_from_config`, crate-only, used by
   `from_sharding_config`). `target_session_attrs` changes it: `read-write` checks (one host
   too), `any` doesn't. **To look at:** PostgreSQL's default stays libpq's `any`, and neither Java
   driver checks (Connector/J marks a connection to a later host read-only instead, item 7).
   Taken: after a failover the old primary is often a replica at host 1; without the check the
   app lands there and every write fails although a writable primary is in the list. The cost:
   one query per new connection, only with several hosts. Not taken: the check off by default
   (as libpq), which leaves that trap. A replica's pool made in code with `from_config` needs
   `target_session_attrs: any`; the message of a server passed over says so, and the docs.
   Not taken: a public `replica_from_config`, more API for a case the setting covers.
5. **`target_session_attrs` is the name**, libpq's, already PostgreSQL's here, with the two
   values that mean something on MySQL: `any` and `read-write`, in that letter case as libpq's.
   Any other value is refused when the config is read, the value not repeated. Not taken: a name
   of Ekbatan's own, or Connector/J's (it has no such setting).
6. **Each address of a host name its own try and its own `connect_timeout`**, as on PostgreSQL:
   Ekbatan looks the name up and gives mysql_async one address (`resolved_ips`), the name kept
   for the certificate check. Connector/J gives up on a name after a timeout at its first
   address, and MariaDB shares one limit among a name's addresses; both measured (H14, H15).
   The session's set-up (Ekbatan's `SET`s, `init_command`) is part of each try, under its
   `connect_timeout`, as PostgreSQL's set-up is; with one host the limit covers what it always
   covered.
7. **No retry rounds, no deny list, no remembered address, no read-only marking.** Java's
   drivers try the whole list up to 120 times (`retriesAllDown`), MariaDB's skips hosts that
   failed lately and tries a name's last good address first, and Connector/J makes a connection
   to a later host read-only (`failOverReadOnly`). Each new connection here walks the list once
   from host 1, and the pool tries again for its caller until `pool_timeout`: no state hidden
   between connections. The read-only check (item 4) instead of the marking.
8. **No random order** for MySQL and MariaDB (Java's `loadbalance:` form): not asked for, and it
   would need a name; `load_balance_hosts` stays PostgreSQL's.
9. **The host list is split as Ekbatan's own check reads the host part** (Java's reading, which
   the check already used to count hosts): `(host=a,port=1)` is one host, however many commas.
   An empty host (`mysql://h1,/db`) goes to mysql_async as written, as one host's URL does: it
   and Connector/J read it as the local machine. Not refused: no rule Java has.
10. **One wording for a walk a server ended**, on every database: "connecting stopped at host 1:
    its server was reached but the connection failed, so the host after it was not tried: ...",
    without PostgreSQL's "(as with libpq)". Not taken: "its server turned the connection down",
    untrue when Ekbatan's `init_command` is what failed.
11. **mysql_async's words are kept**, its prefix twice included ("Input/output error:
    Input/output error: Connection refused"), and given to a lookup Ekbatan does itself, so a
    URL of one host says what it said before.

## schemagen: forced types (EKB-0183-)

The user's request of 2026-12-19: "i want the rust to be as powerful as java and python", about
schemagen's forced types. Each capability of jOOQ 3.21.9's `forcedTypes`, Ekbatan Java's recipes
and ekbatan-py's schemagen, with Rust's state, is in `docs/SCHEMAGEN-FORCED-TYPES-LEDGER.md`;
`scripts/schemagen-twins/run.sh` runs the same migrations and rules through Python's schemagen
and Rust's. Items 1 to 3 are the ones to look at.

1. **A `TIMESTAMPTZ` is an `Instant`, not a time with an offset.** Java and Python give
   `OffsetDateTime`. **To look at:** PostgreSQL keeps the moment only; the offset read back is
   the session's (UTC on Ekbatan's connections), never the one written, which Python's own
   schemagen warns about. A `DateTime<FixedOffset>` would always say `+00:00` and suggest a kept
   offset that isn't there; `Instant` is what the model holds anyway. The twin run lists it as
   an expected difference. Not taken: `DateTime<FixedOffset>`, Java's and Python's shape.
2. **`CHAR(36)` named `id` or `*_id` is a built-in forced type** (MySQL, MariaDB, SQLite), which
   Python has not: there each project writes the rule, as each Java MySQL build does. **To look
   at:** Rust had the rule in its default mapping from the start, with no way out; as a built-in
   it stays on by default, and a rule of the project's or `.default_forced_types(false)`
   overrides it. Removing it would break every MySQL, MariaDB and SQLite app's ids. The twin run
   lists it (6 columns).
3. **Expressions mind letter case, and a forced type needs an include**, as jOOQ and Python.
   **To look at:** both are breaking: Rust ignored case before, and a rule with neither include
   took every column. No release of the crates exists, and the repository's rules all still
   match. Not taken: keeping Rust's old rules, which would make a rule copied from Java or
   Python match other columns.
4. **`include_types` is tried against the database's spellings and Python's short names**
   (`TIMESTAMP`, `TIMESTAMPTZ`, `TIMETZ`, `VARCHAR`, `CHAR`, `INTEGER`, `BOOLEAN`, MariaDB's
   `JSON`), each with and without arguments, plus jOOQ's `(p, s)`. Diesel's SQL type names
   (`BigInt`, `Bool`, `Double`) are not added: Java and Python users write the database's
   names, which match in any case (`Timestamp`, `Text` already do), and more names would take
   columns a rule copied from them doesn't take. The twin run caught a spelling taken out.
5. **A built-in kind that doesn't fit a column leaves it alone; a kind of the project's that
   doesn't fit stops the build** naming the rule and the column, as Python does for its time
   kinds, here for every kind.
6. **PostgreSQL's plain `json` stays `DbJson`** (its text as written), as Python's built-ins take
   `JSONB` only there; before, Rust refused both. `Kind::Json` takes it on request.
7. **A table with `id`, `version` and `state` gets `TableRecord` only if they are a `NOT NULL`
   UUID, `BIGINT` and text**; otherwise a warning names the column. Before, the impl was always
   written and failed to compile deep in the generated code; with the built-ins off a `CHAR(36)`
   id is a `String`, so this would be common.
8. **A rule of the project's that takes no column is a warning**, shown by cargo from build.rs,
   with `.ignore_unused()` per rule, as jOOQ logs it; Python is silent. Built-ins never warn.
9. **The record's `Queryable` and `QueryableByName` are written out, not derived**: Diesel's
   `QueryableByName` derive can't run a conversion that may fail, which a converter's `TryFrom`
   needs. The generated impls carry the clippy allows their shape trips
   (`unnecessary_fallible_conversions` and five more), so a project's clippy stays quiet.
10. **`ekbatan::serde_json` is re-exported**, so a JSON column needs no dependency of the app's
    own and no version to match.
11. **The REST examples' `Currency` is a converter now** (two `From` impls, no Diesel code)
    instead of a type with `ToSql`/`FromSql` and `.sql_type("Text")`: the easier way, and the
    one Java's and Python's examples show. schemagen-roundtrip keeps the `sql_type` way covered.
12. **Found on the way, fixed: MySQL's bulk update lost fractions of a second.** MySQL 8.4 cut
    them off every `DATETIME(6)` and `TIME(6)` value in `update_all`'s
    `UPDATE ... JOIN (SELECT ? ... UNION ALL ...)` once one row's value was `NULL`; MariaDB was
    fine. It was there before this work, in every app's `update_all` on MySQL. Such values are
    now written `CAST(? AS DATETIME(6))` / `CAST(? AS TIME(6))` on MySQL and MariaDB, and
    `update_all_sql` takes the columns to cast (a new argument, which the generated code passes).
    Java's and Python's MySQL drivers put the values into the SQL text by default, as text
    MySQL turns into the column's type, so they should not meet it; not run there.

## Events as Java's (EKB-0185-)

The user's request of 2026-12-20: the state of writing and consuming events in Rust, and which
problems the Python port had against Java could live on here. Each item, with its proof, is in
`docs/EVENTS-PARITY-LEDGER.md`; `scripts/events-twins/run.sh` runs Java's probes from a
throwaway clone, and `cargo test -p wallet-example --test events_twins` compares Rust with
Java's recorded lines on every run.

1. **The fan-out reads the events from the replica, before its transaction begins.** Java reads
   them from the replica too (the twin shows it: an event only on the primary is not fanned out
   through a registry with a replica), inside its transaction's lambda but on another
   connection. Reading first and then opening the primary's transaction is the same thing with
   one connection fewer held at once. A replica that is behind can show an event that was
   fanned out already; its notifications are then skipped by the INSERT (EKB-0186), so nothing
   is handed out twice. Not taken: reading the primary, as Rust did.
2. **SQLite skips an existing notification with `ON CONFLICT DO NOTHING`**, as PostgreSQL does,
   not with `INSERT OR IGNORE` as the plan said: `OR IGNORE` would also drop a row that breaks a
   `NOT NULL` or `CHECK` rule without a word. MySQL and MariaDB use `INSERT IGNORE`, Java's
   (jOOQ's `onConflictDoNothing` there).
3. **An event's name always comes from its type; events may be written by hand (decided by the
   user, 2026-12-20, replacing EKB-0193's seal).** A run showed the problem: an event written by
   hand that overrode `event_type` was logged under its own name and reached no handler, without
   a word. EKB-0193 let only `#[model_event]` implement `AnyModelEvent` (a hidden supertrait).
   The user asked for a check at compile time that would allow both the macro and an impl by
   hand. Comparing a written name with the type's name can't be done while compiling (stable
   Rust 1.99.1: "`std::any::type_name` is not yet stable as a const fn"), so the name is not
   written at all: `event_type`, `type_path` and `as_any` moved to `EventTypeInfo`, which
   Ekbatan implements for every `AnyModelEvent`, so an impl of an app's own conflicts with it
   (E0119), and writing `event_type` in `impl AnyModelEvent` is E0407. This is Java's rule (the
   simple class name, which nothing overrides) and Python's (a class that defines `event_type`
   is refused when it is defined). A hand-written event writes its own JSON, as a Java event's
   Jackson annotations can change its JSON; the event log still refuses JSON that isn't an
   object or has its own `modelId` / `modelName`, at write time.
4. **The plan hands models back with their events, as Java's and Python's do (decided by the
   user, 2026-12-20, reversing EKB-0194).** The twin shows Java writing a model's old events
   again when one action's returned model is handed as it is to the next action
   (`[created, first, second]`); Python's plan does the same (a run: the wallet its plan hands
   back carries `WalletCreatedEvent`, and the next action stages it with the new event). EKB-0194
   had Rust hand models back without their events. The user's view: an action is given an id
   and reads a fresh copy, which carries no events, so this is not a problem; Rust matches Java
   and Python. The docs say to pass an id rather than the returned value.
5. **A blocking handler runs with `block_in_place`, or in place on a current-thread runtime;
   not on `spawn_blocking` as the plan said.** Each delivery already runs in a task of its own
   (EKB-0190), so on a multi-thread runtime `block_in_place` lets the others go on while it
   blocks (the port shows three at once). `spawn_blocking` would need the handler and its event
   to be `'static` and moved to another thread, a bigger change to the handler trait for the
   same result. On a current-thread runtime `block_in_place` panics; there the handler now runs
   in place, one at a time (a test shows the old panic).

## Streaming readers (EKB-0200-)

The `ekbatan-action-event` crate reads what Java's Kafka Connect transforms write, and Debezium's
raw rows (EVENTS-PARITY-LEDGER.md, section R).

1. **Fields are typed as Java's JSON `ActionEvent` types them, so seven inputs Java's generated
   Avro and Protobuf classes read are refused here** (AE18-AE20, PE03, PE12-PE14: an id that is
   not a UUID, `action_params` that is not a JSON object). Java's generated classes hold each
   field as the text it was sent as and leave checking to the app; every Java consumer then
   parses the same fields as `UUID` and `JsonNode`, as Java's JSON reader does. The transforms
   never write such a message from a row Ekbatan wrote. Python made the same call (its ledger,
   part 2). Not taken: string fields, which would hand every app the parsing and its errors.
2. **One generic `ActionEvent<P>`**: the payload is a JSON object for the JSON reader and the
   encoded bytes for Avro and Protobuf, read with the event type's own schema or prost type. Not
   taken: three envelope types, one per format, with the same twelve fields.
3. **Function names follow Python's (`from_row`, `from_message`, `from_avro`, `from_protobuf`,
   `read_avro_payload`)**, as Java's generated classes have no reader of the raw row to copy
   from. `from_avro_with_writer_schemas` is Java's `createDecoder(SchemaStore)` and Python's
   `writer_schemas=`.
4. **Avro's canonical form and fingerprint are this crate's own code, not apache-avro's.**
   apache-avro 0.23.0's canonical form keeps logical types and a decimal's precision and scale,
   so its fingerprints are not Java's: every message Java wrote was refused. The crate writes
   Java's `SchemaNormalization.toParsingForm` over apache-avro's parsed schema, and its own
   CRC-64-AVRO; `scripts/events-twins/streaming/canonical-form.sh` shows the same form and
   fingerprint as Java's Avro 1.12.2 on 15 schemas.
5. **`uuid` moved from `=1.28.0` to `=1.29.3`**: apache-avro 0.23.0 needs 1.29 or newer. The old
   pin came from the two-week rule (EKB-0001), which is suspended; 1.29.3 is from 2026-11-17.
6. **A UUID must be the 36-character form with dashes** (upper or lower case), which is what
   every Ekbatan writer writes. Measured: Java's `UUID.fromString` refuses the 32-digit and
   braced forms too, but takes short groups (`1-1-1-1-1` reads as
   `00000001-0001-0001-0001-000000000001`); Rust refuses those, where the `uuid` crate alone
   would take the 32-digit and braced forms.
7. **`delivered` reads a boolean, or a number where anything but 0 is true**: MySQL's and
   MariaDB's `BOOLEAN` is `TINYINT(1)`, which Debezium sends as a number. Java's transforms
   (`OutboxColumns.bool`) take it the same way.
8. **A refusal names a fingerprint as Java's signed number** (`Cannot resolve schema for
   fingerprint: <n>` in Java), so the number can be looked up next to Java's logs.
9. **A known Protobuf field with another wire type is skipped, as protobuf-java skips it**
   (robustness PE08 reads in Java); prost's derive would refuse it.
10. **A Protobuf Timestamp with nanos outside 0..999,999,999 is refused.** Java's generated
    classes read it and leave it unnormalised; chrono cannot hold it, and no transform writes
    one.
11. **The end-to-end run takes Kafka's messages with Kafka's own console consumer, not a Rust
    Kafka client.** The readers take bytes, whichever client delivers them, and this repo adds no
    Kafka client (rdkafka needs the C library librdkafka; rskafka is one more dependency to vet).
    The console consumer prints each message's bytes escaped (`\xHH`) on one line, which the test
    turns back into the exact bytes.
12. **On MySQL the event log's JSON columns are text with a JSON check** (the user's decision of
    2026-12-21, for all three ports; first recorded here as "documented, not changed"). MySQL's
    `JSON` type keeps every number with a fraction as a double: `120.50` came back `120.5`, and
    Debezium, which prints a double with Java's `Double.toString` and in full when that has an `E`
    (10,000,000 or more, or below 0.001), sent `12345678.91` as
    `12345678.9100000001490116119384765625` in the raw JSON and in a Protobuf `string`. The four
    columns are now `LONGTEXT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin` with a
    `CHECK (JSON_VALID(...))`, the column MariaDB itself makes for `JSON`. The end-to-end run
    (MySQL 8.4, Debezium 3.7.0.Final, Java's transforms; Rust, Python and a patched Java) got
    `19.99` and `120.50` exact in the row, the handler's copy, the handler, the raw JSON, Avro and
    Protobuf. `utf8mb4` is spelled out because a plain `LONGTEXT` in a `latin1` database refused
    Persian text. Rust already sent plain text, so only the tables changed (EKB-0225); Java 1.3.2
    sends `CAST(? AS JSON)`, which MySQL rewrites even into text, so Java's fix is in its library.
    Measured on MySQL 8.4 with 200,000 rows: writes about 20% faster, reads about 3 times faster,
    10% smaller than `JSON`. Not taken: decimals as JSON strings, which would change the JSON
    every port shares; leaving it documented, which left Kafka's consumers the long digits.
13. **serde_json raised from 1.0.154 to 1.0.157** (released 2026-12-07; the two-week rule is
    suspended). The readers parse JSON that arrives from Kafka, and serde_json before 1.0.157 lets
    such text overflow the stack when its `raw_value` feature is on, which axum turns on
    (RUSTSEC-2026-0650). A test feeds the advisory's input to `from_message`: on 1.0.154 the test
    process dies of a stack overflow; on 1.0.157 the column is refused. The update also clears
    RUSTSEC-2026-0649 and RUSTSEC-2026-0659. The workspace's floor is 1.0.157, so a consumer that
    builds the readers gets the fix.
14. **The readers turn on serde_json's `arbitrary_precision` themselves** (EKB-0228; reverses
    "a consumer with only this crate turns it on itself"). Without it, a consumer that built only
    this crate read `120.50` as `120.5`, 2^70 as `1.1805916207174113e+21` and 50 decimals as
    `3.141592653589793`, with no error: the awkward event's test shows it, and passes with the
    feature. Java and Python made their own readers exact the same week (EXACT-NUMBERS-LEDGER.md).
    The feature is on for the consumer's whole build, so one more thing changes for them: reading
    a rust_decimal `Decimal` then needs rust_decimal's `serde-with-arbitrary-precision`, and
    without it fails with `invalid type: map` - an error rather than a lost digit. The crate isn't
    published yet, so nobody upgrades into it. `ekbatan` says the feature explicitly too, where it
    used to come only through rust_decimal's `serde-arbitrary-precision`.
    A `Decimal` field still rounds past its 28 digits without an error: that is rust_decimal's,
    the app's choice of type, written down as a limit (model-event and streaming pages), not
    changed.

## Python's other lessons (EKB-0207-)

The Python port's lessons that are not about events, checked in Rust one by one
(EVENTS-PARITY-LEDGER.md, section P). Three were real failures here too: MySQL's half-second
waits, nested placeholders, and the largest version.

1. **A fallback is filled, as Compose, the shell and Spring fill it** (reverses the "a fallback
   is plain text" part of "Placeholders in the shell's form", item 5). `${A:-${B:-x}}` gave `a}` with A
   set and the text `${B:-x}` with A unset, with no error: a wrong password or URL that loads.
   The braces are now matched and a fallback is filled when it is used, so `$$` in a fallback is
   one `$` too (it stayed two). Only then: an unset variable inside an unused fallback stops
   nothing, as in the shell. A variable's value is still never read again. The old rule came
   from OpenTelemetry's config spec, whose table gives `${UNDEFINED:-${ENV}}` as the text
   `${ENV}`; the page says the shell's form as Docker Compose reads it, and Compose nests. Not
   taken: refusing a `${` inside a fallback, which would keep OpenTelemetry's rule and refuse
   what Java reads.
2. **A row at the largest version is refused with `Error::Invalid`, and `next_version()` panics
   there.** Java's `nextVersion()` refuses it (its long wraps and the builder refuses a version
   below 1). Here `ActionPlan::update` and the four repository updates check first, before any
   SQL, so all four databases answer alike and nothing is written; before, one row's update
   panicked on `current_version + 1` (a release build would write `i64::MIN`), and several
   rows' failed in each database's words or became a float on SQLite. `next_version()` returns
   `Self`, so it can only panic, now with a message, in every build. Not taken: changing
   `next_version()` to return a `Result`, which every caller of a public method would feel for
   a row no one reaches by saving (2^63 updates). The generated `current_version + 1` stays: no
   repository call reaches it with `i64::MAX` now.
3. **A bounded MySQL wait sends the wait as given in its first round**, as Java sends it once;
   later rounds (a wait over 5 s) send the time left. The time left was a little under the wait
   by the time it was sent, and MySQL rounds 0.499 s to nothing where it rounds 0.5 s to a
   second. PostgreSQL and MariaDB keep the fraction and change by under a millisecond.
4. **A flag written as text takes Jackson's six spellings** (`true`, `True`, `TRUE`, `false`,
   `False`, `FALSE`), as Java reads text through Jackson. `yes`, `on` and `1` stay refused with
   the message naming `true or false`: Java takes `yes` only unquoted in YAML, through
   SnakeYAML's YAML 1.1, and this port's YAML reader is YAML 1.2, where it is text.
5. **The lock twin compares with Java's recorded probe output** (ekbatan-py's
   `parity-probes/E-jobs-locks/locks.java.out`, copied into `fixtures/locks-twins`) rather than
   a fresh Java run: Java's lock code hasn't changed since it was recorded. Cases that can't
   apply here are listed with why (re-entrance, LK4; a second release doesn't compile; a
   `Duration` can't be negative; no thread to interrupt).
6. **The JSON id reader keeps the uuid crate's forms** (no dashes, `{...}`, `urn:uuid:`): Java's
   `Id` has no JSON reader to match, each form is the same UUID, and the short form Java's
   `UUID.fromString` takes (`1-1-1-1-1`) is refused, so no text reads as another UUID.
7. **On SQLite a `begin()` inside a transaction fails after `busy_timeout`**, as every
   transaction takes the write lock first (`BEGIN IMMEDIATE`, decided with the SQLite port);
   the no-nesting section now says so. Not changed.

## Finishing the open items: Rust (EKB-0260-)

`docs/FINISH-RUST-LEDGER.md`.

1. **NaN and the infinities follow the other Java shapes: a `with` module (`ekbatan::json::float`)
   that `#[model_event]` and `#[action_params]` put on `f64` and `f32` fields and their
   `Option`s.** So, like bytes, times and durations, an `f64` inside a `Vec`, a map or a nested
   struct keeps serde's rule (NaN is `null`) unless the nested struct takes the module by hand.
   Not taken: a serializer and deserializer wrapping every value, which would catch nested
   numbers too, but would differ from how every other Java shape is done here, and would wrap
   serde_path_to_error's own wrapping.
2. **The module reads a number, `null` into an `Option`, and the seven texts Jackson reads as NaN
   and the infinities** (`NaN`, `Infinity`, `-Infinity`, `+Infinity`, `INF`, `-INF`, `+INF`,
   case and spaces as given). The twin run shows Jackson also reads a number written as text
   (`"1.5"`, `" 1.5 "`, `"1e400"` as infinity) and empty or `"null"` text as null into a
   `Double`; Rust refuses those, as it refuses text in every other number type. Whether to read
   text as a number is open item 10's question (asked of Python); the twin lists each such input
   as a known difference, so a change shows.
3. **`-0.0` read as a number keeps its sign.** Java reads it as `0.0`: its JSON columns read a
   number with a fraction as a `BigDecimal`, which has no negative zero (already among the
   facts of open item 8). Not copied: it loses a sign Rust and Python keep.
4. **A finite double or float is now written with Java's exact digits** where Rust's shortest
   form differed: on a tie between two shortest decimals Java takes the even one (the float
   `-172042.125` is `-172042.12`, Rust's shortest gave `-172042.13`), and Java writes at least
   two digits, the nearest two (`Double.MIN_VALUE` is `4.9E-324`, Rust gave `5.0E-324`). Found
   by the floats twin; proven on 2,000,000 random values against a real JDK 25
   (`run.sh --many`) and 4,000 through Ekbatan's own Jackson path. Python already did the
   second (its `_java_double`).
5. **The streaming twin writes its NaN event only in the twin run, not in the end-to-end run
   (`e2e.sh`)**: Java's Avro transform refuses the event (Avro has no text for NaN, and its
   double field takes only a number), which would stop that run's connector. The twin records
   the refusal and its message.
6. **The payload-to-type function is `ekbatan_action_event::tree_to_value`, a free function on a
   `JsonObject`.** Java's `ActionEvent` readers have no such method: a Java consumer calls
   Jackson's `mapper.treeToValue(event.payload(), Deposited.class)` (Java's `ActionEventTest`,
   and the local handler's `objectMapper.treeToValue`), so the name is that call's. A free
   function, like Jackson's, reads `action_params` from all three readers as well as a JSON
   payload. Not taken: a method on `ActionEvent<JsonObject>`, which would cover only the JSON
   payload.
7. **`tree_to_value`'s error never repeats the value**, as the crate's other errors promise:
   serde's own message where it holds none (a missing field, a list's length), and otherwise
   the field, the kind of value it holds and what the field takes, from serde's `expected`
   part. A type's own message (rust_decimal's, uuid's, an app's `try_from`) is left out, as it
   may quote the value: `amount: holds a number its type refuses`. Jackson's `treeToValue`
   quotes the value; not copied, as `action_params` is whatever an action was given.
8. **Settled by the coordinator, 2026-12-27 (the user's rule for item 10, "match Java"): a number
   field reads text as Jackson does.** This replaces decision 2's "other text is refused" and
   decision 1's `float` module: one module, `ekbatan::json::number`, which the macros put on every
   number type (`i8` to `i128`, `u8` to `u128`, `f32`, `f64`, `Decimal`) and their `Option`s. Each
   reads as Jackson reads its Java twin (`i8` `byte`, `i16` `short`, `i32` `int`, `i64` `long`,
   `f32` `float`, `f64` `double`, `Decimal` `BigDecimal`; an `Option` the boxed type); `i128` and
   the unsigned types have no twin and read as a `BigInteger`, within their range. Checked on
   4,082 reads and on ekbatan-py's 270 recorded answers (`tests/java_numbers.rs`). Not taken: a
   module per kind (`float`, `whole`, `decimal`), three names for one rule.
9. **Kept different from Jackson, on purpose:** Java's `byte` reads 128 to 255 as -128 to -1
   (Jackson allows an unsigned byte); an `i8` refuses them, as the number would change, and `u8`
   holds them. The number `-0.0` keeps its sign in an `f64` (decision 3; Python keeps it too). A
   bare `i128`, unsigned or `Decimal` field refuses null and empty text, where Java's `BigInteger`
   and `BigDecimal` take them as null: the Rust field can't be empty, like Java's primitives.
10. **The unsigned types and `i128` read text as a `BigInteger` does: 0-9 only**, where Java's
    `byte` to `long` take any Unicode digit (`"\u0665"` is 5, from `Character.digit`, table
    recorded from JDK 25). One rule for every type without a Java twin. Not taken: Unicode digits
    for `u8` to `u32` (as `long` would) but not `u64`, which would split one family in two.
11. **The macros now see a type a `macro_rules!` passed in** (`$ty:ty` arrives wrapped in an
    invisible group, and was not recognised, so such a field kept serde's shape, for every
    Java shape, not just numbers). Found because the numbers twin declares its 26 holders with a
    `macro_rules!`.

## The jobs table's schema (EKB-0273-)

docs/JOBS-SCHEMA-LEDGER.md is the spec; these are the calls it left to the Rust side.

1. **`JobsConfig` gets the field only, no builder.** Rust's `JobsConfig` is a plain struct with
   public `Option` fields and no builder (Java's has one), so `schema: Option<String>` is a fourth
   field, and the builder method the ledger names is `JobRegistryBuilder::schema(...)`. Not taken:
   a `JobsConfig` builder for one setting, when the other three have none.
2. **The rule is checked twice, as for the other jobs settings**: `JobsConfig::from_value` refuses
   a config value naming the key (`ekbatan.jobs.schema must be ...`), and `build()` /
   `build_manual()` refuse it again without the key, since a registry wired by hand or a
   `JobsConfig` made in code never passes through the reader. A non-text value in a file (`5`)
   gets the same message with the value as written.
3. **The `schema` key has one spelling.** It is one word, so its snake, kebab and camel spellings
   are the same; nothing to add to `canonical_key`.
4. **`customize_scheduler` still wins.** The registry sets `table_name("<schema>.scheduled_tasks")`
   before the customizer runs, so a customizer that sets its own table name keeps it, as every
   other scheduler setting does; the start-failure messages name the registry's table, as Java's
   do.
5. **The rule function moved, not copied**: `persistence::eventlog::is_schema_name` is now shared
   by `eventlog_schema` and `jobs.schema`, so the two rules can't drift apart.
6. **db-scheduler needed no change (decision 8).** The port already took `schema.table`
   (`is_table_name`: one dot at most, each part an identifier), proven by the crate's
   `a_table_in_another_schema` case on PostgreSQL, two MySQLs and MariaDB, and by Java's
   db-scheduler 16.12.0 itself (`scripts/jobs-schema-twins/upstream/run.sh`): the same row in
   `orders_jobs.scheduled_tasks`. Kept different, as before: a name that is not a table name
   (`scheduled tasks; drop table x`) is refused by the port's builder, where Java's builds and
   then fails at its first statement (PORTING.md already lists it).
7. **`ekbatan::persistence::tables::scheduled_tasks` stays unqualified.** It is the Diesel table
   the wallet example's tests read; with a schema set, an app reads `<schema>.scheduled_tasks` in
   its own SQL. Not changed: nothing in the framework reads it.
8. **The docs' table move was run, not only written**: `ALTER TABLE ... SET SCHEMA` on PostgreSQL
   and `RENAME TABLE` on MySQL and MariaDB keep the row (its `version` goes on, 7 -> 11) and the
   job runs on; and on MySQL and MariaDB a login with only its own database can't start the jobs
   in `orders_jobs` until it has the docs' `GRANT ... ON orders_jobs.*`.

## Avro follows Protobuf (2026-12-27, Java's Avro transform)

docs/AVRO-FOLLOWS-PROTOBUF-LEDGER.md is the spec and holds every run; these are the calls it left
open.

1. **The exact text, not the plain form.** A number in a `string` field gets the text it was
   written with. Jackson's tree keeps only the value, and `BigDecimal.toString()` would have given
   `1E+5` for `1e5`, `1E-7` for PostgreSQL's `0.0000001`, `1.0E+10` for `1.0E10` and `0` for `-0`,
   where Protobuf keeps each as written. So the transform reads the payload tree with a small
   reader of its own (`WrittenNumbers`, a Jackson module for `JsonNode`) whose number nodes keep
   their text; all else is read as Jackson reads a tree (same number types, last duplicate key
   wins, same 1,000-character number limit). The existing Avro fixture comes out byte for byte the
   same. Not taken: the plain form, which the brief allowed only if matching meant big work.
2. **A union prefers the branch that takes the value as it is**, before the existing key-count
   rule. Only the two new conversions count as changing the value (a number into `string`, NaN or
   Infinity text into `double`/`float`); the older ones (text into a decimal or a timestamp) rank
   as before, so a union of `string` and `decimal` holding text still ties and warns, as it did.
3. **Kept strict, as the brief's survey rule says:** a number in an `enum` or a `uuid` string, and
   a boolean in a `string`, still fail (Protobuf takes an enum number and `true` as `"true"`). The
   error for other text in a `double` now names the three texts it takes.
4. **The real Debezium test's event is shared**, so `unlimitedDecimal` (300 decimal places) and
   `notANumber` (NaN) were added to `WalletAwkwardEvent` in the common module and to its
   `values()`. The JSON test therefore compares them too, and the Protobuf test's `.proto` got the
   same two fields, so both binary formats are shown to deliver the same text. All three tests ran.
5. **A new fixture folder, `avro-text/`**, with its own input `payload-text.json`, rather than
   changing `avro/`, which keeps proving the `decimal` path. Written by ekbatan-py's
   exact-numbers probe (a second test method), run in a throwaway copy of the Java working tree.
6. **The docs say "Java's next release"**, not a number: which number comes next is item 24.
7. **The survey found one silent loss** (S.6, S.7: `1.5` in an Avro `int` becomes `1`). Not
   changed, per the brief; added as open item 32.

## Event fields: whose job is each problem? (2026-12-30, EKB-0284-)

Delegated by the user: every yellow, red or hatched item of the "Event fields end to end" page,
settled as the framework's job, the app's, or both. Full table: `EVENT-FIELDS-LEDGER.md`.

1. **A `Decimal` refuses a number it can't hold, rather than round it** (open item 3, which was
   the user's call; option (a), the recommendation). Zeros at the end past the 28th decimal place
   are dropped without a refusal: no number changes. rust_decimal's own serde, in a consumer's
   type without Ekbatan's module, still rounds; the docs say so and name the module.
2. **Numbers of any size are the app's choice of crate, written by Ekbatan.** No big-number
   crate in Ekbatan's dependencies: `ekbatan::json::big_number` takes any type that prints and
   reads itself as a number, and the macros put it on `BigInt`, `BigUint` and `BigDecimal` by
   name, as they treat `Decimal`. Alternative: features for num-bigint and bigdecimal: more
   surface for no gain.
3. **A `BigInt` refuses a fraction or an exponent** (`1.5`, `1E+3`), read by its own `FromStr`,
   where Jackson's `BigInteger` cuts `1.5` to 1 and Ekbatan's `i128` follows Jackson. Ekbatan's
   writers never put a fraction there; it takes a writer and a reader that disagree on the type,
   and refusing says so instead of changing the number.
4. **Numbers with an exponent are written in Java's `BigDecimal.toString()` form** (`1.23E-7`,
   `1.5E+3`, `0.0015`), where the writer used to pass serde_json's `1.23e-7` through. It also
   changes a `serde_json::Value` number with an exponent in an event: `1e5` is now `1E+5`, as
   Java's `ExactJsonMapper` writes it.
5. **Rust's Avro reader gets `record_to_json`** rather than with-modules per logical type: one
   payload type for the JSON and Avro streams, and a decimal's scale taken from the schema, which
   no with-module could see. `apache_avro::from_value` stays available, documented with what it
   hands over.
6. **Nested structs and enum spelling stay the app's job, in docs.** Considered and not built: an
   attribute for types inside an event that gives them camelCase keys, Java's enum names and
   Ekbatan's field modules in one line. serde's own attributes already do it; the docs now say
   what happens without them (Java and Python read two-word fields as null, checked by a run).
7. **Python keeps cutting times and durations past the microsecond**, as Python's own
   `fromisoformat` does, for all four kinds alike, rather than refusing them: a refusal would
   make every event with nanoseconds from Java or Rust unreadable in Python. Already documented.
8. **Java's Protobuf transform refuses an enum value protobuf would drop** (an unknown or
   wrong-case name, and the other values `ignoringUnknownFields` turns into the first value),
   rather than keep the silent first value; Avro already refuses. Java, uncommitted.

## The machine's zone reads `TZ` first (2026-12-31, EKB-0291-)

Item 1 of the Rust-next-to-Python audit, fixed at the user's word: `ZoneId::system_default()`,
the zone of a daily or cron schedule given none, asked only iana-time-zone, which on Linux reads
`/etc/localtime` and never `TZ`. In a Linux container started with `TZ=America/New_York`, Java 25
said `America/New_York` and Rust `Etc/UTC`. Now `TZ` comes first, as in Java, then the system's
setting, then UTC. The same container run over 18 settings of `TZ` (Java, and the crate before
and after) now gives Java's answer for every setting that names a zone; the rest is decision 1.

1. **A `TZ` that names no zone gets a warning, then the system's setting**, as in ekbatan-py: a
   typo, a POSIX rule (`CET-1CEST,M3.5.0,M10.5.0/3`), an offset (`UTC+1`, `+01:00`), a file path,
   or one of Java's three-letter ids (`PST`). Java says nothing and takes the C library's offset
   at that moment as a fixed zone (`GMT`, `GMT+01:00`, `GMT-05:00` for the file path), or maps its
   own ids (`PST` to America/Los_Angeles, where the C library says UTC). Not taken: a fixed offset
   is an hour out after the next clock change, and nothing says so. `EST`, a name the tz database
   has, stays `EST`; Java maps it to America/Panama, the same offset all year.
2. **Only zone names are read, not offsets**, as the system's answer is read and as ekbatan-py
   reads `TZ`. `UTC+1` is an hour *west* to the C library and to Java (`GMT-01:00`), and would be
   an hour east read as an id (`ZoneId::of`).
3. **`TZ` is read on Unix only, as Java reads it.** On Windows Java asks the system and ignores
   `TZ`, whose Windows form (`PST8PDT`) is the C runtime's, not a zone name; ekbatan-py reads it
   everywhere. Java passes over `posix/` on Linux only; here on every Unix, one rule (macOS has no
   zone under `posix/`).
4. **The test of the real variable runs the test program again**, for one test, with
   `TZ=:Pacific/Chatham` (a test can't safely change its own process's environment;
   `ekbatan/tests/sqlite.rs` does the same). With the old lookup it fails on macOS too: macOS's
   lookup reads `TZ`, but not with the `:`, and gave the Mac's own zone. A new CI job, like
   ekbatan-py's non-UTC job, runs db-scheduler's tests and the jobs tests with
   `TZ=America/New_York`. Not taken: a test that checks only when CI sets an expected-zone
   variable, which no local run would ever check.
5. **db-scheduler's tests take the bundled SQLite** (a dev-dependency on the workspace's
   `libsqlite3-sys`), so `cargo test -p db-scheduler`, as the new job runs it, uses SQLite 3.54.1
   as a run of the whole workspace does, not the machine's own (3.45.1 on CI's Ubuntu; none in a
   bare Linux container, where it failed to link).
6. **ekbatan-py passes over neither `:` nor `posix/`** (a run: `TZ=:America/New_York` gives the
   system's zone with its warning, where Java gives New York). Open item 34; not changed here.

## schemagen: completeness (2026-12-31, EKB-0293-)

Item 4 of the Rust-next-to-Python audit, done as delegated work: Rust's schemagen checked against
what jOOQ's generated code gives a Java user, the way ekbatan-py's was. Ledger:
[SCHEMAGEN-COMPLETENESS-LEDGER.md](SCHEMAGEN-COMPLETENESS-LEDGER.md). Proof: the new
`schemagen-completeness` crate generates from an awkward schema on each of the four databases
and writes and reads back a value of every type, name and shape through the generated code.

1. **A type with no Rust type every database shares is kept as its text** (a `String`, jOOQ's
   `OTHER`), where it used to stop the build: PostgreSQL's enums, arrays, ranges, network,
   geometric and text-search types, `money`, `interval`, composites, extension types; MariaDB's
   `INET4`/`INET6`; SQLite's declared types outside its affinities. One rule for all of them (the
   user's 2026-12-23 rule): read cast to text (the record's selection does it,
   `ekbatan::DbAsText`), written as text cast to the column's type on PostgreSQL
   (`ekbatan::DbCast`), as MySQL, MariaDB and SQLite turn text into the column's type themselves.
   What a user sees: on PostgreSQL a condition on such a column compares through
   `DbCast::new(value, "wallet_kind")` (a plain text value fails: `wallet_kind = text` has no
   operator); a hand-written `SELECT *` into the record casts such a column itself, or gets an
   error naming the way out; an `inet` reads with its mask in full (`::1/128`), as PostgreSQL's
   cast writes it (not taken: reading each type its own way, the per-type special case the user
   turned down). Not taken: Rust types of their own (`Vec<T>` for arrays, an enum per PostgreSQL
   enum): proposal P1 in the ledger; each needs a wrapper every backend of `MultiBackend`
   implements.
2. **MySQL's integers take the smallest signed type every database shares that holds each
   value**: `TINYINT` `i16`, `SMALLINT UNSIGNED` and `MEDIUMINT` `i32`, `INT UNSIGNED` `i64`,
   `BIGINT UNSIGNED` a `Decimal`, `YEAR` `i16`; jOOQ's `unsignedTypes=false` does the same. Not
   taken: `u8`..`u64`, whose Diesel type (`Unsigned<T>`) is MySQL's only and can't pass through
   `MultiBackend`; `BIGINT UNSIGNED` as `i64`, which can't hold its top half. `BIT(1)` is a
   `bool` (jOOQ's `Boolean`), `BIT(n)` its bytes, `SET` a `String`, spatial types and `VECTOR`
   their bytes as the database keeps them.
3. **SQLite: its own affinity rule after the named list** (`TINYINT` `i64`, `VARCHAR2` `String`,
   `FLOAT8` `f64`, `MEDIUMBLOB` bytes, `MONEY` or no type `String`), as SQLite itself reads a
   declared type. `DECIMAL` without `COLLATE decimal` still stops the build, as before.
4. **Table modules are snake case now** (`"Order Items"` `order_items`, `OrderItems`
   `order_items`, `2fa` `_2fa`, `type` `r#type`), and a repeat numbered (`Wallets` beside
   `wallets`: `wallets_2`, `Wallets2Record`), as columns already were. Here Rust differs from
   Python: ekbatan-py's schemagen refuses that pair ("wallets and Wallets would both be exported
   as WALLETS; exclude one with `excludes`", run on PostgreSQL 17, 2027-01-01). Breaking for an app
   with a table whose name isn't snake case: its code says `OrderItems::table` today and
   `order_items::table` after (such a module drew rustc's `non_snake_case` warning before). Not
   taken: keeping a name that is already a valid identifier as it is, which leaves `Wallets` and
   `wallets` as two modules differing only in case and keeps the lint warning. A table named
   `diesel` gets `diesel_table` (a module of that name hides the crate from Diesel's derives); a
   table named `table` keeps `TableRecord`, ekbatan's trait's name (the generated code names the
   trait by its path; a user importing both renames one).
5. **The `table!` is keyed by the real primary key**, composite too, where it used to be `id`
   when there was one, else the first column. A table whose key isn't `id` now has `find()` on
   its key; a model table (key `id`) is unchanged.
6. **Views and materialized views are generated** (a record and a `table!` to read with, no
   `TableRecord`, no warning), as jOOQ does; they were left out with no word. A view's column
   has its table's type, but on MariaDB a view's JSON column is a `String`: MariaDB marks a JSON
   column by a check on its table, which a view lacks (`Kind::Json` on it gives JSON back). On
   SQLite the catalog is read with ekbatan's `decimal` collation registered, as SQLite can't
   compile a view reading a `COLLATE decimal` column without it (EKB-0296: EKB-0293 stopped the
   build on such a view), and a view's `DECIMAL_TEXT` column isn't asked for the collation, as
   its table's column is.
7. **A column the database fills is read, never written**: generated columns (stored and
   virtual) and `GENERATED ALWAYS AS IDENTITY`; a model table whose `id`, `version` or `state` is
   one of them gets no `TableRecord`, with a warning. `BY DEFAULT` identity and `AUTO_INCREMENT`
   take the value given, as the database lets them.
8. **`joinable!` only for what Diesel can say**: a one-column key onto a one-column primary key
   of the same type, one per pair of tables. A composite key, a table's key to itself and a
   second key between the same tables are left out with no warning (they still work with the
   `ON` written out). Not taken: a warning for each, noise for something Diesel can't express.
9. **A table of more than 32 columns gets a warning** naming Diesel's `64-column-tables` feature.
   Not taken: ekbatan turning that feature on for every user (Diesel says it slows compiling a
   lot) or schemagen splitting the table. The awkward schema has no such table, so CI keeps the
   workspace's features; the 40-column case compiled in a scratch crate with the feature.
10. **Column comments and table comments become doc comments**, as jOOQ's Javadoc.
11. **Bytes are written cast to `BINARY` on MySQL and MariaDB** (`ekbatan::DbBytes`, every bytes
    column of the generated code), as MariaDB's `VECTOR` refuses bytes sent as text; harmless
    for the other bytes columns. In MySQL's `update_all`, bytes are cast to `BINARY` and a `bool`
    to `SIGNED` (a `BIT(1)` took `'1'` as eight bits).
12. **`TableRecord::update_all_sql` takes the text columns and the returned columns**
    (`#[doc(hidden)]`, called only by generated code, which a build regenerates).
13. **Two bugs from before this pass, fixed on the way**: on MySQL and MariaDB the catalog
    compared table names ignoring case, so `Wallets` and `wallets` mixed their columns; MySQL's
    `update_all` refused bytes that aren't UTF-8 (`Incorrect string value`).
14. **Not built, written up as proposals in the ledger**: PostgreSQL's own types as Rust types
    (P1), tables in other schemas (P2, Python's `schemas` setting), routines (P3).

## The audit's items (2027-01-01, EKB-0298-)

The Rust-vs-Python audit of 2026-12-31 left eleven points; on 2027-01-01 the user said "do all of
them". Ledger: [AUDIT-ITEMS-LEDGER.md](AUDIT-ITEMS-LEDGER.md). Judgement calls taken on the way:

1. **Item 9, a zero job setting given in code is refused** (`EKB-0298`), as Java refuses it when
   the job is built: here when a job registry takes the job (it asks the job's schedule) and when
   a round runs, as the handling job's `handler_timeout` already was. The builder methods keep
   returning `Self`, so a chain of settings stays one expression. The words are Java's in Rust's
   names: `batch_size must be positive`. Not taken: `Result` from each builder method (four more
   `?` in every app that sets them), or Rust's "must be more than zero (left out, it is ...)"
   form, which Java keeps for `handlerTimeout` alone.
2. **Item 5, the migration lock is waited for as long as it takes on every database**
   (`EKB-0299`): `lock_retry_count` is -1 unless set. The user's reasoning for Python
   (2026-10-18): Flyway's 50 tries exist on PostgreSQL only, because its PostgreSQL lock goes
   through `RetryStrategy` while its MySQL lock is an endless loop; giving up crashes every
   instance waiting behind a migration longer than that, and a dead holder can't block anyone,
   as the lock is the database session's. Rust's MySQL and MariaDB locks already waited forever,
   as Flyway's. `lock_retry_count(50)` is Flyway's behaviour. The wait stays silent at INFO, as
   Flyway's (FLYWAY-LEDGER L8), where ekbatan-py logs every 30 s: L8 was decided for the migrator
   already waiting forever on MySQL.
3. **Item 8, a missing schema is not created unless asked** (`EKB-0299`): `create_schemas` is
   off unless set. The user's words for Python (2026-10-18): "if an schema does not exist, people
   should manually create it, automatic is not good". The run stops with the database's own
   error, after Flyway's warning. Flyway's `baseline` warns whenever the setting is off; with off
   as the default, that would be a warning on every baseline, so here it warns only when the
   schema is missing, as `migrate` does. The setting stays, so `create_schemas(true)` gives
   Flyway's behaviour. The twin scenarios and the ported Flyway test that need a schema created
   say `createSchemas=true` on both sides; the twin check (real Flyway 13.10.3, every scenario
   on all four databases) found no difference outside the allowed list.
4. **Item 7, reads across shards ask every shard at once** (`EKB-0300`), as the user chose for
   Python's async reads: `find_all`, `find_all_by_ids`, `count`, `count_where`,
   `find_all_where`, `find_one_where`, `exists_where`. The answers keep shard order; the blocking
   API, which waits on the same futures, gets it too (Python's sync reads stay one after
   another). `find_one_where` and `exists_where` take the answers in shard order, so they answer
   as a shard-by-shard read does (Python's `_first_answer`). A failing shard fails the read with
   its own error, the one a read on that shard alone gives, and a WARN line names the shard
   (`[shard=(1,0)]`): Rust has no exception notes, and a new `Error` variant wrapping the shard
   would change what every caller matches on. Java reads shard after shard.
5. **Item 6, still no shutdown hook; the pages now teach SIGTERM** (no code). Java's registry
   adds a JVM shutdown hook, which the JVM runs on SIGTERM before it exits; ekbatan-py's
   (`EKB-0562`, the user's choice) drains on exit and takes SIGTERM where nothing else in the
   process handles it. Rust has neither a runtime-run hook nor a way to see who handles SIGTERM:
   tokio's handlers are one process-wide handler, and an app's own is often registered after the
   registry starts (`with_graceful_shutdown(stop_signal())` registers when first polled). A
   library that takes SIGTERM must then either end the process itself after draining, cutting
   short the app's own graceful shutdown, or leave it running until SIGKILL, when the app waits
   for no signal. So the app calls `stop()`, as before (db-scheduler port decision 14). What
   changed: wiring-a-service, going-to-production and distributed-jobs no longer teach or
   describe a Ctrl-C-only stop; each shows the examples' `stop_signal()` (SIGTERM or Ctrl-C). Not
   taken: an `ekbatan::shutdown_signal()` helper, which would add tokio's `signal` feature (and
   signal-hook-registry) to every app's build for eight lines each example already has.
6. **Item 11, seven differences from Java, recorded** (the audit found no decision for them):
   - **Log names are module paths** (`ekbatan::action::aio::executor`), where Java and ekbatan-py
     log under Java's class names (`io.ekbatan.core.action.ActionExecutor`). Kept: Rust's log
     filters (`RUST_LOG=ekbatan=debug`, tracing's `EnvFilter`) select by module path, and a Rust
     user writes them that way. The lines themselves, span names and metric names are Java's.
     Matters only for one log filter shared with a Java or Python service.
   - **A new pool opens no connection ahead of use** (`minimum_idle` 0 unless set), where Java's
     HikariCP fills the pool to its maximum at start. ekbatan-py does the same as Rust since its
     EKB-0318. Shown by a run on all four databases (`pool_health`, scenario 0): a new pool is
     still empty after 500 ms and the server counts no new session; one query opens one
     connection; `minimum_idle(2)` opens two.
   - **`effective_shard` of an unregistered shard is the default shard, with a WARN**
     (`UnknownShardPolicy::UseDefaultShard`, or an error under `Fail`), as Java's
     `effectiveShard`. Java's public `primary.get(shard)` map gives null there; Rust has no such
     map, every lookup goes through `effective_shard`, as ekbatan-py's does.
   - **Shards are kept sorted** (the registry's `BTreeMap`), where Java keeps the order they were
     added in. So `shards()`, `primaries()`, `all_transaction_managers()` and the answers of a
     read across shards come in shard order. Pinned by `registry::tests` (MEXICO added first,
     GLOBAL listed first).
   - **Reading a payload is stricter than Jackson**: `{"note":5}` into a `String` field, a
     duplicate `note` key and a missing `note` key are each refused, where Java reads the text
     "5", keeps the last key and leaves null (ekbatan-py's behaviour-parity G rows 80, 83, 84).
     Shown by `java_shapes::a_payload_jackson_would_bend_is_refused`. Kept: each is a mistake on
     the writing side (Java never writes two keys; a number in a text field means the two sides
     declared different types), and a handler whose event can't be read fails that call, with
     the field named, instead of running on a guess. A key the struct doesn't declare is passed
     over, as Java's (row 79).
   - **`find_by_id` takes the model's own id type** (`&IdOf<Self>`), where Java's `findById`
     takes the plain database id. Kept: the compiler refuses a wallet's id given to the order
     repository; the id still turns into the same UUID column value.
   - **`validate()` stays optional in Rust**: ekbatan-py makes every model and entity define
     `validate()` (the user's call for Python, EKB-0497, 2026-10-23), while Java, the reference,
     has no such method, and Rust has `#[model(..., validate = path)]`, run by `build()`. Kept
     optional: mandatory, it would put `validate = ...` on every model of every example and
     app, for a check most models don't need. Settled here on the user's word of 2027-01-01
     (decide the differences, report only what is really critical).
7. **Found on the way (item 12's page): `Id` and `ShardedId` sort as Java's do** (`EKB-0307`).
   Java's `Id` and `ShardedId` are `Comparable` (`UUID.compareTo`: each 64-bit half a signed
   number), and ekbatan-py matched that (its `EKB-0293`); Rust's had no order at all, so a user
   sorting by `.value()` got the uuid crate's byte order, which differs for a first digit of `8`
   to `f`. Checked against 400 UUIDs Java 25 sorted (`ekbatan/tests/java_ids.rs`, the fixture's
   README holds the Java program). Not taken: the byte order, which is what the databases use
   (`ORDER BY id`): it would sort Rust apart from Java and Python, and no framework code sorts
   ids.
8. **Item 13, the setup guide is a page of its own, taken from git** (`EKB-0309`). No page gave
   a new project's `Cargo.toml`, and `your-first-action` said to copy the events table "from an
   example". `learn/complete-project-setup` (Python's name for its page) now gives every file,
   PostgreSQL only, with what changes on MySQL, MariaDB and SQLite listed after it, as the docs'
   one-database rule asks; Python's page has a picker over the four instead. The crates come from
   the public repository (`git = "https://github.com/ekbatan-io/ekbatan-rs"`), as they are not
   on crates.io; `scripts/check-setup-guide.py` swaps that for the checkout's path, its one
   change, and follows the page on each database with each API (8 runs), in CI when the page,
   the framework or the migrations it reads change, and weekly, because a fresh project resolves
   the newest of every other crate. Not taken: the page's files in the repository as a crate of
   their own, which would check the code but not the page's words; a run against the pushed
   repository, which would check the last push, not the commit.
9. **Found on the way (item 13): rustls 0.23.48 marks its *ring* provider deprecated**, for
   having no post-quantum key exchange, so a new project (which resolves 0.23.49, where the
   workspace's lock has 0.23.46) saw a deprecation warning from `ekbatan`, and the workspace's
   own clippy `-D warnings` would fail on the next `cargo update`. `connect.rs` allows it on
   the one function that names the provider (`EKB-0309`), and everything else stays as it was:
   *ring* for every TLS connection. Not taken: aws-lc-rs, the provider with post-quantum key
   exchange (X25519MLKEM768), which builds a C library (cmake or a C compiler on every machine
   that builds an app), and on which `mysql_async` would have to follow (its
   `default-rustls-ring` feature). Revisit when rustls drops *ring* or a driver needs
   aws-lc-rs.

## Java's tests: the differences, settled (2027-01-01, EKB-0354-)

Item 3 of the audit ported Java's test classes case for case
([JAVA-TESTS-LEDGER.md](JAVA-TESTS-LEDGER.md)): 1,469 cases, 184 of them behaving differently in
Rust, and 11 things found on the way. The user's word on 2027-01-01: decide them, and report
only what is really critical. None was: no difference loses or leaks data, and none breaks
what worked. What changed:

1. **A config file without a namespace gets `"default"`** (`EKB-0354`), as Java's DI modules and
   ekbatan-py's config files give it; `EkbatanConfig::namespace` is a `String` now, not an
   `Option`, so the examples hand it over without `unwrap_or_default()`. The executor still
   refuses an empty or malformed namespace given in code, as Java's and Python's builders do
   (`namespaceDefaultsToDefault`, three DI modules).
2. **Spans end with status ERROR when a panic unwinds through them** (`EKB-0354`), as a Java
   exception thrown through a span marks it: a `perform` that panics marks the perform and
   execute spans, a shard that panics mid-commit the persist and execute spans. The status text
   is "panicked"; the outcome attribute stays unset, as the panic ends `execute` before it sets
   one (found on the way 7, ActionExecutorTracingTest 11 and 12).
3. **An encrypted client key is named as such** (`EKB-0354`): "data_source_properties 'sslkey'
   is an encrypted key, which Ekbatan can't read: decrypt it into a file of its own (openssl
   pkey ...) and name that one", where it said "can't be read as PEM", which it can (found on
   the way 11). Reading encrypted keys stays out (DB-CONFIG-LEDGER C29).
4. **`idle_timeout` PT0S stays refused; the message now says what to write instead**
   (`EKB-0354`): "...; to keep idle connections open, write a long one, such as P30D", as
   `max_lifetime`'s does. Java's HikariCP reads 0 as "never close an idle connection". Not
   taken: PT0S as "never", a second way to say what a long value says, which `max_lifetime`
   (settled for the three ports on 2026-12-18) refuses the same way; bb8 panics on zero.
5. **`#[model]` and `#[entity]` allow clippy's `needless_update` on their `next_version`**
   (`EKB-0354`), which a model with no fields of its own tripped in the app's code (found on the
   way 4).
6. **The SQLite settings' order is described as it is** (`EKB-0354`): in code, the order added;
   from a config file, the names' sorted order, since serde_json keeps an object's keys sorted
   (found on the way 1). Not taken: serde_json's `preserve_order`, which would change the key
   order of every JSON value the crate writes.
7. **The streaming twins are recorded against Java's current transforms** (`EKB-0354`), where
   they were Java 1.3.2's: Java's Avro transform now puts NaN and the infinities in a double, and
   Rust reads all ten messages (five events, two formats) on PostgreSQL, MySQL and MariaDB
   (found on the way 10).
8. **The bulk-update gaps are filled** (`EKB-0354`): `schemagen-roundtrip`'s round trip updates
   three rows with NULL in every nullable column, then with the NULL row first and in the
   middle, the others keeping their microseconds, on all four databases (found on the way 6).

Kept as they are, with why:

9. **Found on the way 2, 3, 5, 8, 9.** A JSON column read into a `Value` and written back keeps
   its values, not its key order or an exponent's capital `E` (JSON objects have no order;
   PostgreSQL's `jsonb` and MySQL's `JSON` reorder keys themselves). `?password=` with no
   value: taken in a URL kept whole, refused through `from_url`, where every `password` setting
   is refused whatever its value, as Java refuses one in data-source-properties; nothing leaks
   either way. Model equality compares every field (Rust's derived `PartialEq`), where Java's
   compares the base fields; no framework code compares models. A panic inside a transaction
   sends no ROLLBACK: the pool closes the connection and the database discards the transaction,
   so nothing is committed either way; a ROLLBACK from `Drop` would need blocking I/O inside
   async code. Debezium's `connect` time mode (milliseconds) is not read: the docs say to keep
   the default mode, and a number alone can't say its unit.
10. **Messages are Rust's own words** (the largest group: the repository's stale and not-found
    errors, URL and driver-setting refusals, the config paths in snake_case, serde_json's parse
    errors, the test-support assertions). Each names the setting or the row and never repeats a
    value (never print secrets); wording was never a parity goal (Flyway's messages in Rust's
    words, EKB-0144..0147).
11. **Durations are ISO-8601 only** (the user's rule of 2026-12-15): a bare number is
    refused with one example, not Java's "it used to mean..." per setting. A blank value is
    refused, where Java's Spring binder reads it as left out; ekbatan-py refuses it too, and
    leaving the key out is the one way to say "the default".
12. **No HikariCP floors** (250 ms pool wait, 30 s max lifetime, 2 s leak detection): bb8 has
    none to guard, and a left-out setting is kept as `None`, the pool applying the default.
13. **Keyed locks** (37 cases): not re-entrant (LK4, settled by a run: futures joined in one task
    share its id, so "same task" can't mean "same holder"); a connection whose lock statement
    failed or answered 0 or NULL is closed, not returned to the pool (LK8, stricter); `Error::Lock`
    and `Error::Invalid` are Java's two exceptions.
14. **The DI modules' cases** run against the config reader, as Rust has no DI (the
    user's call, 2026-12-25): two spellings of one key in one section are refused, where Quarkus
    reads each; driver settings Java's drivers read and Rust's don't (`sessionVariables`,
    `serverTimezone`, `service`, `sslpassword`) are refused by name; Ekbatan's sessions run in
    UTC (the UTC-everywhere rule); a time with an offset keeps it in the payload, which is the
    cross-port types question already with the user.
15. **`stop()` leaves a cut-short job's row claimed** until another instance revives it after the
    dead-run window, as distributed-jobs.md says, where Java's interrupt releases it; nothing is
    lost, as the round's events are delivered by the next one. On SQLite a round held open
    keeps the write lock, so a job registry starting meanwhile can't register its job: SQLite's
    one writer.
16. **Smaller ones**: `ActionEvent` is read-only in Rust (no camelCase writer; Java's JSON is
    read from the outbox row's columns); a null or missing `delivered` reads as false (the
    column is `NOT NULL`); `#[model]` refuses a generic struct; `retry.exception` is the Rust
    name `StaleRecord`, as ekbatan-py's is its `StaleRecordError`: each port names its own error
    type; a uuid can't be written into a `BINARY(16)` column, where Java's converter writes 16
    bytes: the framework writes the text, which the column refuses loudly ("Data too long"), as
    multi-database.md says; `CHAR(36)` and MariaDB's `UUID` are the forms it writes.

## The docs claims pass (2027-01-01, EKB-0355-)

Item 2 of the audit, row D3: every checkable claim in docs/learn and docs/reference settled by a
run, 2196 of them in three ledgers ([DOCS-CLAIMS-LEDGER.md](DOCS-CLAIMS-LEDGER.md)): 103 were wrong
on the page and are fixed there and in the website twin, and one was wrong in the code
(`.pgpass`, `EKB-0363`: with `PGPASSFILE` set, `~/.pgpass` was read as well, where libpq reads one
file). Judgement calls, on the user's word of 2027-01-01 (decide, report only what is critical):

1. **The Redis lock keeps 3 reconnection attempts; its comments are corrected** (`EKB-0382`). The
   constant's comment called 3 "Redisson's", but Redisson 4.8.0, Java's client, sends a command up
   to 4 times: resending a command, not reconnecting, so the numbers were never the same thing.
   3 makes a lock call fail in about a second while Redis is down (1.16 s measured), the
   constant's purpose, where redis's own 6 took about 10 s. Not taken: 4, which would copy the
   number without the behaviour. ekbatan-py's latch comment said Redisson's defaults were
   `(3000 + 1500) * 3` ms; it now says before 4.x (its `EKB-0663`); the latch itself is unchanged
   in both ports.
2. **Where the code and a page disagreed and both were defensible, the page changed**: a failed
   `BEGIN` keeps its connection unless it broke; `Error::Pool` doesn't name the target (Java's
   doesn't either); "no error shows a value" is narrowed to data-source values and variables, as
   the size limits do show theirs; `picked_by` is the host name, as db-scheduler writes it in
   Java; `DatabaseRegistryBuilder` is named at `ekbatan::persistence`, not re-exported at the
   crate root; the namespace rule is a package name's, as the namespace becomes an Avro or
   Protobuf package.
3. **A comment a run contradicted is corrected** (`EKB-0382`): `connect.rs`'s walk over
   PostgreSQL's hosts listed "an answer that is no PostgreSQL's" as ending the walk; an HTTP
   server, a MySQL greeting and an SSH banner each led to the next host.
4. **Left as they are**: the migration files' index order on MySQL and MariaDB, which differs
   from db-scheduler's file and works either way (changing a file changes its checksum on every
   existing database); a pool whose tokio runtime was dropped loses its housekeeping (putting
   every pool on Ekbatan's own runtime would start that runtime in every async app); one
   instance can run a job twice once its heartbeat goes stale, db-scheduler's own behaviour in
   Java too, now on the page; the dialect pages' advice to run the server in UTC (the UTC rule).
5. **Not run, said so in the ledgers**: other software's own behaviour (PgBouncer, Kubernetes,
   Debezium's MariaDB connector, Redis ACLs), the hand-run streaming end-to-end test, and a
   packet capture of MySQL's key exchange with TLS off.

## Queries take lent values (2027-01-01, EKB-0384-)

The user asked for this after a review of the API's lifetimes found one avoidable limit: every
value in a query had to be owned (`currency.to_owned()`), in a custom query (`load`,
`get_result`, `get_optional`, `execute`, and the every-shard `load` and `get_results`, blocking
and async) and in the conditions of the `*_where` methods.

1. **The query methods return a boxed future**, and the query only has to outlive it. With the
   `'static` bound dropped from an `async fn`, a query that borrows compiled in a plain function
   but not in `tokio::spawn` or an axum handler ("implementation of `LoadQuery` is not general
   enough"): Rust can't yet prove such a future `Send`. A boxed future is `Send` by its type.
   Not taken: keeping `'static` (the copies stay in every app), or an unboxed `impl Future`,
   which meets the same error.
2. **It costs nothing measurable.** Medians per query in a release build, the old and the new
   code run in turn: SQLite, a custom query 14.72 and 14.68 µs against 14.71 and 14.73,
   `find_by_id` 14.90 to 15.46 against 14.93 to 15.00; PostgreSQL, a custom query 331.5 and 331.8
   against 326.1 and 334.2, `find_by_id` 339.5 to 345.2 against 341.0 to 347.7. Diesel's
   multi-database connection already boxes each query's future.
3. **Calls read as before**: `.await`, and the docs' `db.load::<Record, _>(query)` (the test
   uses that form). Only the signature in the API docs changes, from an `async fn` to one that
   returns `BoxFuture<'f, ...>`.
4. **The docs and the examples drop their copies**: `recipient.to_owned()`,
   `currency.to_owned()`, and `.as_str().to_owned()` on a state's name, a `&'static str` that
   never needed one.
5. **Left as it is**: the code schemagen generates still binds `String::from("DELETED")`. It is
   not code anyone writes, and changing it would change every generated schema for nothing an
   app sees.
