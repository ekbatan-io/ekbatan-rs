# Moving the database layer onto Diesel (ledger)

Started 2026-12-05, the user's decision: replace sqlx + sea-query under ekbatan-rs' queries with Diesel 2.4 +
diesel-async 0.10, for jOOQ-style typed queries with no ORM behaviour. Why Diesel over SeaORM, and the spike
that proved the two open risks (one async connection over the three databases; per-table ready-made methods),
are in DECISIONS-TO-REVIEW ("Diesel"). This file is the plan and the progress; each step is committed on main
and tested on PostgreSQL 17, MySQL 8.4 and MariaDB 11.8.

## What stays the same for users

- Models, entities, actions, `#[model]` / `#[entity]` / `#[model_event]`, sharding, keyed locks, jobs, the local
  event handler, config keys, telemetry names, the blocking / async split.
- A repository: `#[repository(...)] pub struct WalletRepository;` plus `impl AbstractRepository` with
  `type Persistable`, `type Record`, `from_record`, `to_record` (records keep `DbUuid` and `Decimal`).
- The ready-made methods (`add`, `update`, `find_by_id`, `find_all_where`, ...) and their behaviour.

## What changes for users

- Schema: schemagen writes Diesel's `table!` modules (`wallets::table`, `wallets::balance`) instead of the
  `Wallets` enum; `WalletsRecord` keeps its name and gains Diesel's derives.
- Custom queries: Diesel's typed DSL instead of sea-query, run through the same selectors
  (`readonly_dbs()`, `tx_db_else_db(...)`).
- `*_where(condition)`: a Diesel expression typed against the table instead of a sea-query `Condition`.
- `Error::Database` wraps Diesel's error.

## Design

- **Connection:** `AnyConnection`, `#[derive(diesel::MultiConnection)] #[diesel_async]` over `AsyncPgConnection`,
  `AsyncMysqlConnection` and `AsyncMariadbConnection`, picked from `DataSourceConfig::dialect`.
- **Pools:** bb8 through diesel-async's `AsyncDieselConnectionManager<AnyConnection>`; `maximumPoolSize`,
  `minimumIdle`, `idleTimeout`, `connectionTimeout` map as today. Connections are made in the manager's
  `custom_setup`, which is where TLS goes (tokio-postgres + rustls; mysql_async + rustls), from the same
  `dataSourceProperties` (`sslmode`, `sslrootcert`, ...) as today.
- **Column types:** `DbUuid` (PostgreSQL `uuid`, MySQL `CHAR(36)`, MariaDB `UUID`) gets its own Diesel SQL type;
  `Decimal` gets the multi-connection impls through a transparent wrapper (rust_decimal has none for MariaDB);
  JSON and BOOLEAN checked, own types if needed.
- **Executor:** `AsyncDb` / `blocking::Db` keep their roles (a pool, or one held connection) and run Diesel
  queries; `AsyncDbs` runs one query on every shard at once.
- **Transactions:** `AsyncTransaction` / `Transaction` hold one pooled connection with a transaction open;
  dropping one unended discards the connection (diesel-async's manager drops a connection left in a
  transaction).
