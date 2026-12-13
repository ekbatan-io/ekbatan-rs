# SQLite as the fourth database (ledger)

Asked by the user on 2026-12-13: "diesel is the baseline, then let's ignore other dbs, just the dbs
that diesel support are important". Diesel 2.4.1 speaks PostgreSQL, MySQL, MariaDB and SQLite, so
SQLite becomes a fully supported database in every part of the framework, not a test-only one.

One row per framework feature or behaviour that touches the database. Status:

- **done**: built, and a test that ran proves it (the Tests column names it). Where the claim is
  "as Flyway does", the twin runs prove it too: real Flyway 13.10.3 on the SQLite JDBC driver
  (`org.xerial:sqlite-jdbc` 3.55.0.0, pinned in `scripts/flyway-twins/classpath.sh`) beside the
  migrator, every scenario that applies to SQLite (26) the same, each tool alone and each
  carrying on the other's file (`flyway_twins.rs`, the scenario named).
- **left out**: not built; the row says why.

Judgement calls are in `DECISIONS-TO-REVIEW.md`, "SQLite as the fourth database". Count the rows by
status:

```sh
awk -F'|' '/^\| [A-Z]+[0-9]+ \|/ {gsub(/^ +| +$/, "", $8); print $8}' docs/SQLITE-LEDGER.md | sort | uniq -c
```

A test named by its file alone is that file's SQLite run (`on_sqlite`, or the SQLite branch of a
test that runs on all four), in `wallet-example/tests/` unless another place is named.

## Config

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| C1 | the URL | `postgres://host/db`, `mysql://...`, `mariadb://...` (Java's `jdbc:` forms too, until 2026-12-13) | a file, no server | `jdbc:sqlite:<path>` at first, the SQLite JDBC driver's and Flyway's form. Since the user's decision of 2026-12-13, `sqlite://<path>`, sqlx's and Diesel's form: `sqlite://wallet.db` is relative to the working directory, as SQLite reads it, `sqlite:///var/data/wallet.db` the full path; `jdbc:sqlite:` is refused as the Java port's form (DB-CONFIG-LEDGER.md C86). The file is made when missing, as SQLite does | `config::data_source::tests::a_sqlite_url_names_a_file_and_may_carry_its_settings`, `each_form_read_loads_in_code`; `ekbatan/tests/sqlite.rs` `sqlite_relative_is_the_working_directory_s_file_and_three_slashes_a_full_path`; every SQLite suite connects this way | done |
| C2 | `:memory:`, an empty path, `file:` URIs, `sqlite:` | n/a | an in-memory database lives in one connection | refused, each with its reason: Ekbatan opens several connections to one database (its pools, the migrator), each would get an empty database of its own; a `file:` URI is refused too (its settings go in `dataSourceProperties`); tests use a file in a temporary folder. Since 2026-12-13 (C1) `sqlite://` is the form read; `sqlite:` without `//` is refused, saying the form | `config::data_source::tests::sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login` | done |
| C3 | username and password | the login | SQLite has no login | refused when given ("SQLite has no login"), as ekbatan-py refuses them; the "No username is configured" WARN is not logged | `sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login`; `config_file.rs` (a config file with a login is refused, its password never shown); `warnings.rs` | done |
| C4 | `dataSourceProperties` | Ekbatan's own names, each value checked; since 2026-12-13 every other name goes to the driver | the PRAGMAs a connection is opened with | `busy_timeout`, `journal_mode`, `synchronous`, `foreign_keys`, `cache_size` (the SQLite JDBC driver's names) and Ekbatan's `statement-cache-capacity`, read by Ekbatan, each value checked before connecting; since 2026-12-13 any other PRAGMA of `PRAGMA pragma_list` too, run as given, its name in any letter case as SQLite reads it, one SQLite doesn't know refused; since the user's decision later that day no PRAGMA SQLite knows is refused, the docs warning where one can hurt (DB-CONFIG-LEDGER.md C68, C72) | `config::data_source::tests::sqlite_settings_are_checked_by_name_and_read_with_defaults`, `the_names_refused_before_go_to_the_driver`; `ekbatan/tests/sqlite.rs` `data_source_properties_set_the_connection_up`; `driver_settings.rs`; `driver_properties.rs`; `config_file.rs` | done |
| C5 | settings in the URL's query | become `dataSourceProperties` | same | same: `sqlite://app.db?busy_timeout=10000` reads as the property (`from_url`, `from_jdbc_url` before 2026-12-13); a URL given straight to the config must name the file only | `a_sqlite_url_names_a_file_and_may_carry_its_settings`, `sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login` | done |
| C6 | `Debug` and errors never show a secret | password and property values hidden | no password; values hidden as on the others | same redaction; the path is shown (it is not a secret) | `sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login` (a password given is in no refusal and no `Debug`); `config_file.rs`; `migration_rules.rs` `password_never_shown` | done |
| C7 | config files (YAML, TOML, JSON) | read | same | a SQLite data source reads from each | `config_file.rs` | done |
| C8 | an unsupported URL's refusal | lists the databases | | lists all four; since 2026-12-13, the four's forms (DB-CONFIG-LEDGER.md C86) | `config::data_source::tests::any_other_url_is_refused_listing_the_forms_read` | done |