- **Ready-made methods:** schemagen generates, per table, the Diesel code for each operation (an impl of the
  record's trait); the library's `AsyncRepository` / `Repository` methods stay generic and call it. Database-
  specific parts (`RETURNING` on PostgreSQL / MariaDB, `ANY(array)`, `INSERT IGNORE`, the bulk `UPDATE ... FROM
  (VALUES ...)` / `JOIN (SELECT ... UNION ALL ...)`) branch on the connection's variant, as today they branch on
  the dialect.
- **The framework's own tables** (`eventlog.events`, `eventlog.event_notifications`, `scheduled_tasks`): its
  own `table!`s and Diesel queries; lock SQL (`pg_advisory_lock`, `GET_LOCK`) as `sql_query` per database.
- **Migrations:** stay on sqlx's migration engine (a vetted subsystem; see DECISIONS-TO-REVIEW), so sqlx stays a
  dependency for migrations and for schemagen's build-time schema reading only. (Since A2, 2026-12-13, the
  migrator and schemagen run on the app's own drivers and sqlx is gone: `docs/FLYWAY-LEDGER.md`.)

## Steps

Each step leaves the build green and its tests passing on all three databases.

1. [x] Ledger and decisions (this file). EKB-0039.
2. [x] Foundation, alongside sqlx: dependencies; `AnyConnection`; `DbUuid` / `Decimal` / JSON / BOOLEAN on
   Diesel; a Diesel pool in `ConnectionProvider` (bb8, TLS in `custom_setup`). Tests: round trips of every
   column type and a TLS login on each database.
3. [x] Diesel executor and transactions, alongside: statements on a pool and on a held connection; begin /
   commit / rollback / drop. Tests on each database.
4. [x] schemagen writes the Diesel schema too (`table!` modules, records with Diesel's derives, the per-table
   operations), next to today's output.
5. [x] The ready-made methods on Diesel (generic methods + generated per-table operations), tested against
   today's behaviour on each database. (Done before step 4, on a hand-written `DieselTable` impl.)
6. [x] The framework's own tables on Diesel: their column types done (JSON, instants, binary, BOOLEAN; MySQL
   sessions set as sqlx set them). The stores (event persister, notification store, jobs store) move at the
   switch, since they share the actions' transactions.
7. [x] The switch (one commit; steps 7 and 8 together, since `ConnectionProvider` loses its sqlx pool):
   - [x] persistence: `DieselDb`/`DieselDbs`/`DieselTransaction` become `AsyncDb`/`AsyncDbs`/`AsyncTransaction`
     (`begin_diesel`/`in_diesel_transaction` -> `begin`/`in_transaction`); the sqlx ones go; blocking `Db`/`Dbs`/
     `Transaction` wrap the new ones; registry selectors `primary`/`secondary`/`primaries`/`secondaries` are the
     Diesel ones; `ConnectionProvider` keeps only the bb8 pool (`db`, `acquire`, `size`, `idle`, `close`);
     `Record`/`Scalar` go; `Error::Database` wraps Diesel's error (`Query` folds into it).
   - [x] repository: `AsyncDieselRepository` becomes `AsyncRepository` (`diesel_db`... -> `db`...); blocking
     `Repository` wraps it; `DieselTable` becomes `TableRecord` (the sea-query `Table`/`TableRecord` and `sql.rs`
     go); `AbstractRepository::Record: TableRecord`; `RepositoryRegistry` on the new transaction.
   - [x] the framework's stores on Diesel: event persister (`eventlog.events`), notification store
     (`eventlog.event_notifications`), jobs store (`scheduled_tasks`), with their own `table!`s.
   - [x] keyed locks: `pg_advisory_lock` / `GET_LOCK` as `sql_query` on a held Diesel connection.
   - [x] schemagen: only the Diesel output (no sea-query enum, no `sqlx::FromRow`).
   - [x] wallet-example: custom queries and tests on Diesel; the transitional `diesel_*` tests renamed.
   - [x] examples: repositories' custom queries on Diesel (pg sources, then `sync-examples.py`); sea-query deps go.
   - [x] dependencies: sea-query, sea-query-sqlx go; sqlx stays for the migrator and schemagen only.
8. [x] (folded into 7) Keyed locks on Diesel.
9. [x] Examples (all seven, `sync-examples.py`), docs and website (twins), AGENTS.md.
10. [x] Full verification: the framework suite and every example on the three databases, clippy, fmt, site
    build and checks; then report. Done 2026-12-09: CI run 48205928384 on EKB-0079, all 16 jobs green (the
    suite on the three databases, fmt, clippy, the 14 examples), the Website run green; locally the whole suite,
    837 tests, passed; reported to the user.