## Connections

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| N1 | the driver | tokio-postgres, mysql_async under diesel-async | Diesel's `SqliteConnection` | SQLite 3.54.1 compiled in (`libsqlite3-sys` 0.40 through Diesel's `sqlite` feature, `bundled`): one known version on every machine, nothing to install; no other SQLite crate | `ekbatan/tests/sqlite.rs` `sqlite_s_bundled_version_is_the_one_the_docs_name`; `ekbatan/tests/one_driver.rs` `sqlite_is_diesel_s_libsqlite3_sys_alone` | done |
| N2 | async calls | the drivers are async | SQLite calls block | each call runs on tokio's blocking threads (diesel-async's `SyncConnectionWrapper`); a call dropped half way waits for its statement before the connection is used again, on any runtime | `ekbatan/tests/sqlite.rs` `a_dropped_call_on_a_current_thread_runtime_waits_for_sqlite_and_does_not_panic`, `a_dropped_call_on_a_multi_thread_runtime_waits_for_sqlite_too` | done |
| N3 | session set-up | time zone UTC, UTF-8, the app's `sql_mode` | PRAGMAs | each new connection: `busy_timeout` first (5000 ms unless set), then any other PRAGMA given (`page_size`, `encoding`, `auto_vacuum` first), `journal_mode = WAL` (unless set), `foreign_keys = ON` (unless set), then `synchronous` and `cache_size` when set; the `decimal` collation is registered | `ekbatan/tests/sqlite.rs` `a_file_is_opened_in_wal_with_a_busy_timeout_and_foreign_keys`; `driver_settings.rs` (the migrator's session too); `driver_properties.rs` | done |
| N4 | the pool | bb8, Java's half-second check rule, leak detection | same | same pool and rules | `pool_health.rs`; every SQLite suite | done |
| N5 | an error on a connection | a closed socket breaks it | no socket | an error never evicts a SQLite connection (as HikariCP with xerial, whose errors carry no SQL state): after a failed query, and after a query cut off, the same connection answers | `pool_health.rs` | done |
| N6 | a file that can't be opened | connect error | missing folder, no permission | the error says why ("unable to open database file") | `ekbatan/tests/sqlite.rs` `a_folder_that_isn_t_there_fails_the_connection_with_sqlite_s_reason` | done |
| N7 | `statement-cache-capacity` | `0` turns the cache off | same | same | `ekbatan/tests/sqlite.rs` `statement_cache_capacity_0_turns_the_statement_cache_off` | done |
| N8 | TLS, `connect_timeout`, `socket`, `application_name` ... | read | no network | not PRAGMAs: refused as "not a setting read for SQLite" | `sqlite_settings_are_checked_by_name_and_read_with_defaults` | done |

## Transactions and writers

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| T1 | how a transaction starts | `BEGIN` | `BEGIN` is DEFERRED: a reader that later writes fails at once with "database is locked" when another writer got in first, whatever the busy timeout | every transaction on Ekbatan's SQLite connections (and db-scheduler's) starts `BEGIN IMMEDIATE`: it takes the write lock first, waiting up to `busy_timeout` | `ekbatan/tests/sqlite.rs` `a_transaction_takes_the_write_lock_first_so_readers_turned_writers_don_t_fail` | done |
| T2 | one writer at a time | many writers, row locks | one writer per file | writers wait in turn, up to `busy_timeout` each; readers read while one writes (WAL) | `ekbatan/tests/sqlite.rs` `many_writers_at_once_all_get_through`, `readers_read_while_a_writer_writes` | done |
| T3 | a writer that waited too long | lock wait timeout error | "database is locked" | an `Error::Database`; not retried on its own (no hidden retry); raise `busy_timeout` or retry with `RetryOn` | `ekbatan/tests/sqlite.rs` `a_writer_waits_busy_timeout_then_fails_with_database_is_locked`; `driver_settings.rs` (the app's write waits `busy_timeout`, then fails) | done |
| T4 | concurrent updates of one row | the second is stale | same | same | `repository.rs`, `actions.rs` | done |
| T5 | a process killed in the middle of a write | the server rolls back | the next connection rolls the file back | nothing half-written is seen | `ekbatan/tests/sqlite.rs` `a_process_killed_mid_write_leaves_only_what_it_committed` | done |
| T6 | no hidden transactions | Ekbatan opens transactions only where it does on every database | same | same places, no more; a batch too big for one statement goes piece by piece | `large_batches.rs` | done |
| T7 | a file another program is writing, not yet in WAL | n/a | SQLite can't switch a busy file to WAL: the switch fails at once ("database is locked"), without waiting `busy_timeout` | the connection tries the switch again until `busy_timeout` has passed, then fails with "database is locked" (changed 2026-12-13 from failing at once, as SQLite does: several connections opening a new file at the same moment met the same refusal, and 8 at once lost 39 of 1,600 connections, which failed CI's `migration_rules` `on_sqlite`); once the other writer is done the file opens in WAL, and stays in WAL. Files Ekbatan made are in WAL already | `ekbatan/tests/sqlite.rs` `a_file_another_program_is_writing_can_t_be_switched_to_wal_until_it_s_done`, `db-scheduler` `connections_opening_a_new_file_at_once_all_get_set_up` | done |

## Types

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| Y1 | an instant (`DbInstant`) | `timestamptz` / `DATETIME(6)` in UTC, microseconds | no date-time type | UTC text `YYYY-MM-DD HH:MM:SS` and the fraction Diesel writes for a time there (none, 3, 6 or 9 digits, left-aligned), as given, never shifted: sorts and compares as time | `ekbatan/tests/sqlite.rs` `times_sort_and_compare_as_times_whatever_their_fraction`, `every_column_type_comes_back_as_written` | done |
| Y2 | a `NaiveDateTime` (`Timestamp`) | `timestamp` / `DATETIME(6)` | | Diesel's own text, the same form as Y1 | `every_column_type_comes_back_as_written` | done |
| Y3 | money (`Decimal`) | `NUMERIC(19,4)` exact | a `DECIMAL` column turns the value into a float past 15 digits | exact digits as text in a column declared `DECIMAL_TEXT(19,4) COLLATE decimal` (SQLite keeps it as text; the collation compares by value: `'9.5' < '10'`); a float found there is refused, never rounded; `SUM` is done in Rust | `ekbatan/tests/sqlite.rs` `money_keeps_every_digit_and_compares_by_value`, `a_float_where_money_belongs_is_refused_not_rounded` | done |
| Y4 | UUID | `uuid` / `CHAR(36)` | no UUID type | 36-character text, as on MySQL | `every_column_type_comes_back_as_written` | done |
| Y5 | JSON | `jsonb` / `JSON` | text | text, the JSON as written | `every_column_type_comes_back_as_written`; `actions.rs` (event payloads) | done |
| Y6 | booleans | `boolean` / `TINYINT(1)` | integers | `0` / `1` | `every_column_type_comes_back_as_written` | done |
| Y7 | whole numbers | `smallint` / `int` / `bigint` | 64-bit integers | Diesel's | `every_column_type_comes_back_as_written` | done |
| Y8 | bytes | `bytea` / `BLOB` | `BLOB` | `BLOB` | `every_column_type_comes_back_as_written`; `db-scheduler` `data_of_odd_length_round_trips` | done |
| Y9 | far-future instants | year 1 to 9999 | text | same years, still sorted | `db-scheduler` `timestamps_in_the_far_future`; `distributed_jobs.rs` (the year 2500) | done |