## Log
- 2026-12-05, step 1: plan and decisions committed (EKB-0039).
- 2026-12-05, step 2 (foundation, alongside sqlx):
  - `AnyConnection` (async multi-connection), `DbUuid` + `DbUuidSql`, `Decimal` on `MultiBackend` and a public
    `DbDecimal`; a bb8 pool of `AnyConnection` in `ConnectionProvider` (`diesel_connection()`, transitional),
    TLS in the manager's setup with sqlx's `sslmode` meanings and the other `dataSourceProperties`.
  - Found: inserting a plain `Decimal` fails on the multi-connection (inserts use each database's impl;
    rust_decimal has none for MariaDB), so generated inserts / updates bind `DbDecimal` (DECISIONS item 6).
  - Found: bb8 never returns a connect error from `get()` (it connects in the background and only hands
    errors to its error sink), so a refused certificate showed as a 30s timeout. Fixed with our own error
    sink that keeps the latest error and wakes the waiter: the database's reason now comes at once.
  - Found: mysql_async logs in to MySQL 8.4 without TLS even before the server has cached the password (it
    does the RSA exchange sqlx lacks).
  - Tests: `diesel_foundation.rs` (round trip of UUID, DECIMAL(19,4), timestamp, text, bigint, BOOLEAN on
    each database) and `diesel_tls.rs` (the servers of tls.rs: TLS by default and with `required` /
    `require`, plain with `disable`, `verify-full` / `VERIFY_IDENTITY` refuse a self-signed certificate,
    a wrong password is refused without showing it).