## Repositories

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| R1 | `add` gives back the row | `RETURNING` (PostgreSQL, MariaDB); MySQL gives the model | `INSERT ... RETURNING` (3.35+) | not used: the model as given, as on MySQL. SQLite keeps every value as bound (a decimal's digits, a time's text), so the row written is the model | `repository.rs`, `diesel_repository.rs` | done |
| R2 | `update` gives back the row | `RETURNING` on PostgreSQL; the next version elsewhere | `UPDATE ... RETURNING` (3.35+) | not used: the model's next version, as on MySQL and MariaDB, for the same reason as R1 | `repository.rs`, `diesel_repository.rs` | done |
| R3 | `update_all` | `UPDATE ... FROM (VALUES ...)` / `JOIN (SELECT ... UNION ALL ...)` | `UPDATE ... FROM (VALUES ...)` | `UPDATE ... FROM (VALUES ...)` with `RETURNING` | `repository.rs`, `diesel_repository.rs` | done |
| R4 | a batch too big for one statement | split at 65535 values | at most 32766 values | split at 32766 on SQLite, piece by piece, never in a hidden transaction | `large_batches.rs` | done |
| R5 | reads, filters, order, limits, joins | Diesel | Diesel | same | `repository.rs`, `diesel_repository.rs`, `diesel_foundation.rs`, `diesel_executor.rs`, `diesel_framework_types.rs` | done |
| R6 | schemagen's per-table code | matches on the connections | | an arm for SQLite | `ekbatan-schemagen/tests/generate.rs` `the_four_databases_give_the_same_module`; the SQLite examples | done |

## Actions, event log, outbox, local event handler

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| E1 | where the event log lives | `eventlog` schema / database | an attached file would not commit with the app's rows | `events` and `event_notifications` in the app's own file, as ekbatan-py keeps them; Ekbatan's SQL names `eventlog.` and the SQLite connection drops the prefix | `ekbatan/tests/sqlite.rs` `the_event_log_s_tables_are_the_app_file_s_own` | done |
| E2 | an action's rows and events commit together | one transaction | same | same | `actions.rs` | done |
| E3 | the event's JSON | Java's bytes | stored as text | the same bytes | `actions.rs` | done |
| E4 | cross-shard actions, the partial-commit alarm | one transaction per shard | one file per shard | same | `partial_commit.rs`, `actions.rs` | done |
| E5 | retries (`RetryOn`) | stale records | same | same | `actions.rs` | done |
| E6 | outbox reads and marks delivered | yes | same | same | `local_event_handler.rs` | done |
| E7 | local event handler: notifications, claims, retries | yes | same | same | `local_event_handler.rs` | done |