- 2026-12-05, step 3 (executor and transactions, alongside): `DieselDb` / `DieselDbs` (`load`, `get_result`,
  `get_optional`, `execute`; every shard at once) and `DieselTransaction` (`begin_diesel`,
  `in_diesel_transaction`, commit / rollback through Diesel's transaction manager); `ConnectionProvider::diesel_db`
  and the registry's `diesel_primary` / `diesel_secondary` / `diesel_primaries` / `diesel_secondaries`. All
  carry transitional names and take over the sqlx ones' names at the switch. Test `diesel_executor.rs` on each
  database: pool statements, commit, rollback with the block's error, isolation, a dropped transaction leaves
  nothing and later ones start clean, one query on both shards. Steps 2 and 3: EKB-0040.
- 2026-12-05, step 5 (before step 4, so the generated code's shape is settled first): `DieselTable` (one table's
  operations: insert / insert_returning, update / update_returning, update_all / update_all_returning, find by
  id / ids, exists, all, counts, and the typed `*_where`), `Condition<T>`, `AsyncDieselRepository` (the ready-
  made methods, same behaviour as `AsyncRepository`), `DieselDb::with_connection`, `update_all_sql`.
  `AbstractRepository::Record` lost its sea-query bound for the transition (each kind of method asks for its
  own record trait). Test `diesel_repository.rs` drives every method on each database against a hand-written
  `DieselTable` for wallets, the shape schemagen will write. Found:
  - A multi-row INSERT can't go through the multi-connection (DEFAULT-keyword handling differs), so it runs on
    each database's own connection; the values are typed for all three.
  - A borrowed value in a query (`.ne("DELETED")` binds `&str`) trips the compiler's lifetime check for
    `Send` futures in trait methods, so generated code binds owned values (`String::from("DELETED")`), and
    `DieselDb`'s methods take owned (`'static`) queries. (2027-01-01, EKB-0384: the query methods return
    boxed futures, which Rust proves `Send` whatever the query borrows, so queries take lent values.)
  - A generic condition AND-ed with the soft-delete filter needs a plain `Bool` (nullable ones would need
    nullability bounds the compiler can't prove), and `EXISTS (subquery)` needs internal grouping bounds, so
    `exists_where` is `SELECT 1 ... LIMIT 1` (same answer, stops at the first row). EKB-0041.
- 2026-12-05, step 4: schemagen writes, next to today's output, each table's `table!` (Diesel SQL types from the
  Rust types; `Nullable<..>`; `#[sql_name]` where the field name differs), Diesel's derives on the record, the
  `DieselTable` impl (from a template of the hand-written one) for tables with `id` / `version` / `state`,
  and `allow_tables_to_appear_in_same_query!` for them all. `ForcedType::sql_type` names a forced type's
  Diesel SQL type (a table with a forced type without one gets no Diesel schema). The generated code compiled
  on the first build; `diesel_repository.rs` now runs on the generated schema and passes on each database.
  The examples depend on `diesel` / `diesel-async` (their schemas include the Diesel part). EKB-0042.
- 2026-12-05, step 6 (column types): `DbJson` / `DbJsonSql` (PostgreSQL `jsonb` binary with its version byte, or
  `json` text; text on MySQL / MariaDB) and `DbInstant` / `DbInstantSql` (`timestamptz` on PostgreSQL,
  `TIMESTAMP` on MySQL / MariaDB). Wrapper types, not plain `String` / `DateTime<Utc>`: Diesel's own conversion
  impls for those would need its internal `Bound` type. MySQL / MariaDB sessions now get what sqlx set on each:
  `sql_mode` + `PIPES_AS_CONCAT,NO_ENGINE_SUBSTITUTION`, `time_zone='+00:00'` (a `TIMESTAMP` converts through
  it), `NAMES utf8mb4` (or the `charset` / `collation` / `timezone` properties). Test
  `diesel_framework_types.rs`: an `eventlog.events` row (JSON, NULL JSON, BOOLEAN) and a `scheduled_tasks` row
  (instants, binary, NULLs) read back equal on each database; the MySQL / MariaDB session is UTC + utf8mb4.
  The stores themselves move in step 7. EKB-0043.
- 2026-12-05, step 7 (the switch): every statement at runtime now goes through Diesel; sea-query and
  sea-query-sqlx are gone from every crate and the lock file. `AsyncDb` / `AsyncDbs` / `AsyncTransaction` and
  `AsyncRepository` are the Diesel ones (the transitional `Diesel*` names are gone); blocking `Db` / `Dbs` /
  `Repository` wait on them; `ConnectionProvider` is the bb8 pool only; `TableRecord` is the generated per-table
  trait; the event persister, notification store, jobs store and keyed locks run on Diesel (their tables in
  `persistence/tables.rs`). The migrator opens its own sqlx connection per database (sqlx stays for the
  migrator and schemagen's schema reading). schemagen writes only the Diesel schema; a record's
  `insert_values()` is public, for an app's own INSERT (`add_if_absent` uses it). wallet-example and the seven
  examples have their queries in Diesel's DSL and no sea-query or sqlx dependency. Found:
  - diesel-async runs its own MySQL session setup (`time_zone='+00:00'` and the three `character_set_*` set to
    `utf8mb4`) after the driver's init statements, so a configured `timezone` / `charset` / `collation` was
    lost (`config_file.rs` caught it on MySQL and MariaDB). Our session statement now runs after diesel-async's.
  - mysql_async logs in without TLS with MySQL's RSA exchange, always (no setting turns it off), where Java's
    drivers need `allowPublicKeyRetrieval=true`: DECISIONS, Diesel item 9, for review. `tls.rs` tests it.
  - A held keyed lock keeps a pooled Diesel connection, which is large: boxed.
  - The pool lent a connection the server had closed (diesel-async's `Fast` recycling checks nothing), so the
    caller's statement failed with "connection closed"; sqlx pinged first, and the docs promise a check. Now
    `Verified` (`SELECT 1` before lending), and a failed check no longer reaches our connect-error sink, so
    bb8 replaces the connection quietly. Test: `connection_provider.rs` step 5 kills the pooled connections
    from the server side; the next statement runs on a new one.
  - An unset `idle_timeout` was passed to bb8 as "never close idle connections"; now it keeps bb8's 10
    minutes, the documented default (sqlx's too).
  - Blocking `Db` gained `with_connection` (waits on the async one), so blocking code can run a statement
    that differs by database; `blocking.rs` re-adds a wallet through it on each database.
- 2026-12-05, step 9 (docs), found while rewriting the schemagen page:
  - A column named `table`, `star`, `columns`, `dsl` or `all_columns` broke the generated schema (Diesel's
    `table!` defines those names in each table's module); it now gets `_column` added, with its real SQL name
    kept. (A Rust keyword was already fine: `r#type`, and Diesel drops the `r#` for SQL.)
  - Diesel's all-database connection carries only shared SQL types, so `timestamptz` now maps to `DbInstant`,
    and MySQL's `TINYINT` / unsigned integers stop the build asking for a ForcedType (DECISIONS, Diesel item
    10). The generated code named `::diesel::sql_types::DbInstantSql`: fixed to `::ekbatan::DbInstantSql`.
  - Tests: `generate.rs` checks the names, the instant column and the stop on MySQL. The generated module for
    the awkward table was also compiled against ekbatan in a scratch crate (that caught the path); a
    permanent compile test of generated code would need a crate whose build generates from a fixture: not
    built yet.
- 2026-12-05, step 9: every docs/ page and its website twin that showed sea-query or described sqlx's pools,
  drivers, errors or sessions now describes Diesel, bb8, tokio-postgres and mysql_async (the repository,
  schemagen, first-action, sharding, transaction, connecting, multi-database, dialect, production, config,
  executor, observability and scheduled-tasks pages; the home page, footer and page description); MySQL's
  login without TLS is described as it is now (DECISIONS, Diesel item 9). AGENTS.md and docs/LEDGER.md
  updated. Site: `npm run build` (50 pages) and `npm run check` pass; `check-twins.py`: 39 pairs.
- 2026-12-06, the pool's connection check (the user's decision: Java's half-second rule, built safely):
  - Found (measured on the three databases): Diesel derives `AnyConnection`'s pool check as an empty impl, so
    bb8's "is this connection broken?" saw only the transaction state, never the drivers' own checks
    (PostgreSQL's client closed; MySQL's / MariaDB's connection left mid-command). A connection the server had
    closed, after a query failed on it, and a MySQL / MariaDB connection whose query a timeout cut off halfway,
    were given back as healthy. Until now the `SELECT 1` before every lend hid it; a plain half-second rule
    would have lent such a connection again at once, over and over on a busy pool.
  - Now our own bb8 manager wraps diesel-async's: on return and before lending it asks each driver's own check
    (no round trip) and throws a broken connection away; one given back within half a second is lent as it is;
    one unused for longer is asked `SELECT 1`. `PooledAnyConnection` is crate-private now (nothing used it).
  - Tests: `pool_health.rs` on each database: a connection closed while unused is replaced; one that failed a
    query is never lent again, even at once; after a query cut off halfway the next one gets its own answer
    (MySQL / MariaDB replace the connection, PostgreSQL keeps it); 20 calls in a row send no `SELECT 1`, one
    after 0.7 s unused sends one (counted in MySQL's / MariaDB's general log; PostgreSQL counted once from its
    statement log: 0 and 1). Breaking each part on purpose made the tests fail: without the drivers' check,
    step 2 fails on all three; without the half-second skip, step 4 counts 20 checks.
- 2026-12-09, a connection whose query lost it (from CI's failure after EKB-0077): step 2 failed on PostgreSQL
  about one run in six here, and once on CI. PostgreSQL's driver hears of a close on its own task, so a query
  answered with 57P01 ("terminating connection") could come back before the driver knew; the connection went
  back to the pool as healthy and was lent again within the half second. Now a query that fails because its
  connection is gone marks it broken first, by HikariCP's rule: the driver lost it, or the SQLSTATE is class 08,
  0A000, 01002 or 57P01-57P03 (HikariCP 7.1.0's list, read from its class file; its two Sybase codes and its
  vendor error numbers left out). 300 kills on PostgreSQL: 31 lent the dead connection again without the rule,
  0 with it. New step 2b raises "connection gone" on a healthy connection (57P01; 08S01 on MySQL and MariaDB,
  from a procedure, as MySQL won't prepare SIGNAL): without the rule it fails on all three every time (EKB-0078).