## Distributed jobs (db-scheduler)

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| J1 | how due jobs are taken | PostgreSQL and MySQL 8: lock-and-fetch; MariaDB: fetch, then pick each by its version | no `SELECT ... FOR UPDATE` | Java's `SqliteJdbcCustomization`: fetch, then pick each by its version; lock-and-fetch refused with Java's message | `db-scheduler` `db_tests::on_sqlite` (267 cases, `verify_supports_lock_and_fetch_per_database` among them) | done |
| J2 | times in `scheduled_tasks` | UTC | text | Y1's text | `db-scheduler` `instants_keep_their_microseconds`, `timestamps_in_the_far_future` | done |
| J3 | the table | Java's `*_tables.sql` | Java's `sqlite_tables.sql` | Java's, as is (`TIMESTAMP` columns, kept as text) | `db-scheduler` `jdbc::schema::tests::each_database_has_its_table` | done |
| J4 | Java's `CompatibilityTest` | ported, on each database | `SqliteCompatibilityTest` runs it with no lock-and-fetch | every ported case runs on a SQLite file too | `db-scheduler` `db_tests::on_sqlite` | done |
| J5 | the customization is found | by asking the database | | `Sqlite`, logged as Java logs it ("Using SQLite jdbc-overrides.") | `db-scheduler` `autodetect_finds_the_database` | done |
| J6 | heartbeats, dead executions, failures, priorities, the job registry | yes | same | same | `db-scheduler` `db_tests::on_sqlite`; `distributed_jobs.rs` | done |
| J7 | a table in another schema | a schema / database | another schema is an attached file, one connection's own | not possible on SQLite (no pool's table can be in one); the case is skipped there | `db-scheduler` `a_table_in_another_schema` | left out |

## Keyed locks

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| L1 | the lock | advisory locks / `GET_LOCK` on a held connection | none | a row in `keyed_locks` (the key's hash, its owner, when it runs out): taken by one `INSERT ... ON CONFLICT DO UPDATE ... WHERE locked_until <= now`, freed by deleting the owner's row; a held lock keeps one connection, as on the others | `keyed_locks.rs` | done |
| L2 | a holder that never releases (or died) | the server frees the lock with the session | no session | the row runs out after `max_hold` (as Redis's key), and the next one takes it | `keyed_locks.rs` (never released: freed by `max_hold`, the waiter gets it) | done |
| L3 | waiting | the database waits | | asks again after a short pause, 5 ms doubling to 50 ms | `keyed_locks.rs` | done |
| L4 | the table | n/a | the app's | the app adds `keyed_lock::SQLITE_KEYED_LOCKS_TABLE` to its migrations; without it a lock fails with `Error::Lock` showing the statement | `keyed_locks.rs`; the SQLite examples' `V0005__keyed_locks.sql` | done |
| L5 | same rules as the others | blank key, zero hold refused; not re-entrant; `max_hold` releases with a WARN | | same | `keyed_locks.rs` | done |
| L6 | a wait given up part way | the session's lock goes with its connection | a row is not a session's | a wait dropped in the middle of taking the row deletes the row it may have written, in the background (bug found: before, it kept the key until `max_hold`) | `keyed_locks.rs` `sqlite_waits_given_up_mid_insert_leave_no_row` (failed 3 of 3 runs without the fix) | done |

## Sharding

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| S1 | a shard | a database / a server | a file | one file per shard | `actions.rs`, `partial_commit.rs`, `migrations.rs` (several shards) | done |

## Migrator (Flyway 13.10.3's SQLite support)

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite (Flyway) | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| M1 | the history table | Flyway's DDL per database | Flyway's SQLite DDL (`installed_on TEXT ... DEFAULT (strftime('%Y-%m-%d %H:%M:%f','now'))`, `success BOOLEAN`, index `"main"."flyway_schema_history_s_idx"`) | Flyway's text, word for word | `migration_rules.rs`, `flyway_ported.rs`; `flyway_twins.rs` (every scenario: the table's and its index's SQL as SQLite keeps them) | done |
| M2 | `installed_by` | the login | `""` (no user) | `""` | `migration_rules.rs`; `flyway_twins.rs` (every scenario: the history rows), `installed_by_and_table` | done |
| M3 | the lock | advisory / named lock | none: "No concurrent migration supported" (DEBUG) | SQLite's write lock (`BEGIN IMMEDIATE`) for each migration, asked for again every 100 ms until it comes, as Flyway's MySQL lock waits; the history is read again under it, so two migrators on one file don't run a file twice. Between a non-transactional file's statements and its history row another migrator could still get in, as with Flyway on SQLite. The DEBUG line says the lock is taken, where Flyway's says SQLite can't be locked (`FLYWAY-LEDGER.md` W9) | `migration_rules.rs` `lock`, `several_at_once`; `driver_settings.rs` (a migrator waits out another writer) | done |
| M4 | DDL in a transaction | PostgreSQL yes, MySQL no | yes | a failed file is rolled back, no failed row | `migration_rules.rs` `failure_and_repair`, `killed_halfway`; `flyway_twins.rs` `failure_halfway`, `repeatable_failure` | done |
| M5 | connections | PostgreSQL two, MySQL one | one | one; what a file sets on the session carries to the next file | `migration_rules.rs` `connections_and_session`; `flyway_twins.rs` `sqlite_foreign_keys_pragma` (a file's `PRAGMA foreign_keys = OFF` holds for the next file) | done |
| M6 | the schema | current schema / database | `main` | `main`; never created | `migration_rules.rs`, `flyway_ported.rs`; `flyway_twins.rs` (every scenario) | done |
| M7 | is the schema empty | no objects | every table but `sqlite_sequence` and `android_metadata` | same | `flyway_ported.rs` `sqlite_migration_medium_test::system_tables`; `old_history.rs`; `flyway_twins.rs` `sqlite_system_tables` | done |
| M8 | statements that can't run in a transaction | `CREATE INDEX CONCURRENTLY` ... | `PRAGMA foreign_keys` | same; a file mixing it with others is refused unless `mixed` | `migration_rules.rs` `outside_a_transaction`; `migration::statements` tests; `flyway_twins.rs` `sqlite_foreign_keys_pragma` | done |
| M9 | cutting a file | quotes, comments, `$$`, `DELIMITER` | `BEGIN ... END` (trigger bodies) and `CASE ... END` kept whole | same | `migration::statements::tests::flyway_s_sqlite_statement_builder_cases`; `flyway_ported.rs` (Flyway 4.2.0's SQLite tests); `migration_rules.rs` `statements`; `flyway_twins.rs` `sqlite_bodies` | done |
| M10 | a failed statement's message | the driver's | the SQLite JDBC driver's: `[SQLITE_ERROR] SQL error or missing database (no such table: nope)`, SQL State `null`, Error Code the primary code | the same shape, read from the driver's source | `migration_rules.rs` `failure_and_repair`; `flyway_twins.rs` `failure_halfway`, `sql_conf` | done |
| M11 | the `Database:` line | `postgres://******** (PostgreSQL 17.12)` (Flyway: `jdbc:postgresql:`) | `jdbc:sqlite:******** (SQLite 3.x)` | `sqlite://******** (SQLite 3.x)`, Rust's scheme as on the other databases (`FLYWAY-LEDGER.md` W2); the version is each one's own SQLite library | `migration_rules.rs`; `flyway_twins.rs` (every scenario; the version read as `<version>`, Q7) | done |
| M12 | placeholders | `defaultSchema`, `user`, `database` | `main`, `""`, the driver's catalog | `main`, `""`; `${flyway:database}` has no value, so a file using it fails with Flyway's "Failed to populate value for default placeholder: ${flyway:database}" (placed at the placeholder, not at its statement's start: P19 in `FLYWAY-LEDGER.md`) | `migration_rules.rs`; `flyway_twins.rs` `placeholders` | done |
| M13 | query results logged (`outputQueryResults`) | ASCII table | same | same | `migration_rules.rs` `statements`; `flyway_twins.rs` `query_results` | done |
| M14 | migrate, info, validate, repair, baseline | yes | same | same | `migration_rules.rs`, `flyway_ported.rs` (75 cases), `migrations.rs`; `flyway_twins.rs` (every scenario: the five commands, the `baseline*` scenarios, `sql_conf`'s repair) | done |
| M15 | the history before A2 (`_sqlx_migrations`) | converted | never existed on SQLite | nothing to convert: a `_sqlx_migrations` table is an ordinary table (baseline over it) | `old_history.rs` | done |
| M16 | a file outside a transaction (`executeInTransaction=false`) | yes | same; when it fails, Flyway (no lock on SQLite) rolls back a connection in auto-commit mode and logs ERROR "Unable to rollback transaction", the driver's error beside the line | same: the line alone, the error as its fields (the line carried the error's details until the twin runs showed Flyway's; Q13 in `FLYWAY-LEDGER.md`) | `migration_rules.rs` `outside_a_transaction`; `flyway_twins.rs` `sql_conf` | done |
| M17 | twin runs beside real Flyway | each scenario on each database | needs `org.xerial:sqlite-jdbc` | the scenarios run on SQLite too (views made with `DROP VIEW` and `CREATE VIEW`, and three of SQLite's own: trigger bodies, `PRAGMA foreign_keys`, SQLite's own tables), with Flyway on `org.xerial:sqlite-jdbc` 3.55.0.0 (pinned in `classpath.sh`, fetched in CI) | `flyway_twins.rs` (ran: all 26 SQLite scenarios the same as Flyway, alone and handed over both ways; the first run found the rollback line of M16 and the second wording of P19 for M12) | done |
| M18 | Flyway's parse errors for a stray `END` or a body never closed | Flyway's parser refuses the file | | SQLite's own error comes instead ("incomplete input"), and the file is rolled back | `migration_rules.rs` `statements_by_design` | left out |
| M19 | `jdbc:sqlite::memory:` (Flyway's `noDriverCrashIssue746`) | n/a | Flyway opens it | refused, by C2 | `sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login` | left out |

## Schemagen

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| G1 | where the schema comes from | a database in Docker with the migrations applied | a file | a SQLite file in a temporary folder, migrated by the migrator: no Docker | `ekbatan-schemagen/tests/generate.rs` | done |
| G2 | declared types to Rust | from `information_schema` | from `pragma_table_info` (the type as declared) | `INTEGER`/`INT` `i32`, `BIGINT` `i64`, `SMALLINT` `i16`, `BOOLEAN` `bool`, `TEXT`/`VARCHAR(n)`/`CHAR(n)` `String` (`CHAR(36)` on an id column `DbUuid`), `UUID` `DbUuid`, `TIMESTAMP`/`DATETIME` time, `DECIMAL_TEXT(p,s) COLLATE decimal` `Decimal`, `BLOB` bytes, `REAL`/`DOUBLE` floats; anything else asks for a forced type, as on the others | `the_four_databases_give_the_same_module`, `sqlite_money_must_be_exact_text_that_compares_as_a_number` | done |
| G3 | a lossy money column | n/a | `DECIMAL(p,s)` keeps floats; text without the collation compares as text | refused, saying what to write | `sqlite_money_must_be_exact_text_that_compares_as_a_number` | done |
| G4 | Ekbatan's own tables left out | `eventlog`, `scheduled_tasks`, the history | in the app's file | `events`, `event_notifications`, `keyed_locks`, `scheduled_tasks`, `flyway_schema_history`, and SQLite's `sqlite_*` tables | `sqlite_leaves_ekbatan_s_tables_in_the_app_s_file_out` (fails with the rule off) | done |

## Blocking API

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| B1 | the blocking API | Ekbatan's own runtime | same | same | `blocking.rs`; `axum-wallet-rest-sqlite` | done |

## Examples, docs, website, CI

| ID | Feature | PostgreSQL, MySQL, MariaDB | SQLite | Decision | Tests | Status |
| --- | --- | --- | --- | --- | --- | --- |
| X1 | examples | PostgreSQL 10, MySQL 2, MariaDB 2 | | `axum-wallet-rest-sqlite` and `axum-wallet-rest-async-sqlite`, written from the PostgreSQL ones by `sync-examples.py` (no Docker, no login, `V0005__keyed_locks.sql`) | both examples' tests; `sync-examples.py --check` | done |
| X2 | docs and website | three databases | | every page that lists the databases lists SQLite with its differences; a SQLite dialect page | the website's build and check; `check-twins.py` | done |
| X3 | CI | tests on the three in Docker | needs nothing | the tests job runs SQLite too; the two examples join the matrix | `gh api` found both actions' tags | done |
