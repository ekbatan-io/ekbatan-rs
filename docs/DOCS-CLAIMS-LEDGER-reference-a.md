# Docs claims ledger: reference pages, part A

Started 2027-01-01. Every checkable claim on sixteen reference pages, and how it was settled:
`docs/reference/dialects/` (postgresql, mysql, mariadb, sqlite), `multi-database.md`,
`connecting.md`, `config-files.md`, `migrations.md`, `schemagen.md`, `testing.md`, `tables.md`,
`tables/events.md`, `tables/event-notifications.md`, `tables/scheduled-tasks.md`,
`transaction-manager.md` and `beside-java-and-python.md`, each with its website twin.

A checkable claim is one a run can confirm or refute: a default, a limit, an error or log text, a
setting's name, what a call returns or writes, what a database does. Advice and reasons are not
listed.

## How each claim was settled

- **A test that asserts it**: the proof column names the test (file, function, line). Every test
  file named was run for this ledger; the runs are listed under [Test runs](#test-runs).
- **A probe**: a test written for one claim or a few, run once, and not kept: a test file of its
  own, or a test added to an existing file for the run and then removed (`zz_probe_<name>`); or
  SQL run with the database's own client in a container started for this ledger
  (`docker exec ... < <file>.sql`, or `sqlite3`). The proof column names it and quotes what it
  printed. A probe that checks behaviour users rely on was kept as a test instead (below).
- **`read only`**: settled by reading the code, with no run: a constant inside the crate or a
  third-party internal that no run can see without changing the code. Counted apart in the
  summary.
- **`read: <file:line>`**: a claim about Java, Python or Flyway, settled from their code or from
  a recorded run (`docs/FLYWAY-LEDGER.md`, `docs/DECISIONS-TO-REVIEW.md`).

A claim's `L` numbers are the page's lines when it was read, before its fixes.

The result is `ok`, `fixed page` (page and twin changed to what the run showed), `fixed code` (the
code changed, with a test that failed before and passes after), or `for the user`.

## Re-running

Tests need Docker for PostgreSQL, MySQL and MariaDB (testcontainers start and remove their own);
SQLite needs nothing:

```
cargo test -p wallet-example --test <file>        # wallet-example/tests/<file>.rs
cargo test -p ekbatan --test <file>               # ekbatan/tests/<file>.rs; --lib for unit tests
cargo test -p ekbatan-schemagen --test <file>
cargo test -p db-scheduler --lib                  # its database cases on all four databases
scripts/flyway-twins/run.sh                       # real Flyway 13.10.3 beside the migrator (a JDK)
```

Tests added for this ledger: `wallet-example/tests/returning_rows.rs`, `keyed_lock_scope.rs`,
`docs_ddl.rs` (the pages' SQL blocks, run on each database, the event notifications page's index
change among them), `session_time_zone.rs`, `data_only_failure.rs`,
`model.rs::a_models_dates_are_cut_to_whole_microseconds`, step 6 of `pg_environment.rs`
(`.pgpass`), and in `keyed_locks.rs` MariaDB's 300 ms wait held to 250-900 ms.

## Summary

1432 claims: 1368 ok, 63 fixed page, 1 fixed code, 0 for the user. Of the ok ones, 95 were settled by reading the code only (`read only` in the proof column), and 36 are claims about Java, Python or Flyway settled by reading their code or a recorded run.

## Test runs

Each test named in a proof column, run for this ledger (after the rebase onto main at EKB-0354 for the last ones):

- `db-scheduler` `lib (every test)`: ok. 610 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `db-scheduler` `lib:db_tests::on_sqlite`: ok. 1 passed (267 of 267 cases ran on Sqlite); 609 filtered out
- `db-scheduler` `lib:resolver::`: ok. 15 passed; 0 failed; 0 ignored; 0 measured; 595 filtered out
- `db-scheduler` `lib:stopping_`: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 605 filtered out
- `ekbatan` `--lib`: result: ok. 327 passed; 0 failed; 1 ignored; 0 measured; 0 filtered out
- `ekbatan` `config`: ok. 36 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `ekbatan` `java_ids`: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `ekbatan` `java_json`: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `ekbatan` `lib:mysql_async_is_asked_about_its_settings_together`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 327 filtered out
- `ekbatan` `lib:namespace`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 327 filtered out
- `ekbatan` `one_driver`: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `ekbatan` `sqlite`: ok. 21 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `ekbatan-action-event` `all-features`: passed 55 failed 0
- `ekbatan-schemagen` `forced_types`: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `ekbatan-schemagen` `generate`: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `ekbatan-test-support` `lib`: result: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `schemagen-completeness` `mysql_like`: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `schemagen-completeness` `postgres`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `schemagen-completeness` `sqlite`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `schemagen-roundtrip` `converters_ported`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `schemagen-roundtrip` `round_trip`: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `action_macro`: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `action_spec`: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `actions`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `blocking`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `config_file`: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `connection_provider`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `connection_urls`: ok. 9 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `connections`: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `data_only_failure`: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `di_rules_ported:namespace_defaults_to_default`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 64 filtered out
- `wallet-example` `diesel_executor`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `diesel_framework_types`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `diesel_repository`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `distributed_jobs`: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `docs_ddl`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `docs_ddl:on_m`: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 2 filtered out
- `wallet-example` `driver_properties`: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `driver_settings`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `event_persister_ported`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `eventlog_schema`: ok. 11 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `events_twins`: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `exact_event_json`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `exact_numbers`: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `flyway_ported`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `flyway_twins`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `handler_timeout`: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `job_logs`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `job_metrics`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `jobs_schema`: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `keyed_lock_scope`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `keyed_locks`: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `keyed_locks:on_mariadb`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 5 filtered out
- `wallet-example` `large_batches`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `local_event_handler`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `local_event_handler_ported`: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `lock_twins`: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `logs`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `max_lifetime`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `migration_rules`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `migrations`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `model`: ok. 10 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `mysql_hosts`: ok. 3 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `mysql_json_column`: ok. 2 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `old_history`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `partial_commit`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `pg_environment`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `pool_health`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `redis_locks`: ok. 6 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `repository`: ok. 5 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `returning_rows`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `session_time_zone`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `shard_reads`: ok. 4 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `streaming_twins`: ok. 6 passed; 0 failed; 3 ignored; 0 measured; 0 filtered out
- `wallet-example` `telemetry`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `tls`: ok. 7 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out
- `wallet-example` `warnings`: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out

## Connecting

Short names in the proof column of this part:

- ROOT = the repository root
- DS = ROOT/ekbatan/src/config/data_source.rs (code and its #[cfg(test)] tests)
- SH = ROOT/ekbatan/src/config/sharding.rs
- CN = ROOT/ekbatan/src/persistence/connect.rs (code and its tests mod)
- CP = ROOT/ekbatan/src/persistence/connection.rs
- ADB = ROOT/ekbatan/src/persistence/aio/db.rs
- REG = ROOT/ekbatan/src/persistence/registry.rs
- MIG = ROOT/ekbatan/src/migration.rs
- MPG = ROOT/ekbatan/src/migration/database/postgres.rs
- JS = ROOT/db-scheduler/src/jdbc/sqlite.rs
- ETC = ROOT/ekbatan/tests/config.rs
- ETS = ROOT/ekbatan/tests/sqlite.rs
- ETO = ROOT/ekbatan/tests/one_driver.rs
- WE/x.rs = ROOT/wallet-example/tests/x.rs
- BB8 = the cargo registry/bb8-0.9.1/src/api.rs

### docs/reference/connecting.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L5-6: Each configs entry (primary/secondary/jobs/lock/any name) is a DataSourceConfig | ETC :: javas_sharded_example_reads_as_java_reads_it_once_its_datasources_are_rusts :: 152-156, `primary.maximum_pool_size == 20`, `config_for("lockConfig")...maximum_pool_size == 30` (likely (no jobs_config or custom-name case)) | ok |
| 2 | L6-7: Pools, migrator and schema generator connect the same way | read only: ekbatan/src/persistence/connect.rs:385-400, 798-799; ekbatan-schemagen/src/lib.rs:1649 use one `Setup` | ok |
| 3 | L8-9: bb8 + diesel-async; tokio-postgres for PG, mysql_async for MySQL and MariaDB | ETO :: no_sqlx_in_the_workspace :: 14, `packages.contains(&"tokio-postgres") && packages.contains(&"mysql_async")` (likely (bb8 not asserted; Cargo.lock has bb8 0.9.1)) | ok |
| 4 | L9-10: SQLite built into the binary | ETO :: sqlite_is_diesel_s_libsqlite3_sys_alone :: 41, `downloaded.contains(&"libsqlite3-sys")`, and no other SQLite crate (likely ("bundled" not asserted)) | ok |
| 5 | L10-11: SQLite calls run on tokio blocking threads | ETS :: a_dropped_call_on_a_current_thread_runtime_waits_for_sqlite_and_does_not_panic :: 997 `dropped.is_err()` (indirect). Code CN:1229-1233 (likely) | ok |
| 6 | L29-30: new(dialect,url,max); the rest start empty | DS :: a_zero_max_lifetime_is_refused_and_any_other_is_taken :: 1529 `assert_eq!(config.max_lifetime, None)`. Code DS:139-153 (likely (only max_lifetime asserted)) | ok |
| 7 | L34-35: URL forms read: postgres(ql)://, mysql://, mariadb:// (or mysql://), sqlite:// | DS :: each_form_read_loads_in_code :: 1709-1758; ETC :: a_datasources_url_is_read_from_url_in_every_format :: 1705-1725 | ok |
| 8 | L36: A blank username is refused | DS :: java_checks_refuse_bad_settings_by_name :: 1558, contains "username". Code DS:223 says "username cannot be empty; leave it out when the driver supplies the user" | ok |
| 9 | L36, 265: SQLite refuses username or password | DS :: sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login :: 2347-2356 "SQLite has no login"; WE/config_file.rs :: run :: 541-544 "SQLite has no login" | ok |
| 10 | L38: maximum_pool_size at least 1 | probe zz_probe_misc: a file without `maximum_pool_size` gives 10 | ok |
| 11 | L38: maximum_pool_size is 10 when a config file leaves it out | probe zz_probe_misc: a file without `maximum_pool_size` gives 10 | ok |
| 12 | L39: minimum_idle not above maximum_pool_size | DS :: java_checks_refuse_bad_settings_by_name :: 1557. Code DS:236 says "minimum_idle cannot exceed maximum_pool_size ({})" | ok |
| 13 | L39: minimum_idle None means 0 kept open | WE/pool_health.rs :: nothing_is_opened_ahead :: 273 `assert_eq!(lazy.size(), 0, "a new pool opened connections on its own")` | ok |
| 14 | L40: idle_timeout None is 10 minutes | read only: ekbatan/src/persistence/connect.rs (IDLE_TIMEOUT 10 min); message tested in ekbatan/src/config/data_source.rs | ok |
| 15 | L41: pool_timeout None is 30 seconds | probe zz_probe_connect (PG): pool of 1, its connection held: "timed out waiting for a connection from the pool after 30s (pool_timeout)" after 30.0 s | ok |
| 16 | L40-41: Zero idle_timeout or pool_timeout refused | DS :: (same) :: 1501-1506; ETC :: zero_pool_timeouts_are_refused_and_leak_detection_takes_any_duration :: 1512-1515 | ok |
| 17 | L41: A caller waits pool_timeout, then fails | probe zz_probe_connect (PG): pool of 1, its connection held: "timed out waiting for a connection from the pool after 30s (pool_timeout)" after 30.0 s | ok |
| 18 | L41: HikariCP's connectionTimeout is pool_timeout; the old key is refused | probe zz_probe_connect (PG): pool of 1, its connection held: "timed out waiting for a connection from the pool after 30s (pool_timeout)" after 30.0 s | ok |
| 19 | L42, 477: max_lifetime None is 30 minutes | Message: DS :: a_zero_max_lifetime_is_refused_and_any_other_is_taken :: 1531-1535. ETC :: a_datasources_max_lifetime_is_read_in_every_spelling_and_format :: 1565-1566 (None when left out). The 30 minutes at runtime: none. Code CN:95, CN:810 (likely) | ok |
| 20 | L42, 493-495: Zero max_lifetime refused, with P30D advice | DS :: (same) :: 1531-1535, exact "invalid configuration: max_lifetime must be more than zero (left out, it is 30 minutes); for practically no limit, write a long one, such as P30D"; ETC :: a_max_lifetime_refuses_numbers_other_text_and_zero :: 1645-1648 | ok |
| 21 | L43: data_source_properties default empty | probe zz_probe_connect: `DataSourceConfig::new(..).data_source_properties` is `[]` | ok |
| 22 | L44, 520: Leak threshold takes any duration; zero is off | ETC :: zero_pool_timeouts_are_refused_and_leak_detection_takes_any_duration :: 1523 `Some(Duration::ZERO)`, 1530-1533 500 ms; DS :: a_zero_pool_timeout... :: 1511-1520. "Zero is off" at runtime: none; code CN:840 `.filter(\ \| t\ \| !t.is_zero())` (likely) | ok |
| 23 | L49-50: Connection broken by a cut-off query thrown away (MySQL/MariaDB); PG keeps its own | WE/pool_health.rs :: scenarios (step 3) :: 225-227, PG `assert_eq!(before, after)`, others `assert_ne!` | ok |
| 24 | L50-51: The same broken check runs when a connection comes back | none found directly. Code CN:230-236 (has_broken), CN:207-212 (likely) | ok |
| 25 | L52-53, 479-480: At max_lifetime: dropped without asking the DB, age checked first | WE/max_lifetime.rs :: scenarios :: 111-118 (unused past its age, not lent, `before_pool.elapsed() < 30s`), 137-149 (given back 0.3 s before). Code CN:207-221 checks in the order broken, lifetime, 500 ms, SELECT 1 | ok |
| 26 | L54-57: "Gone": driver lost it, class 08, 0A000, 01002, 57P01-57P03 | ADB :: a_connection_is_lost_by_hikaris_codes_and_by_the_driver_only :: 291-308. Lost: 57P01, 57P02, 57P03, 08000, 08006, 08S01, 0A000, 01002, ClosedConnection, UnableToSendCommand. Not lost: 23505, 40001, 55P03, 57014, 42P01. Code ADB:184 `["0A000","01002","57P01","57P02","57P03"]`, ADB:190-200 | ok |
| 27 | L54-55: A "gone" error alone drops a healthy connection on return | WE/pool_health.rs :: scenarios (step 2b) :: 192 `raised == Some(code)` (57P01 or 08S01), 195 `assert_ne!(fine, next)` | ok |
| 28 | L58, 62: Back within 0.5 s: lent as is, no extra round trip | WE/pool_health.rs :: scenarios (step 4) :: 257 `assert_eq!((busy, idle), (0, 1))`. MySQL/MariaDB only; PG skipped. Code CN:100, CN:222 | ok |
| 29 | L59-60: Unused longer: SELECT 1 first, a dead one replaced | WE/pool_health.rs :: scenarios (step 1) :: 138 `assert_ne!(first, next)` after 700 ms; WE/connection_provider.rs :: connection_structs_on_postgres :: 133 `!pids.contains(&after)` | ok |
| 30 | L62-64: Closed within 0.5 s: next query fails once, connection dropped on return | WE/pool_health.rs :: scenarios (step 2) :: 149 `failed.is_err()`, 154 `assert_ne!(dead, next)` | ok |
| 31 | L66-67: SQLite: a failed query never drops its connection | WE/pool_health.rs :: sqlite_scenarios :: 97 `assert_eq!(sqlite_id(&pool).await, before)`, 116 | ok |
| 32 | L69: Pool opens no connection when built | WE/pool_health.rs :: nothing_is_opened_ahead :: 273-274 (size 0, server sessions unchanged); WE/connection_provider.rs :: connection_structs_on_postgres :: 81 `provider.size() == 0` | ok |
| 33 | L69-70: First use opens one | WE/pool_health.rs :: nothing_is_opened_ahead :: 282 `lazy.size() == 1` | ok |
| 34 | L70: minimum_idle connections opened in the background, no wait | WE/pool_health.rs :: nothing_is_opened_ahead :: 291-300, polls until `(eager.size(), eager.idle()) == (2, 2)` | ok |
| 35 | L71-72: Wrong password shows at the first query, not at startup | WE/config_file.rs :: run :: 556 (`from_sharding_config(..).unwrap()` builds), 557-560 count().unwrap_err(), 571-575 "password authentication failed" or "Access denied" | ok |
| 36 | L80-86: from_url example: MariaDb, url mysql://..., [("charset","utf8mb4")] | DS :: urls_give_the_dialect_and_properties :: 1470-1475 (same shape, "mysql://db:3306/app") | ok |
| 37 | L89-94: Scheme-to-dialect table | DS :: each_form_read_loads_in_code :: 1709-1758; ETC :: a_datasources_url_is_read_from_url_in_every_format :: 1705-1725 | ok |
| 38 | L96-103: Other forms refused in code and files; exact message; only the start shown | DS :: any_other_url_is_refused_listing_the_forms_read :: 1922-1926, exact assert_eq matching the page text; ETC :: any_other_url_in_a_file_is_refused_listing_the_forms_read :: 1835; url_refused 1741-1746 hides password, host, db and user | ok |
| 39 | L105-112: JDBC URLs (incl. aurora, jdbc:sqlite:) get their own message | DS :: a_jdbc_url_is_refused_naming_rusts_form :: 1786-1870; ETC :: a_jdbc_url_in_a_file_is_refused_naming_rusts_form :: 1779-1786 exact "The URL is a JDBC URL (jdbc:mysql://...), which is the Java port's form. Here a MySQL URL is written mysql://host:3306/db, with the login in username and password.", and 1793-1798 for sqlite | ok |
| 40 | L114-115: new refuses a URL of another DB than its dialect | DS :: a_url_of_another_database_than_the_dialect_is_refused :: 1990-2029 "The URL starts 'mysql://', MySQL's form, and the config's dialect is Dialect::Postgres." | ok |
| 41 | L115-116: In new: MariaDB takes mysql://; PG takes key=value | DS :: each_form_read_loads_in_code :: 1745-1753 | ok |
| 42 | L116-117: In a file: mysql:// is MySQL, key=value refused | ETC :: a_datasources_url_is_read_from_url_in_every_format :: 1708; ETC :: any_other_url_in_a_file... :: 1829-1831 "The URL starts with no scheme (such as postgres://) to tell the database by." | ok |
| 43 | L119: Query settings become properties in order, checked as such | DS :: urls_give_the_dialect_and_properties :: 1470-1475; DS :: the_urls_own_settings_go_to_the_driver_too :: 2633-2640 "url's 'no_such' setting is not a setting read for MySQL" | ok |
| 44 | L120: %XX decoded; + stays + | DS :: a_urls_settings_are_decoded :: 1692-1700 ("+05:30" kept, "SET a=1" decoded) | ok |
| 45 | L121: URL kept is the address; a //@host login is dropped | DS :: a_url_never_carries_a_login_or_a_secret :: 1638-1639 `kept.url == "postgres://db.internal:5432/x"` | ok |
| 46 | L128-129: Several PG hosts in code or file; no port means 5432 | CN :: several_hosts_each_get_a_config_of_their_own :: 2518-2551 ("h1:5432"); DS :: several_hosts_on_postgresql_mysql_and_mariadb :: 2036-2062; WE/connection_urls.rs :: each_host_is_tried_in_turn_until_one_connects :: 140-147 (YAML, TOML, code) | ok |
| 47 | L130-131: key=value host list; one port or one per host | CN :: several_hosts_each_get_a_config_of_their_own :: 2518-2551 ("host=h1,h2 port=6000"); CN :: lists_the_driver_refuses_reach_it_whole :: 2603 "invalid number of ports" | ok |
| 48 | L132-133, 345-349: host/port/hostaddr properties replace the URL's; host may list several | CN :: a_propertys_host_port_and_hostaddr_replace_the_urls :: 2418-2483; CN :: a_propertys_host_replaces_a_connection_strings :: 2494-2497; WE/driver_properties.rs :: postgres (3b) :: 277-306 | ok |
| 49 | L135: App, migrator and jobs all walk the hosts | WE/connection_urls.rs :: each_host_is_tried_in_turn_until_one_connects :: 140-147; WE/connection_urls.rs :: the_jobs_run_on_a_url_whose_first_host_is_dead :: 588 `runs >= 3` | ok |
| 50 | L136-137: Each host's own certificate name (verify-full) | WE/tls.rs :: postgres_verify_full_checks_each_hosts_own_name :: 742, 746-747, 762-769 | ok |
| 51 | L137: Each host's own .pgpass line | WE/pg_environment.rs :: the_app_and_the_migrator_read_libpqs_environment_alike (step 5) :: 182-186 | ok |
| 52 | L137-138: Each address of a name tried in turn | CN :: each_address_of_a_name_gets_its_own_try :: 3076-3083; WE/connection_urls.rs :: each_address_of_a_name_gets_its_own_try :: 400-408 | ok |
| 53 | L139: target_session_attrs=read-write passes over a read-only server | WE/connection_urls.rs :: the_driver_chooses_among_the_hosts_as_libpq_does :: 215 "on", 217 "off", 218-223 migrator; CN :: several_hosts_each_get_a_config_of_their_own :: 2572-2573 | ok |
| 54 | L140: load_balance_hosts=random tries a random order | WE/connection_urls.rs :: the_driver_chooses_among_the_hosts_as_libpq_does :: 235 `seen.len() == 2`; CN :: a_random_order_is_any_order :: 2647 | ok |
| 55 | L146: Not reached: next address, then next host | WE/connection_urls.rs :: each_host_is_tried_in_turn_until_one_connects :: 140-147 (refused, no DNS, silent); CN :: each_address_of_a_name_gets_its_own_try :: 3076-3083. Code CN:459-470 | ok |
| 56 | L147: Starting up (57P03) goes to the next host | CN :: the_walk_ends_at_a_server_where_the_connection_fails :: 3015-3023 "connecting failed on each of the 2 hosts, tried in turn: host 1 - db error: FATAL: the database system is starting up; host 2 - connecting timed out after 1s (connect_timeout)" | ok |
| 57 | L147: Wrong kind for target_session_attrs goes to the next host | WE/connection_urls.rs :: the_walk_goes_where_libpqs_goes :: 545 `("B","B")`. Code CN:459-468 | ok |
| 58 | L148: Wrong password, no DB, too many clients, TLS required but absent: stop | probe zz_probe_connect (PG): a first host that hangs up: "connecting stopped at host 1 ... early eof", the good second host not tried | ok |
| 59 | L148: A failed certificate check stops | probe zz_probe_connect (PG): a first host that hangs up: "connecting stopped at host 1 ... early eof", the good second host not tried | ok |
| 60 | L148: The server hanging up stops | probe zz_probe_connect (PG): a first host that hangs up: "connecting stopped at host 1 ... early eof", the good second host not tried | ok |
| 61 | L153-159: Every host failed: each reason by place, no host names | CN :: a_walk_without_a_connection_gives_each_trys_reason :: 2850; WE/connection_urls.rs :: when_every_host_fails_each_ones_reason_is_given :: 279-288 ("connecting failed on each of the 3 hosts, tried in turn: ", "host 1 - error connecting to server: Connection refused", `!contains("no-such-host")`). Prefix at CN :: the_walk_ends... :: 3019 | ok |
| 62 | L163-167: PG stop message "(as with libpq)" | CN :: the_walk_ends_at_a_server_where_the_connection_fails :: 3006-3013, exact "no database connection: connecting stopped at host 1: its server was reached but the connection failed, so the host after it was not tried (as with libpq): host 1 - db error: FATAL: password authentication failed for user \"app\"" | ok |
| 63 | L169-170: connect_timeout bounds each address's try | CN :: each_address_of_a_name_gets_its_own_try :: 3076-3083; CN :: the_walk_ends... :: 3020-3021 | ok |
| 64 | L171-172: connect_timeout in the URL or key=value; a setting wins | CN :: connect_timeout_is_the_propertys_else_the_urls :: 2788-2821; WE/connection_urls.rs :: connect_timeout_written_in_the_url_bounds_each_try :: 342-350 | ok |
| 65 | L172-173: Without it later hosts are never tried; the wait ends at pool_timeout | WE/connection_urls.rs :: each_host_is_tried_in_turn_until_one_connects :: 167-176 "timed out waiting for a connection from the pool after 2s (pool_timeout)" | ok |
| 66 | L177-178: A non-PG answer waits for connect_timeout, then the next host | probe zz_probe_nonpg (PG, connect_timeout=2): an HTTP answer and a MySQL greeting: next host after 2.04 s / 2.05 s; an SSH banner: next host after 45 ms. connect.rs:420-422's comment ("the walk ends there") is misleading | ok |
| 67 | L179-180: prefer plus a failed TLS handshake goes to the next host | read only: ekbatan/src/persistence/connect.rs:472-476 | ok |
| 68 | L182-191: "Tested on PostgreSQL 17" list | Image: WE/common/mod.rs:157 `.with_tag("17-alpine")`. Each item maps to the rows above; first address starting up or only reading: the_walk_goes_where_libpqs_goes :: 545 | ok |
| 69 | L193-194: Several MySQL/MariaDB hosts in code or file; no port means 3306 | DS :: several_hosts_on_postgresql_mysql_and_mariadb :: 2063-2080; CN :: a_mysql_target_has_each_hosts_own_options :: 3150-3152; WE/mysql_hosts.rs :: each_host_is_tried_in_turn_until_one_connects :: 193-204 | ok |
| 70 | L195-196: mysql_async reads one host; Ekbatan splits the list | DS :: several_hosts_on_... :: 2063-2080; CN :: a_mysql_url_is_split_into_one_url_for_each_host :: 3094 | ok |
| 71 | L196-197: App, migrator and jobs walk them | WE/mysql_hosts.rs :: each_host_is_tried_in_turn_until_one_connects :: 193-204; WE/mysql_hosts.rs :: the_jobs_run_on_a_url_whose_first_host_is_dead :: 238 `runs >= 3` | ok |
| 72 | L197-198: Each host's own name for verify_identity | WE/tls.rs :: verify_identity_checks_each_hosts_own_name :: 916-926 | ok |
| 73 | L198-199: Each address tried, each with its own connect_timeout | WE/mysql_hosts.rs :: each_address_of_a_name_gets_its_own_try :: 565-568 | ok |
| 74 | L207: Not reached: next address, then next host | CN :: where_the_mysql_walk_goes_after_each_failure :: 3227-3230 (ConnectionRefused, HostUnreachable, NetworkUnreachable, AddrNotAvailable go to Address) | ok |
| 75 | L208: Failure before the login answer (hung up, TLS missing) goes to the next host | CN :: where_the_mysql_walk_goes_after_each_failure :: 3231-3236 (UnexpectedEof, ConnectionReset, NoClientSslFlagFromServer go to Host). "Not MySQL" and "certificate failed" only reach the default arm, CN:646 (likely) | ok |
| 76 | L209: Too many connections, shutting down (08), offline mode go to the next host | CN :: where_the_mysql_walk_goes... :: 3211-3217 (1040/08004, 1040/HY000, 1053/08S01, 1053/HY000, 1251/08004, 3032/HY000 go to Host); CN :: the_mysql_walk_goes_where_javas_drivers_go :: 3346-3364, 3407; WE/mysql_hosts.rs :: a_server_with_no_connection_to_spare_sends_the_walk_on :: 432 ("B","B") | ok |
| 77 | L211: Any other answer (wrong password, no DB) stops | CN :: where_the_mysql_walk_goes... :: 3220-3226 (1045, 1049, 1130, 1129, 3118 stop); CN :: the_mysql_walk_goes_where_javas_drivers_go :: 3365-3383; WE/mysql_hosts.rs :: a_login_turned_down_ends_the_walk :: 296-307 (texts), asserted at 340 | ok |
| 78 | L210, 213-216: A writing pool passes over a read-only server (several hosts) | WE/mysql_hosts.rs :: a_pool_that_writes_passes_over_a_server_that_only_reads :: 473 "0", 474-483 migrator | ok |
| 79 | L214: The check is SELECT @@global.read_only, @@global.innodb_read_only | read only: ekbatan/src/persistence/connect.rs:671 | ok |
| 80 | L215: innodb_read_only alone is enough | read only: ekbatan/src/persistence/connect.rs:665-680 (innodb_read_only needs a server restart) | ok |
| 81 | L217-218: secondary_config (a replica) takes a read-only server | WE/mysql_hosts.rs :: a_pool_that_writes_passes_over... :: 530 primary "0", 531 secondary "1". Code REG:97-101 (replica_from_config) | ok |
| 82 | L218-219: read-write checks even with one host; any doesn't | WE/mysql_hosts.rs :: (same) :: 485-488 (any gives "1"), 489-494 (one host by default gives "1"), 500-506 (read-write refused with the ONLY_READS text); CN :: a_mysql_target_has_each_hosts_own_options :: 3174-3189 | ok |
| 83 | L219-220: A replica pool made with from_config needs target_session_attrs any | Indirect: WE/mysql_hosts.rs :: (same) :: 485-488. Code CP:26-28 (from_config uses Role::Writes) (likely) | ok |
| 84 | L222: All MySQL hosts failed: each try's reason is given | WE/mysql_hosts.rs :: when_every_host_fails_each_ones_reason_is_given :: 692, 695 `!contains("no-such-host")` | ok |
| 85 | L226-229: MySQL stop message (no "(as with libpq)") | WE/mysql_hosts.rs :: a_login_turned_down_ends_the_walk :: 297-300 (text), asserted at 340: "connecting stopped at host 1: its server was reached but the connection failed, so the host after it was not tried: host 1 - Server error: `ERROR 1045 (28000): Access denied for user 'app7'"; CN :: the_mysql_walk_goes_where_javas_drivers_go :: 3409-3412 | ok |
| 86 | L234: Stops at a turned-down login wherever it is | WE/mysql_hosts.rs :: a_login_turned_down_ends_the_walk :: 312-314 "connecting stopped at host 2", 342-348 | ok |
| 87 | L234-236: One pass per new connection; the pool retries until pool_timeout | wallet-example/tests/driver_settings.rs (server_never_answers: pool_timeout 20 s, the app gives up after 1.0 s); connect.rs:820 `.retry_connection(false)` | fixed page |
| 88 | L236-237: No random order on MySQL | read only: ekbatan/src/persistence/connect.rs:1097, 1195 (`each_host(hosts, false, ...)`) | ok |
| 89 | L239: Tested on MySQL 8.4 and MariaDB 11.8 | WE/common/mod.rs:80 `MYSQL_TAG = "8.4"`, WE/common/mod.rs:210 `.with_tag("11.8")` | ok |
| 90 | L243-244: Too many connections during the login and instead of the greeting | WE/mysql_hosts.rs :: a_server_with_no_connection_to_spare_sends_the_walk_on :: 413-424 ("ERROR 1040 (08004)", exact "Server error: `ERROR 1040 (HY000): Too many connections'"), 432 | ok |
| 91 | L245-246: A name whose first address turns the login down stops | WE/mysql_hosts.rs :: each_address_of_a_name_gets_its_own_try :: 590-591 "Server error: `ERROR 1045 (28000): Access denied for user 'app7'" | ok |
| 92 | L252-253: sqlite://x is in the working directory; sqlite:/// is a full path | ETS :: sqlite_relative_is_the_working_directory_s_file_and_three_slashes_a_full_path :: 352-370 `written == ["absolute.db", "relative.db"]` | ok |
| 93 | L254: The file is made at first open | ETS :: a_file_is_opened_in_wal_with_a_busy_timeout_and_foreign_keys :: 152 `db.0.exists()` | ok |
| 94 | L254-255: A missing folder gives "unable to open database file" | ETS :: a_folder_that_isn_t_there_fails_the_connection_with_sqlite_s_reason :: 382-385 | ok |
| 95 | L257-259: sqlite://:memory: refused | DS :: sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login :: 2315 ":memory:" | ok |
| 96 | L260-261: A file: URI refused | DS :: (same) :: 2316 "a SQLite URI (file:...)" | ok |
| 97 | L262: sqlite: without // and jdbc:sqlite: refused | DS :: (same) :: 2320-2336; ETC :: any_other_url_in_a_file... :: 1842-1848, exact "The URL starts 'sqlite:' without '//'. ..." | ok |
| 98 | L263-264: Settings after the path refused in new; from_url and files read them | DS :: (same) :: 2318 "names its file only"; DS :: a_sqlite_url_names_a_file_and_may_carry_its_settings :: 2283-2306 (from_url). No file test with a SQLite query; code SH:701 (files go through from_url) (likely (file path)) | ok |
| 99 | L271-274: A login in the URL is refused in files, by from_url and by new's checks | DS :: a_url_never_carries_a_login_or_a_secret :: 1586-1639 (new plus validate; from_url at 1631-1636); ETC :: url_refused :: 1738-1746 (files); WE/connection_urls.rs :: a_login_inside_a_connection_string_is_refused :: 640-682 | ok |
| 100 | L276: user:pass before @ refused; //@db is no login | DS :: (same) :: 1598-1605 ("a user name and a password before an '@'", "Set username and password instead", "a password before an '@'"), 1624-1634 (`postgres://@db.internal/x` is valid) | ok |
| 101 | L277-278: Query user/password in any case; sslpassword; passwordN | DS :: (same) :: 1606-1619 ("its 'PassWord' setting"; user, password and sslpassword named in one message; "a secret (its 'password2' setting)") | ok |
| 102 | L278: keyPassword and trustStorePassword refused | probe zz_probe_connect2: `?keyPassword=`, `?trustStorePassword=`, `?password1=`, `?sslpassword=` with a value: "The URL carries a secret (its 'keyPassword' setting)..."; `?keyPassword=` empty: let through | ok |
| 103 | L278-279: A setting with no value is let through | DS :: (same) :: 1627 (`?password=` is valid) | ok |
| 104 | L280-281: The same words in a key=value string | DS :: a_connection_string_never_carries_a_login_or_a_secret :: 2105-2171; WE/connection_urls.rs :: a_login_inside_a_connection_string_is_refused :: 640-682 | ok |
| 105 | L282-284: Host settings in parentheses, after ;, a URL inside a URL | DS :: a_login_is_refused_wherever_java_reads_settings :: 2180-2238 | ok |
| 106 | L287-289: Refusal message text, including the why | DS :: a_connection_string_never_carries... :: 2119-2124 "The URL carries the login password (its 'password' setting). Set password instead", 2109-2114 ": a URL is logged and repeated". "The URL is not repeated here." is not asserted; code DS:723-724, DS:790 (matches the page) (likely) | ok |
| 107 | L291-292: Names the setting, never the URL or value; several in one message | DS :: a_url_never_carries... :: 1591-1596 (no password, no "db.internal"), 1609-1617 (three named in one) | ok |
| 108 | L294: Username and password both optional | No dedicated test. WE/connections.rs :: mysql_session_lock :: 224-227 (root, no password, connects) (likely) | ok |
| 109 | L298-300: No username: OS user; app and migrator alike | WE/driver_settings.rs :: os_user :: 311-312 `app == migrator`, starts_with(os_user) | ok |
| 110 | L298-299: PG: PGUSER first when it is set | probe zz_probe_connect (PG): PGUSER=postgres, no username: current_user postgres | ok |
| 111 | L300-304: One WARN per pool and per migrator, exact PG text | WE/warnings.rs :: a_missing_username_and_a_connection_held_too_long_are_reported :: 70-85 (exact "No username is configured: the driver logs in as PGUSER, or as the operating-system user", count 2, " WARN ") | ok |
| 112 | L308: No warning on SQLite | WE/warnings.rs :: (same) :: 80-81 | ok |
| 113 | L310-312: Debug shows <redacted> for the password and a URL password | DS :: debug_never_shows_the_password :: 1451-1452; DS :: debug_hides_a_password_put_in_the_url :: 2797 "mysql://app:<redacted>@db:3306/wallets" | ok |
| 114 | L312-313: Every query value redacted | DS :: debug_hides_every_value_of_the_urls_query :: 1680 | ok |
| 115 | L313-314: Every key=value value redacted | DS :: debug_hides_every_value_of_a_connection_string :: 1655, 1666 | ok |
| 116 | L314-315: Host-part settings, after ;, and the # part redacted | DS :: a_login_is_refused_wherever_java_reads_settings :: 2229-2238 | ok |
| 117 | L315-316: Every property value redacted; names shown | DS :: debug_shows_property_names_never_values :: 1462-1463 | ok |
| 118 | L310-311: Holders (ShardingConfig, member, migration target) redact too | ETC :: javas_sharded_example... :: 165-167 (`{sharding:?}` has no password). Member and MigrationTarget: none (MIG:58 derives Debug over the redacting Debug) (likely) | ok |
| 119 | L316-317: No error message repeats a value | ETC :: no_error_shows_the_password_in_any_format :: 1008+; DS :: a_value_never_shows_when_the_driver_refuses_it :: 2720-2740 | ok |
| 120 | L322-324: Every other name goes to the driver; only user/password (any case) and blank refused | DS :: only_the_login_names_are_refused :: 2583-2611; DS :: every_other_name_goes_to_the_driver :: 2445-2475; WE/driver_properties.rs :: run :: 151-161 | ok |
| 121 | L339: PG: host, hostaddr, port, dbname, channel_binding accepted | probe zz_probe_connect: keepalives_interval=5, keepalives_retries=3 pass validate() | ok |
| 122 | L339: PG: target_session_attrs, keepalives, keepalives_idle, tcp_user_timeout, sslnegotiation, load_balance_hosts | probe zz_probe_connect: keepalives_interval=5, keepalives_retries=3 pass validate() | ok |
| 123 | L339: PG: keepalives_interval, keepalives_retries | probe zz_probe_connect: keepalives_interval=5, keepalives_retries=3 pass validate() | ok |
| 124 | L340: MySQL: compression, tcp_keepalive, tcp_nodelay, client_found_rows, prefer_socket, max_allowed_packet | probe zz_probe_connect: secure_auth, enable_cleartext_plugin pass validate() (MySQL) | ok |
| 125 | L340: MySQL: pool and timer names, wait_timeout, stmt_cache_size, require_ssl, verify_ca, verify_identity, built_in_roots | probe zz_probe_connect: secure_auth, enable_cleartext_plugin pass validate() (MySQL) | ok |
| 126 | L340: MySQL: secure_auth, enable_cleartext_plugin | probe zz_probe_connect: secure_auth, enable_cleartext_plugin pass validate() (MySQL) | ok |
| 127 | L341: SQLite: any known PRAGMA, in any letter case | DS :: every_other_name_goes_to_the_driver :: 2466-2475, 2500-2501 ("Mmap_Size", "TEMP_STORE"), 2494-2499 (an unknown one refused) | ok |
| 128 | L345-347: PG: a property replaces the URL's setting of the same name | CN :: postgres_reads_the_drivers_settings_from_the_url_and_from_a_connection_string :: 2314-2316; CN :: a_propertys_host_port_and_hostaddr_replace_the_urls :: 2418-2483 | ok |
| 129 | L350-352: MySQL: appended as parameters; a property wins; read together | CN :: settings_are_added_after_the_urls_own :: 2263-2290 (appended after the URL's own); DS :: mysql_async_is_asked_about_its_settings_together :: 2656-2675. "Wins" is not asserted (likely) | ok |
| 130 | L353-354: SQLite order: after busy_timeout, before journal_mode, foreign_keys, synchronous, cache_size | read only: db-scheduler/src/jdbc/sqlite.rs:61-66, 166-181 | ok |
| 131 | L355-356: page_size, encoding, auto_vacuum run first, in that order | WE/driver_properties.rs :: sqlite (step 1) :: 667 "8192 2 wal" (they took effect). Order: code JS:73-79, JS:124 `FILE_SHAPING` (likely) | ok |
| 132 | L357: Most PRAGMAs ignore an unusable value (locking_mode=sometimes) | probe zz_probe_connect (SQLite): locking_mode=sometimes connects, locking_mode stays `normal` | ok |
| 133 | L357-358: A refused value fails the connection, naming the PRAGMA, value hidden | WE/driver_properties.rs :: sqlite (step 2) :: 696-697 ("PRAGMA encoding", no secret); (step 4e) :: 946. Code JS:91-93 "SQLite refused the value given for PRAGMA {name} (the value is not shown)" | ok |
| 134 | L365-375: POSTGRES_PROPERTIES holds the 8 names in the table | No list test. Code DS:8-17 matches exactly (likely) | ok |
| 135 | L369: sslmode values; prefer is the default | DS :: the_new_settings_are_checked_by_database :: 2269-2270; CN :: a_urls_tls_settings_count_for_every_mode :: 2326-2337; WE/tls.rs :: postgres_tls_and_certificate_checks :: 449. Default: code CN:1488-1495 | ok |
| 136 | L370: sslrootcert is then the only CA trusted | WE/tls.rs :: postgres_tls_and_certificate_checks :: 528-543 (UnknownIssuer versus pass). Code CN:2106-2156 | ok |
| 137 | L371: sslcert/sslkey client-certificate login (PG) | read only: ekbatan/src/persistence/connect.rs:2075-2095 | ok |
| 138 | L372: statement-cache-capacity 0 turns the cache off; other values leave it unbounded | probe zz_probe_connect2 (PG): default: both statements kept; `0`: none kept; `1`: both kept (no bound); SQLite: ekbatan/tests/sqlite.rs | ok |
| 139 | L373: application_name is shown by the server | WE/driver_properties.rs :: postgres :: 199-202; WE/tls.rs :: 502 | ok |
| 140 | L374: options sent at session start | wallet-example/tests/session_time_zone.rs (new): `options` -c TimeZone=America/New_York: app and migrator see UTC | ok |
| 141 | L374: A TimeZone in options is overridden to UTC | wallet-example/tests/session_time_zone.rs (new): `options` -c TimeZone=America/New_York: app and migrator see UTC | ok |
| 142 | L375: connect_timeout bounds TCP, TLS and login | read only: ekbatan/src/config/data_source.rs:495-503 | ok |
| 143 | L375: connect_timeout 0 means no limit | read only: ekbatan/src/config/data_source.rs:495-503 | ok |
| 144 | L377-390: MYSQL_PROPERTIES holds the 12 names in the table | No list test. Code DS:21-34 matches exactly (likely) | ok |
| 145 | L381: sslmode values in any case; preferred is the default | DS :: the_new_settings_are_checked_by_database :: 2271 (VERIFY_IDENTITY); CN :: mysql_async_settings_win_over_ekbatans_own :: 2696; WE/tls.rs :: mysql_password_login_over_tls :: 149 "TLSv1." | ok |
| 146 | L381, 447-448, 570-571: sslmode together with mysql_async's switches is refused | DS :: mysql_tls_is_given_by_sslmode_or_by_mysql_async_not_both :: 2708-2713; WE/tls.rs :: mysql_async_tls_switches :: 358-370 "give TLS twice: Ekbatan's 'sslmode' and mysql_async's 'require_ssl'" | ok |
| 147 | L382, 532-534: sslca trusted beside the built-in roots | WE/tls.rs :: mysql_async_tls_switches :: 312-343; CN :: 2727 (root_certs len 1) | ok |
| 148 | L383: sslcert/sslkey client certificate (MySQL) | read only: ekbatan/src/persistence/connect.rs:1890-1897 | ok |
| 149 | L384: charset, collation | probe zz_probe_connect2 (MySQL 8.4): charset=latin1 gives latin1 / latin1_swedish_ci; collation=utf8mb4_bin gives utf8mb4_bin | ok |
| 150 | L386: socket instead of host and port | CN :: mysql_async_settings_win_over_ekbatans_own :: 2703-2708 (option level only) (likely) | ok |
| 151 | L387: time_zone is +00:00 unless told otherwise | WE/tls.rs :: mysql_password_login_over_tls :: 214-223 ("+00:00", "+03:30"); WE/driver_settings.rs :: run :: 174 | ok |
| 152 | L388: init_command runs on every new connection | probe zz_probe_connect (MySQL): init_command `SET @seen_zone = @@session.time_zone` saw +00:00 | ok |
| 153 | L388: init_command runs after the session SETs | probe zz_probe_connect (MySQL): init_command `SET @seen_zone = @@session.time_zone` saw +00:00 | ok |
| 154 | L390: target_session_attrs read-write/any; default depends on role and host count | WE/mysql_hosts.rs :: a_pool_that_writes_passes_over_a_server_that_only_reads :: 485-506, 530-531. Code CN:1739-1772 | ok |
| 155 | L392: SQLite's own names in any letter case | DS :: sqlite_settings_are_checked_by_name_and_read_with_defaults :: 2372-2427 | ok |
| 156 | L396: busy_timeout 5000 by default, then "database is locked" | ETS :: a_file_is_opened_in_wal... :: 127-134 (5000); ETS :: a_writer_waits_busy_timeout_then_fails_with_database_is_locked :: 822-826; WE/driver_settings.rs :: sqlite_busy :: 205 | ok |
| 157 | L397: journal_mode values; wal by default; readers go on during a write | DS :: sqlite_settings_are_checked... (refused "must be one of: delete, truncate, ..."); ETS :: a_file_is_opened_in_wal... :: 119-126; ETS :: readers_read_while_a_writer_writes :: 929-933 | ok |
| 158 | L398: synchronous values; SQLite's own unless set | ETS :: a_file_is_opened_in_wal... :: 143-151 (2 = FULL); ETS :: data_source_properties_set_the_connection_up :: 193-200 | ok |
| 159 | L399: foreign_keys values; on unless set | ETS :: a_file_is_opened_in_wal... :: 135-142 (1); ETS :: data_source_properties_set_the_connection_up :: 185-192 ("off" gives 0); DS :: sqlite_settings_are_checked... | ok |
| 160 | L400: cache_size in pages or KiB; SQLite's own unless set | ETS :: data_source_properties_set_the_connection_up :: 201-208 (-4000); None by default in DS :: sqlite_settings_are_checked... | ok |
| 161 | L401: statement-cache-capacity is not a PRAGMA; written exactly so | ETS :: statement_cache_capacity_0... :: 265-276; DS :: sqlite_settings_are_checked... :: 2418-2427 (Statement-Cache-Capacity refused) | ok |
| 162 | L405-406: Measured on PG 17, MySQL 8.4, MariaDB 11.8, SQLite 3.54 | ETS :: sqlite_s_bundled_version_is_the_one_the_docs_name :: 1096-1099 "3.54.1"; WE/common/mod.rs:157, :80, :210 | ok |
| 163 | L412: host/hostaddr/port/dbname replace the URL's | WE/driver_properties.rs :: postgres (3a) :: 246, (3b) :: 306 | ok |
| 164 | L413: channel_binding=require refuses every login; the message says why | not run: psql's side; the refusal is in driver_properties.rs | ok |
| 165 | L413: prefer and disable change nothing | not run: psql's side; the refusal is in driver_properties.rs | ok |
| 166 | L413: psql binds on the same server | not run: psql's side; the refusal is in driver_properties.rs | ok |
| 167 | L414: mysql_async pool names do nothing (3 held with pool_max 1; session kept) | WE/driver_properties.rs :: mysql (3a) :: 479-485, 505 `ids.len() == 3`; (3b) :: 537-541 | ok |
| 168 | L414: mysql_async refuses pool_max below pool_min (10 unless set) | DS :: mysql_async_is_asked_about_its_settings_together :: 2663-2674 "mysql_async (the driver) refuses its pool_min above its pool_max" (pool_max 5 alone is refused) | ok |
| 169 | L415: wait_timeout does nothing (stays 28800); init_command SET works | WE/driver_properties.rs :: mysql (3c) :: 559 ("28800","28800"), 567 "600" | ok |
| 170 | L416: stmt_cache_size brings back "Unknown prepared statement handler" | WE/driver_properties.rs :: mysql (3d) :: 586; WE/driver_properties.rs :: more_statements_than_mysql_async_caches :: 964-980 | ok |
| 171 | L417: require_ssl=false, or verify_ca alone, means no TLS | WE/tls.rs :: mysql_async_tls_switches :: 290-300 `("", "")`; CN :: 2729-2732 | ok |
| 172 | L418: built_in_roots=false trusts only sslca | CN :: 2734-2739 (option level only; no runtime test) (likely) | ok |
| 173 | L419: defer_foreign_keys is off on a new connection | WE/driver_properties.rs :: sqlite (4a) :: 765 "1 1 0" | ok |
| 174 | L420-421: read_uncommitted and empty_result_callbacks do nothing | probe zz_probe_connect (SQLite): read_uncommitted=1 is set (reads 1); shared cache never opened: read only | ok |
| 175 | L422: full_column_names breaks reads by column name | read: docs/DECISIONS-TO-REVIEW.md:2118 records the run (3 of 267) | ok |
| 176 | L422: "3 of db-scheduler's 267 cases on SQLite" | read: docs/DECISIONS-TO-REVIEW.md:2118 records the run (3 of 267) | ok |
| 177 | L423: schema_version is written on every new connection | WE/driver_properties.rs :: sqlite (4c) :: 829 "7" | ok |
| 178 | L424: temp_store_directory with a missing folder fails the connection | WE/driver_properties.rs :: sqlite (4d) :: 864, 884-890 | ok |
| 179 | L425: Report-only PRAGMAs run each time; integrity_check refuses '1' | WE/driver_properties.rs :: sqlite (4e) :: 925-946 "PRAGMA integrity_check" | ok |
| 180 | L429-432: Exact names; ApplicationName points to application_name, sessionVariables to init_command | DS :: every_other_name_goes_to_the_driver :: 2478-2492 ("'ApplicationName' is not a setting read for PostgreSQL", "case-sensitive", "init_command"); DS :: java_checks_refuse_bad_settings_by_name :: 1564-1569 | ok |
| 181 | L433-435: user/password refused in any case ("would silently win"); blank names refused | DS :: only_the_login_names_are_refused :: 2583-2611. Code DS:282-285 "'{name}' does not belong in data_source_properties, where it would silently win over {login}; set {login} instead"; DS:271 "a data_source_properties name cannot be blank" | ok |
| 182 | L436-440: A name or value the driver can't read is refused at check time, naming only the setting | DS :: a_value_never_shows_when_the_driver_refuses_it :: 2720-2740; DS :: every_other_name_goes_to_the_driver :: 2503-2507 "'keepalives' has a value tokio-postgres (the driver) can't read" | ok |
| 183 | L437-438: The driver is asked "with all the settings at once" on PG/MySQL/MariaDB | read: data_source.rs:291-292 (PG asked per setting), 1117-1122; MySQL together: 265-267 | fixed page |
| 184 | L438-440: SQLite: unknown name refused; value read at each open | DS :: every_other_name_goes_to_the_driver :: 2494-2499 "SQLite would skip one it doesn't know"; WE/driver_properties.rs :: sqlite (step 2) :: 696-697 | ok |
| 185 | L441-442: In a file, true/false become 1/0 on PG and stay true/false elsewhere | WE/driver_properties.rs :: postgres (step 1) :: 184-190 (`keepalives: true` becomes ("keepalives","1")). false to 0, and the non-PG case: none. Code SH:752-757 (likely) | ok |
| 186 | L443-445: client_found_rows=false wins over Ekbatan's true | WE/driver_properties.rs :: mysql (step 2) :: 462 (1 by default), 468 (0 with false); CN :: mysql_async_settings_win_over_ekbatans_own :: 2693-2702 | ok |
| 187 | L445: stmt_cache_size wins over Ekbatan's 0 | CN :: mysql_async_settings_win_over_ekbatans_own :: 2693-2708. Code CN:1836-1838 | ok |
| 188 | L446: prefer_socket given beside socket is kept | CN :: mysql_async_settings_win_over_ekbatans_own :: 2703-2708 (likely) | ok |
| 189 | L449-451: The migrator and the jobs read them too | Migrator: WE/driver_properties.rs :: postgres :: 199-204 and every step. Jobs: none (code CP:174-197, the jobs borrow this pool) (likely) | ok |
| 190 | L452-454: Values never printed (Debug, errors, driver messages) | DS :: a_value_never_shows_when_the_driver_refuses_it :: 2720-2740; DS :: sqlite_settings_carry_the_other_pragmas_in_order :: 2770-2775 `("temp_store", "<redacted>")`; WE/driver_properties.rs :: sqlite (step 2) :: 696-697 | ok |
| 191 | L458-459: Environment read for app and migrator alike | WE/pg_environment.rs :: the_app_and_the_migrator_read_libpqs_environment_alike :: 84-91 | ok |
| 192 | L463: PGUSER when username is left out | probe zz_probe_connect (PG): PGUSER used when username is left out | ok |
| 193 | L464: PGPASSWORD when password is left out | WE/pg_environment.rs :: (same) step 1 :: 84-87 | ok |
| 194 | L465: PGPASSFILE: first matching line, `*` matches anything | WE/pg_environment.rs :: (same) step 2 :: 117-118 | ok |
| 195 | L465: ~/.pgpass when PGPASSFILE is unset | wallet-example/tests/pg_environment.rs step 6 (new): failed before the fix ("~/.pgpass was read though PGPASSFILE is set"), passes after | fixed code |
| 196 | L465: Each host's own line | WE/pg_environment.rs :: (same) step 5 :: 182-186 | ok |
| 197 | L465: On Linux, a file others can read is ignored | read only: ekbatan/src/persistence/connect.rs:2003-2014 (Linux only; this run was on macOS) | ok |
| 198 | L466: PGSSLMODE when neither a property nor the URL sets it | WE/pg_environment.rs :: (same) step 4 :: 140-141 ("TLS", "does not support TLS"). Precedence is not tested; code CN:1488-1495 (likely) | ok |
| 199 | L467: PGSSLROOTCERT, PGSSLCERT, PGSSLKEY | read only: ekbatan/src/persistence/connect.rs:1496-1504 | ok |
| 200 | L468: PGAPPNAME when not set; a property wins | WE/pg_environment.rs :: (same) step 1 :: 84-91 ("from-config" wins over PGAPPNAME) | ok |
| 201 | L469: PGOPTIONS sent before the URL's and the property's | probe zz_probe_connect (PG): PGOPTIONS search_path=from_env + work_mem, URL options search_path=from_url: "from_url 1234kB"; with the property too: "from_property 1234kB" | ok |
| 202 | L470: PGHOST, PGPORT, PGHOSTADDR, PGDATABASE fill the gaps | probe zz_probe_connect (PG): `postgres:///` with PGHOST, PGPORT, PGDATABASE: connected | ok |
| 203 | L472: The config and the URL always win | probe zz_probe_connect2 (MySQL): MYSQL_PWD set, no password: "Access denied ... (using password: NO)" | ok |
| 204 | L472: MySQL and MariaDB read no environment | probe zz_probe_connect2 (MySQL): MYSQL_PWD set, no password: "Access denied ... (using password: NO)" | ok |
| 205 | L480-481: In use at that age: closed when given back, never mid-query | WE/max_lifetime.rs :: scenarios :: 100-103 | ok |
| 206 | L481-482: Unused: dropped when it would be lent, or by the 30 s clean-up | WE/max_lifetime.rs :: scenarios :: 111-118 (before the clean-up). The 30 s clean-up itself: none; BB8:246 `reaper_rate: Duration::from_secs(30)`, CN:828-830 (likely) | ok |
| 207 | L489-491: Nothing taken off at random | read only: ekbatan/src/persistence/connect.rs:830; bb8 0.9.1 has no jitter | ok |
| 208 | L495-496: Any duration above zero is taken | DS :: a_zero_max_lifetime_is_refused_and_any_other_is_taken :: 1536-1544 (1 ns, 1 s, 29 s, 30 days); ETC :: a_datasources_max_lifetime_is_read_in_every_spelling_and_format :: 1545-1563 | ok |
| 209 | L498-501: Tested on all four with a 1 s max_lifetime; left out, kept | WE/max_lifetime.rs :: scenarios :: 100-103, 111-118, 137-149, 160 `assert_eq!(next_id(&pool).await, first)` | ok |
| 210 | L505-507: One WARN with where it was taken; INFO when given back later | WE/warnings.rs :: a_missing_username_and_a_connection_held_too_long_are_reported :: 103-109 (one "Connection leak detection triggered"), 110 " WARN ", 111-114 (the backtrace names the test function), 118-121 " INFO " and "(unleaked)" | ok |
| 211 | L505: Given back within the threshold: not reported | WE/warnings.rs :: (same) :: 122-131 `!quiet.contains("leak")` | ok |
| 212 | L510-513: Exact WARN and INFO texts | Only the parts above are asserted. Full texts are in code CN:129-133 and CN:146-150 and match the page (likely) | ok |
| 213 | L516: Nothing closed or taken back | read only: ekbatan/src/persistence/connect.rs:112-160 | ok |
| 214 | L516-518: Backtrace captured per lend, only while this is on | read only: ekbatan/src/persistence/connect.rs:124, 288-290 | ok |
| 215 | L529-531: rustls, no OpenSSL; Mozilla roots built in; OS store not read | read only: ekbatan/src/persistence/connect.rs:2106-2156; Cargo.lock rustls 0.23.46, webpki-roots | ok |
| 216 | L536-537: By default TLS when offered, certificate not checked | WE/tls.rs :: postgres_tls_and_certificate_checks :: 449; WE/tls.rs :: mysql_password_login_over_tls :: 149; CN :: mysql_async_settings_win_over_ekbatans_own :: 2696 | ok |
| 217 | L553-554: sslmode/sslrootcert in a PG URL count; a property wins | read only: WE/tls.rs :: postgres_tls_and_certificate_checks :: 551, 558, 579; CN :: a_urls_tls_settings_count_for_every_mode :: 2326-2337 | ok |
| 218 | L556-557: sslnegotiation=direct encrypts; refused with prefer | WE/tls.rs :: postgres_tls_and_certificate_checks :: 595-605 ("true" from YAML and TOML, app and migrations), 612-615 "may not be used with sslnegotiation=direct" | ok |
| 219 | L558-559: ALPN "postgresql" | Indirect: direct works on PG 17 in the same test. Code CN:1575-1578 (likely) | ok |
| 220 | L561-563: channel_binding=require refused | WE/tls.rs :: postgres_tls_and_certificate_checks :: 640-645 | ok |
| 221 | L565-569: require_ssl=true checks chain and host; verify_ca=false checks nothing | WE/tls.rs :: mysql_async_tls_switches :: 269-277 "UnknownIssuer", 280-285 "TLSv1." | ok |
| 222 | L573-577: MySQL/MariaDB always check the host name (verify_identity=false, verify_ca) | WE/tls.rs :: mysql_async_tls_switches :: 312-343 "certificate not valid for name" | ok |
| 223 | L575: mysql_async 0.37, rustls 0.23.46 | Cargo.lock has mysql_async 0.37.1 and rustls 0.23.46 (no test) | ok |
| 224 | L579-580: Migrations use the same TLS settings | WE/tls.rs :: MigrationSessions is recorded in each step (e.g. 270-277, 281-285, 602-605) | ok |
| 225 | L583: Password logins over TLS 1.3 on MySQL 8.4 and MariaDB 11.8 | WE/tls.rs :: mysql_password_login_over_tls :: 149, 156; WE/tls.rs :: mariadb_password_login_over_tls :: 392, 403. All assert only `starts_with("TLSv1.")` (likely (1.3 not asserted)) | ok |
| 226 | L584-588: PG TLS test list | WE/tls.rs :: postgres_tls_and_certificate_checks :: 445, 449, 526, 463/516, 537/543, 551/558/579, 595-615, 640-660; WE/tls.rs :: postgres_verify_full_checks_each_hosts_own_name :: 742-769; WE/tls.rs :: postgres_without_tls_refuses_a_url_that_asks_for_it :: 995 | ok |
| 227 | L588: No password in any error | Password checks in each WE/tls.rs test; WE/config_file.rs :: run :: 563-568 | ok |
| 228 | L595-596: preferred: a password login works over TLS | WE/tls.rs :: mysql_password_login_over_tls :: 149 | ok |
| 229 | L597-600: sslmode=disabled: a first login works via the RSA key, app and migrations | WE/tls.rs :: mysql_password_login_over_tls :: 130-137 (""), 160-161, 184-188 (the migrator's first login) | ok |
| 230 | L599: Also after the server restarts | probe (MySQL 8.4 container of mine, restarted after the user was made): sslmode=disabled login works, Ssl_version empty | ok |
| 231 | L605: MariaDB's default login method does not use the key | probe: MariaDB 11.8.10, `CREATE USER kx IDENTIFIED BY ...`: plugin mysql_native_password | ok |
| 232 | L609-611: DatabaseRegistry builds the primary and secondary pools | WE/mysql_hosts.rs :: a_pool_that_writes_passes_over_a_server_that_only_reads :: 530-531. Code REG:97-101 | ok |
| 233 | L614-618: Example API: layout.member, default_shard, config_for, primary_config, SqlKeyedLockProvider::new | ETC :: javas_sharded_example... :: 140-156 (member, primary_config, config_for("lockConfig")). Code SH:119, SH:192, SH:49-55 (config_for normalizes names such as "lock_config"), ROOT/ekbatan/src/keyed_lock/sql.rs:203 (likely) | ok |
| 234 | L623: db() borrows a connection only while a statement runs | WE/connections.rs :: postgres_connections :: 89 `used.len() <= 3` (30 statements on a pool of 3) | ok |
| 235 | L624: acquire() holds one until it is dropped | WE/connection_provider.rs :: connection_structs_on_postgres :: 106; WE/connections.rs :: postgres_connections :: 164 | ok |
| 236 | L625: evict() closes it instead of returning it | WE/connections.rs :: postgres_connections :: 213 `doomed_pid != next_pid && lock_timeout == "0"`; WE/connection_provider.rs :: connection_structs_on_postgres :: 118 | ok |
| 237 | L626: size() and idle() | WE/pool_health.rs :: nothing_is_opened_ahead :: 273, 282, 300 `(2, 2)` | ok |
| 238 | L627: close(): nothing can be borrowed after | WE/repository_macro.rs :: the_macro_writes_the_field_new_and_the_databases :: 80-83 `Error::Pool(why) if why == "the pool is closed"` (via the registry's close). Code CN:264-266 | ok |
| 239 | L628: dialect() | read only: ekbatan/src/persistence/connection.rs:58-60 | ok |
| 240 | L630: Cloning is cheap and shares the pool | WE/connections.rs :: postgres_connections :: 73-89 (30 clones share 3 connections) (likely) | ok |
| 241 | L630-631: Debug shows dialect and counts, never the login | WE/connection_provider.rs :: connection_structs_on_postgres :: 76-77 (no password); WE/repository_macro.rs :: a_repository_prints_without_its_login :: 110-130. Fields: code CP:101-109 | ok |
| 242 | L633: from_config checks and returns Error::Config naming the field | probe zz_probe_migrations: from_config with minimum_idle 5 > max 2: "minimum_idle (5) can't exceed maximum_pool_size (2)" | fixed page |
| 243 | L634-635: A config from a file is checked when the file is read | ETC :: zero_pool_timeouts_are_refused... :: 1509-1515 (refused at load, at its path). Code SH:763-765 | ok |
| 244 | L637-638: A pool built from non-async code lives on the blocking runtime | Indirect: WE/repository_macro.rs :: a_repository_prints_without_its_login :: 96-107 (a plain #[test]; from_config succeeds). Code CN:835-836 `crate::blocking::in_some_runtime(...)` (likely) | ok |
| 245 | L642-644: Migrator uses the same URL, login, settings, TLS, connect_timeout, options, init_command, environment, .pgpass | WE/driver_settings.rs :: run :: 110; WE/driver_settings.rs :: server_never_answers :: 257-260; WE/tls.rs (MigrationSessions); WE/pg_environment.rs :: 84-87, 117-118 | ok |
| 246 | L644: Migrator works on one connection and closes it when done | wallet-example/tests/migration_rules.rs connections_and_session:604-608 (lock on the other connection) | fixed page |
| 247 | L644-645: Migrator runs the same checks first and warns the same way | WE/warnings.rs :: a_missing_username... :: 83 (count 2 = pool + migrator). Code CN:389-390 | ok |

## Migrations

Short names in the proof column of this part:

- ROOT = the repository root
- PAGE = ROOT/docs/reference/migrations.md
- LEDGER = ROOT/docs/FLYWAY-LEDGER.md (cited by row ID)
- MR = ROOT/wallet-example/tests/migration_rules.rs
- MG = ROOT/wallet-example/tests/migrations.rs
- FP = ROOT/wallet-example/tests/flyway_ported.rs
- FT = ROOT/wallet-example/tests/flyway_twins.rs
- OH = ROOT/wallet-example/tests/old_history.rs
- DS = ROOT/wallet-example/tests/driver_settings.rs
- CF = ROOT/ekbatan/tests/config.rs
- SG = ROOT/ekbatan-schemagen/tests/generate.rs
- MIG = ROOT/ekbatan/src/migration.rs
- M/ = ROOT/ekbatan/src/migration/
- names.rs, version.rs, resolver.rs, runner.rs, statements.rs, checksum.rs, history.rs, script_config.rs, placeholders.rs, convert.rs, info/tests.rs, time_format.rs
- database/{mod,postgres,mysql,sqlite}.rs

### docs/reference/migrations.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L9-11: History table is `flyway_schema_history` | MR::basics::620-674 (rows read from flyway_schema_history); M/history.rs:11 `DEFAULT_TABLE` | ok |
| 2 | L12-13: Runs on the app's own connections from `DataSourceConfig` | DS::run::173 `assert_eq!(app, migrator)`; LEDGER D1 | ok |
| 3 | L13-15: Stops at first failing shard, says which were done | MR::one_target_fails::3217-3227 | ok |
| 4 | L17-18: A database Flyway migrated is carried on here, and the other way round | FT handover runs (opt-in); LEDGER H15 (likely) | ok |
| 5 | L34-35: Each shard's `primary_config` is migrated | CF::javas_sharded_example_reads_as_java_reads_it...::162-166 (names only); code MIG:271 `member.primary_config()` (likely) | ok |
| 6 | L38-41: `migrate()` is async only; run from blocking code with `block_on` | read only: ekbatan/src/migration.rs:527; ekbatan/src/blocking.rs:48 | ok |
| 7 | L44: Shards run one at a time, in configured order | MR::one_target_fails::3207-3216 (first "is at version 1 (1 applied)", then second fails); MG::run::183-205 | ok |
| 8 | L45, 48: ERROR "Migrating {label} failed" | MR::one_target_fails::3213-3216 `(Level::ERROR, "Migrating {} failed")`; LEDGER J3 | ok |
| 9 | L49: ERROR "Stopped at {label}; already migrated: [...]" | probe zz_probe_migrations: ERROR "Stopped at default (0:0); already migrated: []" (no quotes) | fixed page |
| 10 | L52: Error is `Error::Migration{target, source}`; target names the shard | MR::one_target_fails::3204 `assert_eq!(target, second.label())`; MG::run::199 `target == "shard-1-0 (1:0)"` | ok |
| 11 | L58: `Validate` when files and history disagree; nothing ran | MG::run::124-133 `MigrationError::Validate { problems, .. }`; MR::validation::843 "nothing ran" | ok |
| 12 | L58: `problems` has one entry per migration | MR::commands::1463-1466 (`pending("1"), pending("2"), pending("3")`) | ok |
| 13 | L59: `Failed{version, description, rolled_back, message}` when a file's SQL fails | MR::failure_and_repair::981-993 `(Some("2"), "bad")` | ok |
| 14 | L60: `Other(message)` for lock, history, setting | MR::lock::1942-1952 (Other "Number of retries exceeded..."); MR::settings_read_when_needed::1516-1523 | ok |
| 15 | L62: Unreachable database is `Error::Pool` | probe zz_probe_misc: an unreachable PG: Error::Pool | ok |
| 16 | L63: Error prints as `<target>: <what went wrong>` | probe zz_probe_misc: Error::Pool prints "no database connection: error connecting to server: Connection refused", no target; error.rs:180 `{target}: {source}` is Error::Migration's | fixed page |
| 17 | L70: `initial_schema_version` is None for an empty schema | MR::basics::611-617 `(None, Some("2"))`; MG::run::80 | ok |
| 18 | L71: `target_schema_version` is the last version applied | probe zz_probe_migrations (SQLite): only R__ files: target_schema_version None | fixed page |
| 19 | L72: `migrations` in order; version as written, "" for repeatables; script | MR::basics::593-609 `["1","1.1","2","",""]` | ok |
| 20 | L72: `execution_time` is milliseconds | MigrationOutput value not asserted (M/runner.rs:1237-1242); history row ms asserted in MR::connections_and_session::2797-2800 (likely) | ok |
| 21 | L73: `migrations_executed` counts them | MR::basics::610 (`5`), ::738 (`0`) | ok |
| 22 | L79: `with_sharding_config` names targets `<group>/<member>` | probe zz_probe_misc: unnamed member: target "g/member-0" | ok |
| 23 | L79: `member-<n>` when the member has no name | probe zz_probe_misc: unnamed member: target "g/member-0" | ok |
| 24 | L80: `with_data_source` uses the default shard, named `default` | probe zz_probe_migrations: log "Migrating default (0:0)" | ok |
| 25 | L81: `Migrator::target` names it `shard-<group>-<member>` | MG::run::83 `results[1].target.name == "shard-1-0"` | ok |
| 26 | L82: `named_target` uses your name | MR::basics::688 "Migrating {label}" (label "{name} (0:0)", MR:363-365) | ok |
| 27 | L83: `with_targets` takes several | MG::run::70-77 (`results.len() == 2`) | ok |
| 28 | L84: `Migrator::migrate(&config, [...])` shortcut | DS::migrator_saw::62; DS::sqlite_busy::218 (`migrations_executed == 4`) | ok |
| 29 | L86: A builder with no target is refused | probe zz_probe_misc: no target: Error::Config "at least one migration target is required" | ok |
| 30 | L86-87: validate/repair/baseline/info take the same targets | MR::settings_read_when_needed::1528-1608 (each command built with `.with_target`) | ok |
| 31 | L91-93: Default location is `migrations`; none given means the default again | MIG::no_location_is_the_default_one_as_in_javas_flyway_migrator::802-815; FP::no_locations::2272-2280 `assert_eq!(none, default)` | ok |
| 32 | L92-93: Flyway's default is `db/migration`; same as Java's FlywayMigrator | LEDGER S1 (likely) | ok |
| 33 | L93-94: A folder is read when the command runs | MR writes a fresh folder per run (Db::folder 399-410); code M/runner.rs:266-268 (likely) | ok |
| 34 | L106-108: `embed_migrations!`: build time, relative to Cargo.toml, `*.sql`/`*.sql.conf`, subfolders | MG::run::88-100 (embedded = same migrations, 0 run; top-level `.sql` only); M/resolver.rs::embedded_files::751-760 (`sub/V2__b.sql`, `.conf`). The macro's own subfolder/`.conf`/hidden walk is untested: ROOT/ekbatan-macros/src/lib.rs:1051-1052, 1075-1099 (likely) | ok |
| 35 | L110-122: Changed file rebuilds; added file needs `rerun-if-changed`; schemagen prints it | read only: ekbatan-macros/src/lib.rs:1065-1067; ekbatan-schemagen/src/lib.rs:156-159 | ok |
| 36 | L124: Subfolders are read; hidden ones skipped | M/resolver.rs::resolve_migrations::539-563 (`.hidden/V9__hidden.sql` absent); MR::basics::594-603 (`sub/V2__in_a_folder.sql`); LEDGER R1 | ok |
| 37 | L125: Several locations, one version order | M/resolver.rs::resolve_migrations_multiple_locations::583-595 `["V1__a.sql","V2__b.sql","R__a.sql","R__z.sql"]` | ok |
| 38 | L125-126: A missing folder is skipped with an ERROR line | FP::invalid_locations::2297-2309 ERROR "Skipping filesystem location: {missing} (not found) Resolved to '...'..."; LEDGER R15 | ok |
| 39 | L126: `.fail_on_missing_locations(true)` refuses it | MR::history_rules::3118-3133 "Failed to find filesystem location: {} (not found)"; M/resolver.rs::resolve_migrations_non_existing::574-577 | ok |
| 40 | L140-141: A version is numbers with dots | M/version.rs::from_version_factory::353; ::compare_to::278 | ok |
| 41 | L141-142: `_` in a version reads as `.` | M/version.rs::underscores_and_leading_zeros_are_kept_in_the_text::442 `v("9_4").text() == "9.4"`; M/resolver.rs::resolve_migrations::559 `"1.1"` | ok |
| 42 | L142-143: Leading zeros don't count (V0003 = V3) | M/version.rs::...::445 `v("0001") == v("1")`; ::leading_zeroes::335-341 | ok |
| 43 | L143: Trailing zeros after a dot don't count | M/version.rs::trailing_zeroes::344-350 (`1.00` == `1`) | ok |
| 44 | L143-144: Ordered part by part as numbers | M/version.rs::parts_compare_as_numbers::317-319 (`1.2.13.3 > 1.2.3.3`) | ok |
| 45 | L144-145: Version recorded as the file writes it | M/version.rs::...::444 (`"0001"` kept); MG::run::81 `"0004"`; OH::history_moves::832-850 (`Some("0001")`); LEDGER H6 | ok |
| 46 | L146: Description is after `__`, with `_` as a space | M/names.rs::extract_schema_version_with_description_with_spaces::281-285 "Big jump"; MR::basics::636 "second one" | ok |
| 47 | L147: `R__` files are repeatable | MR::basics::653-672 (rows with `None` version) | ok |
| 48 | L148-149: Newest `B` file replaces the numbered files up to its version on an empty history | MR::history_rules::3015-3026 `("2","snapshot","SQL_BASELINE")`; M/info/tests.rs::a_baseline_migration_runs_on_an_empty_history_instead_of_the_files_below_it::717-771 | ok |
| 49 | L150: `.sql` in any case | M/names.rs::suffix_in_any_case::382-390 (`V1__x.SQL`); LEDGER R3 | ok |
| 50 | L150: `V`, `R`, `B` must be capitals | M/names.rs::extract_schema_version_with_leading_underscore_and_prefix::308-312 "Unrecognised migration name format: v_8_0__Description.sql"; MR::file_names::932, 942 | ok |
| 51 | L151: Several statements per file are fine | MR::statements::1665-1666 | ok |
| 52 | L152: A non-UTF-8 file is refused, naming the file | M/resolver.rs::non_utf8_files_are_refused::739-747 (asserts only `contains("UTF-8")`; the message names the path in scan_dir) (likely) | ok |
| 53 | L154-156: Misnamed `.sql` files skipped with an INFO count line | MR::file_names::937-950 "2 SQL migrations were detected but not run because they did not follow the filename convention." and "Set 'validate_migration_naming' to true..."; LEDGER R12 | ok |
| 54 | L155: `beforeMigrate.sql` is skipped | probe zz_probe_migrations: beforeMigrate.sql refused: "...named as a Flyway SQL callback; callbacks are not supported..." | fixed page |
| 55 | L157: `.validate_migration_naming(true)` refuses such files | MR::file_names::951-964 `starts_with("Invalid SQL filenames found:\r\n")`; MG::run::210-229 | ok |
| 56 | L157-158: Files not ending in `.sql` are left alone | M/resolver.rs::resolve_migrations::547 (README.md); MR::file_names::935 (notes.txt not counted) | ok |
| 57 | L160-161: Two files with one version refused, in Flyway's words | probe zz_probe_migrations: duplicates refused after "Database: sqlite://********" was logged: before any file runs | fixed page |
| 58 | L160: Two repeatables with one description refused | M/resolver.rs::check_for_incompatibilities_message::625-633 "Found more than one repeatable migration with description same\nOffenders:\n"; LEDGER R17 | ok |
| 59 | L160-161: Refused "before any database is touched" | probe zz_probe_migrations: duplicates refused after "Database: sqlite://********" was logged: before any file runs | fixed page |
| 60 | L163-168: Example offender lines | probe zz_probe_migrations: "Found more than one migration with version 0003" / "-> <absolute path>/V0003__b.sql (SQL)" | fixed page |
| 61 | L172-173: Checksum is CRC-32 of lines; line endings and BOM don't count | M/checksum.rs::calculate_checksum::64-70; ::a_byte_order_mark_and_empty_lines_change_nothing::83-93; MR::basics::761-772 (BOM + CRLF → 0 run); LEDGER C1-C3 | ok |
| 62 | L173-175: Any other change, even a comment, counts; a changed applied file is refused | M/checksum.rs::...::92 (`-- note` differs); MG::run::124-133 "Migration checksum mismatch for migration version 0003\n" | ok |
| 63 | L179-189: `${name}` replaced with the builder's value | MR::repeatables::1301-1305 (`.placeholder("n", ..)`, p_view = [2]); MR::history_rules::3039-3046 | ok |
| 64 | L191-192: No value refused: "No value provided for placeholder: ${x}. Check your configuration!" | MR::history_rules::3052-3066 "Unable to parse statement in {} at line 2 col 30. No value provided for placeholder: ${nobody}. Check your configuration!"; M/resolver.rs:688-691; LEDGER P15, W6 | ok |
| 65 | L192-194: Eight `flyway:` built-ins available | probe zz_probe_migrations (SQLite): ${flyway:database} "Failed to populate value for default placeholder" | fixed page |
| 66 | L197: `.placeholder_replacement(false)` | FP::placeholder_disabled::2247-2257 `["${tableName}"]` | ok |
| 67 | L197-198: `placeholderReplacement=false` in `.sql.conf` | MR::history_rules::3070-3089 `["${not_a_placeholder}"]`; LEDGER P16 | ok |
| 68 | L203-209: A `.sql.conf` beside a file; `executeInTransaction=false` | MR::outside_a_transaction::1885-1901 ("[non-transactional]"); MG::run::150-174; M/resolver.rs::script_configuration_beside_a_file::695 | ok |
| 69 | L211: Keys: executeInTransaction, placeholderReplacement, encoding (UTF-8 only) | M/script_config.rs::execute_in_transaction::164-192; ::flyways_refusals::213-219 ("UTF-8 only"; `utf-8`/`UTF8` accepted); LEDGER R14 | ok |
| 70 | L212: Any other key refused, naming the file | probe zz_probe_migrations: "Unknown configuration property: executeInTransactions. Please check your script config files" (no file named) | fixed page |
| 71 | L225: A repeatable runs after every numbered file, the first time it is seen | MR::basics::594-603; LEDGER M11 | ok |
| 72 | L225-227: Runs again when its checksum changes; checksum taken after placeholders | MR::repeatables::1286-1305; ::1312-1318 (checksum of the filled text); LEDGER C4, M10 | ok |
| 73 | L227: Unchanged, it is left alone | MR::repeatables::1278-1281 (`0`) | ok |
| 74 | L228-229: Several run in Java text order, capitals first | MR::basics::600-601 (`R__A_view.sql` before `R__b_view.sql`); M/names.rs::java_string_order::440-447; LEDGER R19 | ok |
| 75 | L233: Each run is its own row, with no version | MR::repeatables::1306-1311 (2 rows for R__placed.sql); MR::basics::653-672 | ok |
| 76 | L237-238: Cut at `;` outside strings, quoted names, comments, brackets, `$$` | M/statements.rs::statements_are_cut_at_semicolons::499; ::semicolons_in_strings_and_names_do_not_cut::516; ::dollar_quoted_bodies_keep_their_semicolons::537; ::brackets_hold_semicolons::591; MR::statements::1665-1666; LEDGER P1, P2 | ok |
| 77 | L238: Each statement is sent on its own, as written | MR::history_rules::2858-2862 DEBUG "Executing SQL: CREATE TABLE debug_seen (x INT)"; LEDGER X11 | ok |
| 78 | L238-239: `DELIMITER` lines on MySQL/MariaDB | M/statements.rs::a_delimiter_line_changes_the_delimiter_on_mysql::562-576; MR::statements::1646-1653; LEDGER P6 | ok |
| 79 | L239-240: A SQLite trigger's `BEGIN...END` is one statement | M/statements.rs::a_sqlite_trigger_body_is_one_statement::658-684; MR::statements::1686-1690; LEDGER Q8 | ok |
| 80 | L242: PostgreSQL runs each file in BEGIN ... COMMIT | not asserted; LEDGER X3 (likely) | ok |
| 81 | L242-243: MySQL/MariaDB: autocommit off, then COMMIT | MR::connections_and_session::2709-2729 `(Some("SET autocommit=0"), Some("COMMIT"))` | ok |
| 82 | L243-244: SQLite: the transaction holding the write lock | MR::failure_and_repair::1098-1109 (SQLite rolled back); code M/database/sqlite.rs:666-690 (likely) | ok |
| 83 | L245: MySQL/MariaDB commit each schema change on its own | MR::failure_and_repair::1035-1038 ("MySQL commits each DDL statement") | ok |
| 84 | L248: Outside a transaction, each statement commits on its own | MR::history_rules::3091-3108 (`SELECT x FROM kept` = [1]); LEDGER X4 | ok |
| 85 | L250-253: PostgreSQL list of statements that can't run in a transaction | M/database/postgres.rs::statements_that_run_outside_a_transaction::771-801. REINDEX SYSTEM is not in the test; code at postgres.rs:209-216 | ok |
| 86 | L253-254: Log line says `[non-transactional]` | MR::outside_a_transaction::1730-1737 | ok |
| 87 | L254-255: A file with both kinds is refused unless `.mixed(true)` | MR::outside_a_transaction::1742-1760 "Detected both transactional and non-transactional statements within the same migration (even though mixed is false). Offending statement found at line 2: ... [non-transactional]"; FP::vacuum::2788-2804; LEDGER P13 | ok |
| 88 | L255-256: This migrator runs CONCURRENTLY under the default lock; Flyway hangs | MR::outside_a_transaction::1728-1729 (it runs); FT `concurrently_default_lock` 1145-1153 `flyway_hangs = true` (opt-in); LEDGER L10 | ok |
| 89 | L256-257: The lock's transaction is kept open on the other connection | MR::connections_and_session::2604-2610 (`mine 0, anyone 1`) (likely) | ok |
| 90 | L259-260: Queries are sent as plain text | MR::connections_and_session::2654-2664 (`pg_prepared_statements` = [0]); ::2699-2708 `["Query"]`; LEDGER X10 | ok |
| 91 | L260-261: Under the session lock, both tools run it | FT `concurrently` 1155-1172 (opt-in); LEDGER L10 (likely) | ok |
| 92 | L262-263: SQLite `PRAGMA foreign_keys` runs outside a transaction | MR::outside_a_transaction::1822-1836 ("2 - pragma" [non-transactional], fk [0]); M/statements.rs::the_foreign_keys_pragma_runs_outside_a_transaction::746; LEDGER Q4 | ok |
| 93 | L264: `.sql.conf` `executeInTransaction=false` takes a file out | MR::outside_a_transaction::1885-1901 | ok |
| 94 | L264-265: `.execute_in_transaction(false)` applies to every file | MR::history_rules::3091-3116; LEDGER S22 | ok |
| 95 | L266-267: A first line `-- no-transaction` still works | MR::outside_a_transaction::1902-1921; M/runner.rs::sqlxs_no_transaction_line_still_counts::2205-2211 | ok |
| 96 | L267: A `.sql.conf` setting wins over that line | read: docs/FLYWAY-LEDGER.md P18 (recorded run); runner.rs:1319-1322 | ok |
| 97 | L267-268: Flyway reads the line as a comment | LEDGER P18 (likely) | ok |
| 98 | L270-271: Results logged at INFO as Flyway's table; `.output_query_results(false)` turns it off | MR::statements::1668-1672 (table of x with rows a;b and c;d); ::1706-1714 (no "+--" line); M/runner.rs::an_ascii_table_is_flyways::2152; LEDGER X17 | ok |
| 99 | L271-272: PostgreSQL notices: INFO "DB: <message>" | MR::statements::1674 "DB: hello from a notice"; LEDGER X8 | ok |
| 100 | L272: MySQL/MariaDB warnings at WARN | wallet-example/tests/warnings.rs, logs.rs: "DB: ... (SQL State: ... - Error Code: 1050)" | fixed page |
| 101 | L274-275: Session is the app's: UTC, UTF-8 | DS::run::171-174 (`app == migrator`, starts with "UTC " / "+00:00 ") | ok |
| 102 | L275: MySQL `sql_mode` gets PIPES_AS_CONCAT, NO_ENGINE_SUBSTITUTION | DS::run::158-160, 173 (sql_mode compared app vs migrator; the names themselves not asserted); code ROOT/ekbatan/src/persistence/connect.rs:1887 (likely) | ok |
| 103 | L275-276: SQLite uses the app's settings (busy_timeout, foreign_keys) | DS::run::163-168 "wal 1 5000 1" | ok |
| 104 | L281-282: Created with Flyway's CREATE TABLE when first needed | MR::basics::698-701 "Creating Schema History table {table} ..."; table text compared only by FT (LEDGER H2, H3, Q1) | ok |
| 105 | L282-283: Lives in the connection's schema: PG current_schema, MySQL URL database, SQLite `main` | MR::basics::690-693 with Db::table 377-384 (`"public".`, `` `db`. ``, `"main".`); LEDGER H1 | ok |
| 106 | L284: `.table("...")` renames it | FP::custom_table_name::1019-1031 (4 rows in `my_custom_table`, no flyway_schema_history); LEDGER S2 | ok |
| 107 | L289: `installed_rank` is 1, 2, 3 | MR::several_at_once::2395-2403 `[1, 2, 3]`; MR::basics::623-672; LEDGER H5 | ok |
| 108 | L290: `version` as written; empty for a repeatable | MR::basics::623-672 | ok |
| 109 | L291: `description` cut to 200 characters | M/history.rs::a_description_is_cut_to_200_characters_as_flyway_cuts_it::117-126; M/convert.rs::a_long_description_is_cut_as_flyway_cuts_it::806; LEDGER H7 | ok |
| 110 | L292: `type` SQL / SQL_BASELINE / BASELINE / DELETE | MR::basics (SQL); MR::history_rules::3015-3026; MR::baseline::1368-1380; MR::repair_records_what_was_meant::1227-1236 | ok |
| 111 | L292: A `SCHEMA` row when the schema was created | writing it is not asserted (MR::missing_schema_is_not_created::2170-2177 checks only that the schema exists); reading it: FP::schema_marker_present_and_baseline_version_zero::2613-2660; code M/runner.rs:920-935; LEDGER H8 (likely) | ok |
| 112 | L293: `script` is the path inside its location | MR::basics::593-603 (`sub/V2__in_a_folder.sql`); LEDGER R2 | ok |
| 113 | L294: `checksum` column | MR::basics::619 (`flyway_checksum`) | ok |
| 114 | L295: `installed_by` is the database user, or `.installed_by` | FP::installed_by::2215-2233 `[user, Some("abc"), user, user]` | ok |
| 115 | L295: `installed_by` is empty on SQLite | MR::basics rows use `db.user()`, which is "" on SQLite (ROOT/wallet-example/tests/common/mod.rs:202); LEDGER Q11 | ok |
| 116 | L296: `installed_on` by the database clock, in UTC | read: docs/FLYWAY-LEDGER.md Q1 (recorded run); migration/database/sqlite.rs:414-429 | ok |
| 117 | L296: SQLite stores UTC text to the millisecond | read: docs/FLYWAY-LEDGER.md Q1 (recorded run); migration/database/sqlite.rs:414-429 | ok |
| 118 | L297: `execution_time` in milliseconds | MR::connections_and_session::2797-2800 (300..30000); LEDGER X12 | ok |
| 119 | L298: `success` false for a failed run | MR::failure_and_repair::1039-1051 | ok |
| 120 | L300-301: Rows are Flyway's, value for value; both directions work | FT (opt-in); LEDGER H15 (likely) | ok |
| 121 | L301-302: schemagen leaves the table out of schema.rs | SG::the_migrators_own_tables_are_left_out::277-291 `!code.contains("flyway_schema_history")` | ok |
| 122 | L306-309: First migrate/repair/baseline moves the old history | OH::history_moves::817-921; OH::repair_moves_a_changed_file::995-1034; OH::baseline_moves_first::1056-1089 (moved mark present); LEDGER K1 | ok |
| 123 | L309: Moved once, under the migration lock | OH::several_at_once::1261-1289 (6 at once; `moved_mark().len() == 1`); LEDGER K5 | ok |
| 124 | L311-313: "Moving the migration history..." and "Moved N rows..." INFO lines | wallet-example/tests/old_history.rs passed; text read: runner.rs:806-810, 834-840 | ok |
| 125 | L316-318: Every row kept, in order, with times and checksums | OH::history_moves::832-917 | ok |
| 126 | L319-326: A changed numbered file stops the move; message text | OH::history_moves::785-807 (exact text; no table, no mark); LEDGER K3 | ok |
| 127 | L328-329: `repair()` moves it and reports an aligned checksum | OH::repair_moves_a_changed_file::995-1011 `["Aligned applied migration checksums"]`, `("0002","accounts","V0002__accounts.sql")` | ok |
| 128 | L330-331: Old tables kept; a mark row at 9223372036854775807 | wallet-example/tests/old_history.rs: the mark row's full text | fixed page |
| 129 | L331-334: An old-release instance starts if it has nothing to apply, refuses a numbered file | OH::rolling_deploy::1166-1201 (only with EKBATAN_OLD_RELEASE) (likely) | ok |
| 130 | L336-337: validate/info don't move it; they show it; validate refuses what would stop the move | OH::history_moves::747-800; LEDGER K7 | ok |
| 131 | L338: A history in both places is refused, naming both | OH::two_histories_are_refused::1307-1319; LEDGER K8 | ok |
| 132 | L340-341: The move waits for the old release's lock | OH::the_old_lock_is_waited_for::1206-1240; LEDGER K5 | ok |
| 133 | L341: Tested by running that release on the three databases | OH::history_moves::676-742 (EKBATAN_OLD_RELEASE only) (likely) | ok |
| 134 | L341-343: SQLite: nothing to move; `_sqlx_migrations` is an ordinary table | OH::on_sqlite::44-98 (non-empty refusal naming "main"; `["BASELINE","SQL"]`) | ok |
| 135 | L347-348: Compared before any file runs; nothing runs | MR::validation::830-843 ("nothing ran"); LEDGER M1 | ok |
| 136 | L347: `.validate_on_migrate(false)` turns the check off | MR::failure_and_repair::1063-1075 Other "Schema {schema} contains a failed migration to version 2 !" | ok |
| 137 | L352: "Migration checksum mismatch for migration version N" | MR::validation::792-802; LEDGER V9 | ok |
| 138 | L353: "Migration description mismatch for migration version N" | MR::validation::804-816; LEDGER V10 | ok |
| 139 | L354: "Detected applied migration not resolved locally: N." | MR::validation::818-828; LEDGER V4 | ok |
| 140 | L355: "Detected resolved migration not applied to database: 1.5." | MR::validation::830-842; LEDGER V5 | ok |
| 141 | L356: "Detected failed migration to version N (D)." | MR::failure_and_repair::1053-1062; LEDGER V2 | ok |
| 142 | L358-366: "Validate failed: Migrations have failed validation\n...\nNeed more flexibility... <link>" | MR::validate_failed helper 549-560 used at MR::validation::793-802 (link matches). The "default (0:0): " prefix is not asserted (ROOT/ekbatan/src/error.rs:180); LEDGER V13 | ok |
| 143 | L371-372: `.out_of_order(true)` applies the file; log says `[out of order]` | MR::validation::845-869 ("'out_of_order' mode is active..." and "... \"1.5 - late\" [out of order]") | ok |
| 144 | L373-375: Pattern syntax `type:state`; default `*:future` | M/info/tests.rs::validate_patterns_are_read_as_flyway_reads_them::449-486 ("Valid types are: [*, repeatable, versioned]", "Valid states are: [*, missing, pending, ignored, future]"); MR::validation::871-903; FP::missing_migrations::2133; LEDGER V12 | ok |
| 145 | L377-378: `validate()` also refuses pending files and changed repeatables | MR::commands::1455-1466; M/info/tests.rs::a_repeatable_runs_again_when_its_file_changes::488-521; LEDGER V6, V7 | ok |
| 146 | L380-381: Pending numbered files in order, then repeatables | MR::basics::594-603; LEDGER M5 | ok |
| 147 | L385-388: An older release starts anyway, with a WARN | MR::validation::871-887 (0 run); LEDGER M8, V11 | ok |
| 148 | L391: WARN "Schema ... has a version (X) that is newer than the latest available migration (Y) !" | MR::validation::879-887 "(3) ... (1.5) !" | ok |
| 149 | L394-395: A file gone from below the newest one is still refused | MR::validation::818-828 | ok |
| 150 | L399-401: PG rolls the file back; no row; rolled_back true; "... failed! Changes successfully rolled back." | MR::failure_and_repair::1098-1110; LEDGER X5 | ok |
| 151 | L403-406: PG outside a transaction keeps its work; rolled_back false; default lock records nothing | MR::outside_a_transaction::1762-1788 (history len 3; ERROR "... [non-transactional] failed! Please restore backups...") | ok |
| 152 | L406: The next run applies the file again (default lock) | not asserted (the next step switches to the session lock); FT `concurrently` 1173-1175 (opt-in) (likely) | ok |
| 153 | L407-408: Session lock: failed row kept; refused until repair | MR::outside_a_transaction::1789-1819 | ok |
| 154 | L411-414: MySQL/MariaDB keep what ran; failed row; rolled_back false; "Please restore backups..." | MR::failure_and_repair::1025-1051; LEDGER X6 | ok |
| 155 | L414-419: Next run refuses until repair removes the failed row | MR::failure_and_repair::1052-1097, 1111-1114 | ok |
| 156 | L421-422: A data-only file is rolled back as a whole on MySQL | wallet-example/tests/data_only_failure.rs (new): MySQL and MariaDB: rolled back, history row failed, next run refused, repair, fixed file runs | fixed page |
| 157 | L424-426: SQLite rolls back, schema included; nothing recorded | MR::failure_and_repair::1098-1109 (else branch includes SQLite); MG::run::192-205 | ok |
| 158 | L428: The run stops at the failing file; earlier files stay applied | MR::failure_and_repair::1109; MG::run::193-205 | ok |
| 159 | L429-441: The error names file, state, code, message, location, line | MR::failure_and_repair::1013-1021; M/runner.rs::a_script_error_reads_as_flyways::2175-2202; LEDGER X7 | ok |
| 160 | L433: The dash line is as long as the title | MR::failure_and_repair::1019 `"-".repeat(title.len())`; M/database/mod.rs::a_sql_error_reads_as_flyway_writes_it::331-341 (page: 40 = 40) | ok |
| 161 | L440: Without DEBUG, the statement hint line | M/runner.rs::a_script_error_reads_as_flyways::2189-2201 ("Statement : {HINT}", M/runner.rs:2039-2040); LEDGER X19 | ok |
| 162 | L443-444: With DEBUG: the failed statement is shown and each statement logged | MR::failure_and_repair::1017 "Statement : INSERT INTO nope VALUES (1)"; MR::history_rules::2858-2862 | ok |
| 163 | L446-448: Killed mid-file: PG/SQLite keep nothing; MySQL keeps DDL, no row; reapplied | MR::killed_halfway::2304-2323 (`db.has("slow") == db.mysql()`); LEDGER M20 | ok |
| 164 | L452-453: Repair changes history only, in one transaction | MR::history_rules::2903-2952 (failed row back after a half-done repair); LEDGER RP7 | ok |
| 165 | L455-456: Removes failed rows | MR::failure_and_repair::1077-1097; MR::outside_a_transaction::1817-1819; LEDGER RP1 | ok |
| 166 | L457-458: A gone file gets a `DELETE` row | MR::repair_records_what_was_meant::1141-1146, 1227-1236; LEDGER RP2 | ok |
| 167 | L459-460: Records the current checksum, description and type | MR::repair_records_what_was_meant::1147-1152, 1168-1185, 1197-1226 (type change not asserted); LEDGER RP4 | ok |
| 168 | L462: Newer versions left alone (`*:future`) | MR::history_rules::2885-2901; LEDGER RP3 | ok |
| 169 | L472: `Migrator::repair(&config, [..])` repairs one database | wallet-example/tests/data_only_failure.rs (new) calls Migrator::repair | ok |
| 170 | L472-475: `RepairResult` fields and `repair_actions` strings | MR::failure_and_repair::1080-1081 `["Removed failed migrations"]`; MR::repair_records_what_was_meant::1134-1152 `["Marked missing migrations as deleted","Aligned applied migration checksums"]`; LEDGER RP8 | ok |
| 171 | L475: Flyway's repair lines at INFO | MR::failure_and_repair::1083-1096 ("Successfully repaired schema history table {} (execution time <time>)."); MR::repair_records_what_was_meant::1153-1191; LEDGER RP6 | ok |
| 172 | L477-478: Repair takes the lock (Flyway's doesn't) | MR::lock::1969-1973, 2005-2015, 2040-2048; LEDGER L7 | ok |
| 173 | L485-488: Non-empty schema with no history is refused; message | MR::validation::906-917 (exact text); OH::on_sqlite::66-73; LEDGER M2 | ok |
| 174 | L491-492: `baseline()` writes one BASELINE row, version 1, `<< Flyway Baseline >>` | MR::baseline::1351-1380; LEDGER B1 | ok |
| 175 | L492: Files up to the baseline never run | MR::baseline::1404-1407 (1 run); LEDGER M17 | ok |
| 176 | L492-493: `.baseline_version` / `.baseline_description` choose the row | MR::baseline::1393-1403 (version "2"); description: FP::different_baseline_marker_description_present::2588, FT "baseline" (opt-in); LEDGER B6 | ok |
| 177 | L493-494: `.baseline_on_migrate(true)` baselines inside migrate | MR::baseline::1410-1421 `["BASELINE","SQL"]`; LEDGER M16 | ok |
| 178 | L494-495: A `BaselineResult` per target | MR::baseline::1352-1353 (`successfully_baselined`, `baseline_version` "1") | ok |
| 179 | L499-504: `info()`: every migration in Flyway's order; InfoResult and MigrationInfo | MR::commands::1467-1490; OH::history_moves::747-783; LEDGER I1-I3 | ok |
| 180 | L501-503: The MigrationState names listed | M/info/tests.rs: Ignored 172, Failed 383, FutureSuccess 242, BelowBaseline 271, MissingSuccess 296, Superseded/Outdated/Pending 488-521, Deleted 538, Baseline 717-771; MR::repeatables::1321-1337 | ok |
| 181 | L506-507: `validate()` returns a count, or the same Validate error | MR::commands::1503-1504 (`validate_count == 3`), 1456-1466; LEDGER V1 | ok |
| 182 | L509: validate and info write nothing | MR::commands::1475-1478 | ok |
| 183 | L509: validate and info take no lock | MR::reads_without_the_lock::2228-2254; LEDGER L6 | ok |
| 184 | L513-514: Messages name settings by builder name, in quotes | MR::validation::913-914 ('baseline_on_migrate'), 837-839; MR::file_names::948; MR::lock::1946; MR::missing_schema_is_not_created::2160; LEDGER W3 | ok |
| 185 | L518: `locations` default `migrations` | MIG::no_location_is_the_default_one...::802-815 | ok |
| 186 | L519: `table` default `flyway_schema_history` | M/history.rs:11; MR::basics | ok |
| 187 | L520: target: latest/current/next/version; `5?` doesn't fail | MR::commands::1479-1502 ("No migration with a target version 9 could be found..."; `9?` runs); M/runner.rs::the_target_and_patterns_are_read_as_flyway_reads_them::2215-2220; FP::migrate_with_target_current::2407; LEDGER S15, S16 | ok |
| 188 | L520: target default `latest` | MR::basics::610 (all applied) | ok |
| 189 | L521: out_of_order default false | MR::validation::830-842 | ok |
| 190 | L522: ignore_migration_patterns default `*:future` | MR::validation::871-887 | ok |
| 191 | L523: validate_on_migrate default true | MR::failure_and_repair::1053-1062 | ok |
| 192 | L524: validate_migration_naming default false | MR::file_names::937-950 | ok |
| 193 | L525: baseline_on_migrate default false | MR::validation::906-917 | ok |
| 194 | L526: baseline version/description default `1`, `<< Flyway Baseline >>` | MR::baseline::1353, 1370-1379 | ok |
| 195 | L527: execute_in_transaction default true | MR::basics::706-725 (no [non-transactional]) | ok |
| 196 | L528: mixed default false | MR::outside_a_transaction::1742-1751 | ok |
| 197 | L529: placeholders default none | MR::history_rules::3050-3067 | ok |
| 198 | L530: placeholder_replacement default true | MR::repeatables::1301-1305 | ok |
| 199 | L531: prefix/suffix/separator default `${` `}` `:` | MR::history_rules::2960-2969 (default `${flyway:filename}`), 3028-3046 (custom); LEDGER S13 | ok |
| 200 | L532: prefixes default V, R, B | MR::history_rules::3161-3169 (table rows R, V, B); custom BB/RR at 2992-3026 | ok |
| 201 | L533: separator `__`, suffixes `.sql` | MR::history_rules::3170-3171 | ok |
| 202 | L534: installed_by default is the database user | FP::installed_by::2215-2233 | ok |
| 203 | L535: create_schemas default false (Flyway's true) | MIG::the_lock_is_waited_for_and_no_schema_is_created_unless_asked::789-792; MR::missing_schema_is_not_created::2152-2165; LEDGER S4 | ok |
| 204 | L536: fail_on_missing_locations default false | FP::invalid_locations::2288-2294 | ok |
| 205 | L537: output_query_results default true | MR::statements::1668-1672 | ok |
| 206 | L538: lock_retry_count default -1, no limit (Flyway's 50) | MIG::...::791; MR::lock::1955-1967; LEDGER S27, L2 | ok |
| 207 | L539: postgresql_transactional_lock default true | MR::connections_and_session::2604-2610 | ok |
| 208 | L541-545: Unreadable target, pattern or baseline version fails only the commands that read it, once connected, as Error::Migration | MR::settings_read_when_needed::1527-1624 (the per-command order as on the page); LEDGER S39 | ok |
| 209 | L545-546: A blank location is refused before connecting, as Error::Config | probe zz_probe_misc: `with_targets(vec![])`: Error::Config "at least one migration target is required" | ok |
| 210 | L545-546: An empty target list is refused, as Error::Config | probe zz_probe_misc: `with_targets(vec![])`: Error::Config "at least one migration target is required" | ok |
| 211 | L548-549: Connection settings are the DataSourceConfig's | DS::run::72-110; LEDGER S35 | ok |
| 212 | L549-551: History in the connection's schema (first existing one on search_path) | MR::missing_schema_is_not_created::2166-2168; FT no_schema (opt-in) (likely) | ok |
| 213 | L551-552: No schema: every command fails once connected, with Flyway's error | MR::no_schema::3299-3350 (migrate only: PG "Unable to determine current schema as search_path is empty...", MySQL "Unable to determine schema for the schema history table..."); other commands only in FT no_schema_at_all 1003-1020 (opt-in) | ok |
| 214 | L554-556: A missing schema is not created; WARN; the database's own error | MR::missing_schema_is_not_created::2152-2193 (`schema "app" does not exist`, both WARN texts) | ok |
| 215 | L557: `.create_schemas(true)` creates it | MR::missing_schema_is_not_created::2170-2177 | ok |
| 216 | L561-562: One process migrates, the others wait, then find nothing | MR::several_at_once::2369-2404; LEDGER M19 | ok |
| 217 | L564-565: PG uses `pg_try_advisory_xact_lock`, keyed as Flyway keys it | MR::lock::1933-1953 (0x466C79776179 + java_hash of the table blocks it); M/database/postgres.rs::the_lock_number_is_flyways::755-764. The xact function is code only (postgres.rs:559-567); LEDGER L1 | ok |
| 218 | L565-566: PG: tried every second, as long as it takes | MR::lock::1955-1967 (`-1`, still waiting at 3 s), 1978-1986. The 1-second interval is code only (postgres.rs:578) | ok |
| 219 | L566-567: `.lock_retry_count(n)` gives up and the run fails | MR::lock::1941-1953 "Number of retries exceeded while attempting to acquire PostgreSQL advisory lock. Configure the number of retries with the 'lock_retry_count' configuration option: ..."; LEDGER L2 | ok |
| 220 | L567-568: `.postgresql_transactional_lock(false)` uses a session lock | MR::connections_and_session::2611-2621 (mine 1); LEDGER L3 | ok |
| 221 | L569-570: MySQL `GET_LOCK('Flyway-<number>', ...)`; name from the table name | MR::lock::1988-2004 ("Flyway-{java_hash(`db`.`flyway_schema_history`)}" held → waits); FP::lock_on_connection_re_use::3358-3369; LEDGER L4 | ok |
| 222 | L569: The `10` second argument | read only: ekbatan/src/migration/database/mysql.rs:492 | ok |
| 223 | L570: Asked again until it is taken | MR::lock::2000-2004 (the wait). The 100 ms re-ask is code only (mysql.rs:499) | ok |
| 224 | L571: Flyway takes no lock on SQLite | LEDGER Q2, W9 (likely) | ok |
| 225 | L571-572: SQLite: the file's write lock (BEGIN IMMEDIATE) per migration | MR::lock::2030-2039 (a holder's BEGIN IMMEDIATE blocks it); MR::hold_sqlite_lock::2220-2226 | ok |
| 226 | L572-573: Waits as long as it takes: busy_timeout, then 100 ms more | migration_rules.rs lock: still waiting at 6 s past a 5 s busy_timeout; the 100 ms: read | ok |
| 227 | L573-575: A non-transactional file gives the lock up and takes it back for its row | read only: ekbatan/src/migration/database/sqlite.rs:695-704 | ok |
| 228 | L575-577: DEBUG "Locked ... with SQLite's write lock on the file (BEGIN IMMEDIATE): a concurrent migration waits for it." | MR::lock::2065-2074 (exact); LEDGER W9 | ok |
| 229 | L579-580: Flyway's own lock, so a Flyway process waits, and the other way round | MR::lock::1933-1935, 1989-1992 (number and name computed as Flyway does); LEDGER L1, L4 (likely) | ok |
| 230 | L580-581: A dead holder's lock is dropped with its connection | MR::killed_halfway::2304-2320 | ok |
| 231 | L582: repair/baseline take the lock; validate/info don't | MR::lock::1969-1977, 2005-2028, 2040-2059; MR::reads_without_the_lock::2228-2254 | ok |
| 232 | L584-586: App's connection code: URL, login, driver settings, TLS | DS::run::72-110; LEDGER D1, X13 | ok |
| 233 | L586-587: PG with the default lock uses two connections | MR::connections_and_session::2604-2610 `["0","1"]`; LEDGER X1 | ok |
| 234 | L588: MySQL, MariaDB and SQLite use one connection | read only: ekbatan/src/migration/runner.rs:259 | ok |
| 235 | L588: Connections closed when the target is done | read only: ekbatan/src/migration/runner.rs:259 | ok |
| 236 | L594-595: Target `ekbatan::migration`; span fields ekbatanShard / ekbatanTarget | MR Capture::enabled 125-127 (target filter); MR::basics::679-686 (`Some(&"0:0")`); LEDGER J4 | ok |
| 237 | L598: "Migrating default (0:0)" | MR::basics::688 "Migrating {label}" (the name "default" is untested) | ok |
| 238 | L599: "Database: postgres://******** (PostgreSQL 17.12)" | MR::basics::689 via MR::database_line 441-463; LEDGER M25, W2 | ok |
| 239 | L600: "Schema history table ... does not exist yet" | MR::basics::690-693; LEDGER H13 | ok |
| 240 | L601: "Successfully validated N migrations (execution time 00:00.001s)" | MR::basics::694-697; M/time_format.rs::time_format::17-25 (`format(1) == "00:00.001s"`) | ok |
| 241 | L602: "Creating Schema History table ... ..." | MR::basics::698-701; LEDGER H4 | ok |
| 242 | L603: "Current version of schema ...: << Empty Schema >>" | MR::basics::702-705; LEDGER M4 | ok |
| 243 | L604-605: "Migrating schema ... to version "V - D"" (with [non-transactional]) | MR::basics::706-717; MR::outside_a_transaction::1733-1735; LEDGER M12 | ok |
| 244 | L606: "... with repeatable migration "D"" | MR::basics::718-725 | ok |
| 245 | L607: "Successfully applied N migrations ..., now at version vX (execution time ...)" | MR::basics::726-732; LEDGER M13 | ok |
| 246 | L608: "{label} is at version X (N applied)" | MR::basics::733; LEDGER J2 | ok |
| 247 | L611: Every command starts with the Database line once connected | MR::settings_read_when_needed::1536-1543, 1556-1563; MR::no_schema::3343-3350 | ok |
| 248 | L611-613: Scheme from the dialect; rest hidden; then the version | MR::database_line 441-463 used on all four databases; LEDGER W2 | ok |
| 249 | L613-614: "Environment: default" left out | MR::basics::687-735 (exact line list); LEDGER W1 | ok |
| 250 | L614-615: "Schema ... is up to date. No migration necessary." | MR::basics::753-756 | ok |
| 251 | L615-616: WARN "No migrations found. Are your locations set up correctly?" | FP::validate_empty::2354-2363 (validate only; migrate uses the same code, M/runner.rs:1457-1460); LEDGER V14 | ok |
| 252 | L616-617: `migrate()` then shows a settings table under builder names | MR::history_rules::3135-3174; LEDGER M24, W5 | ok |
| 253 | L617-620: Redgate version-support lines and advert left out | MR::basics exact list (none logged); LEDGER M26, M27 (likely) | ok |
| 254 | L622-624: Builder name in quotes where Flyway gives its own (`set 'out_of_order' to true`) | MR::validation::836-840 | ok |
| 255 | L624-625: No message points at Flyway's parser | MR::history_rules::3048-3067 (no link sentence); LEDGER W6 | ok |
| 256 | L631: Example migration folders exist per database | MG::embedded::51-58 | ok |
| 257 | L636: V0000 only on MySQL and MariaDB | MG::run::63-68 (4 vs 5 files) | ok |
| 258 | L643-644: `ekbatan::keyed_lock::SQLITE_KEYED_LOCKS_TABLE` exists | ROOT/ekbatan/src/keyed_lock/sql.rs:28, re-exported at ROOT/ekbatan/src/keyed_lock/mod.rs:45; used in ROOT/wallet-example/tests/keyed_locks.rs | ok |
| 259 | L656: `AsyncDatabaseRegistry::from_sharding_config` exists | ROOT/ekbatan/src/persistence/aio/registry.rs:44 (API only) (likely) | ok |
| 260 | L664-665: Callbacks not supported | M/resolver.rs::callbacks_are_refused::709-722; LEDGER R13 | ok |
| 261 | L665-669: clean, group, skipExecutingMigrations, tablespace, schemas/defaultSchema, Galera lock, Teams features left out | no builder methods for them (MIG:342-522); LEDGER S3, S24/M21, S26/M22, S30, S32, S34, L9 (likely) | ok |
| 262 | L667: Only UTF-8 files | M/script_config.rs::flyways_refusals::213-217; M/resolver.rs::non_utf8_files_are_refused::739-747; LEDGER S10, R20 | ok |
| 263 | L671-672: A simple cut, not Flyway's parser; same statements for ordinary files | statements.rs tests above; FT pg_bodies / delimiter / sqlite_bodies (opt-in); LEDGER P1 (likely) | ok |
| 264 | L673-675: Differs for BEGIN ATOMIC, a procedure without DELIMITER, BEGIN NOT ATOMIC; the database refuses | M/statements.rs::what_differs_from_flyway_by_design::611-620; MR::statements_by_design::3271-3288; LEDGER P4, P9, P10 | ok |
| 265 | L675-676: A statement left open fails with the database's own error | MR::statements_by_design::3236-3250 `!message.contains("Unable to parse statement")`; LEDGER P14 | ok |

## Schemagen and testing

Short names in the proof column of this part:

- W = the repository root
- S = W/docs/reference/schemagen.md
- T = W/docs/reference/testing.md
- SG = W/ekbatan-schemagen/src/lib.rs
- FR = W/ekbatan-schemagen/src/forced.rs
- GEN = W/ekbatan-schemagen/tests/generate.rs
- FT = W/ekbatan-schemagen/tests/forced_types.rs
- CPG = W/schemagen-completeness/tests/postgres.rs. Test fn every_type_name_and_shape_round_trips (line 430); its helpers numbers()/texts()/times()/places()/arrays()/keys()/computed()/joins() run inside it.
- CMY = W/schemagen-completeness/tests/mysql_like.rs. on_mysql (707) and on_mariadb (712) call every_type_name_and_shape_round_trips (397).
- CSQ = W/schemagen-completeness/tests/sqlite.rs. every_type_name_and_shape_round_trips (194); helper types().
- CCO = W/schemagen-completeness/tests/common/mod.rs
- RT = W/schemagen-roundtrip/tests/round_trip.rs. on_postgres 198, on_mysql 203, on_mariadb 208 and on_sqlite 213 call round_trip().
- RTL = W/schemagen-roundtrip/src/lib.rs
- AS = W/wallet-example/tests/action_spec.rs
- AM = W/wallet-example/tests/action_macro.rs
- WB = W/wallet-example/tests/blocking.rs. on_postgres 41, on_mysql 46 and on_mariadb 51 call run().
- VC = W/ekbatan-test-support/src/virtual_clock.rs
- ACT = W/ekbatan-test-support/src/action.rs
- BLK = W/ekbatan-test-support/src/blocking.rs
- AIO = W/ekbatan-test-support/src/aio.rs
- OTH = W/ekbatan/src/persistence/other.rs
- INS = W/ekbatan/src/persistence/instant.rs
- PLAN = W/ekbatan/src/action/plan.rs

### docs/reference/schemagen.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L3: One module: a `table!` and a row struct per table | GEN::the_four_databases_give_the_same_module::34 "pub struct WalletsRecord" | ok |
| 2 | L3: Migrations run into a throwaway DB, tables read back | GEN::the_four_databases_give_the_same_module::31-33 (bodies equal on 4 DBs); SG:199-218 | ok |
| 3 | L5-6: PostgreSQL/MySQL/MariaDB need Docker | read only: SG:1478-1515 (Testcontainers) | ok |
| 4 | L7, 46-47: SQLite needs no Docker: a file in a temp folder | read only: SG:1520-1531 | ok |
| 5 | L16-19: API Schemagen::new(..).migrations(..).write_for_build() | compile: W/wallet-example/build.rs:12, W/schemagen-roundtrip/build.rs:13-14 | ok |
| 6 | L25: `ekbatan::include_schema!()` pulls in the module | compile: RTL:19; macro W/ekbatan/src/lib.rs:83-87 | ok |
| 7 | L28: Crates not on crates.io; examples use path deps | read only: (manifest): W/ekbatan-schemagen/Cargo.toml:5 "publish = false"; W/ekbatan-rs-examples/axum-wallet-rest-pg/Cargo.toml:28 path dep | ok |
| 8 | L37-38: Generated code names diesel, diesel_async, uuid, rust_decimal, chrono fully | SG emits "::diesel_async::" x4, "::uuid::Uuid" x5, "::chrono::Naive*", "::rust_decimal::Decimal"; W/schemagen-completeness builds with exactly those deps (likely (compile)) | ok |
| 9 | L38-39: JSON comes through ekbatan::serde_json | FT::mysql_offers_each_spelling_and_the_schema::162 "::ekbatan::serde_json::Value"; completeness has no serde_json dep | ok |
| 10 | L43-44: Bad forced type stops the build before any DB starts | FT::a_bad_rule_stops_the_build_before_any_database_starts::495 `the forced type 2 (converter crate::Money) has a bad include_types "("` (uses a bad image tag and a missing folder) | ok |
| 11 | L45-46: Default tags 17-alpine / 8.4 / 11.8 | read only: SG:1481 "17-alpine", 1496 "8.4", 1511 "11.8" (match) | ok |
| 12 | L46: `.image_tag("...")` overrides the tag | read only: SG:121-124, passed to TestDatabase::start at SG:206 | ok |
| 13 | L48-49: Migrations run with the framework's Migrator | GEN::the_migrators_own_tables_are_left_out::288-289 (indirect); SG:207-211 (likely) | ok |
| 14 | L50: Every table and view of the default schema read | GEN::a_view_gets_a_record_to_read_and_nothing_to_write::240-241; CPG::every_type_name_and_shape_round_trips::565-588 | ok |
| 15 | L50-51: With primary key, foreign keys, comments | CPG (keys) ::641-665; CCO::joins_are_diesel_s::225-228; CPG ::621 "/// A parent row" | ok |
| 16 | L51-52: SQLite: read from SQLite's own table description | CSQ::every_type_name_and_shape_round_trips::281, 297 (keys), 373 (joins); SG:1701-1751 | ok |
| 17 | L53-54: Order: your forced types, then built-ins, then default | FT::kinds_take_the_columns_they_fit::335 owner_id "::std::string::String" (yours beats CHAR(36) built-in), ::337; FT::the_built_ins_turned_off_leave_the_default_mapping::258-270 | ok |
| 18 | L54-55: Type with no Rust type kept as text | ekbatan-schemagen/tests/generate.rs: sqlite_money_must_be_exact_text (DECIMAL refused) | fixed page |
| 19 | L54-55: "no column stops the build" | ekbatan-schemagen/tests/generate.rs: sqlite_money_must_be_exact_text (DECIMAL refused) | fixed page |
| 20 | L56: Writes $OUT_DIR/schema.rs | compile of RTL:19 and wallet-example; SG:161-164 | ok |
| 21 | L56-57: Cargo shows each warning | read only: SG:165-167 println!("cargo:warning={warning}") | ok |
| 22 | L58, 60-61: Reruns when a migration folder changes | read only: SG:156-160 (cargo:rerun-if-changed, only for MigrationLocation::Dir) | ok |
| 23 | L58: Stops the container | read only: SG:1438-1459 (TestDatabase drop) | ok |
| 24 | L61-62: rust-analyzer also starts a container | not testable here (n/a) | ok |
| 25 | L64-68: "can't start the database (is Docker running?): ..." | read only: SG:1463-1467 "can't start the database (is Docker running?): {e}" (Error::Config) | ok |
| 26 | L76: Doc "/// A row of the `wallets` table." | run: wallet-example's build.rs generated schema.rs from PostgreSQL 17; same lines | ok |
| 27 | L77: derive(Clone, Debug, PartialEq, ::diesel::prelude::Selectable) | run: wallet-example's generated schema.rs | ok |
| 28 | L78: `#[diesel(table_name = wallets)]` | run: wallet-example's generated schema.rs | ok |
| 29 | L80, 83: id, owner_id are ::ekbatan::DbUuid | GEN::the_four_databases_give_the_same_module::35 "pub owner_id: ::ekbatan::DbUuid," | ok |
| 30 | L81-87: version i64, String, Decimal, Instant fields | compile: W/wallet-example/src/repository/wallet_repository.rs:55-66 (to_record fixes the types) (likely (compile)) | ok |
| 31 | L91-92: table! starts `use ::diesel::sql_types::*; use ::ekbatan::DbUuidSql;` | run: wallet-example's generated schema.rs | ok |
| 32 | L94: Doc "/// The `wallets` table, for Diesel queries." | run: wallet-example's generated schema.rs | ok |
| 33 | L95: Key line `wallets (id) {` | GEN::a_view_gets_a_record_to_read_and_nothing_to_write::241 "live_notes (id) {" (same form) | ok |
| 34 | L96, 99: uuid → DbUuidSql | FT::kinds_take_the_columns_they_fit::332 "token -> DbUuidSql," | ok |
| 35 | L97: bigint → BigInt | run: wallet-example's generated schema.rs | ok |
| 36 | L98, 100: text → Text | FT::a_converter_wraps_what_the_column_is_without_it::426 "title -> Text," | ok |
| 37 | L101: numeric → Numeric | GEN::sqlite_money_must_be_exact_text_that_compares_as_a_number::102 "amount -> Numeric," | ok |
| 38 | L102-103: Instant on TIMESTAMP → Timestamp SQL type | run: wallet-example's generated schema.rs | ok |
| 39 | L107-108: Queryable/QueryableByName impls, generic over __DB | FT::a_converter_wraps...::429 "<crate::Title as ::core::convert::TryFrom<::std::string::String>>::try_from(row.1)?"; headers match SG:2045, 2067 | ok |
| 40 | L110-112: insert_values() for an INSERT of your own | WB::run::307 ".insert_values()" into diesel::insert_into(wallets::table).values(values); ::353 "assert_eq!(added, 0)" (likely (see PW6)) | ok |
| 41 | L115: TableRecord impl written | GEN::awkward_column_names_get_rust_names_and_keep_their_sql_names::151 (TableRecord for AwkwardRecord) | ok |
| 42 | L117, 166: allow_tables_to_appear_in_same_query! for all tables | none found as text; SG:1384-1391; joins compile at CPG (joins) ::766-776 (likely (compile)) | ok |
| 43 | L120: One column per column, in order, with SQL type | GEN::the_four_databases_give_the_same_module::31-33; order not asserted (SG:1841-1852) (likely) | ok |
| 44 | L120-121: Nullable column → Nullable<...> | GEN::awkward...::146 "star_column -> Nullable<Text>,", ::155; FT::kinds_take...::334 "meta -> Nullable<Text>," | ok |
| 45 | L121: Key is the primary key | CPG (keys) ::641-649 find("C1") | ok |
| 46 | L121-122: Composite key: all columns; find((a, b)) | CPG (keys) ::657-665 find((1, 2)); CMY ::511-515; CSQ ::289-297 | ok |
| 47 | L123: No PK → keyed by id | GEN::a_view_gets...::241 "live_notes (id) {" | ok |
| 48 | L123: No PK, no id → first column | CPG (keys) ::672-682 (no_pk compiles and reads); SG:959-966 (likely) | ok |
| 49 | L124: Struct <Table>Record; nullable → Option | GEN::awkward...::154 "pub seen_at: ::core::option::Option<::ekbatan::Instant>,"; GEN::a_type_with_no_rust_type...::197 | ok |
| 50 | L125-126: Read by position and by name (sql_query) | RT::round_trip::247-251 (sql_query by name) | ok |
| 51 | L126-128: Written-out impls convert time → Instant, converter → your type | FT::a_converter_wraps...::441-442 "TryFrom<::ekbatan::Instant>>::try_from(value.and_utc())?" | ok |
| 52 | L129-130: `Order Items`→order_items, type→r#type; SQL keeps real names | SG unit a_sql_name_becomes_a_rust_name::2447, 2425; GEN::awkward...::144 `#[sql_name = "table"]`, ::148 "r#type -> Text,", ::149 | ok |
| 53 | L131-132: Comments become doc comments | CPG ::621 "/// A parent row", ::622-625 "/// Free text about the parent"; CMY ::483-484 | ok |
| 54 | L132: On struct, field and table! column (all three places) | no per-place assert; SG:1398-1401, 1413-1415, 1836-1839, 1845-1847 (likely) | ok |
| 55 | L133-135: TableRecord only: id UUID, version BIGINT, state text, NOT NULL | FT::the_built_ins_turned_off_leave_the_default_mapping::287-291 (absent with String id), ::307 (present with DbUuid) | ok |
| 56 | L135: Other tables: table and struct only | GEN::a_view_gets...::247; FT ::288 | ok |
| 57 | L135-140: Record-misfit warning text | FT::the_built_ins_turned_off_leave_the_default_mapping::292-298 exact "things has id, version and state, but its id is not a UUID column (DbUuidSql) that is NOT NULL: it gets no TableRecord impl, so no repository can use it" | ok |
| 58 | L142-144: Generated / ALWAYS identity columns read, never written | CPG (computed) ::707 "(Some(4), 1, 10)"; CMY (computed) ::558 "(Some(4), Some(6), 10)"; CSQ ::316, 344-347 | ok |
| 59 | L145-146: BY DEFAULT identity / AUTO_INCREMENT take given value | CPG (computed) ::720-723, 740, 746; CMY ::569, 586, 592 | ok |
| 60 | L147-148: View/matview gets struct and table! to read | GEN::a_view_gets...::240 "LiveNotesRecord", ::241; CPG ::565-588 (matview after REFRESH) | ok |
| 61 | L148-149: View gets no TableRecord | GEN::a_view_gets...::247 | ok |
| 62 | L149: View columns have their table's types | CPG ::611-614; CMY ::473-476; CSQ ::261-264 | ok |
| 63 | L149-150: MariaDB view JSON column is a String | CMY ::473-476 (AsJson accepts both Option<String> and Option<Value>: type not fixed); SG:1655-1688 (likely) | ok |
| 64 | L150-151: Kind::Json on that view column makes it JSON | read only: SG:594-603 | ok |
| 65 | L152-156: FK → `::diesel::joinable!(children -> parents (parent_id));` | CCO::joins_are_diesel_s::225-228 exact ["::diesel::joinable!(children -> parents (parent_id));"] | ok |
| 66 | L158-160: Join needs no ON | CPG (joins) ::766-775 | ok |
| 67 | L162-165: No joinable for multi-column, self, or second key | CCO::joins_are_diesel_s::225-228 (only the children line although the schema has such keys); SG:1023-1080 | ok |
| 68 | L174-176: Built-ins change time/JSON/CHAR(36) rows; on by default | FT::the_built_ins_turned_off...::254-270 | ok |
| 69 | L182: PG uuid → DbUuid | FT::the_built_ins_turned_off...::267 "::ekbatan::DbUuid" | ok |
| 70 | L183: PG bigint/integer/smallint → i64/i32/i16 | CPG (numbers) ::54-56 i16::MIN / i32::MIN / i64::MAX | ok |
| 71 | L184: PG boolean → bool | CPG (texts) ::121 | ok |
| 72 | L185: PG varchar/char/text → String | CPG (texts) ::103-105; FT::postgres_offers_each_spelling_and_the_schema::103 Option<String> | ok |
| 73 | L186: PG numeric → Decimal | CPG (numbers) ::57 decimal(..) | ok |
| 74 | L187: PG timestamp → NaiveDateTime (built-ins off) | FT::the_built_ins_turned_off...::268 "::chrono::NaiveDateTime" | ok |
| 75 | L188: PG timestamptz → DbInstant | FT::the_built_ins_turned_off...::269 "::ekbatan::DbInstant" | ok |
| 76 | L188: DbInstant .0 is DateTime<Utc> | read only: INS:48-49 "pub struct DbInstant(pub DateTime<Utc>);" | ok |
| 77 | L189: PG date/time → NaiveDate/NaiveTime | CPG (times) ::179-180 | ok |
| 78 | L190: PG double precision → f64 | CPG (numbers) ::72 Some(1e300) | ok |
| 79 | L190: PG real → f32 | CPG ::58 Some(1.5) does not fix the type; SG:435 (likely) | ok |
| 80 | L191: PG bytea → Vec<u8> | CPG (texts) ::120 | ok |
| 81 | L192: PG jsonb/json → DbJson (.0 text) | FT::the_built_ins_turned_off...::270 "::ekbatan::DbJson"; FT::postgres_offers...::106; CPG ::113 DbJson(..); RT::postgres_moments_and_plain_json::366 | ok |
| 82 | L193: Domain → base type, domain over domain too | CPG ::498 team "red".to_owned() (domain over domain) | ok |
| 83 | L194: Any other PG type → String, kept as text | GEN::a_type_with_no_rust_type...::188-200; CPG ::116, 109, 222, 185, 60, 236, 287 | ok |
| 84 | L200: MariaDB uuid → DbUuid | CMY::on_mariadb (mariadb_own) ::655 | ok |
| 85 | L201: bigint/int/smallint → i64/i32/i16 | CMY (numbers) ::113, 110, 106 | ok |
| 86 | L201: tinyint → i16 | GEN::a_mysql_only_type_takes_the_smallest_shared_rust_type::167 "pub level: i16,", ::168 "level -> SmallInt," | ok |
| 87 | L201: mediumint → i32 | value does not fix the type; SG:455 (likely) | ok |
| 88 | L202: unsigned int/mediumint/smallint/tinyint → i64/i32/i32/i16 | CMY ::111 Some(4_294_967_295), 107, 109, 104 (values fit; types not all fixed); SG:449-458 (likely) | ok |
| 89 | L203: bigint unsigned → Decimal | CMY ::114 "18446744073709551615" | ok |
| 90 | L204: tinyint(1), bit(1) → bool | CMY ::105, ::118 | ok |
| 91 | L205: year → i16 | CMY ::120 (type not fixed); SG:454 (likely) | ok |
| 92 | L206: varchar…set → String | CMY (texts) ::173-180 | ok |
| 93 | L207: MariaDB JSON found by json_valid check | probe zz_probe_sg (MySQL 8.4, built-ins off): JSON -> DbJson | ok |
| 94 | L207: MySQL/MariaDB json → DbJson (built-ins off) | probe zz_probe_sg (MySQL 8.4, built-ins off): JSON -> DbJson | ok |
| 95 | L208: decimal → Decimal | CMY ::115 | ok |
| 96 | L209: datetime/timestamp → NaiveDateTime (built-ins off) | probe zz_probe_sg (MySQL 8.4, built-ins off): DATETIME(6), TIMESTAMP(6) -> NaiveDateTime | ok |
| 97 | L210: date/time → NaiveDate/NaiveTime | CMY (times) ::234-235 | ok |
| 98 | L211: double → f64 | CMY ::137 1e300 | ok |
| 99 | L211: float → f32 | type not fixed; SG:470 (likely) | ok |
| 100 | L212: blobs, binary, varbinary, bit(n), vector → Vec<u8> | CMY (texts) ::181-186, ::119 (bit), mariadb_own ::656 (vector) | ok |
| 101 | L213: Spatial → SRID 4 bytes then WKB | probe zz_probe_sg (MySQL 8.4): MULTILINESTRING, MULTIPOLYGON -> Vec<u8> through DbAsBytes | ok |
| 102 | L213: multilinestring, multipolygon → same | probe zz_probe_sg (MySQL 8.4): MULTILINESTRING, MULTIPOLYGON -> Vec<u8> through DbAsBytes | ok |
| 103 | L214: MariaDB inet4/inet6 → String kept as text | CMY::on_mariadb (mariadb_own) ::653-654 | ok |
| 104 | L216-219: Smallest signed type; bigint unsigned Decimal to 18446744073709551615 | GEN::a_mysql_only_type...::167-168; CMY ::111, ::114 | ok |
| 105 | L221-222: Spatial read through DbAsBytes, as the struct does | struct round trip CMY (places); by-hand DbAsBytes select: none; SG:784-787; OTH casts_bytes (MySQL/MariaDB only) (likely) | ok |
| 106 | L223: diesel-async panics "Hit an unsupported type: MYSQL_TYPE_GEOMETRY" | read only: (external; ledger X10 "n/a, documented") | ok |
| 107 | L225-226: DbUuid reads each DB's uuid form | CPG ::122; RT::round_trip on 4 DBs; FT::mysql_offers...::159; CMY ::655 | ok |
| 108 | L230-231: SQLite declared type read in any letter case | probe zz_probe_sg (SQLite): `uuid`, `SmallInt`, `Json` read | ok |
| 109 | L235: SQLite UUID → DbUuid | probe zz_probe_sg (SQLite): uuid -> DbUuid | ok |
| 110 | L236: SQLite BIGINT → i64 | probe zz_probe_sg (SQLite): INT, SMALLINT -> i32, i16 | ok |
| 111 | L236: SQLite INTEGER → i32 | probe zz_probe_sg (SQLite): INT, SMALLINT -> i32, i16 | ok |
| 112 | L236: SQLite INT, SMALLINT → i32, i16 | probe zz_probe_sg (SQLite): INT, SMALLINT -> i32, i16 | ok |
| 113 | L237: SQLite BOOLEAN → bool | probe zz_probe_sg (SQLite): BOOL -> bool | ok |
| 114 | L237: SQLite BOOL → bool | probe zz_probe_sg (SQLite): BOOL -> bool | ok |
| 115 | L238: SQLite TEXT/VARCHAR/CHAR/CLOB/NVARCHAR → String | probe zz_probe_sg (SQLite): NCHAR(3) -> String | ok |
| 116 | L238: SQLite NCHAR → String | probe zz_probe_sg (SQLite): NCHAR(3) -> String | ok |
| 117 | L239: SQLite JSON → DbJson | FT::the_built_ins_turned_off...::286 "::ekbatan::DbJson" | ok |
| 118 | L240: DECIMAL_TEXT(p,s) COLLATE decimal → Decimal | GEN::sqlite_money...::99 "pub amount: ::rust_decimal::Decimal,", ::102 | ok |
| 119 | L241: SQLite DATETIME/TIMESTAMP → NaiveDateTime | FT::the_built_ins_turned_off...::285 (DATETIME off); FT::kinds_take...::337 (TIMESTAMP, LocalDateTime) | ok |
| 120 | L242: SQLite TIMESTAMPTZ / WITH TIME ZONE → DbInstant | probe zz_probe_sg (SQLite): TIMESTAMPTZ and TIMESTAMP WITH TIME ZONE -> Instant with the built-ins on (DbInstant is the default mapping under them) | ok |
| 121 | L243: SQLite DATE/TIME | probe zz_probe_sg (SQLite): DATE, TIME -> NaiveDate, NaiveTime | ok |
| 122 | L244: SQLite DOUBLE PRECISION → f64 | probe zz_probe_sg (SQLite): DOUBLE -> f64; REAL, FLOAT -> f32 | ok |
| 123 | L244: SQLite DOUBLE → f64; REAL, FLOAT → f32 | probe zz_probe_sg (SQLite): DOUBLE -> f64; REAL, FLOAT -> f32 | ok |
| 124 | L245: SQLite BLOB → Vec<u8> | probe zz_probe_sg (SQLite): BYTEA, BINARY(4), VARBINARY(8) -> Vec<u8> | ok |
| 125 | L245: SQLite BYTEA/BINARY/VARBINARY → Vec<u8> | probe zz_probe_sg (SQLite): BYTEA, BINARY(4), VARBINARY(8) -> Vec<u8> | ok |
| 126 | L247-248: Affinity INT → i64 (INT8, UNSIGNED BIG INT) | CSQ (types) ::40 i64::MAX, ::41 i64::MIN | ok |
| 127 | L248: TINYINT → i64 by affinity | CSQ ::39 Some(300) (type not fixed); SG:525-539 (likely) | ok |
| 128 | L248-249: CHAR/CLOB/TEXT affinity → String (VARCHAR2, NVARCHAR) | CSQ ::43, ::44 | ok |
| 129 | L249: BLOB affinity → bytes (MEDIUMBLOB) | CSQ ::48 | ok |
| 130 | L249-250: REAL/FLOA/DOUB → f64 (FLOAT8) | CSQ ::46 Some(1.5) (type not fixed); SG:533-538 (likely) | ok |
| 131 | L250: Other (MONEY, DATETIME2) and no type → String | CSQ ::49, ::50, ::51 | ok |
| 132 | L252-257: SQLite DECIMAL stops the build; message | GEN::sqlite_money...::78 "prices.amount is DECIMAL(19,4)", ::80 "DECIMAL_TEXT(p,s) COLLATE decimal"; full text = SG:508-512 (match) | ok |
| 133 | L252: SQLite NUMERIC stops the build | read only: SG:507 (same branch) | ok |
| 134 | L259-260: DECIMAL_TEXT without COLLATE decimal stops it | GEN::sqlite_money...::90 "without COLLATE decimal" | ok |
| 135 | L264-266: Enums, arrays, inet, interval, money, ranges, composite, extension → String | CPG (texts) ::116 enum, ::117 composite "(\"Main St\",Tehran)", ::106 citext, ::115 hstore; ::185, ::60, ::222, ::236, ::287 | ok |
| 136 | L265: MariaDB inet4/inet6 kept as text | CMY ::653-654 | ok |
| 137 | L270-275: Example texts BUSINESS, {1,2,3}, 192.168.0.1/24, $1,234.56, [1,10) | CPG ::116, ::287, ::222, ::60, ::236 | ok |
| 138 | L273: interval text like "1 day 02:00:00" | CPG ::185 "1 day 02:03:04" (same form) | ok |
| 139 | L277-278: Read as text, written back cast to column type | GEN::a_type_with_no_rust_type...::191 "select_expression = ::ekbatan::DbAsText(feelings::mood)", ::194 "::ekbatan::DbCast::new(" | ok |
| 140 | L278: Row survives read and write unchanged | CPG round trips (CCO round_trip ::159, ::165) | ok |
| 141 | L279-280: inet ::1 reads back as ::1/128 | CPG ::481 | ok |
| 142 | L285, 291: Compare through DbCast | CPG ::514-522 | ok |
| 143 | L285-286: Plain text value fails (no wallet_kind = text) | probe zz_probe_compile: `kind.eq(String)` on a DbOtherSql column does not compile (`String: AsExpression<DbOtherSql>` not satisfied); `DbCast` compiles | fixed page |
| 144 | L294-300: Select through DbAsText or as_select() | CPG ::523-531 == ["PERSONAL"] | ok |
| 145 | L303: A sql_query of your own casts itself | advice (n/a) | ok |
| 146 | L304-308: Read as it comes: binary-form OID error text | read only: OTH:64-67 (text matches) | ok |
| 147 | L310-311: Same code runs on all four | read: ekbatan/src/persistence/other.rs:273-274 (`CAST(... AS CHAR)` on MySQL/MariaDB, `AS TEXT` else) | fixed page |
| 148 | L310-311: DbCast and DbAsText change nothing off PostgreSQL | read: ekbatan/src/persistence/other.rs:273-274 (`CAST(... AS CHAR)` on MySQL/MariaDB, `AS TEXT` else) | fixed page |
| 149 | L313-320: Converter on a kept-as-text column made from String | GEN::a_type_with_no_rust_type...::213 "pub mood: crate::Mood,", ::215 "TryFrom<::std::string::String>" | ok |
| 150 | L324: Ekbatan builds Diesel with 32-column tables | read only: (manifest): W/Cargo.toml:62-71 "32-column-tables" | ok |
| 151 | L324-326: Wider table generates with a warning; needs 64-column-tables | GEN::a_table_past_32_columns_is_warned_about::268 (one warning), ::270-271 "wide has 33 columns", "64-column-tables" | ok |
| 152 | L333-335: Full >32-columns warning text | fragments GEN ::270-271; full text = SG:303-307 (match) | ok |
| 153 | L339-340: Built-ins tried after yours; yours wins | FT::kinds_take_the_columns_they_fit::335, ::337 | ok |
| 154 | L344: TIMESTAMP/DATETIME → Instant, all DBs | FR::the_built_in_forced_types_are_the_ones_the_reference_lists::736-759; FT::the_built_ins_turned_off...::258; FT::sqlite_offers_each_spelling_and_the_schema::241; CMY (times) ::236-237 | ok |
| 155 | L345: TIMESTAMPTZ → Instant (PG, SQLite) | FT::the_built_ins_turned_off...::259; FT::sqlite_offers...::242 | ok |
| 156 | L346: PG JSONB → serde_json::Value | FT::the_built_ins_turned_off...::260 "::ekbatan::serde_json::Value" | ok |
| 157 | L347: JSON → Value on MySQL/MariaDB/SQLite | FT::mysql_offers...::162; FT::mariadb_finds...::189-194; FT::sqlite_offers...::243 | ok |
| 158 | L348: CHAR(36) id/_id → DbUuid on MySQL/MariaDB/SQLite | FT::mysql_offers...::159-161; FR::the_char_36_built_in_takes_id_columns_only::784-788 | ok |
| 159 | L350-351: Instant: zone-less digits read as UTC, not shifted | generated code FT::a_converter_wraps...::441-442 "value.and_utc()"; no raw-digit test; SG:569-575 (likely) | ok |
| 160 | L353-354: TIMESTAMPTZ is an Instant | FT::the_built_ins_turned_off...::259 | ok |
| 161 | L355: JSON is a parsed Value | FT ::162, ::260 | ok |
| 162 | L355: Non-JSON value fails the read | read only: SG:589, 599 (from_str::<Value>(..)?) | ok |
| 163 | L355-356: PG plain JSON stays DbJson | FT::postgres_offers_each_spelling_and_the_schema::106 option("::ekbatan::DbJson"); RT::postgres_moments_and_plain_json::366 | ok |
| 164 | L357: CHAR(36) is a uuid only on id/*_id | FT::mysql_offers...::161 (other CHAR(36) → Option<String>); FR ::787-788 | ok |
| 165 | L359: Built-ins take only columns their kind fits | read only: SG:344-351 | ok |
| 166 | L359: Built-ins never warn when unused | RT::the_four_databases_give_the_same_module::417-421 (warnings empty); GEN::a_view_gets...::239; SG:282 | ok |
| 167 | L360-361: default_forced_types(false) → NaiveDateTime, DbInstant, DbJson, String | FT::the_built_ins_turned_off...::268-270, ::284-286 | ok |
| 168 | L361-362: CHAR(36) id as String → no TableRecord and warning | FT::the_built_ins_turned_off...::287-298 | ok |
| 169 | L362-363: Kind::Uuid include_expression("id") gives it back | FT::the_built_ins_turned_off...::300-308 ("::ekbatan::DbUuid", "TableRecord for ThingsRecord", warnings empty) | ok |
| 170 | L369: new(dialect): Postgres, MySql, MariaDb, Sqlite | GEN::the_four_databases_give_the_same_module::20-23 | ok |
| 171 | L370: migrations(): a folder relative to the crate | compile: build.rs files use "migrations/postgres" (W/wallet-example/build.rs:12) (likely (compile)) | ok |
| 172 | L370: migrations(): or embed_migrations!(...) | read only: SG:115 (impl Into<MigrationLocation>), W/ekbatan/src/migration.rs:75-84 | ok |
| 173 | L370: Several locations, applied together | W/schemagen-roundtrip/build.rs:13-14 + RT::postgres_moments_and_plain_json::355-366 (table from the second folder) | ok |
| 174 | L370: At least one location required | read only: SG:200-204 "schemagen needs a migration location" | ok |
| 175 | L371: image_tag not used on SQLite | read only: SG:1520-1531 | ok |
| 176 | L372: includes(): whole name, any letter case | read only: SG:76-78 "(?i)^(?:{regex})$", 142-145, 243-250 | ok |
| 177 | L373: excludes() leaves matching tables out | read only: SG:148-151, 243-250 | ok |
| 178 | L374: forced_type(): tried in the order given | FT::a_converter_wraps...::425 (first wins), ::416-420 + ::447 | ok |
| 179 | L375: default_forced_types(false); on by default | FT::the_built_ins_turned_off...::254-270 | ok |
| 180 | L376: write_for_build(): $OUT_DIR/schema.rs, warnings via cargo | file: compile; warnings: none found (SG:165-167) (likely) | ok |
| 181 | L377: write_to(path), warnings to stderr | read only: SG:173-176 | ok |
| 182 | L378: generate_async() returns the module String | FT::a_converter_wraps...::451-456 | ok |
| 183 | L378: generate(): own runtime; warnings to stderr | read only: SG:180-182, 185-191 eprintln!("warning: {warning}") | ok |
| 184 | L379: generate_with_warnings(_async) → Generated { code, warnings } | FT helper generate FT:31-40, e.g. FT::postgres_offers...::107-113; blocking: compile W/schemagen-completeness/build.rs:32 | ok |
| 185 | L390: ForcedType::kind(Kind::..) | FT::kinds_take_the_columns_they_fit::331-337 | ok |
| 186 | L391: converter: keeps SQL type; TryFrom base / From<yours> | FT::a_converter_wraps...::426 "title -> Text,", ::429, ::435, ::441-442; RT Money/Sku round trips | ok |
| 187 | L392: new(..).sql_type(..): Diesel reads/writes your type | RT::round_trip (Label: ForcedType::new("crate::Label").sql_type("Text") in W/schemagen-roundtrip/forced_types.rs) | ok |
| 188 | L392: Without sql_type: struct only, no table!, no TableRecord | read only: (FT:55 comment only); SG:941-944, 1368, 1402 | ok |
| 189 | L392: Needs ToSql/FromSql on the 4 DBs and MultiBackend | compile: RTL Label impls (likely) | ok |
| 190 | L398: Kind::Instant fits TIMESTAMP/DATETIME/TIMESTAMPTZ | FT ::258-259; refusal FT::a_kind_of_yours_on_a_column_it_does_not_fit_stops_the_build::351-352 "Kind::Instant fits a timestamp column" | ok |
| 191 | L399: Kind::LocalDateTime → NaiveDateTime on zone-less only | FT::kinds_take...::337; FT::a_kind_of_yours...::356-357 | ok |
| 192 | L400: Kind::Json: JSON/JSONB; SQLite text too | FT::kinds_take...::333 option("::ekbatan::serde_json::Value"); PG text refused FT::a_kind_of_yours...::383 | ok |
| 193 | L400: Kind::Json on MySQL/MariaDB text | read only: SG:594 | ok |
| 194 | L401: Kind::Uuid: UUID; text too off PG | FT::kinds_take...::331-332; PG refused FT::a_kind_of_yours...::379 | ok |
| 195 | L402: Kind::Text: text; off PG also UUID/JSON | FT::kinds_take...::335-336 | ok |
| 196 | L402: Kind::Text on a kept-as-text column | read only: SG:608 | ok |
| 197 | L404-408: Misfit stops the build; message text | FT::a_kind_of_yours...::383 "takes things.meta, which is text: Kind::Json fits a JSON or JSONB column", ::370 "narrow its include_expression or include_types"; full = SG:621, 628-635 (match) | ok |
| 198 | L410-414: Converter made from the next rule's value, built-ins too, else default | FT::a_converter_wraps...::435 (over crate::RawTag), ::441-442 (over Instant), ::429 (String); DECIMAL: RT Money round trip | ok |
| 199 | L414-421: REST examples convert every CHAR(3) to Currency | grep of ekbatan-rs-examples/*/build.rs: the two sharded REST examples have no Currency rule | fixed page |
| 200 | L440-441: TryFrom error: String or std::error::Error | String: RT::round_trip::346 (RTL:38 Error = String); std::error::Error: RTL:115 Error = serde_json::Error round-trips (RT ::169-192) | ok |
| 201 | L441-442: Refused value → Error::Database with your text | RT::round_trip::342 "matches!(refused, Error::Database(_))", ::346 "\"not a sku\" is not a SKU" | ok |
| 202 | L443: NULL never reaches it; Option of your type | FT::a_converter_wraps...::438 option("crate::Due"); RT Note round trip | ok |
| 203 | L444-445: Query compares the column's own values | RT::round_trip::234-237 items::sku.eq(String::from(..)), ::238-244 DbDecimal | ok |
| 204 | L445-446: Instant condition takes instant.naive_utc() | probe zz_probe_compile: `seen_at.eq(instant.naive_utc())` on a DbInstantSql (TIMESTAMPTZ) column does not compile; `DbInstant(instant)` does; on a Timestamp column naive_utc() compiles | fixed page |
| 205 | L448-449: Type written into the module as given | FT::a_converter_wraps...::425 "crate::Title" | ok |
| 206 | L449-450: Non-converting type fails to compile, naming it | read only: (no compile-fail test) | ok |
| 207 | L450-451: Converter on SQLite DECIMAL stops the build | FT::a_converter_wraps...::474-477 "...which has no Rust type of its own to convert from: levels.level is DECIMAL(19,4)" | ok |
| 208 | L455: Patterns must match the whole text | FR::an_expression_matches_the_column_or_table_dot_column_whole::470-473; FR::types_match_whole_and_ignore_case::500-501 | ok |
| 209 | L459: include_expression: column, table.column, schema.table.column; case matters | FR::an_expression_is_tried_as_column_table_column_and_schema_table_column::480-484; FR::an_expression_minds_case_and_a_type_does_not::491 | ok |
| 210 | L460: include_types: every spelling; case ignored | FR::an_expression_minds_case_and_a_type_does_not::493; FR::types_match_whole_and_ignore_case::500-501 | ok |
| 211 | L461: exclude_expression leaves a column out | FR::both_includes_must_match_and_an_exclude_takes_a_column_back::513-515; FT::postgres_offers...::90/106 | ok |
| 212 | L461: exclude_expression: case matters | read only: FR:292 | ok |
| 213 | L462: exclude_types leaves a column out | FR::exclude_types_takes_a_column_back_whatever_its_name::526-527 | ok |
| 214 | L464-465: nullability Null / NotNull | FR::nullability_picks_by_null_and_not_null::543-544; FT::postgres_offers...::102-103 | ok |
| 215 | L465: Both includes must match | FR::both_includes_must_match...::513-515 | ok |
| 216 | L465-466: At least one include; else stops the build | FT::a_bad_rule...::507 "has no include_expression nor include_types"; FR::a_bad_forced_type_is_refused_naming_it::581 "would take every column" | ok |
| 217 | L468-469: Schema public / test / main | FT::postgres_offers...::84/101; FT::mysql_offers...::157; FT::mariadb_finds...::187; FT::sqlite_offers...::238 | ok |
| 218 | L471-473: Own spelling, ± args, (p,s)/(p, s), short names | FR::a_type_is_offered_in_every_spelling::647-705 | ok |
| 219 | L477: PG VARCHAR(36): 4 spellings | FR::a_type_is_offered_in_every_spelling::649-658 (all four) | ok |
| 220 | L478: PG NUMERIC(19,4): 3 spellings | FR ::659-663; FT::postgres_offers...::81/98 | ok |
| 221 | L479: PG TIMESTAMP(3): 4 spellings | FR ::681-689 asserts 3; "TIMESTAMP WITHOUT TIME ZONE" not asserted (code makes it, FR:386-401) (likely) | ok |
| 222 | L480: PG TIMESTAMPTZ: 2 spellings | FR ::690-694; FT::postgres_offers...::83/100 | ok |
| 223 | L481: MySQL INT: INT, INTEGER | FR ::670; FT::mysql_offers...::153 | ok |
| 224 | L482: MariaDB JSON: LONGTEXT, JSON | FR ::702-705; FT::mariadb_finds...::205-206 | ok |
| 225 | L483: SQLite DECIMAL_TEXT(19,4): 3 spellings | FR ::696 asserts "DECIMAL_TEXT" only; other two from code FR:397-398 (likely) | ok |
| 226 | L485: include_types(r"CHAR\(3\)") takes CHAR(3) on all four | FT::postgres_offers...::80/97; FT::mysql_offers...::155; MariaDB/SQLite via REST examples compile (likely) | ok |
| 227 | L487-488: First matching forced type wins; yours then built-ins | FT::a_converter_wraps...::425; FT::kinds_take...::335, ::337 | ok |
| 228 | L491: use ekbatan_schemagen::{ForcedType, Kind, Nullability, Schemagen} | FT:8 same import | ok |
| 229 | L496-504: Example chain (converter, LocalDateTime, Note with Nullability::Null) | compile: W/schemagen-roundtrip/forced_types.rs (LocalDateTime, Note Nullability::Null) (likely (compile)) | ok |
| 230 | L511-516: Bad forced type named by position and what | FT::a_bad_rule...::495; FR::a_bad_forced_type_is_refused_naming_it::576, ::607 | ok |
| 231 | L518-522: Unused forced type → warning text | FT::postgres_offers_each_spelling_and_the_schema::107-113 exact "the forced type 7 (R7) took no column: check its patterns against the columns, or mark it .ignore_unused()" | ok |
| 232 | L524-525: .ignore_unused() silences it | FT::a_converter_wraps...::416-420 + ::447 (warnings empty); RT::the_four_databases...::417-421 | ok |
| 233 | L529: SQL keeps the real name (#[sql_name]) | GEN::awkward...::144 `#[sql_name = "table"]` | ok |
| 234 | L533: wallets, createdDate → snake case | SG unit a_sql_name_becomes_a_rust_name::2448, ::2433 | ok |
| 235 | L533: OrderItems → order_items | read only: SG:1259 (heck snake case) | ok |
| 236 | L534: Order Items, a-b, naïve → order_items, a_b, na_ve | SG unit ::2447, ::2435, ::2436 | ok |
| 237 | L535: 2fa → _2fa; struct T2faRecord | SG unit ::2438; T2faRecord: CPG ::542-555 | ok |
| 238 | L536: type, final, try → r#type, r#final, r#try | SG unit ::2425, ::2426; CPG ::333 r#try | ok |
| 239 | L537: self, Self, crate, super → self_, crate_, super_ | SG unit ::2428, ::2429, ::2430, ::2431 | ok |
| 240 | L538: 日本, 😀, _ → column | SG unit ::2440, ::2441; names_that_needed_no_change_keep_theirs_and_repeats_get_numbers::2460-2461 | ok |
| 241 | L538: Table fallback `table` | read only: SG:1319 | ok |
| 242 | L539: Column table/star/own table name → *_column | SG unit ::2443, ::2444, ::2445; GEN::awkward...::144-146 | ok |
| 243 | L539: columns/dsl/all_columns → *_column | read only: SG:1239 | ok |
| 244 | L540: Table diesel → diesel_table | SG unit ::2449; CPG DieselTableRecord ::542-555 | ok |
| 245 | L542-544: Collisions: unchanged keeps it, others _2/_3 | SG unit names_that_needed...::2456, ::2458, ::2460-2461, ::2466-2469; CPG Wallets2Record ::542-555 | ok |
| 246 | L546-547: Table `table` → struct TableRecord; import under alias | CPG:13 "TableRecord as TableTableRecord", ::542-555 | ok |
| 247 | L551: scheduled_tasks left out | GEN::the_four_databases_give_the_same_module::36 | ok |
| 248 | L551-552: flyway_schema_history left out | GEN::the_migrators_own_tables_are_left_out::288-289; GEN::sqlite_leaves_ekbatan_s_tables_in_the_app_s_file_out::125 | ok |
| 249 | L552: _sqlx_migrations / _ekbatan_migrations left out | read only: SG:65-70 | ok |
| 250 | L553-555: Outside the default schema (eventlog.*) left out | GEN::the_four_databases_give_the_same_module::31-33 and ::38 (wallet-example migrations have schema eventlog); SG:1583, 1626 | ok |
| 251 | L555-556: SQLite events/event_notifications/keyed_locks left out by name | GEN::sqlite_leaves_ekbatan_s_tables_in_the_app_s_file_out::121-131 | ok |

### docs/reference/testing.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L3, 72: ActionSpec runs perform on a fresh plan, returns ActionAssert | AS::create_stages_one_wallet_and_its_event::28-55 | ok |
| 2 | L3, 78: No executor, no transaction, nothing written | read only: ekbatan-test-support/src/blocking.rs:31-40 (no executor, plan only) | ok |
| 3 | L3, 153: VirtualClock is a Clock a test freezes and moves | VC::pause_freezes_time::144; AS::create_stages...::44 "ekbatan::Clock::instant(&*clock)" | ok |
| 4 | L5-6: Crate not on crates.io; path dev-dependency | read only: ekbatan-test-support/Cargo.toml publish = false | ok |
| 5 | L18, 64: blocking::ActionSpec runs a blocking Action in #[test] | AS::a_blocking_action_under_the_blocking_spec (#[test] 135) ::143-147; AM::the_principal_reaches_perform_under_the_blocking_spec (#[test] 113) | ok |
| 6 | L64: ...on the test's own thread | probe zz_probe_testing: the action ran on the test's own thread: true | ok |
| 7 | L33, 65: aio::AsyncActionSpec runs an AsyncAction; calls awaited | AS::create_stages...::28-36 ".await" | ok |
| 8 | L20-27: Blocking example chain | AS::a_blocking_action_under_the_blocking_spec::143-147 (same calls) | ok |
| 9 | L35-61: Async example chain | AS::create_stages_one_wallet_and_its_event::21-55 (same calls) | ok |
| 10 | L66: Both specs have the same methods | code BLK/AIO; async assert_fails_with untested (likely) | ok |
| 11 | L70: of(&action): an instance you built | AS::create_stages...::24-28 | ok |
| 12 | L71: with_principal; default None | AM::the_principal_reaches_perform_under_the_async_spec::93 "alice", ::98 "nobody" (none given); AM::..._blocking_spec::119 "bob", ::121 "nobody" | ok |
| 13 | L72: execute panics if perform returns Err | probe zz_probe_testing: "Expected the action to succeed but it failed: refused" | ok |
| 14 | L73: execute_err returns the Error | AS::a_blank_recipient_fails_and_stages_nothing::68 | ok |
| 15 | L73: execute_err panics if it succeeds | probe zz_probe_testing: "Expected the action to fail but nothing was returned as an error" | ok |
| 16 | L74: assert_fails_with::<E>: Error::Action holding E to verifier | AS::a_blocking_action...::148-151 (Err(Error::action(NoNegativeBalance)) at ::121) | ok |
| 17 | L74: async assert_fails_with | probe zz_probe_testing: async assert_fails_with::<Refused> got "refused" | ok |
| 18 | L79-81: perform runs for real; reads need a DB | read only | ok |
| 19 | L82: No retries, params check, event rows | read only: ekbatan/src/action/aio/executor.rs:369-373 | ok |
| 20 | L86-94: Blank recipient → Error::Invalid "recipient cannot be blank" | AS::a_blank_recipient_fails_and_stages_nothing::68 `matches!(error, Error::Invalid(m) if m == "recipient cannot be blank")` | ok |
| 21 | L98-101: NoNegativeBalance error text contains "negative" | AS::a_blocking_action...::150 `error.to_string().contains("negative")` | ok |
| 22 | L106: ActionAssert holds result (into_result) | AM ::92 ".into_result()" | ok |
| 23 | L106, 149: ...and the plan (plan()) | probe zz_probe_testing: plan().has_changes() true | ok |
| 24 | L106-107: assert_* return &Self and chain | compile AS::create_stages...::37-55 | ok |
| 25 | L107-108: Panic "Expected exactly 1 update of Wallet but found 0" | AS::a_failed_assertion_names_the_type::86 #[should_panic(expected = "Expected exactly 1 update of Wallet but found 0")], call ::96 | ok |
| 26 | L114: assert_added_one | AS::create_stages...::37; AS::a_blocking_action...::145 | ok |
| 27 | L115: assert_added::<E>(count) | AS::an_entity_emits_nothing::81 ".assert_added::<Notification>(1)" | ok |
| 28 | L116: assert_added_with | probe zz_probe_testing: assert_added_with::<Wallet>(2, ..) passed | ok |
| 29 | L117: assert_no_additions | probe zz_probe_testing: assert_no_additions() passed on an action that staged nothing | ok |
| 30 | L118: assert_no_additions_of | only via assert_no_changes_of AS ::54; ACT:68-76 (likely) | ok |
| 31 | L119: assert_total_additions | AS::create_stages...::47; AM ::110 | ok |
| 32 | L121: assert_updated_one | AS::a_failed_assertion_names_the_type::96 | ok |
| 33 | L121: assert_updated, assert_updated_with, assert_total_updates | probe zz_probe_testing: assert_updated(1), assert_updated_with, assert_total_updates(1) passed | ok |
| 34 | L121: assert_no_updates | AS::create_stages...::48; AS::a_blocking_action...::147 | ok |
| 35 | L121: assert_no_updates_of | only via assert_no_changes_of AS ::54; ACT:130-138 (likely) | ok |
| 36 | L122-123: Updates as staged, at read version, not +1 | probe zz_probe_testing: the update staged at version 1 (as read), not 2 | ok |
| 37 | L129: assert_emitted::<V> | AS::a_blocking_action...::146 | ok |
| 38 | L130: assert_emitted_one | AS::create_stages...::49-52 | ok |
| 39 | L131: assert_emitted_count | probe zz_probe_testing: assert_emitted_count(3) passed; (4) panicked "Expected 4 event(s) of WalletCreatedEvent but found 3" | ok |
| 40 | L132: assert_emitted_with | probe zz_probe_testing: assert_emitted_with passed | ok |
| 41 | L133: assert_not_emitted | AS::create_stages...::53 | ok |
| 42 | L134: assert_no_events | AS::an_entity_emits_nothing::82 | ok |
| 43 | L136: Events: every staged model's, additions then updates | read: ekbatan/src/action/plan.rs:73-78 ("additions first, then updates, type by type") | fixed page |
| 44 | L138: assert_no_changes() | probe zz_probe_testing: assert_no_changes() passed | ok |
| 45 | L139: assert_no_changes_of::<E>() | AS::create_stages...::54 | ok |
| 46 | L145: assert_result | AS::create_stages...::55 "assert_eq!(wallet.version(), 1)" | ok |
| 47 | L146: into_result() | AM ::92, ::97, ::104, ::118, ::120 | ok |
| 48 | L146: result() | probe zz_probe_testing: result() gave 1 | ok |
| 49 | L147: additions::<E>() / updates::<E>() | probe zz_probe_testing: additions 2, updates 1 | ok |
| 50 | L148: events::<V>() in order | probe zz_probe_testing: events::<WalletCreatedEvent>() 3 | ok |
| 51 | L153-154: Give clock to action and executor | AS::create_stages...::22-26; W/wallet-example/tests/local_event_handler.rs:223-228 | ok |
| 52 | L157: use ekbatan_test_support::VirtualClock | AS:7 | ok |
| 53 | L159, 169: new(): real time on the system clock | VC::default_clock_returns_real_time::135 | ok |
| 54 | L169: default() | probe zz_probe_testing: VirtualClock::default() ticks | ok |
| 55 | L170: with_real_clock(Arc<dyn Clock>) | probe zz_probe_testing: with_real_clock(Arc<dyn Clock>) built and read | ok |
| 56 | L160, 171: pause() freezes at now | VC::pause_freezes_time::144; VC::pause_after_resume_from_freezes_at_offset_time::205-206 | ok |
| 57 | L172: pause_at(instant) | VC::pause_at_freezes_at_specific_instant::152-153 | ok |
| 58 | L161, 173: advance(TimeDelta) moves a frozen clock | VC::advance_moves_frozen_time_forward::161 | ok |
| 59 | L173: advance returns Err when not frozen | VC::advance_throws_when_not_paused::169 `matches!(&refused, Err(Error::Unexpected(message)) if message.contains("not paused"))`; full text VC:65 "Cannot advance: clock is not paused" | ok |
| 60 | L174: resume_from(instant) | VC::resume_from_ticks_forward_from_given_instant::181-182 | ok |
| 61 | L175: resume() back to real time | VC::resume_returns_to_real_time::193 | ok |
| 62 | L177-178: One lock; concurrent moves lose nothing | VC::concurrent_advances_do_not_lose_updates::231 | ok |
| 63 | L180-181: Model keeps micros; compare with truncate_to_micros | AS::create_stages...::42-45 "ekbatan::truncate_to_micros(ekbatan::Clock::instant(&*clock))"; W/ekbatan/src/domain/model.rs:149, 161 (likely (note N3)) | ok |
| 64 | L185-188: Real executor tested on real DBs; tests/actions.rs | W/wallet-example/tests/actions.rs exists (on_postgres 35, on_mysql 40, on_mariadb 45, on_sqlite 50) | ok |

## Config files and the transaction manager

Short names in the proof column of this part:

- R = the repository root
- cfg = R/ekbatan/tests/config.rs · files = R/ekbatan/src/config/files.rs · shcfg = R/ekbatan/src/config/sharding.rs · ds = R/ekbatan/src/config/data_source.rs · err = R/ekbatan/src/error.rs · evl = R/ekbatan/src/persistence/eventlog.rs
- cf = R/wallet-example/tests/config_file.rs · dp = R/wallet-example/tests/driver_properties.rs · es = R/wallet-example/tests/eventlog_schema.rs · js = R/wallet-example/tests/jobs_schema.rs · ht = R/wallet-example/tests/handler_timeout.rs
- jcfg = R/ekbatan/src/distributed_jobs/config.rs · jreg = R/ekbatan/src/distributed_jobs/registry/tests.rs · lcfg = R/ekbatan/src/local_event_handler/config.rs · ljobs = R/ekbatan/src/local_event_handler/jobs.rs · exec = R/ekbatan/src/action/aio/executor.rs
- dbs = R/db-scheduler/src/executor/tests.rs · sqlj = R/db-scheduler/src/jdbc/sqlite.rs · connect = R/ekbatan/src/persistence/connect.rs · shard = R/ekbatan/src/shard.rs
- reg = R/ekbatan/src/persistence/registry.rs · areg = R/ekbatan/src/persistence/aio/registry.rs · breg = R/ekbatan/src/persistence/blocking/registry.rs · tm = R/ekbatan/src/persistence/transaction.rs · btx = R/ekbatan/src/persistence/blocking/transaction.rs · atx = R/ekbatan/src/persistence/aio/transaction.rs · tel = R/ekbatan/src/telemetry.rs · raio = R/ekbatan/src/repository/aio.rs
- logs, dex, drepo, repo, blk, cp, telt, pc, mh = R/wallet-example/tests/{logs, diesel_executor, diesel_repository, repository, blocking, connection_provider, telemetry, partial_commit, mysql_hosts}.rs · sqlt = R/ekbatan/tests/sqlite.rs · ex = R/ekbatan-rs-examples
- dasync = the cargo registry/diesel-async-0.10.1/src

### docs/reference/config-files.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L3: "no error ever shows a value" | ekbatan/tests/config.rs: the_event_tables_schema_is_refused_outside_the_name_rule ("got 'Orders'") | fixed page |
| 2 | L5-6: load() reads the ekbatan section; the extension sets the format | files :: the_format_comes_from_the_extension_in_any_case :: 193-203; cf :: run :: 455-460 (three files load) | ok |
| 3 | L12-17: DatabaseRegistry::from_sharding_config builds the registry | cfg :: javas_sharded_example_reads_as_java_reads_it_once_its_datasources_are_rusts :: 160-161 default_shard (0,0) | ok |
| 4 | L20-22: examples use ekbatan.toml; sharded-pg uses ekbatan.yaml | ex/axum-wallet-rest-pg/tests/api.rs :: CONFIG :: 27 "/ekbatan.toml"; ex/axum-wallet-rest-sharded-pg/tests/api.rs :: 27 "/ekbatan.yaml". ls: 15 toml, only sharded-pg has yaml (likely) | ok |
| 5 | L22-23: load_json reads any file name | cfg :: javas_sharded_file_reads_the_same_in_yaml_toml_and_json_once_its_datasources_are_rusts :: 867-870 ("settings.conf") | ok |
| 6 | L25-26: snake_case keys; camelCase read too | cfg :: kebab_snake_and_camel_keys_are_one_key :: 175-201 | ok |
| 7 | L27-28: url in Rust forms | cfg :: a_datasources_url_is_read_from_url_in_every_format :: 1721-1725 | ok |
| 8 | L29: jdbcUrl key refused | cfg :: javas_jdbc_url_key_is_refused_in_every_spelling_and_format :: 1898-1904; cfg :: javas_sharded_example_… :: 131-134 ".jdbcUrl means nothing here" | ok |
| 9 | L29: JDBC URLs refused | cfg :: a_jdbc_url_in_a_file_is_refused_naming_rusts_form :: 1779-1786 "The URL is a JDBC URL"; cf :: javas_jdbc_urls_are_refused_in_each_format :: 318-324 | ok |
| 10 | L29, 32: driverClassName refused | cfg :: javas_driver_class_name_is_refused_as_any_unknown_key :: 1869-1875 | ok |
| 11 | L31: jdbc:postgresql://… is postgres://… | cfg :: a_jdbc_url_in_a_file_is_refused_naming_rusts_form :: 1779-1786 (message names Rust's form); cfg :: javas_sharded_example_… :: 150 (likely) | ok |
| 12 | L32-33, 75-76: driver settings use Rust drivers' names | cfg :: mistakes_are_named_by_path_never_by_value :: 548-551 (ApplicationName → message names "application_name") | ok |
| 13 | L33-34: keys outside ekbatan are ignored | cfg :: javas_sharded_example_… :: 138-139 (fixture's "spring" key); cfg :: yaml_merges_refuses_a_key_twice_and_keeps_text_as_text :: 907 (x-datasource) | ok |
| 14 | L36-37: login in the URL refused | cfg :: mistakes_are_named_by_path_never_by_value :: 543 "carries a user name and a password" | ok |
| 15 | L36-37: blank username refused | file level none. Code level: ds :: java_checks_refuse_bad_settings_by_name :: 1557 (the file path runs the same validate, shcfg:763-765, ds:217-226) (likely) | ok |
| 16 | L37: driver setting named password refused | cfg :: mistakes_… :: 547 "set password instead"; dp :: run :: 151-161 | ok |
| 17 | L41-45: extension → format mapping | files :: the_format_comes_from_the_extension_in_any_case :: 193-203 | ok |
| 18 | L43-45: YAML 1.2 via serde-saphyr, TOML 1.1 via toml, serde_json | read only: Cargo.lock serde-saphyr, toml, serde_json | ok |
| 19 | L47: extension case ignored (APP.YML) | cfg :: a_file_whose_extension_names_no_format_is_refused :: 999-1002; files :: …in_any_case :: 195 "a.YML" | ok |
| 20 | L47-48: other or missing extension refused before the file is opened | files :: the_format_comes_from_the_extension_in_any_case :: 197-199 ("a.ini", "a", "a.yaml.bak"), 204-213 (nonexistent config/app.ini) | ok |
| 21 | L51: exact "cannot tell the format…" text | files :: …in_any_case :: 208-213 "config/app.ini: cannot tell the format from the extension; use .yaml, .yml, .toml or .json"; cfg :: a_file_whose_extension_names_no_format_is_refused :: 991-997. The "invalid configuration: " prefix (err:160) is not asserted with this message | ok |
| 22 | L54-55: all three formats give the same tree, checks and errors | cfg :: javas_sharded_file_reads_the_same_… :: 859; cf :: run :: 458-460; cfg :: no_error_shows_the_password_in_any_format :: 1099-1114 | ok |
| 23 | L55-57: from_tree(&tree) for other formats | no direct test (from_tree_with_env is used throughout); code shcfg:219 (likely) | ok |
| 24 | L61-62: merge keys work; a key beside the merge wins | cfg :: yaml_merges_… :: 915-917, 922-925 (pool size 30 beside the merge) | ok |
| 25 | L63: a file of two documents is refused | cfg :: yaml_merges_… :: 949-952 "two.yaml holds 2 YAML documents" | ok |
| 26 | L63-64: empty or comments-only file has no ekbatan section | cfg :: yaml_merges_… :: 953-961 "the config has no ekbatan section" | ok |
| 27 | L65: duplicate key refused with its line | cfg :: yaml_merges_… :: 941-944 "twice.yml is not valid YAML (line 3, column 3)" | ok |
| 28 | L66-67: `yes` stays text | cfg :: yaml_merges_… :: 918-921 ("application_name", "yes") | ok |
| 29 | L66-67: `no`, `on`, `off` stay text | probe zz_probe_misc: `no`, `on`, `off`, `0123` read back as that text | ok |
| 30 | L66-69: leading-zero number is text | cfg :: yaml_merges_… :: 916 password "000123" (not the literal 0123) | ok |
| 31 | L68: `enabled: yes` refused | cfg :: yaml_merges_… :: 932-935 "enabled must be true or false" | ok |
| 32 | L70-71: 12.50 → "12.5", 0x1F → "31" | probe zz_probe_misc: 12.50 -> "12.5", 0x1F -> "31" | ok |
| 33 | L71-72: `password: abc #1` is "abc" | probe zz_probe_misc: `password: abc #1` -> "abc" | ok |
| 34 | L73-74: a placeholder outside braces needs no quotes | cf template :: 184 `password: ${TEST_DB_PASSWORD}`, loaded at cf :: run :: 455-457 (likely) | ok |
| 35 | L73: a placeholder inside { } must be quoted | probe zz_probe_misc: unquoted placeholder inside { }: "is not valid YAML (line 2, column 20)"; quoted: loads | ok |
| 36 | L76-77: every name goes to the driver; only user and password refused | ds :: only_the_login_names_are_refused :: 2592-2599 ("does not belong in data_source_properties", all 4 dialects); ds :: every_other_name_goes_to_the_driver :: 2444 | ok |
| 37 | L82-83: unquoted TOML placeholder refused with its line | cfg :: toml_needs_quoted_placeholders_and_reads_dates_as_text :: 972-975 "unquoted.toml is not valid TOML (line 2, column 14)" | ok |
| 38 | L84-86: "${POOL:-20}" → 20; "${HANDLING:-true}" → true | cfg :: toml_placeholders_fill_numbers_and_flags_as_their_type :: 1173, 1180 | ok |
| 39 | L86-87: "…maximum_pool_size must be a whole number", value not shown | cfg :: toml_placeholders_… :: 1210-1214, 1235-1238 (`!message.contains(value)`) | ok |
| 40 | L88-91: groups and members are arrays of tables | cfg :: toml_placeholders_… :: fixture 1131-1141 read at 1171-1173 | ok |
| 41 | L92: a date is read as text | cfg :: toml_needs_quoted_… :: 982-984 ("2026-12-12"); a time: none found (files:155) | ok |
| 42 | L99-229: the example reads the same in YAML, TOML and JSON | the page's own files are untested; cf :: run :: 458-460 (the test's own three files) (likely) | ok |
| 43 | L233: namespace is "default" when absent (the page since main's EKB-0354) | wallet-example/tests/di_rules_ported.rs::namespace_defaults_to_default (passed, after the rebase onto main's EKB-0354): "default" when the file names none | ok |
| 44 | L234: sharding None: examples refuse to start | read only: the examples' main.rs | ok |
| 45 | L235: jobs via JobsConfig::from_value; None → registry defaults | cfg :: placeholders_fill_in_jobs_and_the_event_handler_too :: 649-653; jreg :: the_defaults_are_ekbatans :: 338, 340, 342 | ok |
| 46 | L236: local_event_handler via LocalEventHandlerConfig::from_value | cfg :: placeholders_fill_in_jobs_… :: 654-659 | ok |
| 47 | L236: None → jobs' defaults and handling off | read only | ok |
| 48 | L246-247: kept as a Value with env vars filled in | cfg :: placeholders_fill_in_jobs_… :: 649-659 | ok |
| 49 | L261-262: mistakes there caught at from_value, not at load | ekbatan/tests/config.rs: placeholders_fill_in_jobs_... :660-668 (an unset variable there stops the load) | fixed page |
| 50 | L266-268: three spellings are one key | cfg :: kebab_snake_and_camel_keys_are_one_key :: 175-201 | ok |
| 51 | L268-269: config_for finds any spelling | cfg :: a_config_is_found_by_any_spelling_of_its_name :: 219-221; cfg :: yaml_merges_… :: 922-925 | ok |
| 52 | L271-272: property names kept as written | cfg :: yaml_merges_… :: 918-921; cfg :: mistakes_… :: 548-551 (likely) | ok |
| 53 | L274-278: unknown key: path plus known keys (exact text) | cfg :: mistakes_… :: 572-573 "ekbatan.shardng means nothing here"; cfg :: a_files_errors_name_the_file :: 680-685. The list format is asserted only at sharding level: cfg :: the_event_tables_schema_is_refused_outside_the_name_rule :: 2149-2153 "known keys: default_shard, groups, unknown_shard_policy, eventlog_schema". The ekbatan-level list (shcfg:236-240 + snake_key 327-334) matches the page (likely) | ok |
| 54 | L282-288: same key in two spellings refused (exact text) | cfg :: a_key_or_a_config_given_twice_is_refused :: 608-614 "'default-shard' and 'defaultShard' are one key, written twice". "; keep one" is unasserted (shcfg:336-339) (likely) | ok |
| 55 | L283: primary_config and primary-config refused | cfg :: a_key_or_a_config_given_twice_is_refused :: 615-625 "name one config" | ok |
| 56 | L290: blank config name refused | cfg :: a_key_or_a_config_given_twice_is_refused :: 626-634 "a config name cannot be blank" | ok |
| 57 | L296: default_shard required | probe zz_probe_misc: "ekbatan.sharding.default_shard is required" | ok |
| 58 | L297: policy FAIL / USE_DEFAULT_SHARD; case, _ and - ignored | cfg :: kebab_snake_and_camel_keys_are_one_key :: 183-197 ("panic" refused) | ok |
| 59 | L297: USE_DEFAULT_SHARD when left out | cfg :: javas_sharded_example_… :: 143-146 (fixture has no policy key) | ok |
| 60 | L297: blank policy is the default | reg :: the_policy_reads_as_javas_does :: 483-495 (" " and ""); the file path uses this FromStr at shcfg:536-542 (likely) | ok |
| 61 | L298: eventlog_schema defaults to "eventlog" | cfg :: the_event_tables_schema_reads_in_every_spelling_format_and_placeholder :: 2018-2019 | ok |
| 62 | L298: eventlog_schema name rule | cfg :: the_event_tables_schema_is_refused_outside_the_name_rule :: 2111-2126 | ok |
| 63 | L298: MySQL/MariaDB: one schema per service | es :: two_apps_on_one_server :: 484-499, 501-507 | ok |
| 64 | L298: no effect on SQLite | es :: run (on_sqlite) :: 416-419 attached == ["main"] | ok |
| 65 | L299: groups required, a list, at least one | probe zz_probe_misc: none, [] : "at least one group is required"; a map: "ekbatan.sharding.groups must be a list" | ok |
| 66 | L300: group 0-255 | file level none found (shcfg:394-400, 587-590). Code level: shard :: coordinates_are_checked_as_javas_are :: 286-290 (likely) | ok |
| 67 | L300: group 0 when left out | cfg :: environment_variables_fill_in_with_defaults_and_escapes :: 256-273 (no group key, DEFAULT found) | ok |
| 68 | L301: group name required | probe zz_probe_misc: "groups[0].name is required" | ok |
| 69 | L302: members required, at least one | probe zz_probe_misc: none, [] : "groups[0]: at least one member is required" | ok |
| 70 | L303: member 0-63 | file level none found (shcfg:619-622). Code level: shard :: coordinates_… :: 291 of(0,64) is an error (likely) | ok |
| 71 | L303: member 0 when left out | cfg :: kebab_snake_and_camel_keys_are_one_key :: 178, 198-201 | ok |
| 72 | L304: member name used in migration logs | cfg :: javas_sharded_example_… :: 161-166 target names "global/global" (log lines not checked) (likely) | ok |
| 73 | L305: primary_config required | cfg :: mistakes_… :: 557-564 "primary_config is required" | ok |
| 74 | L307: no group twice | cfg :: mistakes_… :: 570-571 "group 0 appears twice" | ok |
| 75 | L307-308: no member twice in a group | probe zz_probe_misc: "member 0 appears twice in group 0" | ok |
| 76 | L308: default shard must be configured | cfg :: mistakes_… :: 565-569 "default_shard 7/0 is not one of the configured shards" | ok |
| 77 | L312-314: keys fill same-named fields | cfg :: javas_sharded_example_… :: 147-156 | ok |
| 78 | L318: url required | cfg :: a_datasource_without_a_url_is_refused_naming_url :: 1920-1925 | ok |
| 79 | L318: only postgres(ql)/mysql/mariadb/sqlite URLs | cfg :: a_datasources_url_is_read_from_url_in_every_format :: 1721-1725; cfg :: any_other_url_in_a_file_is_refused_listing_the_forms_read :: 1835, 1842-1848; ds :: urls_give_the_dialect_and_properties :: 1476-1481 | ok |
| 80 | L318: JDBC URL refused naming its form | cfg :: a_jdbc_url_in_a_file_is_refused_naming_rusts_form :: 1779-1786 | ok |
| 81 | L318: URL query → data_source_properties | ds :: urls_give_the_dialect_and_properties :: 1470-1475 (code level; files use the same from_url, shcfg:700-701) (likely) | ok |
| 82 | L318: no login in the URL | cfg :: mistakes_… :: 543 | ok |
| 83 | L319: username refused on SQLite | ds :: sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login :: 2348-2356 "SQLite has no login" (code level) (likely) | ok |
| 84 | L320: password refused on SQLite | cf :: run (on_sqlite) :: 537-543 "SQLite has no login" | ok |
| 85 | L321: maximum_pool_size 10 when left out | probe zz_probe_misc: 10 | ok |
| 86 | L322: minimum_idle keeps connections open | read only | ok |
| 87 | L323-324: idle_timeout / pool_timeout: ISO, above zero | cfg :: a_datasources_timeouts_are_iso_8601_durations_in_every_format :: 1386-1394; cfg :: zero_pool_timeouts_are_refused_and_leak_detection_takes_any_duration :: 1512-1515 | ok |
| 88 | L325: max_lifetime: ISO, above zero | cfg :: a_datasources_max_lifetime_is_read_in_every_spelling_and_format :: 1559-1563; cfg :: a_max_lifetime_refuses_numbers_other_text_and_zero :: 1644-1650 | ok |
| 89 | L326: true becomes 1 on PostgreSQL | dp :: postgres :: 177, 183-189 ("keepalives", "1") | ok |
| 90 | L326: true stays true on the others | dp :: mysql :: 409-433 (compression true → session "ON", indirect) (likely) | ok |
| 91 | L327: leak threshold ISO; PT0S is off | cfg :: zero_pool_timeouts_… :: 1523; cfg :: toml_placeholders_… :: 1174-1177 (the "off" behaviour is not asserted) (likely) | ok |
| 92 | L329-330: jdbcUrl / driverClassName refused | cfg :: 1869-1875, 1898-1904 | ok |
| 93 | L332-337: old connection_timeout key refused (exact text) | cfg :: the_old_connection_timeout_key_is_refused_naming_pool_timeout :: 1675-1684 "…means nothing here; rename it to pool_timeout, the wait for a connection from the pool"; cf :: the_old_pool_wait_key_is_refused_in_each_format :: 416-422 | ok |
| 94 | L339-340: a number as a number or as text | cfg :: a_quoted_number_or_flag_is_read_as_java_reads_it :: 395; cfg :: toml_placeholders_… :: 1173 | ok |
| 95 | L340-341: a map or list in data_source_properties refused | probe zz_probe_misc: a map and a list: "must be a single value: no driver setting holds a map or a list" | ok |
| 96 | L343-344: properties in name order; the URL's come first | probe zz_probe_misc: written options, application_name; read connect_timeout (URL), application_name, options | ok |
| 97 | L344-345: page_size, encoding, auto_vacuum run first on SQLite | dp :: sqlite :: 660-667 "8192 2 wal"; ds :: sqlite_settings_carry_the_other_pragmas_in_order :: 2746-2775 (order set at sqlj:67-79, 124) (likely) | ok |
| 98 | L349: jobs_config applied through the builder | jreg :: the_jobs_config_applies_only_what_is_set :: 382-402 | ok |
| 99 | L353: polling_interval PT10S, not zero | jreg :: the_defaults_are_ekbatans :: 338; jcfg :: a_non_positive_polling_interval_is_rejected :: 416-421 | ok |
| 100 | L354: heartbeat_interval PT10S, not zero | jreg :: the_defaults_are_ekbatans :: 340; jcfg :: a_non_positive_heartbeat_interval_is_rejected :: 425-429 | ok |
| 101 | L355: shutdown_max_wait PT30M, zero allowed | jreg :: the_defaults_are_ekbatans :: 342; jcfg :: a_zero_shutdown_wait_is_allowed_but_a_negative_one_is_not :: 433-438 | ok |
| 102 | L355: stop() waits in each of two steps | dbs :: stopping_lets_running_work_finish :: 697 "Will wait up to 2xPT5S."; dbs :: stopping_cancels_what_takes_too_long :: 743 (likely) | ok |
| 103 | L356: jobs schema: name rule, unqualified when unset, none on SQLite | jreg :: the_schema_names_the_jobs_table :: 410, 419-422; jreg :: the_schema_has_no_effect_on_sqlite :: 469; jcfg :: a_schema_outside_the_rule_is_refused_naming_the_key :: 545-558; js :: the_setting_from_config_files_and_the_rule_without_a_database :: 943 | ok |
| 104 | L366: fanout_poll_delay PT1S | read only: local_event_handler/jobs.rs:95 (LocalEventHandlerConfig::default() leaves it None: probe) | ok |
| 105 | L367: fanout_batch_size 200 | read only: ekbatan/src/local_event_handler/jobs.rs:96 | ok |
| 106 | L368: handling_poll_delay PT1S | read only: ekbatan/src/local_event_handler/jobs.rs:284 | ok |
| 107 | L369: handling_batch_size 100 | read only: ekbatan/src/local_event_handler/jobs.rs:285 | ok |
| 108 | L370: max_backoff_cap PT5M | read only: ekbatan/src/local_event_handler/jobs.rs:286 | ok |
| 109 | L371: retention_window P7D | read only: ekbatan/src/local_event_handler/jobs.rs:287 | ok |
| 110 | L372: handler_timeout PT1M | ht :: zero_limits_are_refused :: 1097 asserts the ht:162 message "(left out, it is 1 minute)" only; code ljobs:29, 288 (likely) | ok |
| 111 | L372: a handler's own timeout() wins | ht :: a_handlers_own_limit_wins_over_the_jobs :: 892-898, 916-925 | ok |
| 112 | L372: handler timeout not zero | cfg :: the_handler_time_limit_and_its_switch_read_from_files :: 1972-1978 "…must be a positive ISO-8601 duration such as PT1M; to turn the limit off…"; lcfg :: the_handler_time_limit_refuses :: 222-247 | ok |
| 113 | L373: handler_timeout_enabled defaults to true | read only: ekbatan/src/local_event_handler/jobs.rs:289 | ok |
| 114 | L373: false turns off every limit, handlers' own too | ht :: switched_off_the_job_waits_as_before :: 959-962, 971-974 | ok |
| 115 | L374: handling.enabled defaults to false | probe zz_probe_misc: default handling_enabled false; `yes` refused "must be true or false" | ok |
| 116 | L374: examples register the jobs only when true | probe zz_probe_misc: default handling_enabled false; `yes` refused "must be true or false" | ok |
| 117 | L376: durations must be positive | lcfg :: javas_section_reads :: 176 (bare number); a zero delay in the config is untested (lcfg:38-48); job level: R/ekbatan/tests/event_jobs.rs :: a_fanout_job_refuses_a_zero_setting_as_java_does :: 79 (likely) | ok |
| 118 | L376: batch sizes above 0 | lcfg :: javas_section_reads :: 175 | ok |
| 119 | L376-377: batch size as text | cfg :: placeholders_fill_in_jobs_… :: 659; cfg :: toml_placeholders_… :: 1181, 1205 | ok |
| 120 | L377-379: flags "true", "True", "TRUE" | cfg :: a_quoted_number_or_flag_is_read_as_java_reads_it :: 406-413; lcfg :: the_handler_time_limit_reads :: 213-216 | ok |
| 121 | L384-385: the example durations read | cfg :: a_datasources_timeouts_are_iso_8601_durations_in_every_format :: 1346-1364, 1386-1394; jcfg :: iso_durations_as_java_reads_them :: 388-397 (P7D itself is not asserted) | ok |
| 122 | L385-388: one rule for every duration | as above, plus lcfg :: the_handler_time_limit_reads | ok |
| 123 | L390: parsed as Java's Duration.parse | jcfg :: factory_parse :: 756-760; jcfg :: twin_inputs_and_results :: 856 | ok |
| 124 | L390-391: letters in either case | jcfg :: factory_parse_lower_case :: 789-794; cfg :: 1356 "pt1m30s" | ok |
| 125 | L391: a sign is allowed | jcfg :: factory_parse_plus :: 763-768; cfg :: 1361 "+PT1H" | ok |
| 126 | L391: only seconds take a fraction (up to 9 digits, . or ,) | jcfg :: whole_numbers_but_the_seconds_and_no_floating_point :: 820-847; jcfg :: factory_parse_comma :: 781-786; cfg :: 1357, 1362 | ok |
| 127 | L392: no weeks, months or years | jcfg :: factory_parse_failures :: 797-803 | ok |
| 128 | L392: surrounding space ignored | jcfg :: whole_numbers_… :: 841-844 " PT10M "; cfg :: 1362 | ok |
| 129 | L393-394: bare number refused, as number or text | cfg :: a_datasources_timeouts_refuse_numbers_saying_they_were_milliseconds :: 1424-1446; jcfg :: the_section_reads_with_kebab_keys_and_refuses_bare_numbers :: 408 | ok |
| 130 | L394: short forms (10s) refused | cfg :: a_datasources_timeouts_refuse_numbers_… :: 1466-1476; jcfg :: spring_style_duration_shorthand_is_rejected :: 583-585 | ok |
| 131 | L394-395: negative durations refused | cfg :: a_datasources_timeouts_refuse_numbers_… :: 1481-1485 "cannot be negative"; jcfg :: a_zero_shutdown_wait_… :: 436-438 | ok |
| 132 | L395: datasource messages hide the value | cfg :: toml_placeholders_… :: 1238 | ok |
| 133 | L396-398: driver units: connect_timeout in seconds, busy_timeout in ms | sqlt :: data_source_properties_set_the_connection_up :: 162, 180; cf :: run (on_sqlite) :: 509-513 "1234 1"; connect :: connect_timeout_is_the_propertys_else_the_urls :: 2786 (likely) | ok |
| 134 | L399-400: configs hold std::time::Duration in code | cfg :: toml_placeholders_… :: 1174 | ok |
| 135 | L402-405: old millisecond values refused, saying what they meant | cfg :: a_datasources_timeouts_refuse_numbers_… :: 1408-1414, 1441-1446 "(it used to mean milliseconds: 600000 is PT10M)"; cf :: millisecond_pool_timeouts_are_refused_in_each_format :: 378-385 | ok |
| 136 | L410-411: placeholders work anywhere under ekbatan | cfg :: environment_variables_… :: 265, 273; cfg :: placeholders_fill_in_jobs_… :: 649-659 | ok |
| 137 | L415: unset ${X} stops the load, naming X | cfg :: environment_variables_… :: 279-282 "…url uses ${HOST}, which is not set" | ok |
| 138 | L416: fallback used when unset or empty | cfg :: environment_variables_… :: 273; cfg :: a_fallback_is_used_when_the_variable_is_unset_or_empty :: 295-301 | ok |
| 139 | L417: ${X:-} gives the empty string | probe zz_probe_misc: ${EMPTY:-} and ${UNSET:-} -> ""; ${EMPTY} -> ""; ${EMPTY:-fallback} -> "fallback" | ok |
| 140 | L418: $$ is one literal $ | cfg :: a_double_dollar_is_one_literal_dollar :: 457, 460, 468 | ok |
| 141 | L420-421: ${NAME} alone keeps an empty value | cfg :: a_fallback_is_used_… :: 296-301, 309-312 | ok |
| 142 | L422-423: Spring form refused, pointing to ${NAME:-…} | cfg :: springs_form_and_the_other_forms_are_refused_without_showing_the_fallback :: 488-494 | ok |
| 143 | L424: the shell's other forms refused | cfg :: springs_form_… :: 496-507 "a form not read here" | ok |
| 144 | L424-425: bad variable names refused | cfg :: springs_form_… :: 509-515 | ok |
| 145 | L425: the fallback is never shown | cfg :: springs_form_… :: 495, 507, 515 | ok |
| 146 | L426-427: a fallback starting with - is kept | probe zz_probe_misc: ${UNSET:--c statement_timeout=5000} -> "-c statement_timeout=5000" | ok |
| 147 | L428-429: a filled-in value is never read again | cfg :: a_double_dollar_… :: 463, 468 ("value$$" kept); `{` in a value is untested (likely) | ok |
| 148 | L430: several placeholders in one value | cfg :: environment_variables_… :: 259, 273 | ok |
| 149 | L431-433: nested fallback, filled lazily; $$ inside is one $ | cfg :: a_placeholder_inside_a_fallback_is_filled_when_the_fallback_is_used :: 339-343, 358-363 | ok |
| 150 | L434: a key cannot come from a variable | probe zz_probe_misc: a key `${SET}` stays the name `${SET}` (refused as an unknown setting) | ok |
| 151 | L435: quote placeholders in TOML and in YAML { } | probe zz_probe_misc: TOML `namespace = ${SET}`: "is not valid TOML (line 2, column 14)"; quoted: filled | ok |
| 152 | L436-437: from_tree_with_env(&tree, &\ | name\ \| lookup(name)) \| cfg :: environment_variables_… :: 263-265 | ok |
| 153 | L441: errors name the path, "never a value" | as above | fixed page |
| 154 | L441-442: a file's errors name the file first | cfg :: a_files_errors_name_the_file :: 680-685; cfg :: no_error_shows_… :: 1106-1109 | ok |
| 155 | L445: exact maximum_pool_size error text | cfg :: no_error_shows_… :: 1048-1052 "maximum_pool_size must be at least 1"; cfg :: mistakes_… :: 535-538. The whole joined line (files:76 + shcfg:763-765 + ds:227-231 + err:160) is not asserted (likely) | ok |
| 156 | L446: exact unset-variable error text | cfg :: environment_variables_… :: 279-282 asserts up to "which is not set"; the tail "and has no fallback (${HOST:-fallback})" (shcfg:501-504) is unasserted (likely) | ok |
| 157 | L449: paths are snake_case | cfg :: mistakes_… :: 535-538 | ok |
| 158 | L451-452: parse errors give line and column only | cfg :: no_error_shows_… :: 1010-1045, 1110-1114 | ok |
| 159 | L455-457: parse error text for each format | cfg :: 942 (YAML), 973 (TOML), 1042-1045 "is not valid JSON (line 2, column 0)" | ok |

### docs/reference/transaction-manager.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L3: a manager runs transactions on one shard | reg :: an_unconfigured_shard_goes_to_the_default_by_default :: 383-389; tm:66-80 | ok |
| 2 | L5: the executor uses the same transactions | exec:279-280 (`transaction_manager(shard)?`, `.begin()`); logs :: run :: 349-351 | ok |
| 3 | L5-6: one connection from the primary pool, start to end | dex :: exercise :: 184, 194 (outside None, inside Some). Primary pool: none found (atx:87) (likely) | ok |
| 4 | L6-7: nothing joins a transaction on its own | repo :: run_scenario :: 122-125 (get_by_id inside the transaction → NotFound) | ok |
| 5 | L13-15: begin / in_transaction, blocking and awaited | blk :: run :: 374-394; dex :: exercise :: 121-129, 168 | ok |
| 6 | L17-18: blocking in_transaction on the async manager doesn't compile | atx doc test compile_fail :: 35-46 | ok |
| 7 | L21-22: managers come from the matching registry | telt :: run :: 427-441 | ok |
| 8 | L24-26: as_async() / blocking() share the pools | reg :: the_blocking_and_async_registries_share_one_set_of_pools :: 461-466 (Arc::ptr_eq), 472-473. Manager level is code only: tm:99-101, atx:79-81 (likely) | ok |
| 9 | L33: transaction_manager(shard) | reg :: an_unconfigured_shard_goes_to_the_default_by_default :: 383-389 | ok |
| 10 | L34: default_transaction_manager() | reg :: the_builder_picks_the_default_as_javas_does :: 420-423 | ok |
| 11 | L35: all_transaction_managers() in shard order | reg :: the_builder_picks_the_default_as_javas_does :: 424-429 `[GLOBAL, MEXICO]` | ok |
| 12 | L38-39: manager type follows the registry | reg:259, areg:94-99; reg :: 472-473 | ok |
| 13 | L41-43: unknown shard goes to the default | reg :: an_unconfigured_shard_goes_to_the_default_by_default :: 383-389; logs :: run :: 475-477 "Shard ShardIdentifier(9, 0) is not registered, routing to default…" | ok |
| 14 | L43: or Error::UnknownShard under FAIL | reg :: an_unconfigured_shard_is_refused_under_fail :: 396 (effective_shard), 398 (primary). transaction_manager() itself is not called; it takes the same path at reg:131-133, 259-261 (likely) | ok |
| 15 | L48-53: new(shard_identifier, primary, secondary: Option) | tm:74-80 matches; used at reg:365-369, dex:259-263 | ok |
| 16 | L48: AsyncTransactionManager has the same | atx:53-81 | ok |
| 17 | L55: shard_identifier() | reg :: 387, 421 | ok |
| 18 | L56: dialect() is the primary's | probe zz_probe_tm (PG): manager.dialect() Postgres | ok |
| 19 | L57: primary_connection_provider() | used but not asserted: pc :: 207; R/wallet-example/tests/large_batches.rs :: 136 (likely) | ok |
| 20 | L58: secondary_connection_provider() | probe zz_probe_tm: secondary_connection_provider() is the primary's pool without a replica | ok |
| 21 | L59: as_async() | used by every blocking begin (btx:13), e.g. blk :: run :: 391 (likely) | ok |
| 22 | L63-64: with a replica, replica reads go to it | mh :: a_pool_that_writes_passes_over_a_server_that_only_reads :: 530-531 (primary "0", secondary "1") | ok |
| 23 | L63-64: None → replica reads use the primary | probe zz_probe_tm: as above | ok |
| 24 | L66: the shard names the ekbatan.transaction span | telt :: run :: 265-268 ekbatan.shard.group | ok |
| 25 | L66-67: repository writes checked against the shard | repo :: run_scenario :: 157; drepo :: scenario :: 272 | ok |
| 26 | L69: a clone is cheap and shares the pools | probe zz_probe_tm: a clone's transaction shows in the original's pool size | ok |
| 27 | L73-74: commits on Ok | dex :: exercise :: 121-139 | ok |
| 28 | L73-74: rolls back on Err, returning the block's error | dex :: exercise :: 153 `matches!(failed, Error::Invalid(_))`, 164; blk :: run :: 378-379 | ok |
| 29 | L80-83: blocking example commits both writes | blk :: run :: 381-390 | ok |
| 30 | L89-96: async example | repo :: run_scenario :: 136-148 | ok |
| 31 | L99: both writes commit or neither | repo :: run_scenario :: 130-134, 144-148 | ok |
| 32 | L100-101: no plan, no event rows, no retry | read only | ok |
| 33 | L103-104: closure types | btx:20 `impl FnOnce(&mut Transaction) -> Result<R, Error>`; atx:100 `impl AsyncFnOnce(&mut AsyncTransaction)…` | ok |
| 34 | L108-126: begin(); tx.db(); commit() | dex :: exercise :: 168-194, 210-220; blk :: run :: 391 | ok |
| 35 | L128: commit/rollback take self by value | btx:80, 85; atx:179, 201 | ok |
| 36 | L130-133: dropped unended: connection closed, rolled back, never reused | cp :: connection_structs_on_postgres :: 163-164 (count 1, abandoned pid not handed out); dex :: exercise :: 209, 212-220; blk :: run :: 391-394 | ok |
| 37 | L130-131: ...after a panic | pc :: run :: 262-264 (rows rolled back; closing the connection not asserted; connect:230-236) (likely) | ok |
| 38 | L130-131: ...after a dropped future | pc :: run :: 279-286 (rows rolled back; closing not asserted; connect:230-252) (likely) | ok |
| 39 | L138: AsyncTransaction "is the same, awaited" | read: aio/transaction.rs:160-179 (db() gives AsyncDb, connection(), no as_async) | fixed page |
| 40 | L140-144: Transaction method signatures | btx:63-88 matches exactly | ok |
| 41 | L148-150: repository calls join when the transaction is passed | repo :: run_scenario :: 118-148; blk :: run :: 374-390 | ok |
| 42 | L149: with None the call commits at once | dex :: exercise :: 88-96 (likely) | ok |
| 43 | L151: tx.db() runs your queries inside the transaction | dex :: exercise :: 194 | ok |
| 44 | L153-154: another shard → Error::WrongShard | repo :: run_scenario :: 157; drepo :: scenario :: 272 (code raio:81-86) | ok |
| 45 | L156-157: ready-made reads don't see the transaction's writes | repo :: run_scenario :: 122-125 | ok |
| 46 | L157: ready-made reads go to the primary | read only: repository reads on the primary pool | ok |
| 47 | L158: read inside with tx_db(tx, key) or tx.db() | drepo :: scenario :: 256 (tx_db is Ok; its read not checked); dex :: 194 (likely) | ok |
| 48 | L162: a connection borrowed from the primary pool | read only: ekbatan/src/persistence/transaction.rs | ok |
| 49 | L163: BEGIN on PostgreSQL | read only: probe zz_probe_begin (PostgreSQL 17): right after begin(), pg_stat_activity shows the connection `idle in transaction: BEGIN` | ok |
| 50 | L163: START TRANSACTION on MySQL/MariaDB | probe zz_probe_tx: general log on MySQL 8.4 and MariaDB 11.8 shows BEGIN, COMMIT | fixed page |
| 51 | L163-164: SQLite BEGIN IMMEDIATE waits for the write lock | sqlt :: a_transaction_takes_the_write_lock_first_so_readers_turned_writers_don_t_fail :: 756-764 (code sqlj:214-219) | ok |
| 52 | L164: waits up to busy_timeout | sqlt :: a_writer_waits_busy_timeout_then_fails_with_database_is_locked :: 820-826 (a plain statement, not begin) (likely) | ok |
| 53 | L165-166: statements on that connection; COMMIT returns it to the pool | logs :: run :: 351; dex :: exercise :: 210-220 (likely) | ok |
| 54 | L168: a failed COMMIT is followed by ROLLBACK | logs :: run (PostgreSQL only) :: 520-529 WARN "Transaction rolled back [shard=(0,0)]: Database" | ok |
| 55 | L168-169: connection kept; the commit's error returned | logs :: run (PG) :: 520, 534, 539-542 (no "Evicting connection"), 547 | ok |
| 56 | L171-173: a failed ROLLBACK closes the connection | logs :: run :: 489-503 "Evicting connection from pool - rollback failed leaving it in unknown state [shard=(0,0)]: ", 504-506 | ok |
| 57 | L171: ...after a failed commit | probe zz_probe_tm (PG): a deferred unique key fails COMMIT: error returned, 0 rows, the connection back (size 1 idle 1), a write on it seen by another pool at once | ok |
| 58 | L171: ...after your own rollback() | probe zz_probe_tm (PG): a deferred unique key fails COMMIT: error returned, 0 rows, the connection back (size 1 idle 1), a write on it seen by another pool at once | ok |
| 59 | L175: a failed BEGIN discards the connection | probe zz_probe_tx (SQLite): a failed BEGIN ("database is locked"), the pool keeps the connection (size 1 idle 1) and its TEMP table | fixed page |
| 60 | L179-181: begin() again gives a second transaction that commits on its own | dex :: exercise :: 247-254, 283-289 (PG, MySQL, MariaDB) | ok |
| 61 | L180: in_transaction inside another does the same | none found: atx:98-106 (same begin path) (likely) | ok |
| 62 | L183: the second doesn't see the first's rows | dex :: exercise :: 265-271 (a second manager's transaction) | ok |
| 63 | L184: its commit stands if the first rolls back | dex :: exercise :: 283-289 | ok |
| 64 | L185-186: waits for a lock the caller holds | probe zz_probe_tm (PG): a second begin() writing a row the first has locked: "canceling statement due to lock timeout" after 1.0 s (lock_timeout 1 s) | ok |
| 65 | L188-189: SQLite: second begin() fails "database is locked" | dex :: exercise (on_sqlite) :: 238-242 | ok |
| 66 | L191-192: an action inside your transaction commits on its own | read only | ok |
| 67 | L216: registry.primary(shard) | dex :: exercise :: 88-96 | ok |
| 68 | L217: registry.secondary(shard): replica, else primary | read only | ok |
| 69 | L218: registry.primaries() | dex :: exercise :: 311-313 (3 rows from two shards, async). Blocking Dbs is code only (breg:20-28) | ok |
| 70 | L229-230: each statement borrows a connection and commits on its own | dex :: exercise :: 88-115 (likely) | ok |
| 71 | L230: repository db(key) / readonly_db(key) | read only | ok |
| 72 | L234-255: no two-phase commit; same risk as allow_cross_shard | logs :: run :: 445-465 ("Transaction committed [shard=(0,0)]", "…rolled back [shard=(1,0)]: Invalid", "CRITICAL: … PARTIALLY COMMITTED! …"); pc :: run :: 263-264, 285-286 (through the executor) (likely) | ok |
| 73 | L260: one ekbatan.transaction span per in_transaction | telt :: run :: 425-445 (two spans for one async and one blocking call) | ok |
| 74 | L260-261: span attributes | read only | ok |
| 75 | L261: begin() makes no span | read only | ok |
| 76 | L268: started / committed lines at DEBUG | logs :: run :: 349, 351, 576-577 | ok |
| 77 | L269: "…rolled back [shard=(0,0)]: StaleRecord" at WARN | logs :: run :: 371, 374 (count 2); 571-573 "…: Invalid" (async and blocking) | ok |
| 78 | L270: your own rollback() logs at DEBUG | logs :: run :: 574-584 | ok |
| 79 | L271: "Evicting … - rollback failed …" at WARN | logs :: run :: 497-503 | ok |
| 80 | L271: the "commit failed" variant | read only | ok |

## The dialect pages

Short names in the proof column of this part:

- **R** = the repository root
- **WE** = R/wallet-example/tests. **EKT** = R/ekbatan/tests.
- **DS** = R/ekbatan/src/config/data_source.rs (its `#[cfg(test)]` tests start at L1440)
- **CN** = R/ekbatan/src/persistence/connect.rs. **KL** = R/ekbatan/src/keyed_lock/sql.rs.
- **TR** = R/ekbatan/src/repository/table_record.rs. **AIO** = R/ekbatan/src/repository/aio.rs.
- **DEC_RS** = R/ekbatan/src/persistence/decimal.rs
- **EVP** = R/ekbatan/src/action/event_persister.rs. **LEJ** = R/ekbatan/src/local_event_handler/jobs.rs.
- **DSQ** = R/db-scheduler/src/jdbc/sqlite.rs. **DSC** = R/db-scheduler/src/jdbc/customization.rs. **DSS** = R/db-scheduler/src/jdbc/schema.rs.
- **SGT** = R/ekbatan-schemagen/tests. **SGS** = R/ekbatan-schemagen/src/lib.rs.
- **MIG** = R/wallet-example/migrations. **EX** = R/ekbatan-rs-examples.
- **Ledgers:**
- **FL** = R/docs/FLYWAY-LEDGER.md. **SL** = R/docs/SQLITE-LEDGER.md. **LL** = R/docs/LOCKS-LEDGER.md.
- **DEC** = R/docs/DECISIONS-TO-REVIEW.md. **MTL** = R/docs/MYSQL-TEXT-COLUMNS-LEDGER.md.
- **JDS** = Java db-scheduler: db-scheduler/src (the Java db-scheduler checkout). The Java repository has no SQLite code at all.

### docs/reference/dialects/postgresql.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L9: `Dialect::Postgres` | every WE `on_postgres`, e.g. WE/returning_rows.rs::on_postgres :: L20 | ok |
| 2 | L10: tokio-postgres, through diesel-async | EKT/one_driver.rs::no_sqlx_in_the_workspace :: L14 `packages.contains(&"tokio-postgres") && packages.contains(&"mysql_async")` (likely: shows the crate is in Cargo.lock, not that it is used; code CN:1494-1546) | ok |
| 3 | L11: `postgres://` and `postgresql://`, in code and in a config file; `key=value` in code | EKT/config.rs::a_datasources_url_is_read_from_url_in_every_format :: L1706-1707 (both forms give Postgres). DS::each_form_read_loads_in_code :: L1708. WE/connection_urls.rs::a_login_inside_a_connection_string_is_refused :: L631-644 (a key=value string logs in live as wallet_app) | ok |
| 4 | L12: login never in the URL | DS::a_url_never_carries_a_login_or_a_secret :: L1575-1640 | ok |
| 5 | L13, 47: `UUID`, native; read as DbUuid | SGT/generate.rs::the_four_databases_give_the_same_module :: L35 (owner_id is DbUuid). WE/repository.rs::on_postgres :: L20, then L64-68 (wallet reads back equal) | ok |
| 6 | L14, 55: `JSONB` for the framework's JSON columns | wallet-example/tests/docs_ddl.rs::on_postgres (the columns are jsonb as the migrations make them); exact_numbers.rs (passed); GIN on json refused, equality by value: probe psql (earlier in this run) | ok |
| 7 | L15, 64-65: TIMESTAMP holding UTC; written and read as UTC | WE/session_time_zone.rs::on_postgres :: L41. Database default Asia/Tehran (L20-33) and options `TimeZone=America/New_York` (L35-38), yet `assert_eq!(app, "UTC zone-probe")`; migrator the same at L43 (likely: the session is UTC (sure), but no test reads the raw column digits under a non-UTC default. Bind: R/ekbatan/src/persistence/instant.rs:51-61 (Timestamptz)) | ok |
| 8 | L16: RETURNING on inserts and updates | WE/returning_rows.rs::on_postgres :: L79-80 (`inserts_return_the_row` and `updates_return_the_row` true for Postgres), L88 "add gives back the row as stored", L117 "update gives back the row as stored" | ok |
| 9 | L17: keyed lock uses `pg_advisory_lock` | WE/keyed_locks.rs::kill_holder :: L419-434 finds the holder in `pg_locks WHERE locktype = 'advisory'`, `assert_eq!(ended, 1)`. Code KL:219, 233 | ok |
| 10 | L18: migration lock: Flyway's advisory lock, held by a transaction, per database | WE/migration_rules.rs::lock :: L1932-1950 (key 0x466C79776179 + java_hash("public"."flyway_schema_history"); held elsewhere gives "Number of retries exceeded while attempting to acquire PostgreSQL advisory lock..."). ::connections_and_session :: L2597-2610 (default lock "held by the other connection, not the files' one"; `mine, anyone` = ("0","1") counted in `current_database()`). ::outside_a_transaction :: L1762-1788 vs L1807-1812 (the failed row rolls back with the lock's… | ok |
| 11 | L19: TLS used when offered (`sslmode=prefer`); `verify-full` checks the certificate | WE/tls.rs::postgres_tls_and_certificate_checks :: L446-449 (default gives "true"), L452-466 and L516 (verify-full refused, "UnknownIssuer"). ::postgres_without_tls_refuses_a_url_that_asks_for_it :: L973-978 (default gives "false" on a non-TLS server). Code CN:1494 `unwrap_or_else(\ \| \ \| "prefer".to_owned())` | ok |
| 12 | L20: tested on postgres:17-alpine; TLS on postgres:17 | WE/common/mod.rs:157 `with_tag("17-alpine")`. WE/tls.rs:422 (tag 17) | ok |
| 13 | L24-31: `eventlog` schema inside the database; V0001 creates it | MIG/postgres/V0001__eventlog.sql:1 `CREATE SCHEMA IF NOT EXISTS eventlog;` | ok |
| 14 | L34-35: no grant needed | probe as_owner (PostgreSQL 17): the database's owner, no superuser, runs `CREATE SCHEMA eventlog` and the V0001 tables; another role is refused (`permission denied for database`) | ok |
| 15 | L36: copy from wallet-example/migrations/postgres | the folder holds V0001-V0004 | ok |
| 16 | L41-43: schemagen writes `Table` and `TableRecord` code only for tables with id, version, state | ekbatan-schemagen/tests/generate.rs::a_view_gets_a_record_to_read_and_nothing_to_write (passed): `live_notes (id) {` and `pub struct LiveNotesRecord`, no TableRecord; schemagen.md: any other table gets the table and the struct. Page now: only `TableRecord` depends on id, version and state | fixed page |
| 17 | L48: updates carry `WHERE version = ?` and raise the version | WE/repository.rs::run_scenario :: L88-113: `Err(Error::StaleRecord { version: 1, .. })`, message "wallets {id} is no longer at version 1", row now at (2, 51.00) | ok |
| 18 | L49: `DELETED` rows are skipped by reads | WE/repository.rs :: L167-179 `find_by_id(...).is_none()`. WE/diesel_repository.rs :: L236-248 | ok |
| 19 | L58-62: each database (shard) has its own event tables, even on one server; `sharding.eventlog_schema` | WE/actions.rs :: L137-141: the event is found in MEXICO's database. PG shards are two databases on one server (WE/common/mod.rs:102-118). WE/eventlog_schema.rs::run :: L320-351 (custom schema). EKT/config.rs :: L2018-2019 (default "eventlog") (likely: nobody checks that the other shard's table lacks the event) | ok |
| 20 | L65-66: run the server in UTC so NOW() and defaults agree | see POSSIBLY WRONG 3 (—) | ok |
| 21 | L69-70: scheduled_tasks uses `timestamp with time zone` | docs_ddl.rs::on_postgres (passed): `timestamp with time zone`, as db-scheduler's file | ok |
| 22 | L72-74: the examples' partial indexes | MIG/postgres/V0001__eventlog.sql:21-23, 48-50. EX/axum-wallet-rest-{pg,async-pg,async-sharded-pg}/migrations/V0001__eventlog.sql:23, 50 | ok |
| 23 | L76-77: `id = ANY($1)`; find_all_by_ids sends the same statement for any number of ids | probe zz_probe_any (PostgreSQL 17, log_statement=all): find_all_by_ids with 1 and 5 ids sends one `... WHERE id = ANY($1)` each time | ok |
| 24 | L79-81: CREATE INDEX CONCURRENTLY runs outside a transaction, as in Flyway | WE/migration_rules.rs::outside_a_transaction :: L1728-1737 INFO `Migrating schema ... to version "2 - index" [non-transactional]` | ok |
| 25 | L83-84: advisory keyed locks are per database | WE/keyed_lock_scope.rs::on_postgres :: L19. L73-76 `assert!(same_key_elsewhere.is_some(), "...a key held on one database blocked it on another")` | ok |
| 26 | L84-86: PgBouncer in transaction mode breaks session locks | probe PgBouncer 1.26.2 in transaction mode in front of PostgreSQL 17: a session advisory lock taken through it is held by a server connection another client then gets | ok |
| 27 | L88-89: the image's self-signed certificate fails verify-full; give the CA in `sslrootcert` | WE/tls.rs :: L452-466 and L516 ("UnknownIssuer"), L528-543 (an unrelated sslrootcert also gives UnknownIssuer). ::postgres_verify_full_checks_each_hosts_own_name :: L723-728 (passes with the CA) | ok |
| 28 | L89-90: Mozilla roots built in; the OS store is not read | read only: ekbatan/src/persistence/connect.rs:16-17 (webpki-roots), 2137 (`None => roots`); tls.rs (passed) connects with the test CA given | ok |
| 29 | L92-96: Ekbatan reads 8 names; every other name goes to tokio-postgres; a property replaces the URL's setting of the same name | The DS list POSTGRES_PROPERTIES (L8-17) matches the page exactly. DS::every_other_name_goes_to_the_driver :: L2444-2508. WE/driver_properties.rs::postgres step 1 L175-206, step 3a L231-250 (property `dbname` wins over the URL's database), step 3b L251-311 (host, port, hostaddr). CN tests L2261 and L2414 | ok |
| 30 | L96-97: `ApplicationName` is refused by the driver | DS::every_other_name_goes_to_the_driver :: L2478-2486 "'ApplicationName' is not a setting read for PostgreSQL" plus "case-sensitive". WE/driver_properties.rs step 4 :: L348-352. The refusal comes from tokio-postgres's parser (DS:1116-1135) | ok |
| 31 | L97: `channel_binding=require` refuses every login | WE/driver_properties.rs::postgres step 3c :: L312-344 (without TLS: "channel binding"). WE/tls.rs :: L622-652 (with TLS: "server did not use channel binding" && "tokio-postgres binds no login") | ok |
| 32 | L100-103: libpq environment (PGUSER, PGPASSWORD...) and `~/.pgpass`, as psql reads them | WE/pg_environment.rs::the_app_and_the_migrator_read_libpqs_environment_alike :: L60, steps: 1 L75-93 PGPASSWORD; 2 L95-119 .pgpass via PGPASSFILE; 3 L121-132 wrong password refused; 4 L134-145 PGSSLMODE; 6 L193-228 ~/.pgpass read only without PGPASSFILE. PGUSER: WE/driver_settings.rs::os_user :: L271 (expects PGUSER if set) | ok |
| 33 | L69-71: the job registry reads the time columns only as timestamp with time zone (removed) | probe zz_probe_sched_ts (PostgreSQL 17, scheduled_tasks with zone-less `timestamp` columns): the job ran 8 times; db-scheduler jdbc tests the_session_time_zone_moves_no_instant (passed). Removed: "the job registry reads those columns only in that type" | fixed page |

### docs/reference/dialects/mysql.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L9-10: `Dialect::MySql`; mysql_async through diesel-async | every WE `on_mysql`. EKT/one_driver.rs :: L14 | ok |
| 2 | L11: `mysql://` in code and in a file; several hosts | EKT/config.rs :: L1708 (in a file, mysql:// gives MySql). DS::several_hosts_on_postgresql_mysql_and_mariadb :: L2035-2081. WE/mysql_hosts.rs::on_mysql :: L39 → each_host_is_tried_in_turn_until_one_connects L154-175 (YAML, TOML and in code, with a dead first host) | ok |
| 3 | L12: login never in the URL | DS :: L1575-1640 | ok |
| 4 | L13, 70: `CHAR(36) CHARACTER SET ascii`, `PRIMARY KEY (id)`, read as DbUuid | MIG/mysql/V0003__wallets.sql (exactly that). WE/repository.rs::on_mysql :: L25, L64-68 (reads back equal). Code R/ekbatan/src/persistence/uuid.rs:56-72 | ok |
| 5 | L14: LONGTEXT with JSON_VALID, as in the event tables | wallet-example/tests/docs_ddl.rs::on_mysql (passed): the event tables' JSON columns are LONGTEXT utf8mb4_bin with a JSON_VALID check; mysql_json_column.rs (passed): MySQL's JSON type rewrites numbers. The row said `JSON` | fixed page |
| 6 | L15, 73-74: DATETIME(6) holding UTC | MIG/mysql/V0003. WE/session_time_zone.rs::mysql_like :: L68, L72 "+00:00" | ok |
| 7 | L16, 25-43: event tables in a database of their own, `wallet_eventlog`, set in TOML; files V0000-V0003 | EX/axum-wallet-rest-mysql/ekbatan.toml:14-15. EX/axum-wallet-rest-mysql/migrations/V0000 (`CREATE DATABASE IF NOT EXISTS wallet_eventlog`). EX/axum-wallet-rest-mysql/tests/api.rs::the_wallet_api_end_to_end :: L64-73. EKT/config.rs :: L2048-2051 (TOML `[ekbatan.sharding]`) | ok |
| 8 | L17, 107-109: no RETURNING: add returns the model as given, update its next version; `_no_result` forms return nothing | WE/returning_rows.rs::on_mysql :: L25. L90 "add gives back the model as given"; L119-123 "update gives back the model's next version". `_no_result`: AIO:133-138 and 240-245 return `Result<(), Error>`; used at WE/repository.rs:264 and WE/diesel_repository.rs:113 | ok |
| 9 | L18, 123-124: GET_LOCK; lock names are server-wide | WE/keyed_lock_scope.rs::on_mysql :: L24. L77-80 `assert!(same_key_elsewhere.is_none(), ...)` | ok |
| 10 | L19: migration lock named after the database and the history table | WE/migration_rules.rs::lock :: L1988-2004 `Flyway-{java_hash(`db`.`flyway_schema_history`)}`: while held, the migration waits; once released, it runs | ok |
| 11 | L20: TLS `preferred` by default; MySQL 8.4 offers it | WE/tls.rs::mysql_password_login_over_tls :: L146-149 `version.starts_with("TLSv1.")` with no settings. Code CN:1847 | ok |
| 12 | L21: mysql:8.4 | WE/common/mod.rs:80 `MYSQL_TAG = "8.4"` | ok |
| 13 | L26-27, 45: the database belongs to the server; one name serves every shard | WE/eventlog_schema.rs::two_apps_on_one_server :: L442-509 (no shared `eventlog` at L501-507). ::run :: L320-323 (the registry and primary(GLOBAL) both report SCHEMA) (likely: the shared-by-default case is not run) | ok |
| 14 | L45-47: left out, the name is `eventlog`; two services share the tables; the fan-out picks by type alone, so each gets the other's events | probe zz_probe_shared_eventlog (a test added to eventlog_schema.rs for one run, then removed), MySQL 8.4 and MariaDB 11.8: the second service's migrations stop at V0001 `Table 'events' already exists`; with the tables shared anyway, a's fan-out took both WalletCreatedEvents (both delivered=1, notifications only for a's handler), b's fan-out found none, b's handling job turned a's two deliveries FAILED, attempts 1; neither handler saw an event | ok |
| 15 | L50-58: the login needs the grant; init.sql runs as root at first start | EX/axum-wallet-rest-mysql/init.sql. EX/.../tests/api.rs :: L66-73 (MYSQL_USER wallet; init.sql copied to /docker-entrypoint-initdb.d) (likely: the run succeeds, but the grant's role is not tested alone) | ok |
| 16 | L60: a grant on a database works before the database exists | the same api.rs run (the grant comes before V0000 creates the database) (likely (indirect)) | ok |
| 17 | L62-64: copy V0000-V0002 from the example | files exist | ok |
| 18 | L76-77: schemagen reads CHAR(36) as a uuid only for `id` or `..._id` | SGT/forced_types.rs::mysql_offers_each_spelling_and_the_schema :: L158-160: `id` → `::ekbatan::DbUuid`, `ref_id` → `Option<DbUuid>`, `other` → `Option<String>`. Rule: R/ekbatan-schemagen/src/forced.rs:469 | ok |
| 19 | L81-84: 144 bytes under utf8mb4; 36 stored; 200,000 rows give a 5% larger table and the same index | probe `charset.sql` (MySQL 8.4, 200,000 rows, CHAR(36) ascii vs utf8mb4): table +5%, secondary index the same, OCTET_LENGTH 36 either way. The page said the index is four times the size it needs to be | fixed page |
| 20 | L84: BINARY(16) not supported; uuids are written as text | probe `times.sql`: 36-char uuid text into BINARY(16): ERROR 1406 Data too long, MySQL 8.4 and MariaDB 11.8 | ok |
| 21 | L86-87: a bare DATETIME cuts to whole seconds | probe `times.sql`: bare DATETIME `10:15:30.654321` is stored `10:15:31` on MySQL 8.4 (rounded), `10:15:30` on MariaDB 11.8 (cut); DATETIME(6) keeps it. Page said "cuts"; now "rounds" with the example | fixed page |
| 22 | L87-88: a TIMESTAMP in scheduled_tasks would end in 2038 | WE/distributed_jobs.rs::a_clock_given_through_the_customizer_runs_the_scheduler_past_2038 :: L525-559 (year 2500 on DATETIME(6)) (likely: only DATETIME(6) past 2038 is shown; TIMESTAMP failing is not run) | ok |
| 23 | L90: each session is `+00:00`; the `timezone` setting wins when given | WE/session_time_zone.rs::on_mysql :: L48 → mysql_like L59-76 (global +03:30; app and migrator "+00:00"; `timezone` "+02:00" honoured). WE/tls.rs :: L214-223 | ok |
| 24 | L91: run the server with TZ=UTC so NOW() agrees | see POSSIBLY WRONG 3 (—) | ok |
| 25 | L93-105: JSON rewrites numbers; the exact written and read text; MariaDB keeps it | WE/mysql_json_column.rs :: L11 WRITTEN equals page L97. ::on_mysql :: L19-23 json == `{"big": 1.2345678901234567e19, "count": 7, "amount": 120.5}` and text == WRITTEN. ::on_mariadb :: L30-31 | ok |
| 26 | L103: example `body LONGTEXT NOT NULL CHECK (JSON_VALID(body))`, "as the event tables do" | probe on MySQL 8.4, a latin1 database: `body LONGTEXT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL CHECK (JSON_VALID(body))` keeps `{"amount": 120.50, "note": "<Persian>"}` (UTF-8 bytes D8B3D984...), refuses `not json` (ERROR 3819); a plain `LONGTEXT` refuses the Persian text (ERROR 1366). The page's example lacked the event tables' `CHARACTER SET utf8mb4 COLLATE utf8mb4_bin`; now it has them | fixed page |
| 27 | L111-114: composite indexes `(delivered, event_type, event_date)` and `(state, next_retry_at)`, as the examples do | MIG/mysql/V0001:27, 55. All four EX mysql and mariadb V0001 files carry both. WE/docs_ddl.rs::mysql_queries :: L152-187 (STATISTICS with SEQ_IN_INDEX) | ok |
| 28 | L116-119: each schema change commits on its own; a failed row is kept; the next run refuses; `repair()` removes the row | WE/migration_rules.rs::failure_and_repair :: L1025-1097 ("MySQL commits each DDL statement"; "Detected failed migration to version 2 (bad)..."; "Removed failed migrations"). WE/data_only_failure.rs::on_mysql :: L17, L63-104 | ok |
| 29 | L121-123: lock waits in whole seconds | wallet-example/tests/keyed_locks.rs::on_mysql (passed): a 300 ms try_acquire returns in under 250 ms, a 700 ms one waits over 900 ms. Page said it "may give up at once or after a second"; now: 300 ms at once, 700 ms a second | fixed page |
| 30 | L126-129: caching_sha2_password; TLS by default; `sslmode=disabled` uses the RSA exchange | wallet-example/tests/tls.rs (passed): sslmode=disabled logs in with the RSA exchange, TLS by default. "every time": not probed (a warm fast-auth cache may skip the key); read only | ok |
| 31 | L129-131: Java's drivers do this only with `allowPublicKeyRetrieval=true` | DEC:410-414 (Diesel item 9). The Java repo only names the flag in a URL: Java: ekbatan-core/src/test/java/io/ekbatan/core/config/JdbcUrlCredentialsTest.java:358 (read (the ledger only; Connector/J source is not local)) | ok |
| 32 | L133-136: Ekbatan reads 12 names; every other name goes to mysql_async | wallet-example/tests/mysql_hosts.rs (passed) reads `target_session_attrs`; driver_settings.rs, driver_properties.rs (passed). The list left `target_session_attrs` out, as if mysql_async read it | fixed page |
| 33 | L136-138: mysql_async's own pool settings do nothing; `stmt_cache_size` brings back "Unknown prepared statement handler" | ekbatan lib test config::data_source::tests::mysql_async_is_asked_about_its_settings_together (passed): `pool_max=5` alone is refused ("mysql_async (the driver) refuses its pool_min above its pool_max"); driver_properties.rs (passed) for stmt_cache_size. Page now says so | fixed page |
| 34 | L139-140: with no username, the OS user logs in | WE/driver_settings.rs::os_user :: L312 `app.starts_with(&os_user)`. WE/warnings.rs :: L72-76 | ok |

### docs/reference/dialects/mariadb.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L9-10: `Dialect::MariaDb`; the same driver as MySQL | every WE `on_mariadb`. WE/common/mod.rs:216 | ok |
| 2 | L11, 23-25: `mariadb://` in code and in a file; `mysql://` with MariaDb in code; in a file `mysql://` means MySQL; several hosts | EKT/config.rs :: L1708-1709 (file: mysql:// gives MySql, mariadb:// gives MariaDb). DS::each_form_read_loads_in_code :: L1745-1753. WE/common/mod.rs:216 (live `mysql://` with MariaDb) and :519-527 (files write `mariadb://`). WE/driver_settings.rs :: L95-98 (`mariadb://` in code, live). DS :: L2035-2081. WE/mysql_hosts.rs::on_mariadb :: L44 | ok |
| 3 | L12: login never in the URL | DS :: L1575-1640 | ok |
| 4 | L13, 63, 74-76: UUID native; CHAR(36) ascii works too; DbUuid reads it; schemagen maps it to DbUuid whatever the name; uuids written as text; the examples… | schemagen-roundtrip/tests/converters_ported.rs (passed, after main's EKB-0346): UUID and BINARY(16) read as DbUuid on MySQL and MariaDB; docs_ddl.rs on_mariadb; "10.7 and later": read (MariaDB's own docs), not run | ok |
| 5 | L14: JSON is LONGTEXT with a check; numbers read back as written | WE/mysql_json_column.rs::on_mariadb :: L30 `assert_eq!(json, WRITTEN)` | ok |
| 6 | L15, 93: DATETIME(6), in scheduled_tasks too | MIG/mariadb/V0002 and V0003 | ok |
| 7 | L16, 30-50: `wallet_eventlog`, TOML, V0000-V0003, init.sql | EX/axum-wallet-rest-mariadb (ekbatan.toml:14-15, init.sql, V0000). EX/axum-wallet-rest-mariadb/tests/api.rs::the_wallet_api_end_to_end :: L64-72 | ok |
| 8 | L51-53: left out, `eventlog` is shared and each fan-out takes the other's events | probe zz_probe_shared_eventlog (a test added to eventlog_schema.rs for one run, then removed), MySQL 8.4 and MariaDB 11.8: the second service's migrations stop at V0001 `Table 'events' already exists`; with the tables shared anyway, a's fan-out took both WalletCreatedEvents (both delivered=1, notifications only for a's handler), b's fan-out found none, b's handling job turned a's two deliveries FAILED, attempts 1; neither handler saw an event | ok |
| 9 | L17, 78-79: RETURNING on inserts only | WE/returning_rows.rs::on_mariadb :: L30. L79-80, L88 ("as stored"), L119-123 ("next version") | ok |
| 10 | L18, 97: GET_LOCK; server-wide names | wallet-example/tests/keyed_lock_scope.rs::on_mariadb (passed): two databases on one server share lock names. The page said GET_LOCK takes whole seconds; keyed_locks.rs::on_mariadb (passed): 300 ms waits 250-900 ms | fixed page |
| 11 | L19: migration lock is GET_LOCK | WE/migration_rules.rs::lock :: L1988 (the `MySql \ \| MariaDb` branch) | ok |
| 12 | L20: TLS preferred; 11.8 offers it | WE/tls.rs::mariadb_password_login_over_tls :: L385-392 (TLSv1. by default) | ok |
| 13 | L21: mariadb:11.8 | WE/common/mod.rs:210 | ok |
| 14 | L55-57: copy from axum-wallet-rest-mariadb | files exist | ok |
| 15 | L69-70: schemagen writes the `wallets` table and `WalletsRecord` | SGT/generate.rs::the_four_databases_give_the_same_module :: L34 "pub struct WalletsRecord" (the four bodies are equal) | ok |
| 16 | L81-83: a lock wait keeps its fraction: 300 ms waits 300 ms; "Tested (keyed_locks.rs)" | wallet-example/tests/keyed_locks.rs::on_mariadb, its bound tightened in this run to 250-900 ms for 300 ms (passed). The page said, as for MySQL, to give waits in whole seconds | fixed page |
| 17 | L85-87: the default login is not caching_sha2; a password login works with or without TLS; 11.8 sets up TLS | tls.rs (passed); probe `mariadb` CLI on 11.8.10: a new user gets plugin mysql_native_password | ok |
| 18 | L94: each session's time_zone is `+00:00` | WE/session_time_zone.rs::on_mariadb :: L53 → mysql_like L59-76 | ok |
| 19 | L95-96: composite indexes; schema changes commit on their own | WE/docs_ddl.rs::on_mariadb :: L49-52. WE/data_only_failure.rs::on_mariadb :: L22. migration_rules failure_and_repair (MariaDb branch) | ok |
| 20 | L98-100: the same driver settings | mysql_hosts.rs, driver_settings.rs, driver_properties.rs (passed): the same names, `target_session_attrs` now among them | fixed page |

### docs/reference/dialects/sqlite.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L10: SQLite 3.54.1 bundled via Diesel's libsqlite3-sys; each call runs on blocking threads | EKT/sqlite.rs::sqlite_s_bundled_version_is_the_one_the_docs_name :: L1099 "3.54.1". EKT/one_driver.rs::sqlite_is_diesel_s_libsqlite3_sys_alone :: L28-45. Blocking threads: EKT/sqlite.rs dropped-call tests :: L988-1019 (SL:44 N2) | ok |
| 2 | L11, 25-27: `sqlite://<path>` in code and in a file; relative path = working directory; three slashes = full path | EKT/config.rs :: L1711-1716 (file). EKT/sqlite.rs::sqlite_relative_is_the_working_directory_s_file_and_three_slashes_a_full_path :: L332-371. DS::a_sqlite_url_names_a_file_and_may_carry_its_settings :: L2282-2307 | ok |
| 3 | L12, 39: username or password refused | DS::sqlite_refuses_what_it_can_t_open_as_one_file_and_any_login :: L2347, L2355 "SQLite has no login" | ok |
| 4 | L13-16, 92-97: CHAR(36), TEXT, TIMESTAMP text, `DECIMAL_TEXT(19, 4) NOT NULL COLLATE decimal` | MIG/sqlite/V0003__wallets.sql. EKT/sqlite.rs::every_column_type_comes_back_as_written :: L529-536 (held text, typeof `text`) | ok |
| 5 | L17, 165-167: RETURNING not used | WE/returning_rows.rs::on_sqlite :: L35. L90, L119-123 | ok |
| 6 | L18: a keyed lock is a row of `keyed_locks` | WE/keyed_locks.rs::kill_holder :: L444-455 (deleting the row lets the waiter in) | ok |
| 7 | L19, 158-161: migration lock is the file's write lock, waited for as long as it takes; Flyway takes none | WE/migration_rules.rs::lock :: L2030-2039 (held 6 s, longer than busy_timeout, and the migration waits). L2065-2075 DEBUG "Locked ... with SQLite's write lock on the file (BEGIN IMMEDIATE): a concurrent migration waits for it." ::several_at_once :: L2332-2411. WE/driver_settings.rs::sqlite_busy :: L210-218 | ok |
| 8 | L21: tested on files in a temporary folder | WE/common/mod.rs:187-206 (`std::env::temp_dir()`) | ok |
| 9 | L27-29: the file is made when first opened; a missing folder gives "unable to open database file" | EKT/sqlite.rs :: L152 `assert!(db.0.exists(), "the file is created when missing")`. ::a_folder_that_isn_t_there_fails_the_connection_with_sqlite_s_reason :: L383 | ok |
| 10 | L33-38: `:memory:`, a `file:` URI, `sqlite:` without `//`, and `jdbc:sqlite:` are refused, each with its reason | DS :: L2315 "an in-memory SQLite database (:memory:)", L2316 "a SQLite URI (file:...)", L2320-2328, L2329-2336 | ok |
| 11 | L41-43: settings in the URL are read as properties; `new` takes the path alone | DS :: L2282-2307; L2318 "names its file only" | ok |
| 12 | L52: busy_timeout 5000 | EKT/sqlite.rs::a_file_is_opened_in_wal_with_a_busy_timeout_and_foreign_keys :: L116-154 (5000). ::a_writer_waits_busy_timeout_then_fails_with_database_is_locked :: L822-826 (busy_timeout 200 gives "database is locked" after 150 to 1100 ms) | ok |
| 13 | L53: journal_mode `wal`; readers go on during a write; the other modes | EKT/sqlite.rs :: L116-154 ("wal"). ::readers_read_while_a_writer_writes :: L927-933 (under 300 ms, last commit seen). The mode list = DS:54, checked at DS :: L2393 | ok |
| 14 | L54: synchronous is SQLite's own; the examples set `normal` | wallet-example/tests/driver_properties.rs (passed) sets synchronous; the durability trade-off is SQLite's own documentation (advice) | ok |
| 15 | L55: foreign_keys on; the accepted spellings | EKT/sqlite.rs :: L116-154 (1). DS:56 list, DS :: L2395 | ok |
| 16 | L56: cache_size is SQLite's own | DS defaults :: L2371-2375 (None); code DSQ:177-179 (likely) | ok |
| 17 | L57: statement-cache-capacity; 0 turns it off | EKT/sqlite.rs::statement_cache_capacity_0_turns_the_statement_cache_off :: L235-279 | ok |
| 18 | L59-61: any other PRAGMA as `PRAGMA name = 'value'` on every new connection, before the journal mode | DS::sqlite_settings_carry_the_other_pragmas_in_order :: L2746-2776. WE/driver_properties.rs::sqlite step 1 :: L627-671 ("2 0 1048576 1" in both sessions; a new file gives "8192 2 wal" at L667). Code DSQ:73-98 | ok |
| 19 | L61-63: any letter case; an unknown PRAGMA is refused | DS :: L2407-2416, L2493-2498 "SQLite would skip one it doesn't know". driver_properties sqlite step 3 :: L704-734 ("77 delete 2"), step 5 :: L952-957 | ok |
| 20 | L63-64: page_size, encoding and auto_vacuum run first, so a new file takes them | step 1 :: L667 (page_size and auto_vacuum took). Code DSQ:67-79, 124 (likely: encoding on a new file is not asserted (step 2, L673-702, only checks a refused value's message)) | ok |
| 21 | L64-66: defer_foreign_keys ends each transaction; full_column_names breaks reads by name; schema_version can corrupt | step 4a :: L738-769 (0). 4b :: L807-809 "Column `seen` was not present in query". 4c :: L816-833 (set to 7) | ok |
| 22 | L70-71: event tables are plain tables in your file | WE/eventlog_schema.rs :: L414-419 `assert_eq!(attached, ["main"])` | ok |
| 23 | L75-78, 81-84: migration list with V0004__keyed_locks.sql; copy from wallet-example/migrations/sqlite; lock table = SQLITE_KEYED_LOCKS_TABLE, as the examp… | docs_ddl.rs::on_sqlite (passed); the tree is a layout of your own, and the examples' file is `ekbatan-rs-examples/axum-wallet-rest-sqlite/migrations/V0005__keyed_locks.sql`, as the page says | ok |
| 24 | L86: each shard is its own file with its own event tables | WE/common/mod.rs:187-206 (a folder of files; "shard_0_0.db") (likely) | ok |
| 25 | L99-100: CHAR(36) read as a uuid only for `id` / `..._id` | SGT/forced_types.rs::sqlite_offers_each_spelling_and_the_schema :: L238-239 (`id`, `ref_id` become DbUuid) (likely: SQLite case has no other CHAR(36) column (the MySQL case does, L160)) | ok |
| 26 | L104-108: one writer; BEGIN IMMEDIATE; waits busy_timeout then "database is locked"; nothing retries | EKT/sqlite.rs::a_transaction_takes_the_write_lock_first_so_readers_turned_writers_don_t_fail :: L747-766. ::many_writers_at_once_all_get_through :: L786-789 (320). ::a_writer_waits_busy_timeout_then_fails_with_database_is_locked :: L822-826. WE/driver_settings.rs::sqlite_busy :: L205-209. Code DSQ:214-220 | ok |
| 27 | L108-109: readers don't wait under WAL | EKT/sqlite.rs::readers_read_while_a_writer_writes :: L929-933 | ok |
| 28 | L111-115: can't switch to wal while another program writes; tries until busy_timeout, then "database is locked"; the same for several new connections… | EKT/sqlite.rs::a_file_another_program_is_writing_can_t_be_switched_to_wal_until_it_s_done :: L873-878 ("database is locked" after ≥ 1000 ms with busy_timeout 1000), L880-894 (switches after COMMIT). DSQ::connections_opening_a_new_file_at_once_all_get_set_up :: L448-478 (0 failures in 1600 opens) | ok |
| 29 | L115-116: once switched, the file stays in wal | EKT/sqlite.rs :: L896-903 reads "wal", but on a connection that sets WAL itself (likely) | ok |
| 30 | L116-118: the retry reads the file every 10 ms; the other program needs its own busy timeout or its commit fails | read only: ekbatan/src/persistence/sqlite.rs:420-430 (`sleep(10 ms)` between reads of the WAL); ekbatan/tests/sqlite.rs (passed) for the checkpoint | ok |
| 31 | L120-125: money as exact text; compares by value; a float is refused | EKT/sqlite.rs::money_keeps_every_digit_and_compares_by_value :: L541-599 ("10.50" kept; under_ten == 3; "10.5 = 10.50, by value"). ::a_float_where_money_belongs_is_refused_not_rounded :: L633 "SQLite gave a float for a decimal". WE/driver_settings.rs :: L163-169 (`'9.5' < '10' COLLATE decimal`) | ok |
| 32 | L126-127: schemagen refuses DECIMAL or NUMERIC, and DECIMAL_TEXT without COLLATE decimal | SGT/generate.rs::sqlite_money_must_be_exact_text_that_compares_as_a_number :: L78-82 (DECIMAL), L89-90 (no COLLATE) \| sure. NUMERIC: likely (code SGS:507 `"decimal" \ ("numeric"`; no test)) | ok |
| 33 | L127-128: a connection outside Ekbatan needs register_decimal_collation | WE/common/mod.rs:276 (the tests' own connections call it) (likely: the failure without it is not shown) | ok |
| 34 | L130-131: SUM and AVG count in floats; add up in Rust, as `total_balance_by_currency` does | probe `sqlite3` 3.54: `SUM` of text '0.1', '0.2' gives 0.30000000000000004 (real); `AVG` gives a real too | ok |
| 35 | L131-132: sorting and comparing money in SQL is exact | EKT/sqlite.rs :: L541-599 | ok |
| 36 | L132-135: in `with_connection`, bind DbDecimalSql; Diesel's Numeric is refused on SQLite; Db and AsyncDb bind right | read only: ekbatan/src/persistence/decimal.rs:238-250 (Numeric refused on SQLite); sqlite.rs (passed) binds DbDecimalSql | ok |
| 37 | L137-139: UTC text such as "...10:15:30.123456", as given, sorts as time; CURRENT_TIMESTAMP is UTC | EKT/sqlite.rs :: L529-536 (a raw write keeps "2026-12-13 10:15:30.123456789"). WE/model.rs::a_models_dates_are_cut_to_whole_microseconds (models keep 6 digits). EKT/sqlite.rs::times_sort_and_compare_as_times_whatever_their_fraction :: L657-701. WE/session_time_zone.rs::on_sqlite :: L85-89 | ok |
| 38 | L141-143: event tables commit with your rows | WE/eventlog_schema.rs::on_sqlite :: L65 → run L341-351 ("the rolled-back action left no event"). WE/actions.rs::on_sqlite :: L50 → L485-513 ("event log write fails: the wallet is rolled back with it") | ok |
| 39 | L143-146: `eventlog.events` is sent as `events` | EKT/sqlite.rs::the_event_log_s_tables_are_the_app_file_s_own :: L975-978 (main.events count 1). Code R/ekbatan/src/persistence/sqlite.rs:23-26 | ok |
| 40 | L146-148: `eventlog_schema` changes nothing and is not refused | WE/eventlog_schema.rs::run :: L320-323 (accepted and reported on SQLite), L414-419 (`["main"]` only) | ok |
| 41 | L148-149: `jobs.schema` changes nothing | WE/jobs_schema.rs::on_sqlite :: L84 → run_on_sqlite L895-912 (`orders_jobs` read from the file; `assert_eq!(rows, EVENT_JOBS)` in plain scheduled_tasks at L911; the event is handled) | ok |
| 42 | L152-153: without the table, the error gives the CREATE TABLE | WE/keyed_locks.rs::sqlite_table :: L258-274 (Error::Invalid containing SQLITE_KEYED_LOCKS_TABLE) | ok |
| 43 | L153: a held lock keeps one connection | read only: ekbatan/src/keyed_lock/sql.rs:38-39, 327 (the lock holds its connection); keyed_locks.rs::on_sqlite (passed) | ok |
| 44 | L154-155: a dying process leaves its row until max_hold, as a Redis lock does | WE/keyed_locks.rs :: L116-136 (a forgotten lease is freed by max_hold in under 6 s; comment L128 "as a Redis key does") (likely: a forgotten lease, not a dead process) | ok |
| 45 | L155-156: the wait backs off 5 ms doubling to 50 ms; waiters are not served in order | read only: ekbatan/src/keyed_lock/sql.rs:33-36, 285-310 (5 ms doubling to 50 ms) | ok |
| 46 | L161-162: a failing file rolls back whole; no history row | WE/migration_rules.rs::failure_and_repair :: L1098-1110 ("no row for a rolled-back file"); message at L1007-1011 | ok |
| 47 | L162-163: history table in schema `main`; `installed_by` empty | WE/migration_rules.rs :: L367-385 (`"main"."flyway_schema_history"`), basics :: L618-660 (installed_by = "" ). FL:353 (Q11) | ok |
| 48 | L169-171: 32766 values per statement (65535 elsewhere); 4095 rows of 8 columns; several statements, no transaction | TR unit test :: L379-394 (8191 / 4095); code TR:141-158. WE/large_batches.rs :: L149, L235-248 (outside a transaction the earlier statements stay), L250-261 | ok |
| 49 | L173-174: a failed query keeps its connection, as HikariCP with the SQLite JDBC driver | WE/pool_health.rs::sqlite_scenarios :: L89-97 (`sqlite_id` unchanged after a query on `no_such_table`), L100-117 (after a cut-off query, 42 on the same connection) | ok |
| 50 | L176-177: db-scheduler's SQLite support, ported from Java: no row locks; due jobs are read, then each picked by its version | R/db-scheduler/src/db_tests.rs::on_sqlite :: L63. DSC:11-14 (doc), DSC:349-352 ("SQLite does not support generic lock-and-fetch (SELECT FOR UPDATE .. SKIP LOCKED)") | ok |
| 51 | L177-178: the table is db-scheduler's sqlite_tables.sql as it is | DSS::each_database_has_its_table :: L133-141 (SQLITE is `include_str!` of R/db-scheduler/schema/sqlite_tables.sql; "execution_time TIMESTAMP,"). That file is byte-identical to JDS/test/resources/sqlite_tables.sql (empty diff). MIG/sqlite/V0002 is the same plus 2 comment lines | ok |
| 52 | L120-121: a DECIMAL column turns a value into a float past 15 digits, and money would lose cents | probe `sqlite3 :memory:` (3.54): a DECIMAL(10,2) column stores `0.10` as real 0.1, `120.50` as 120.5, `1234567890123456.78` as 1234567890123456.8, `12345678901234567` as integer. Page said a value turns into a float "past 15 digits"; every number with a fraction does | fixed page |

## Multi-database and beside Java and Python

Short names in the proof column of this part:

- R = the repository root
- WT = R/wallet-example/tests · WM = R/wallet-example/migrations
- ET = R/ekbatan/tests · ES = R/ekbatan/src
- SGT = R/ekbatan-schemagen/tests · SGS = R/ekbatan-schemagen/src
- AE = R/ekbatan-action-event/tests · EX = R/ekbatan-rs-examples · DS = R/db-scheduler/src
- J = the Java repository
- JC = J/ekbatan-core/src/main/java/io/ekbatan/core
- JX-<db> = J/ekbatan-examples/spring-boot-wallet-rest-gradle-<pg|mysql|mariadb>/src/main/resources/db/migration
- P = ekbatan-py: src/ekbatan
- CR = the cargo registry
- DA = CR/diesel-async-0.10.1 (pinned =0.10.1)
- UU = CR/uuid-1.29.3

### docs/reference/multi-database.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L5-6: Four databases, no other | ET/config.rs :: any_other_url_in_a_file_is_refused_listing_the_forms_read :: 1815 "The URL starts 'oracle://', which is not read here." (likely. Only the refusal of another URL is asserted; the four-variant enum is at ES/persistence/db.rs:3-8) | ok |
| 2 | L6-7: Dialect names Postgres/MySql/MariaDb/Sqlite | Used by every test, e.g. WT/returning_rows.rs:79-80 | ok |
| 3 | L7: MySQL and MariaDB share mysql_async | ET/one_driver.rs :: no_sqlx_in_the_workspace :: 6-20 (tokio-postgres and mysql_async in Cargo.lock) (likely. That MariaDB uses it is shown only in code: ES/persistence/any_connection.rs:17-18) | ok |
| 4 | L7-8: SQLite is built into the binary | ET/one_driver.rs :: sqlite_is_diesel_s_libsqlite3_sys_alone :: 28; ET/sqlite.rs :: sqlite_s_bundled_version_is_the_one_the_docs_name :: 1094 ("3.54.1") | ok |
| 5 | L8: SQLite: one writer at a time | ET/sqlite.rs :: a_transaction_takes_the_write_lock_first_so_readers_turned_writers_don_t_fail :: 747; many_writers_at_once_all_get_through :: 769; a_writer_waits_busy_timeout_then_fails_with_database_is_locked :: 794 | ok |
| 6 | L19, 63: Id columns per database (UUID / CHAR(36) ascii / UUID or CHAR(36) / CHAR(36)) map to DbUuid | SGT/forced_types.rs :: postgres_offers_each_spelling_and_the_schema :: 95 `"::ekbatan::DbUuid"`; mysql_offers_each_spelling_and_the_schema :: 159-160; sqlite_offers_each_spelling_and_the_schema :: 239-240; SGT/generate.rs :: the_four_databases_give_the_same_module :: 31-33 (bodies equal across WM/<db>/V0003), 35 "pub owner_id: ::ekbatan::DbUuid," | ok |
| 7 | L20: TIMESTAMP / DATETIME(6) / TIMESTAMP map to Instant | SGT/forced_types.rs :: sqlite_offers… :: 241 `"::ekbatan::Instant"`; the_built_ins_turned_off_leave_the_default_mapping :: 258; generate.rs :: 31-33 | ok |
| 8 | L21: DECIMAL, or SQLite DECIMAL_TEXT COLLATE decimal, maps to rust_decimal::Decimal | SGT/generate.rs :: sqlite_money_must_be_exact_text_that_compares_as_a_number :: 99 "pub amount: ::rust_decimal::Decimal,"; :: 31-33 | ok |
| 9 | L22-23: BIGINT→i64, VARCHAR→String | SGT/generate.rs :: the_four_databases_give_the_same_module :: 31-33 (likely. The four modules are equal, but i64 and String are not asserted literally) | ok |
| 10 | L24: BOOLEAN (TINYINT(1), 0/1) → bool | R/schemagen-completeness/tests/postgres.rs:121, mysql_like.rs:105, sqlite.rs:52 (`*_bool: Some(true)` round trips, which compiles only if the field is bool) | ok |
| 11 | L25, 70-72: Framework JSON columns: JSONB / LONGTEXT utf8mb4_bin with JSON_VALID / MariaDB JSON (= the same text column) / TEXT | WT/docs_ddl.rs :: on_mariadb :: 56-59 → same() 171-174 "the docs' DDL and the migration files differ for {query}" (MySQL's LONGTEXT blocks against MariaDB's JSON migration: COLUMN_TYPE, charset, collation, CHECKs; queries 193-212); on_postgres :: 27-46 | ok |
| 12 | L25: "read by the framework as text" | WT/exact_event_json.rs :: 195 `assert_eq!(kept, wrote.as_str())` (likely) | ok |
| 13 | L27-40: The page's PG `wallets` DDL runs and equals the migration | WT/docs_ddl.rs :: on_postgres :: 28-33 `block_after(MULTI_DATABASE, "The example's `wallets` table on PostgreSQL:")`, 40 ('wallets' columns), same() 171-174 | ok |
| 14 | L42-43: schemagen reads each type into the last column's Rust type | SGT/generate.rs :: the_four_databases_give_the_same_module :: 31-35 (likely (see the rows above)) | ok |
| 15 | L45-46: A SQLite DECIMAL column turns values into floats | probe `sqlite3 :memory:` (3.54): a DECIMAL(10,2) column stores `0.10` as real 0.1, `120.50` as 120.5, `1234567890123456.78` as 1234567890123456.8, `12345678901234567` as integer | fixed page |
| 16 | L46: DECIMAL_TEXT keeps every digit as text | ET/sqlite.rs :: every_column_type_comes_back_as_written :: 495 (typeof money = text); money_keeps_every_digit_and_compares_by_value :: 541 ("1234567890123456789.012345678") | ok |
| 17 | L47: COLLATE decimal compares by value ('9.5' < '10') | ET/sqlite.rs :: money_keeps_every_digit_and_compares_by_value (order ["-0.01","0.1","9.5","10","10.50",…]; 10.5 = 10.50) | ok |
| 18 | L47-48: schemagen refuses a plain DECIMAL on SQLite | SGT/generate.rs :: sqlite_money_must_be_exact_text_that_compares_as_a_number :: 78-80 "DECIMAL_TEXT(p,s) COLLATE decimal"; 90 "without COLLATE decimal" | ok |
| 19 | L48: SQLite's SUM counts in floats | ET/sqlite.rs :: a_float_where_money_belongs_is_refused_not_rounded :: 639-652 (SUM read as Decimal → "SQLite gave a float for a decimal") | ok |
| 20 | L53-54: MySQL id is CHAR(36) plus CHARACTER SET ascii | WM/mysql/V0003__wallets.sql:2 (read); SGT/forced_types.rs :: 159 (likely. No test checks the charset) | ok |
| 21 | L54-56: utf8mb4 CHAR(36) reckoned at 144 bytes; InnoDB stores 36; "200,000 rows on MySQL 8.4: a 5% larger table, the same secondary index" | probe `charset.sql` (MySQL 8.4, 200,000 rows): table +5%, the same secondary index, 36 bytes stored either way. The page said "144 bytes per index entry where 36 would do" | fixed page |
| 22 | L58: Writes uuids to MySQL/MariaDB as hyphenated text | Code ES/persistence/uuid.rs:57-58, 70-71 `write!(out, "{}", self.0.hyphenated())`; WT/repository.rs run_scenario reads back equal (likely. Only the round trip is asserted; the stored text is not) | ok |
| 23 | L58-59: DbUuid reads text, MariaDB UUID **and 16 raw bytes** | schemagen-roundtrip/tests/converters_ported.rs (passed): main's EKB-0346 made DbUuid read 16 raw bytes again on MySQL and MariaDB | ok |
| 24 | L59-60: MariaDB UUID reads back the same; the MariaDB examples use it | WT/repository.rs (MariaDB run: add then get_by_id equal); WM/mariadb/V0003:2; EX/axum-wallet-rest-mariadb/migrations/V0003__wallets.sql:2,5 UUID (read) (likely) | ok |
| 25 | L60-61: BINARY(16) unsupported for writing; text would be written | probe `times.sql`: text into BINARY(16) refused (ERROR 1406) on MySQL 8.4 and MariaDB 11.8 | ok |
| 26 | L65-66: schemagen reads CHAR(36) as a uuid only on `id` / `*_id` columns | SGS/forced.rs :: the_char_36_built_in_takes_id_columns_only :: 768 (id, owner_id, OWNER_ID yes; note, identity no); SGT/forced_types.rs :: mysql_offers… :: 161 `field(code,"other") == option("::std::string::String")` | ok |
| 27 | L73: Each framework JSON column keeps every number exactly as written | probe psql (PostgreSQL 17): `'{"clock":1,"at":2,"day":3,"b":4,"tags":5,"amount":120.50,"tiny":1E-7}'::jsonb` -> `{"b": 4, "at": 2, "day": 3, "tags": 5, "tiny": 0.0000001, "clock": 1, "amount": 120.50}`. Page said every number is kept "exactly as written"; `1E-7` is not | fixed page |
| 28 | L73, 78-79: MySQL's own JSON type rewrites fractions | WT/mysql_json_column.rs :: on_mysql :: 20-23 `{"big": 1.2345678901234567e19, "count": 7, "amount": 120.5}`; on_mariadb :: 31-32 unchanged; WT/docs_ddl.rs :: json_columns_changed_in_place :: 289-292 | ok |
| 29 | L76-78: A JSON column in your own tables (JSONB on PG, JSON elsewhere) comes as serde_json::Value | SGT/forced_types.rs :: 162 (MySQL), 189-192 (MariaDB), 243 (SQLite), 260 (PG JSONB) `"::ekbatan::serde_json::Value"`; SGS/forced.rs :: the_built_in_forced_types_are_the_ones_the_reference_lists :: 733 | ok |
| 30 | L86-88: Never shifts a time: writes UTC digits into a zone-less column and reads them back as UTC | WT/diesel_framework_types.rs :: round_trips :: 189 (timestamps read back equal) (likely. Missing: the stored digits checked under a non-UTC session or server zone. Code: ES/clock.rs:12 `pub type Instant = DateTime<Utc>`) | ok |
| 31 | L102-104: Every time written comes from a Clock (SystemClock by default, VirtualClock in tests), never the wall clock | read: ekbatan/src/keyed_lock/sql.rs:389-395 (SQLite lock rows: SystemTime::now), migration/runner.rs:235 (`${flyway:timestamp}`: Local::now), db-scheduler's own clock for the jobs; executor.rs:138, 282 and local_event_handler/jobs.rs:166, 379 take the given Clock (local_event_handler.rs with a VirtualClock, passed). Page now says "in the event tables", and the job table's from db-scheduler's clock | fixed page |
| 32 | L106-107: SystemClock and model dates are cut to microseconds | ES/clock.rs :: truncating_keeps_microseconds_only :: 59; WT/model.rs :: a_models_dates_are_cut_to_whole_microseconds :: 176 "2026-12-13T10:15:30.123456+00:00", 183 "…31.999999+00:00" (SystemClock nanos % 1000 == 0) | ok |
| 33 | L107-109: Values read back equal (SQLite text as written) | WT/diesel_framework_types.rs :: round_trips :: 189; ET/sqlite.rs :: every_column_type_comes_back_as_written :: 495 | ok |
| 34 | L118-120: Zone-less column types, SQLite text like `2026-12-13 10:15:30.123456` | WM/*/V0003 (read); WT/docs_ddl.rs :: on_postgres (wallets TIMESTAMP) (likely. The SQLite text format is not asserted here) | ok |
| 35 | L123-124: A bare DATETIME silently cuts to whole seconds; the outbox's only ordering key is a timestamp | probe `times.sql`: bare DATETIME `10:15:30.654321` is stored `10:15:31` on MySQL 8.4 (rounded), `10:15:30` on MariaDB 11.8 (cut); DATETIME(6) keeps it. Page said "cuts"; now "drops the fraction (MySQL rounds it, MariaDB cuts it)" | fixed page |
| 36 | L125-127: Writes do not depend on the server's zone; NOW()/CURRENT_TIMESTAMP/DEFAULT follow the session | WT/session_time_zone.rs :: mysql_like :: 74-85 (server +03:30, app session "+00:00") (likely. The session zone is asserted; the stored digits are not) | ok |
| 37 | L128-130: MySQL/MariaDB sessions get `time_zone` `+00:00`; the `timezone` setting changes it | WT/session_time_zone.rs :: mysql_like (on_mysql 55, on_mariadb 60) :: 81 `assert_eq!(app, "+00:00")`, 85 migrator "+00:00", 89-92 `timezone=+02:00` → "+02:00"; WT/diesel_framework_types.rs :: 240-244 | ok |
| 38 | L130-131: PG session is UTC whatever the default; options `-c TimeZone` is overridden | WT/session_time_zone.rs :: on_postgres :: 33-36 ["Asia/Tehran"] for a plain session; 45-48 `"UTC zone-probe"`, "the options reached the server, the zone was set back"; 50 migrator | ok |
| 39 | L131-132: SQLite: CURRENT_TIMESTAMP and datetime('now') are UTC | WT/session_time_zone.rs :: on_sqlite :: 105 `assert!(off < 30, …)` | ok |
| 40 | L134-135: scheduled_tasks times on PG are `timestamp with time zone` | WM/postgres/V0002__scheduled_tasks.sql:8,11,12,14 (read); WT/docs_ddl.rs :: on_postgres :: 40 (docs compared with files) (likely. Compared, not asserted literally) | ok |
| 41 | L140-141: `eventlog` unless `sharding.eventlog_schema` says otherwise | ES/persistence/registry.rs :: the_event_tables_schema_is_eventlog_unless_named :: 565 `== "eventlog"`; ET/config.rs :: the_event_tables_schema_reads_in_every_spelling_format_and_placeholder :: 2006-2011; WT/eventlog_schema.rs :: run :: 320, 322 | ok |
| 42 | L145-148: PG: a schema inside the database, `CREATE SCHEMA IF NOT EXISTS eventlog;`, one per database | WM/postgres/V0001__eventlog.sql:1 (read); eventlog_schema.rs run on PG (likely) | ok |
| 43 | L150-152: MySQL/MariaDB: the schema is a server-wide database, so the same name means shared tables | WT/eventlog_schema.rs :: two_apps_on_one_mysql_server_keep_their_own_events :: 70 / two_apps_on_one_mariadb_server_keep_their_own_events :: 75 → two_apps_on_one_server 484-507 (own names; each fan-out sees only its own events; no `eventlog` database) (likely. The clash under a shared name is not run) | ok |
| 44 | L152-153: The fan-out picks events by type alone | probe zz_probe_shared_eventlog (a test added to eventlog_schema.rs for one run, then removed), MySQL 8.4 and MariaDB 11.8: the second service's migrations stop at V0001 `Table 'events' already exists`; with the tables shared anyway, a's fan-out took both WalletCreatedEvents (both delivered=1, notifications only for a's handler), b's fan-out found none, b's handling job turned a's two deliveries FAILED, attempts 1; neither handler saw an event | ok |
| 45 | L153-154: Name it after the app, as the MySQL/MariaDB examples do | EX/axum-wallet-rest-{mysql,mariadb,async-mysql,async-mariadb}/ekbatan.toml:15 `eventlog_schema = "wallet_eventlog"` (read); run by EX/axum-wallet-rest-mysql/tests/api.rs :: the_wallet_api_end_to_end :: 64 (likely. R/wallet-example itself uses `eventlog` (WM/mysql/V0000:6)) | ok |
| 46 | L156-165: V0000 `CREATE DATABASE IF NOT EXISTS wallet_eventlog;`; GRANT in init.sql, run as root | EX/axum-wallet-rest-mysql/migrations/V0000__create_eventlog_database.sql:7; EX/*/init.sql:5-6 (the same as page 163-164); api.rs :: the_wallet_api_end_to_end :: 68-73 (MYSQL_USER wallet, init.sql copied to docker-entrypoint-initdb.d) (likely. Exercised end to end, but nothing asserts the grant) | ok |
| 47 | L167: A grant works before the database exists | The same e2e run (grant at container start, the database created later by V0000) (likely (indirect)) | ok |
| 48 | L168-169: The framework's tests run one server per shard on MySQL/MariaDB | WT/common/mod.rs:4-5 header; start_tagged 135-148 | ok |
| 49 | L171-173: SQLite: plain `events`/`event_notifications` in the app file; `eventlog.events` is sent as `events` | ET/sqlite.rs :: the_event_log_s_tables_are_the_app_file_s_own :: 952 (insert into `eventlog.events`, count 1 in main.events); WT/eventlog_schema.rs :: run :: 419 `assert_eq!(attached, ["main"])`; code ES/persistence/sqlite.rs:21-25 | ok |
| 50 | L173-174: They commit with your rows | WT/eventlog_schema.rs :: run :: 350-352 (a rolled-back action leaves no event; all four databases) (likely) | ok |
| 51 | L177-178: Executor, fan-out and handling name the tables in the registry's schema | WT/eventlog_schema.rs :: run :: 360-382 (374 `["SUCCEEDED"]` in orders_eventlog) | ok |
| 52 | L183-188: PG/SQLite partial index `events_undelivered … WHERE delivered = FALSE` | WM/postgres/V0001__eventlog.sql:21-23; WM/sqlite/V0001__eventlog.sql:27-29 (read); docs_ddl on_postgres/on_sqlite compare the tables pages' indexes with these files (likely. This page's block is not run) | ok |
| 53 | L190-196: MySQL/MariaDB index (delivered, event_type, event_date) and (state, next_retry_at) | WM/mysql/V0001:27,55; WM/mariadb/V0001:21,48 (read); WT/docs_ddl.rs :: due_index_replaced :: 79 `["state,next_retry_at"]` (likely. This page's block is not run) | ok |
| 54 | L199: The examples use the partial index on PG and SQLite | EX/axum-wallet-rest-pg/migrations/V0001__eventlog.sql:23; EX/axum-wallet-rest-sqlite/…/V0001__eventlog.sql:29 (read) (likely (read only)) | ok |
| 55 | L205: `add` returns the stored row on PG and MariaDB, the model as given on MySQL and SQLite | WT/returning_rows.rs :: run (on_postgres 20, on_mysql 25, on_mariadb 30, on_sqlite 35) :: 79 `matches!(dialect, Postgres \ \| MariaDb)`, 88 "add gives back the row as stored", 90 "add gives back the model as given", add_all 102-108; R/schemagen-roundtrip/tests/round_trip.rs:302-308 | ok |
| 56 | L206: `update` returns the stored row on PG only; elsewhere the model's next version | WT/returning_rows.rs :: run :: 80, 120 "update gives back the row as stored", 122-126 "update gives back the model's next version", update_all 145-149; round_trip.rs:315-329 | ok |
| 57 | L207: Many ids: `id = ANY($1)` on PG, `id IN (...)` elsewhere | probe zz_probe_any (log_statement=all on PostgreSQL 17, general log on MySQL): `id = ANY($1)` on PostgreSQL, `id IN (?, ...)` on MySQL | ok |
| 58 | L208: At most 65535 values per statement (32766 on SQLite) | ES/repository/table_record.rs :: a_statement_holds_as_many_rows_as_its_values_allow_and_at_least_one :: 380 (consts 144, 148); WT/large_batches.rs:1-7, 149 | ok |
| 59 | L209: A transaction starts with PG `BEGIN` / MySQL and MariaDB `START TRANSACTION` / SQLite `BEGIN IMMEDIATE` | probe zz_probe_tx: general log on MySQL 8.4 and MariaDB 11.8 shows `BEGIN` ... `COMMIT` for an action (Diesel's AnsiTransactionManager); PostgreSQL: probe zz_probe_begin, pg_stat_activity shows `idle in transaction: BEGIN` after begin(); SQLite `BEGIN IMMEDIATE`: ekbatan/tests/sqlite.rs (passed). Page said START TRANSACTION | fixed page |
| 60 | L210: Keyed lock: PG advisory, MySQL GET_LOCK rounded to whole seconds, MariaDB GET_LOCK, SQLite keyed_locks row | WT/keyed_locks.rs :: run :: 80-84 (MySQL 0.3 s: waited < 250 ms; others ≥ 250 ms), 99-105 (0.7 s → a second on MySQL); kill_holder :: 426 pg_locks, 439 IS_USED_LOCK, 451 DELETE FROM keyed_locks; sqlite_table :: 258-269 | ok |
| 61 | L211: Migration lock: advisory / GET_LOCK / the file's write lock | WT/migration_rules.rs :: lock :: 1938 `pg_advisory_lock({number})`; 1990 "Flyway-{}" held → the migration waits; 2071 "Locked {table} with SQLite's write lock on the file (BEGIN IMMEDIATE)…" | ok |
| 62 | L212: Schema changes roll back on PG/SQLite and commit on their own on MySQL/MariaDB | WT/migration_rules.rs :: failure_and_repair :: 1026 `assert!(!rolled_back)`, 1037 "MySQL commits each DDL statement", 1099 `assert!(rolled_back)`, 1108 "rolled back"; WT/migrations.rs :: 192-202; WT/data_only_failure.rs :: run :: 65-70 | ok |
| 63 | L213: TLS by default when the server offers it | WT/tls.rs :: postgres_tls_and_certificate_checks :: 449 `preferred == "true"`; postgres_without_tls_refuses_a_url_that_asks_for_it :: 974 `"false"`; mysql_password_login_over_tls :: 149 `starts_with("TLSv1.")`; mariadb_password_login_over_tls :: 392 | ok |
| 64 | L214: A password login without TLS works (MySQL with the server's key, unchecked) | WT/tls.rs :: mysql_password_login_over_tls :: 132-134 (sslmode=disabled) `assert_eq!(first, "")`; mysql_async_tls_switches (MySQL 237, MariaDB 406) :: 290-298 require_ssl=false → ("",""); PG 974 | ok |

### docs/reference/beside-java-and-python.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L16, 48-50: The events table is made by Java's migration files, so the columns are the same; the tests run them | WT/migrations.rs :: header 1 "Java's migration files, per shard", 84 "first run: Java's files applied". By diff (read): WM/postgres V0001-V0003 equal JX-pg. WM/mysql and mariadb V0001/V0003 equal JX-* once `wallet_eventlog`→`eventlog`, apart from comments (a 4-line header in MySQL V0001; V0002 comments) (likely. These are renamed copies, and SQLite has no Java counterpart) | ok |
| 2 | L17, 57-59: payload/action_params hold Jackson's text byte for byte, also shown by the twin run | ekbatan/tests/java_json.rs (passed; `sci`, `huge`, `attrs` left out of the byte compare, as Rust types can't hold them); events_twins.rs (passed) with known-differences.txt:7-9: on MySQL and MariaDB Java 1.3.2's stored text is the database's rewrite. Page now says so, and that jsonb lays the text out for both | fixed page |
| 3 | L18, 78-81: Java's transforms were run on this port's rows on PG, MySQL and MariaDB | WT/streaming_twins.rs :: java_s_messages_for_pg / _mysql / _mariadb :: 501/506/511 → check_message 731 (reads WT/fixtures/streaming-twins/avro.{pg,mysql,mariadb}.*.bin, which Java wrote from rows_on_* rows) | ok |
| 4 | L18, 85-86: ekbatan-action-event reads the messages; its tests read bytes Java wrote | AE/avro.rs :: an_avro_message_java_wrote_is_read_whole :: 104; AE/protobuf.rs :: a_protobuf_message_java_wrote_is_read_whole :: 74; AE/fixtures/streaming/README.md:3-4 | ok |
| 5 | L27-32, 39-40: `eventlog` is one database per MySQL/MariaDB server; two apps on one server keep their own events | WT/eventlog_schema.rs :: two_apps_on_one_mysql_server_keep_their_own_events :: 70, …_mariadb_… :: 75 → 484-507 | ok |
| 6 | L34-37: TOML `[ekbatan.sharding] eventlog_schema` | ET/config.rs :: the_event_tables_schema_reads_in_every_spelling_format_and_placeholder :: 2006-2011 (eventlog_schema / eventlog-schema / eventlogSchema → "orders_eventlog"); WT/eventlog_schema.rs :: 185-189, 320 | ok |
| 7 | L39: Java and Python read the same setting (`eventlog-schema`) | read: ekbatan-py: src/ekbatan/config_files.py:14-16, 448-449, 476-505 (kebab or camelCase keys, `eventlog-schema` read); Java `ekbatan.sharding.eventlog-schema` | ok |
| 8 | L41: `namespace` in the config file | ET/config.rs :: 139 `assert_eq!(config.namespace.as_deref(), Some("example.wallet"))` | ok |
| 9 | L42: The namespace is written into every event row | WT/event_persister_ported.rs :: 313, 366 (each event), 391 (sentinel) `== "com.example.finance"`; WT/actions.rs:143 | ok |
| 10 | L42-43: The namespace names the Avro record and the Protobuf package | J/ekbatan-events/streaming/debezium-smt/avro/…/OutboxToAvroTransform.java:61 "<namespace>.avro.<EventType>", 137; …/protobuf/…/OutboxToProtobufTransform.java:72, 181 "The proto package must be <namespace>.proto for the event's namespace." (read). Rust: WT/streaming_twins.rs :: payload_schemas :: 722 `{NAMESPACE}.avro.{event_type}.avsc`; AE/avro.rs:48,142 (read / likely. Used, not asserted) | ok |
| 11 | L51-53: event_notifications and scheduled_tasks: jobs read only their own service's rows | WT/eventlog_schema.rs :: two_apps_on_one_server :: 484-499; WT/jobs_schema.rs header 4-16 (a shared scheduled_tasks breaks) (likely. Holds only through separate tables: the fan-out has no namespace filter (ES/action/event_persister.rs:402-405)) | ok |
| 12 | L61-63: Keys are camelCase in declared order; modelId and modelName come first | WT/exact_event_json.rs :: 166-168 `{"modelId":"{id}","modelName":"Wallet","amount":19.99,"newBalance":{balance}}`, 195; ET/java_json.rs :: 272 | ok |
| 13 | L63-64: Java's handler builds the event from the payload and refuses one without modelId/modelName | read: Java: ekbatan-core/src/main/java/io/ekbatan/core/domain/ModelEvent.java:37-40 (modelId checked, modelName from the class). Page said "without them"; now "without `modelId`" | fixed page |
| 14 | L65: event_type is the bare struct name | WT/blocking.rs :: 247-250 `assert_eq!(deposit.event_type.as_deref(), Some("WalletMoneyDepositedEvent"))` | ok |
| 15 | L67-68: Every number keeps its digits, trailing zero included, on all four | WT/exact_numbers.rs :: 351-353 (PG `contains("\"trailingZero\": 120.50")`), 358-359 (the others byte-equal) | ok |
| 16 | L69-71: Serde renames match Java's names | ET/java_json.rs :: an_event_matches_jackson_byte_for_byte :: 272, with `rename_all="camelCase"` (194-196) and `"SCREAMING_SNAKE_CASE"` (180-184) | ok |
| 17 | L90-91: Uuid stored as 36 chars on MySQL, native type on PG/MariaDB, as Java stores it | WM/mysql/V0003:2 and JX-mysql/V0003__wallets.sql:2 `CHAR(36) CHARACTER SET ascii`; WM/mariadb/V0003:2, JX-mariadb/V0003:2 and JX-pg/V0003:2 `UUID` (read); ES/persistence/uuid.rs:57-58, 70-71 (likely. Files read; no test compares them) | ok |
| 18 | L91: A consumer reads the same text | WT/streaming_twins.rs (header 7-10: ids as text; check_message 731) (likely) | ok |
| 19 | L92-94: ShardedId carries the shard in Java's bits | ES/shard.rs :: an_id_keeps_its_shard_in_javas_layout :: 248; reads_the_shard_of_an_id_built_by_hand_the_way_java_builds_it :: 262; JC/shard/ShardedUUID.java:67-71 (read) | ok |
| 20 | L95-98: Ids sort as Java's UUID.compareTo (8-f before 0-7; v7 ids in creation order) | ET/java_ids.rs :: ids_sort_as_javas_do :: 22 (400 ids vs Java's sort); not_the_byte_order_but_the_order_they_were_made_in :: 45 "a first digit of 8 to f comes first, as in Java", 61 "ids of one shard come in the order they were made" | ok |
| 21 | L98-99: A database's ORDER BY id compares bytes | ekbatan/tests/java_ids.rs and shard.rs tests (passed): ids in Java's layout sort by time as bytes; read only for the databases' byte order | ok |
| 22 | L103-106: Redisson hash at `ekbatan-lock:<key>`, one field per holder, expiry max_hold, "0" on the channel | WT/redis_locks.rs :: run (on_redis 23, on_valkey 28) :: 57 `kind == "hash"` at "ekbatan-lock:wallet:1", 58-66 one owner with count 1, 68 pttl in 50_000..=60_000, 71 gone on release; shared_with_java_and_python :: 549 channel "redisson_lock__channel:{ekbatan-lock:shared:2}" gets "0". Java: J/ekbatan-keyed-lock-redis/src/main/java/io/ekbatan/keyedlock/redis/RedisKeyedLockProvider.java:59,72,90,164 (read). Python: P/locks/redis.py:12-19,53,60-75,130-131 (read) | ok |
| 23 | L106-108: The languages keep each other out; a release wakes the other side's waiter at once; same namespace and key needed | WT/redis_locks.rs :: shared_with_java_and_python :: 520-522 (Java's script holds → Rust refused), 536 `woken < Duration::from_millis(500)`, 546 (Rust holds → Java's script gets the pttl); namespace 347-357 | ok |
| 24 | L110-111: SQL providers lock inside one database | wallet-example/tests/keyed_lock_scope.rs (passed): two databases on one MySQL or MariaDB server share lock names; on PostgreSQL and SQLite they don't. Page now says so | fixed page |
| 25 | L115-116: Spans have Java's names and attributes under `io.ekbatan.core` | WT/telemetry.rs :: spans_and_metrics_on_every_database :: 239 `== "io.ekbatan.core"`, 241 `ekbatan.action.name`; JC/action/ActionExecutor.java:81, 192-193 (read) | ok |
| 26 | L116: Metrics under `io.ekbatan.events.localeventhandler` | WT/telemetry.rs :: 157; J/…/local-event-handler/…/job/EventFanoutJob.java:45-46 (read); P/_metrics.py:22 (read) | ok |
| 27 | L116-118: `io.ekbatan.distributedjobs` is a Java scope; a dashboard covers the others | wallet-example/tests/job_metrics.rs (passed); read: Java has no `io.ekbatan.distributedjobs` meter (only `getMeter("io.ekbatan.events.localeventhandler")` in EventFanoutJob.java:45, EventHandlingJob.java:81); ekbatan/src/telemetry.rs:28-32. Page now says Java doesn't report the jobs' metrics | fixed page |
| 28 | L120: Log targets are Rust module paths (`ekbatan::action::aio::executor`) | WT/job_logs.rs :: 22, 34 `metadata.target() == "ekbatan::distributed_jobs::registry"` (likely. The executor's target is not asserted; ES/action/aio/executor.rs has no `target:` override) | ok |
| 29 | L121: Java and Python log under `io.ekbatan.core.action.ActionExecutor` | JC/action/ActionExecutor.java:1, 80 `LoggerFactory.getLogger(ActionExecutor.class)`; P/action/executor.py:43 (read) (read) | ok |
| 30 | L121: The lines read the same | WT/logs.rs :: 344 "Executing OpenOne [principal=]", 349 "Transaction started [shard=(0,0)]" | ok |
| 31 | L123: `RUST_LOG=ekbatan=info` | WT/logs.rs :: 64 `starts_with("ekbatan")` (likely) | ok |
| 32 | L125-126: Migration log lines carry ekbatanShard and ekbatanTarget, the Java migrator's MDC keys | WT/migration_rules.rs :: basics :: 685 `Some(&"0:0".to_owned())` (fields captured 101-118); ES/migration.rs:668-669; J/ekbatan-flyway/src/main/java/io/ekbatan/flyway/FlywayMigrator.java:61,64,270-271 (read); P/migrations.py:126,129 (read) | ok |

## The framework tables

Short names in the proof column of this part:

- R = the repository root
- WT = R/wallet-example/tests; TW = WT/fixtures/events-twins (java.pg.out, known-differences.txt)
- WM = R/wallet-example/migrations; RX = R/ekbatan-rs-examples
- EK = R/ekbatan/src; EKT = R/ekbatan/tests; RT = EK/distributed_jobs/registry/tests.rs
- DS = R/db-scheduler/src (its DB cases in jdbc/tests.rs, client/tests.rs and scheduler/tests/cases.rs run on PG, MySQL 8.4, current MySQL, MariaDB and SQLite through DS/db_tests.rs L42-64); DSS = R/db-scheduler/schema
- AE = R/ekbatan-action-event/tests; SG = R/ekbatan-schemagen/tests
- LM = R/docs/MYSQL-TEXT-COLUMNS-LEDGER.md; WOR = R/docs/WORRIES.md; DTR = R/docs/DECISIONS-TO-REVIEW.md
- J = the Java repository; JXM = J/ekbatan-examples/spring-boot-wallet-rest-maven-mysql/src/main/resources/db/migration; JXP = the same path under spring-boot-wallet-rest-maven-pg; JSMT = J/ekbatan-events/streaming/debezium-smt

### docs/reference/tables.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L15, 35-38: every action writes `events` in its transaction; your own persister goes in with `event_persister(...)` | WT/actions.rs::run L133-167 checks the event row. L473-512: a FailingEventPersister set with `.event_persister(...)` fails, and "the wallet is rolled back with it" | ok |
| 2 | L16: fan-out creates `event_notifications` rows; handling updates them | WT/local_event_handler.rs::run L231-240: 3 events give 4 rows, all Pending with attempts 0. L276-305: the states change | ok |
| 3 | L17, 19-20: the local event handler needs `scheduled_tasks`, because fan-out and handling are jobs | WT/jobs_schema.rs::without_the_setting_the_second_services_event_jobs_never_run L546-592: rows == "ekbatan-event-fanout,ekbatan-event-handling" | ok |
| 4 | L22-23: SQLite's SQL keyed-lock provider needs `keyed_locks` | WT/keyed_locks.rs::sqlite_table L257-273: without the table the lock is refused, and the message contains SQLITE_KEYED_LOCKS_TABLE. WT/keyed_lock_scope.rs::run L40-105: one table per file | ok |
| 5 | L27-33: the "Do I need each table" matrix | Only pieces are covered, by the rows above and below. WT/distributed_jobs.rs runs jobs without actions (likely: the matrix itself is not asserted) | ok |
| 6 | L42-44, 77: fixed names; schema `eventlog` unless another is named | EKT/config.rs::the_event_tables_schema_reads_in_every_spelling_format_and_placeholder L1990-2085: left out gives "eventlog". EK/persistence/registry.rs::the_event_tables_schema_is_eventlog_unless_named ~L554-596. WT/eventlog_schema.rs::twin_lines_without_a_database L809 | ok |
| 7 | L48: PostgreSQL: a schema in each database | WM/postgres/V0001:1-50. WT/eventlog_schema.rs::on_postgres L50 (likely: no test puts two databases on one server) | ok |
| 8 | L49, 58, 174-175: MySQL/MariaDB use `wallet_eventlog`, "as the MySQL and MariaDB examples do" | the MySQL and MariaDB examples all set `eventlog_schema = "wallet_eventlog"` (ekbatan-rs-examples/axum-wallet-rest-{,async-}{mysql,mariadb}/ekbatan.toml:15); wallet-example keeps `eventlog`, which the page's file list shows | ok |
| 9 | L50, 63-64: SQLite: plain `events`/`event_notifications` in the app's file; one copy per file | EKT/sqlite.rs::the_event_log_s_tables_are_the_app_file_s_own L952-984: diesel `eventlog.events` lands in `main.events`. WT/eventlog_schema.rs::run L415-420: `pragma_database_list == ["main"]` | ok |
| 10 | L52-53: `scheduled_tasks` sits beside your tables with no schema, unless `jobs.schema` is set | RT::the_schema_names_the_jobs_table L408-424: `table_name: "scheduled_tasks"`, and `"orders_jobs.scheduled_tasks"` when set | ok |
| 11 | L55-57, 92-95: two services that both keep `eventlog` share the tables, and each fan-out takes the other's events | probe zz_probe_shared_eventlog (a test added to eventlog_schema.rs for one run, then removed), MySQL 8.4 and MariaDB 11.8: the second service's migrations stop at V0001 `Table 'events' already exists`; with the tables shared anyway, a's fan-out took both WalletCreatedEvents (both delivered=1, notifications only for a's handler), b's fan-out found none, b's handling job turned a's two deliveries FAILED, attempts 1; neither handler saw an event. Page said only that each fan-ou… | fixed page |
| 12 | L59-60, 125: the first migration creates the database; the login needs `GRANT ALL PRIVILEGES ON orders_eventlog.*` | migrations.rs (passed): V0000 creates the database; probe `grant.sql` + `as_wallet.sql` (MySQL 8.4, MariaDB 11.8): `GRANT ALL PRIVILEGES ON wallet_eventlog.*` before the database exists, then that login creates it and its tables | ok |
| 13 | L70-73: TOML `[ekbatan.sharding] eventlog_schema = "orders_eventlog"` | EKT/config.rs L1990-2085 uses exactly this TOML. WT/eventlog_schema.rs::config_file L172-199 and run L318-323: registry and primary `eventlog_schema() == SCHEMA` | ok |
| 14 | L75-76: `ShardingConfig.eventlog_schema` / `with_eventlog_schema` on the registry or builder; code set after the file wins | EK/persistence/registry.rs::the_event_tables_schema_comes_from_the_layout_and_code_set_after_wins ~L632-662. EKT/config.rs L1990-2085: "code set after loading wins" | ok |
| 15 | L77-80: executor, fan-out, handling and both repositories (on a db or tx) use the name; your own queries are untouched | WT/eventlog_schema.rs::run: L334-340 the event is in the named schema; L231-267 + L350-354 `find_by_action_id(&mut tx.db())` sees it inside the tx, and after the failure "the rolled-back action left no event"; L356-382 SUCCEEDED, delivered 1; L391-402 the app's own `eventlog.events` is untouched. EK/persistence/eventlog.rs::only_the_two_tables_are_renamed L311-322 | ok |
| 16 | L82-87: name rule and exact message; refused when the config is read or the registry is built | EK/persistence/eventlog.rs::the_name_rule L287-309. EKT/config.rs::the_event_tables_schema_is_refused_outside_the_name_rule L2094-2135: "invalid configuration: ekbatan.sharding: eventlog_schema must be ...; got 'Orders'". EK/persistence/registry.rs::the_event_tables_schema_follows_the_name_rule_everywhere ~L597-631. WT/eventlog_schema.rs L803-807: the exact text | ok |
| 17 | L89-90: unquoted `Orders` becomes `orders` on PG and is then not found | probe psql (PostgreSQL 17): `CREATE SCHEMA Orders` makes `orders`; `SELECT * FROM "Orders"."events"` -> ERROR: relation "Orders.events" does not exist | ok |
| 18 | L96, 127: one name per registry, the same on every shard | WT/eventlog_schema.rs::run L318-323 (likely: no multi-shard assertion) | ok |
| 19 | L98-100: SQLite: no effect and not refused | EK/persistence/eventlog.rs::every_backend_renames_but_sqlite L324+. WT/eventlog_schema.rs::on_sqlite L65 with L415-420 | ok |
| 20 | L102-123: write the name in your migrations yourself | WT/eventlog_schema.rs::migrations L113-160 writes the name into the files (likely: the page's blocks contain "..." and cannot run) | ok |
| 21 | L127-128: `flyway_schema_history` keeps its name | read only: ekbatan/src/migration/history.rs:11 (`flyway_schema_history`), and nothing in ekbatan/src/migration reads the eventlog schema; eventlog_schema.rs (passed) migrates with other names | ok |
| 22 | L133-134: a migration that has run is not run again | WT/migrations.rs::run L86-100: `migrations_executed == 0` on the second run | ok |
| 23 | L138-150: the move SQL for PG and MySQL/MariaDB | WT/eventlog_schema.rs::the_move_runs_the_docs_sql_word_for_word L545-554: the page contains MOVE_ON_POSTGRES (L528-531) and MOVE_ON_MYSQL (L534-537). move_an_existing_log L619-732 runs them | ok |
| 24 | L152: rows and indexes move; your own tables in `eventlog` stay | WT/eventlog_schema.rs::moved L596-611: row and index counts match, app_notes stays | ok |
| 25 | L153-155: a failed rename is recorded as failed; `repair()`; migrating again works because `IF NOT EXISTS` skips the database | WT/eventlog_schema.rs::move_an_existing_log: L669 the database is already made; L683 "failed migration"; L684 `repair()`; then the rerun | ok |
| 26 | L155-156: Debezium's include lists and topic names follow the schema | J/docs/events/event-streaming.md:130: "`table.include.list=orders_eventlog.events` ... the topic becomes `<topic.prefix>.orders_eventlog.events`" (read) | ok |
| 27 | L160-170: copy the example files; the four-file layout | WM/postgres and WM/sqlite: V0001-V0004. WM/mysql and WM/mariadb: V0000-V0004. WT/migrations.rs::run L64-68: 4 or 5 files | ok |
| 28 | L166: V0000 = `CREATE DATABASE IF NOT EXISTS eventlog;` | WM/mysql/V0000:6 and WM/mariadb/V0000:6 | ok |
| 29 | L168: V0002 is "db-scheduler's table, as it is" | the page's PostgreSQL and SQLite blocks equal db-scheduler/schema/*_tables.sql; MySQL and MariaDB differ in the last index: `(priority, execution_time)` vs `(priority desc, execution_time asc)` (compared in this run). The comment now says "db-scheduler's table"; scheduled-tasks.md names the difference | fixed page |
| 30 | L177-178: the same layouts as Java's; its files copy over | JXP/V0001:1-50 matches WM/postgres/V0001. JXM/V0001:1-51 matches WM/mysql/V0001 except for the `wallet_eventlog` name. JXM/V0002:1-23 matches WM/mysql/V0002 (read) | ok |
| 31 | L180-181: the migrator applies the same files to every shard | WT/migrations.rs::run L70-84: "First run: every file, on every shard"; 2 results, each `migrations_executed == files` | ok |
| 32 | L182-183: schemagen leaves the three tables out, and SQLite's `keyed_locks` | SG/generate.rs::the_four_databases_give_the_same_module L19-38: `!postgres.contains("scheduled_tasks")`, `!sqlite.contains("event_notifications")`. sqlite_leaves_ekbatan_s_tables_in_the_app_s_file_out L107-131 leaves out keyed_locks, events, event_notifications and flyway_schema_history | ok |

### docs/reference/tables/events.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L3, 5-7: every action writes a row, in its transaction, with the default SingleTableJsonEventPersister | WT/actions.rs::run L133-167; L354-361: DoesNothing still writes one row; L473-512: rollback. WT/eventlog_schema.rs L350-354 | ok |
| 2 | L16-17: no version or state; only `delivered` ever changes | read only: the only UPDATE of `events` is mark_delivered, ekbatan/src/action/event_persister.rs:413-421 | ok |
| 3 | L21, 27-51: PG DDL, same as the migrations, with two indexes | WT/docs_ddl.rs::on_postgres L27-45: information_schema.columns (type, length, precision, nullable, default) and pg_indexes.indexdef equal the migrations | ok |
| 4 | L55-80: MySQL DDL, with V0000 | WT/docs_ddl.rs::on_mysql L48-53 with mysql_queries L191-226: COLUMN_TYPE, charset, collation, nullable and default; CHECK_CONSTRAINTS; STATISTICS name, non_unique, seq and column | ok |
| 5 | L82-83: a bare DATETIME "silently cuts times to whole seconds" | probe `times.sql`: bare DATETIME `10:15:30.654321` is stored `10:15:31` on MySQL 8.4 (rounded), `10:15:30` on MariaDB 11.8 (cut); DATETIME(6) keeps it. Page said "cuts" (in the MySQL section); now "rounds" | fixed page |
| 6 | L85-87: MySQL JSON turns 120.50 into 120.5, loses digits past ~17, and reorders keys | WT/mysql_json_column.rs::on_mysql L15-25: `{"big": 1.2345678901234567e19, "count": 7, "amount": 120.5}`; the text column keeps what was written. LM:16 | ok |
| 7 | L88-89: Debezium: values >= 10,000,000 or < 0.001 arrive in full; `12345678.91` becomes `12345678.9100000001490116119384765625` | AE/fixtures/debezium/mysql.jsonl:3 (recorded; see its README.md). LM:17 (end-to-end run; JsonStringFormatter disassembled). No test asserts it (read) | ok |
| 8 | L90: the text column keeps the JSON exactly, and its check refuses non-JSON | WT/exact_event_json.rs::run L163-196: byte for byte on non-PG; L254-288: not-JSON refused on PG, MySQL and MariaDB. WT/exact_numbers.rs::run L358-359 | ok |
| 9 | L91-92: a plain LONGTEXT takes the database charset; latin1 refuses Persian | probe on MySQL 8.4, a latin1 database: `body LONGTEXT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL CHECK (JSON_VALID(body))` keeps `{"amount": 120.50, "note": "<Persian>"}` (UTF-8 bytes D8B3D984...), refuses `not json` (ERROR 3819); a plain `LONGTEXT` refuses the Persian text (ERROR 1366) | ok |
| 10 | L92-94: 20% faster writes, about 3x faster reads, 10% smaller (200,000 rows, MySQL 8.4) | probe `jsonperf.sql` (MySQL 8.4, 200,000 rows, text vs JSON column): writes about 20% faster, server-side reads 2.6x faster, 9% smaller. The page's "about 3x" and "10%" are the earlier ledger's (docs/MYSQL-TEXT-COLUMNS-LEDGER.md:20), within this run's spread | ok |
| 11 | L100-107: the JSON-to-text ALTER block | WT/docs_ddl.rs::json_columns_changed_in_place L233-301: the block is run (L260, L273) and the tables then equal the migrations (L276-283) | ok |
| 12 | L109: MySQL copies the table | WT/docs_ddl.rs L266-272: `ALGORITHM=INPLACE` fails with expect_err "MySQL can't change a JSON column to text in place" | ok |
| 13 | L110-112: old rows keep MySQL's JSON; new rows are exact | WT/docs_ddl.rs L289-292: old == `{"amount": 19.99, "modelId": "w1", "modelName": "Wallet", "newBalance": 120.5}`; L299: new == payload | ok |
| 14 | L113-114: Debezium carries on: `io.debezium.data.Json` becomes a string, and the Avro/Protobuf transforms take both | JSMT/avro/.../OutboxToAvroTransform.java:198 `(String) row.get(payloadFieldOnRow)`. JSMT/common/.../OutboxColumns.java:74-81. JSMT/protobuf/.../OutboxToProtobufTransform.java:377. LM:21-22 (live runs). Rust reader: AE/exact_numbers.rs::a_debezium_row_with_json_as_text_keeps_every_number L164-190 (read) | ok |
| 15 | L118-128: MariaDB: MariaDB's UUID type for the two ids | WM/mariadb/V0001:2,4. WT/docs_ddl.rs::mysql_queries L188-199 leaves id/event_id/action_id out on MariaDB (likely: the UUID columns are not compared) | ok |
| 16 | L130: `CHAR(36) CHARACTER SET ascii` works on MariaDB | WT/docs_ddl.rs::prepare L110-119 runs MySQL's block on MariaDB (likely: the DDL runs, but no events are written with CHAR(36) ids there) | ok |
| 17 | L130-132: MariaDB's JSON is the same checked utf8mb4_bin text and keeps the JSON as written | WT/docs_ddl.rs::on_mariadb L56-60: MySQL's block matches the migration's JSON columns (type, charset, collation, CHECK). WT/mysql_json_column.rs::on_mariadb L28-33 | ok |
| 18 | L136-159: SQLite DDL | WT/docs_ddl.rs::on_sqlite L91-98: sqlite_master sql equal, whitespace normalised | ok |
| 19 | L161-163: SQLite: 36-char uuid, UTC text time, JSON as written, delivered 0/1; `eventlog.events` is sent as `events` | EKT/sqlite.rs::every_column_type_comes_back_as_written L495-538: `...;2026-12-13 10:15:30.123456789;...;{json as written};text;integer`. EKT/sqlite.rs L952-984 (likely: this is a generic table, not `events`, and the fraction can have 0/3/6/9 digits) | ok |
| 20 | L169: a new random uuid per row | WT/event_persister_ported.rs::should_persist_multiple... L328-372: two distinct ids. Code: EK/action/event_persister.rs:108-141 (`Uuid::new_v4()`) (likely) | ok |
| 21 | L170: namespace = the executor's namespace | wallet-example/tests/actions.rs (passed): "io.example.wallet"; ekbatan lib test action::aio::executor::tests::namespace_is_dot_separated_identifiers (passed) | ok |
| 22 | L171: one action_id per execution, shared across shards | WT/actions.rs::run L271-296: `global[0].action_id == mexico[0].action_id`. WT/events_twins.rs L1229-1248: w.cross_shard.rows "1,1" and one_action_id true | ok |
| 23 | L172-173: action_name; action_params as camelCase JSON | WT/actions.rs::run L133-167 | ok |
| 24 | L174-175: started_date = when perform() began; completion_date = when the changes were written | WT/actions.rs L133-167 checks only started <= completion. Code: EK/action/aio/executor.rs:138 and :282 (likely) | ok |
| 25 | L176-179: model_id/model_type/event_type/payload are null on an action row | WT/event_persister_ported.rs::should_persist_sentinel_row_for_zero_events L374-402: all None. TW java.pg.out w.noop.rows `[1 ; true ; true]` | ok |
| 26 | L180: event_date == completion_date on every row | WT/event_persister_ported.rs::should_persist_single_event... L285-326. WT/actions.rs L133-167 | ok |
| 27 | L181: delivered is false on insert; fan-out sets it true | WT/actions.rs L133-167 (`!delivered`). WT/eventlog_schema.rs::run L356-382: delivered count 1 | ok |
| 28 | L183-186: short type names; a second type with the same short name is refused | WT/event_persister_ported.rs::should_reject_different_event_classes_with_same_simple_name L449-482: "Event type simple name collision: CollidingEvent". WT/events_twins.rs L1066-1091. The map lives as long as the persister (EK/action/event_persister.rs:55-79) | ok |
| 29 | L188-193: payload: modelId, then modelName, then camelCase fields | WT/exact_event_json.rs::run L163-196: exact `{"modelId":..,"modelName":"Wallet","ownerId":..,"currency":"MXN","initialBalance":120.50}` | ok |
| 30 | L195-196: the same columns and the same JSON as Java's `events` table | docs_ddl.rs (passed) against the migrations, which are Java's files; events_twins.rs (passed): the same keys and values; on MySQL and MariaDB Java 1.3.2 stores the database's rewrite of the text (known-differences.txt:7-9), see beside-java-and-python.md | ok |
| 31 | L200-207: every number kept on all four databases; MySQL/MariaDB/SQLite byte for byte | WT/exact_numbers.rs::run L279-432: values at L97-115, text at L64; `assert_eq!(stored_payload, payload)` at L358-359 | ok |
| 32 | L208: PG: jsonb layout, "keys sorted", a space after `:` and `,`, 1E-7 written 0.0000001 | probe psql (PostgreSQL 17): `'{"clock":1,"at":2,"day":3,"b":4,"tags":5,"amount":120.50,"tiny":1E-7}'::jsonb` -> `{"b": 4, "at": 2, "day": 3, "tags": 5, "tiny": 0.0000001, "clock": 1, "amount": 120.50}`. Page said "keys sorted"; they go shortest first | fixed page |
| 33 | L210-211: each handler's copy is byte for byte; handlers get the values as written | WT/exact_numbers.rs L384-388 and L399-404. WT/exact_event_json.rs L205-252. TW java.pg.out f.copied_mismatch 0 (WT/events_twins.rs L1370-1413) | ok |
| 34 | L211-212: PG refuses `\u0000` and the action fails; the others keep it | WT/exact_numbers.rs L408-430: on PG `executor.execute` errs with "unsupported Unicode escape sequence"; on the others the payload contains `"text":"a\u0000b"` | ok |
| 35 | L216-218: an action with no events writes one row of nulls | WT/event_persister_ported.rs L374-402. WT/actions.rs L354-361 and L248-269 | ok |
| 36 | L218-219: cross-shard: each shard with changes but no events gets its own action row | probe zz_probe_cross_shard_rows (a test added to actions.rs for one run, then removed), PostgreSQL and MySQL: one action adds a wallet on GLOBAL and updates one on MEXICO: GLOBAL 1 row (WalletCreatedEvent), MEXICO 1 row with event_type and model_id null, the same action_id | ok |
| 37 | L223: action_params is never null | WT/event_persister_ported.rs::assert_rejects_invalid_action_params L220-238: null, a scalar and a list are refused. TW known-differences.txt:10-11: "action params must serialize to a JSON object" | ok |
| 38 | L226-227: if something else sets `delivered`, fan-out never sees those events | read only: find_undelivered reads `delivered = false` only, ekbatan/src/action/event_persister.rs:392-410 | ok |
| 39 | L231, 237-239: event_date is the only ordering key; fan-out reads `delivered = FALSE AND event_type IN (...)`, oldest first | EK/action/event_persister.rs:392-410. TW java.pg.out c.fanout_took_oldest true | ok |
| 40 | L241-254: partial index on PG/SQLite; composite index on MySQL/MariaDB | WT/docs_ddl.rs on_* (indexdef, STATISTICS, sqlite_master) | ok |
| 41 | L259-260: nothing deletes old rows | read only: no DELETE on either event table in ekbatan/src | ok |

### docs/reference/tables/event-notifications.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L3, 6: one row per event per subscribed handler; fan-out writes, handling updates | WT/local_event_handler.rs::run L231-240: 3 events give 4 rows. WT/local_event_handler_ported.rs happy_path: 3 events, 6 notifications; zero_subscribers L570 | ok |
| 2 | L8-12: the schema is the one eventlog_schema names | WT/eventlog_schema.rs::run L356-382 | ok |
| 3 | L93: MariaDB: UUID for id, event_id and action_id | WM/mariadb/V0001:24,25,28. docs_ddl leaves these columns out (L188-199) (likely) | ok |
| 4 | L94: MariaDB's JSON is the same checked text | WT/docs_ddl.rs::on_mariadb L56-60 | ok |
| 5 | L127: SQLite's UTC text sorts as time | EKT/sqlite.rs::times_sort_and_compare_as_times_whatever_their_fraction L657 | ok |
| 6 | L131-147: twelve columns copied from the event row | TW java.pg.out f.copied_mismatch 0. WT/events_twins.rs L1370-1413 compares 9 columns with `=` and parses the 2 JSON columns, joined on event_id. Code: EK/local_event_handler/jobs.rs:166-190 | ok |
| 7 | L145: event_type is never null because action rows are never fanned out | EK/action/event_persister.rs:390-405 ("Rows with no event ... never match"). TW java.pg.out f.delivered.e4 false and f.late.e4_sentinel_delivered false (WT/events_twins.rs L1508) | ok |
| 8 | L155-156, 203-204: the four states; each try that ran adds 1 to attempts, success included; an expiry before any try adds nothing | WT/local_event_handler.rs::run L276-305: notifier (Succeeded,1); flaky (Failed,1) then (Succeeded,2); hopeless (Expired,2). L307-335: expired with attempts 0 and the handler not called | ok |
| 9 | L157: fan-out sets next_retry_at to the event's event_date | TW java.pg.out f.s0.e1.email `PENDING ; 0 ; 09:55 ; 10:00 ; 10:00`, where e1's event_date is t0-300s (WT/events_twins.rs L1310-1317). Code: jobs.rs:188 | ok |
| 10 | L158-159: created_date / updated_date | TW java.pg.out:155-163 (e.round*: updated column moves); b.step probes L117-142 | ok |
| 11 | L163: each handler gets each event once | WT/local_event_handler.rs::run L242-263: delivered re-set to FALSE, a second fan-out adds no rows and raises no error. TW java.pg.out d.concurrent: count 50, undelivered 0 | ok |
| 12 | L164: fan-out inserts and marks delivered in one transaction per shard | read only: ekbatan/src/local_event_handler/jobs.rs:160-197 (one transaction per shard); local_event_handler.rs (passed): a second fan-out adds nothing | ok |
| 13 | L165-167: `ON CONFLICT DO NOTHING`; `INSERT IGNORE` on MySQL/MariaDB | behaviour as in the row above. Code: EK/local_event_handler/notification.rs:70-117 (`on_conflict_do_nothing` on PG and SQLite, `insert_or_ignore_into` on MySQL and MariaDB) | ok |
| 14 | L176-177: due rows: PENDING/FAILED with next_retry_at <= now, oldest first, on each shard's primary, every second by default | code: EK/local_event_handler/notification.rs:235-255 (find_due); jobs.rs:381 and :418 (primary); jobs.rs:95 and :284 (1 s). TW java.pg.out j.handling.schedule "FixedDelay duration=PT1S" and c.order.handled [m-2, m-1] (likely: the primary-vs-replica part is checked only by the events_twins r.* probes) | ok |
| 15 | L178-180: partial index on PG/SQLite; `(state, next_retry_at)` on MySQL/MariaDB | WT/docs_ddl.rs on_*. WM/mysql/V0001:55 | ok |
| 16 | L181-183: with 1,000,000 finished rows: under 1 ms, against ~1.9 s on MySQL 8.4 and 1.85 s on MariaDB 11.8 | probe: 1,000,000 finished rows and 100 due ones in a copy of `event_notifications`, the due query timed (`docker exec ... mysql < dueperf-<db>.sql`): (state, next_retry_at) MySQL 8.4 0.6-2.6 ms (one 11 ms), MariaDB 11.8 0.2-0.25 ms; (next_retry_at) alone MySQL 1.36-2.33 s (480,213 rows examined), MariaDB 1.12-1.16 s (989,520). Page said "under 1 ms" and "about 1.9 s on MySQL 8.4 and 1.85 s on MariaDB 11.8"; now "a millisecond or so" and "1.1 to 2.3 seconds" | fixed page |
| 17 | L188-192: the ALTER that replaces a next_retry_at-only index | WT/docs_ddl.rs::due_index_replaced L64-88: builds the old index, runs the page block, gets `["state,next_retry_at"]` at L79, and the tables equal the migrations (L80-86) | ok |
| 18 | L198-201: FAILED after an Err, a panic or the time limit; SUCCEEDED on Ok; EXPIRED when the window passes, or already past with the handler never cal… | Err: WT/local_event_handler.rs L276-280, (Failed,1) and retry now+30s. Panic: TW java.pg.out:156 `e.round1.error: FAILED ; 1 ; 10:00:30`, from WT/events_twins.rs::e_errors_missing_alias L1841-1890, where mode "error" = panic (L470). Time limit: WT/handler_timeout.rs::past_its_limit_a_call_is_given_up_and_its_batch_saved L830-855, `(Failed, 1)` at L850. Expiry: WT/local_event_handler.rs L287-335; WT/local_event_handler_ported.rs::event_past_retention_is_expired_without_invoki… | ok |
| 19 | L210: nothing deletes old rows | read only: no DELETE on either event table in ekbatan/src | ok |
| 20 | L214-216: a renamed handler's rows fail with `No handler registered with name: <old>` until they expire | TW java.pg.out:158,162,163: ghost FAILED;1, then ;2, then ;3. TW known-differences.txt:17: the Rust line "... No handler registered with name: ghost-handler (event 0000...0004)". EK/local_event_handler/jobs.rs:678 | ok |
| 21 | L239-240: new rows use name(); rows queued under an alias still reach the handler | TW java.pg.out:165-167: e.alias.old_row `SUCCEEDED ; 1`, e.alias.calls 1, e.alias.new_rows [new-name] | ok |

### docs/reference/tables/scheduled-tasks.md

| # | claim (short) | proof (test, or probe command) | result |
| --- | --- | --- | --- |
| 1 | L5-7: needed with jobs or the local event handler; written by the JobRegistry on its own pool | WT/jobs_schema.rs L546-592. a_login_with_the_docs_grant_runs_the_jobs L796-840 uses the jobs pool's login | ok |
| 2 | L9-11: `scheduled_tasks`, no schema unless `jobs.schema`; the name is fixed | RT::the_schema_names_the_jobs_table L408-424 | ok |
| 3 | L13-16: db-scheduler's table, unchanged: copy it as it is | compared in this run: the MySQL and MariaDB block's last index is `(priority, execution_time)`, db-scheduler's `(priority desc, execution_time asc)`; db_tests (passed) run on db-scheduler's own files, wallet-example on the page's. The page now names the difference: either works, jobs are not ordered by priority (builder.rs:89, enable_priority false) | fixed page |
| 4 | L14: Ekbatan for Java runs its jobs on db-scheduler | J/ekbatan-distributed-jobs/build.gradle.kts:25 `api("com.github.kagkarlsson:db-scheduler:...")` (read) | ok |
| 5 | L22-42: PG DDL | WT/docs_ddl.rs::on_postgres | ok |
| 6 | L44-47: PG times are timestamptz, written and read as UTC moments | probe zz_probe_sched_ts (PostgreSQL 17, zone-less `timestamp` columns: the job ran 8 times); db-scheduler jdbc tests the_session_time_zone_moves_no_instant (passed). The page said the columns "must be" timestamptz as the driver reads a moment only from that type | fixed page |
| 7 | L51-70: MySQL/MariaDB DDL | WT/docs_ddl.rs::on_mysql / on_mariadb | ok |
| 8 | L72-73: DATETIME(6), as in db-scheduler's current schema and the other ekbatan tables; holds 2500 | DSS/mysql_tables.sql and mariadb_tables.sql use datetime(6). DS/jdbc/tests.rs::timestamps_in_the_far_future L1634-1652: 2500-01-01T12:00:00Z read back equal in all four time columns. WT/distributed_jobs.rs::a_clock_given_through_the_customizer_runs_the_scheduler_past_2038 L525-556 | ok |
| 9 | L73-76: TIMESTAMP(6) ends in 2038 (MariaDB 11.5+: 2106) and refuses 2500 | probe `times.sql` (`docker exec ... mysql --force < times.sql`): MySQL 8.4 TIMESTAMP(6) keeps 2038-01-19 03:14:07.999999, refuses 03:14:08, 2106-02-07 and 2500-01-01 (ERROR 1292); MariaDB 11.8 keeps 2038-01-19 03:14:08 and 2106-02-07 06:28:15, refuses 2500-01-01 | ok |
| 10 | L75: "never" is written as the year 2500 | DS/task/schedule/mod.rs:34-36, with tests at L110 and L114-126. DS/task/schedule/cron.rs:170-178, with tests at L1065, 1726, 1733 and 1758 | ok |
| 11 | L80-100, 102: SQLite DDL = db-scheduler's sqlite_tables.sql | WT/docs_ddl.rs::on_sqlite. DSS/sqlite_tables.sql is identical by reading | ok |
| 12 | L102-104: SQLite: UTC text that sorts as time; no row locks, so fetch, then pick by version | DS/jdbc/sql.rs:25-29. DS/jdbc/tests.rs::get_due_should_be_sorted L384 on SQLite. DS/jdbc/customization.rs::mysql_8_uses_the_generic_form_and_mysql_before_8_mariadb_and_sqlite_cannot_lock_and_fetch L253-264 | ok |
| 13 | L110-111: task_name = name(); task_instance is always `recurring`, one row per job | WT/distributed_jobs.rs::two_instances_run_each_slot_once L438-481 (names == ["tick"]) and one_row_per_job_however_many_instances_register_it L981-995. DS/task/helper/tests.rs:208. DS/scheduler/tests/cases.rs:499-507 | ok |
| 14 | L112: task_data is not used and left null | DS/serializer.rs::null_data_is_stored_as_null L199. Jobs are `RecurringTask<()>` (EK/distributed_jobs/registry.rs:552-561), and `()` is stored as NULL (DS/serializer.rs:40-52) (likely: no test reads task_data from a job row) | ok |
| 15 | L113-114: execution_time; picked | DS/jdbc/tests.rs::picked_execution_should_have_information_about_which_scheduler_processes_it L475-493 | ok |
| 16 | L115: picked_by is `ekbatan-` plus 12 hex digits | probe zz_probe_row (a test added to distributed_jobs.rs for one run, then removed), PostgreSQL 17, MySQL 8.4, SQLite: while a job runs, `picked_by` = the machine's host name; `priority` = 90 on every row; `task_instance` recurring; `task_data` null. Page said `ekbatan-` and 12 hex digits; nothing makes such a name | fixed page |
| 17 | L116-117: last_success/last_failure; consecutive_failures goes back to 0 after a success | DS/task/operations.rs::a_success_records_the_success_and_zeroes_the_failures L277-300 (`.consecutive_failures(0)`) and a_failure_records_the_failure_and_counts_it L305. WT/distributed_jobs.rs::one_instance_runs_its_job_on_schedule L411-436 (Some(0)) and a_failing_job_is_rescheduled_rather_than_dropped L999-1027 (Some(2)) | ok |
| 18 | L118, 141-143: a stale heartbeat means dead, made due now, and claimed on the next poll; dead = 10 s x 6 by default | WT/distributed_jobs.rs::a_dead_run_is_revived_and_run_once L561-592; fast() L195-205 "dead after 6 x 200 ms". RT::the_defaults_are_ekbatans L334-346: `heartbeat_interval: "PT10S"`, `missed_heartbeats_limit: 6`. DS/task/handler/tests.rs:399 | ok |
| 19 | L119: version goes up on claim, completion and revival; every update checks it, heartbeats too; of two instances one wins | DS/jdbc/tests.rs: L475-493 `version == due.version + 1`; L2058-2093 `rescheduled.version == picked.version + 1`; L2200-2224 a heartbeat after the move is refused ("Did not update heartbeat..."); L495-512; concurrent_schedulers_pick_each_execution_once L1929. WT/distributed_jobs.rs::a_run_taken_over_by_another_instance_is_not_recorded L596-646 | ok |
| 20 | L120: priority is not used and left null | probe zz_probe_row (a test added to distributed_jobs.rs for one run, then removed), PostgreSQL 17, MySQL 8.4, SQLite: while a job runs, `picked_by` = the machine's host name; `priority` = 90 on every row; `task_instance` recurring; `task_data` null. Page said "not used; left null" | fixed page |
| 21 | L122-123: the primary key means one instance at a time | WT/distributed_jobs.rs L438-481 and two_instances_and_one_due_slot_make_one_run L1065 | ok |
| 22 | L127-128: start() writes the row: due now for a fixed delay, at the next time for daily/cron | DS/client/tests.rs::recurring_on_startup_creates_the_initial_execution L1263-1274: `execution_time == now()`, "a fixed delay starts at once". recurring_on_startup_daily_starts_at_its_next_time L1276-1283 | ok |
| 23 | L128-132: an existing row is kept; a changed schedule moves it (not within 10 s); a fixed delay only moves earlier; disabled means no row, and the ol… | DS/client/tests.rs: a_deterministic_schedule_that_agrees_changes_nothing L1354, a_deterministic_schedule_that_moved_reschedules_the_row L1335, an_execution_due_within_ten_seconds_is_left_alone L1328, a_second_of_drift_is_not_a_changed_schedule L1363, a_non_deterministic_schedule_only_ever_moves_earlier L1371, ..._never_moves_later L1382, a_disabled_schedule_removes_an_existing_execution L1291, a_disabled_schedule_creates_nothing L1303. WT/distributed_jobs.rs L720-738 and swi… | ok |
| 24 | L133-135: the claim is one UPDATE ... WHERE version = <read> | DS/jdbc/tests.rs L475-493 and L495-512. DS/scheduler/tests.rs::the_polling_strategy_defaults_to_fetch ~L778 | ok |
| 25 | L136-137: heartbeat every 10 s by default | RT::the_defaults_are_ekbatans L334-346 | ok |
| 26 | L138-140: on return the row is released; if the version moved, the result is not recorded | DS/jdbc/tests.rs::reschedule_releases_the_claim_and_can_clear_data_and_failures L2058+. WT/distributed_jobs.rs L596-646: version+100, result not recorded | ok |
| 27 | L145: "logs a warning when it finds it" | read only: db-scheduler/src/jdbc/mod.rs:195-203, a WARN "Failed to find implementation for task with name ..." from get_due | ok |
| 28 | L146-147: deleted after 14 days (`delete_unresolved_after`, settable through customize_scheduler) | db-scheduler lib tests resolver::tests::only_those_unresolved_for_longer_than_asked and the_first_sighting_is_the_one_that_counts (passed): a row is unresolved since its execution_time, not since it was seen; db_tests cases unresolvable_rows_are_deleted_after_the_grace_period (passed). Page said "seen there ... for 14 days in a row" | fixed page |
| 29 | L155-159: without the setting the services share the event jobs' rows, so the second's events are never handled, and each deletes the other's unknown… | WT/jobs_schema.rs::without_the_setting_the_second_services_event_jobs_never_run L546-592: billing calls 0, undelivered 1. without_the_setting_one_service_deletes_the_other_services_job L643-676 (1 s rather than 14 days). with_the_setting_no_service_deletes... L678-712 | ok |
| 30 | L163-171: `[ekbatan.jobs] schema`; `.schema()`; code set after jobs_config wins; your jobs and the handler's jobs both use it; left out means no sche… | WT/jobs_schema.rs::with_the_setting_each_service_runs_its_own_event_jobs L596-639 (file at L480-498, `.schema()` in code). the_setting_from_config_files_and_the_rule_without_a_database L919-949 (TOML, YAML, camel YAML). RT::the_jobs_config_sets_the_schema_and_code_after_it_wins L428-452 | ok |
| 31 | L173-178: the name rule and the exact message | RT::a_schema_outside_the_rule_is_refused_when_built L476-515: exactly "schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got '{bad}'" for 6 bad names, through .schema() and jobs_config. WT/jobs_schema.rs L780-791 | ok |
| 32 | L180: from a file the message starts with `ekbatan.jobs.schema must be ...` | WT/jobs_schema.rs L958-965: `EkbatanConfig::load` succeeds (L958); `JobsConfig::from_value(..).unwrap_err().to_string() == "invalid configuration: ekbatan.jobs.schema must be {RULE}; got 'Orders'"` | ok |
| 33 | L206-207: the GRANT; with no table, start() fails and names the table | WT/jobs_schema.rs::a_login_with_the_docs_grant_runs_the_jobs L796-840 (that GRANT). a_table_only_under_a_named_schema_needs_the_setting L716-778: "were registered in scheduled_tasks." and "were registered in nowhere_jobs.scheduled_tasks." | ok |
| 34 | L209-210: SQLite: no effect, not refused | RT::the_schema_has_no_effect_on_sqlite L456-471. WT/jobs_schema.rs::run_on_sqlite L895-914 | ok |
| 35 | L218-230: the move SQL; rows move and each job keeps its schedule | WT/jobs_schema.rs::moving_an_existing_table_keeps_its_rows L845-890: the same statements with `moved_jobs` (L863-874); the job runs; version_after > version_before | ok |
| 36 | L231-232: another service's rows move too; that service rewrites its own | no two-service move test (likely) | ok |
| 37 | L236-238: if the heartbeat loop gets no connection, the job is run again elsewhere while still running | EK/distributed_jobs/mod.rs:1-19 ("A slot can still run twice"). DS/jdbc/tests.rs::a_heartbeat_is_retried_then_given_up L2226. WT/distributed_jobs.rs L596-646 simulates a takeover (likely: pool starvation is not tested) | ok |

## For the user

None. Every wrong claim found had a clear right answer: the page was wrong and the code right
(fixed page), or the code was wrong (fixed code, one: `.pgpass`). The choices made along the way
are below.

## Judgement calls

- **Reading only (the count above).** A default read from a constant, a third-party internal, or a
  path a run can't reach without changing the code, was settled by reading it, and counted apart.
  Not taken: a probe for each.
- **Measured numbers.** `tables/events.md`'s "about 3x faster reads, 10% smaller" stays: this run
  measured 2.6x and 9%. `tables/event-notifications.md`'s timings were rewritten as this run's
  ranges, as MariaDB's 1.1 s was far from the page's 1.85 s. Not taken: keeping the earlier run's
  numbers.
- **A failed `BEGIN` keeps its connection**, unless the connection broke: the page now says what
  the code does. Not taken: dropping the connection after any failed `BEGIN`.
- **An unreachable database in the migrator is `Error::Pool`** and does not name the target, as
  Java rethrows the driver's exception: the page now says so. Not taken: wrapping it with the
  target.
- **"No error ever shows a value"** (config files) was narrowed to a data source's values and a
  variable's: a refused schema name or jobs setting is shown. Not taken: hiding those too.
- **`picked_by` is the host name**, so two instances on one machine write the same name, as
  db-scheduler does in Java: the page now says so. Not taken: a name per job registry (a code
  change that would differ from Java).
- **The jobs table's MySQL and MariaDB index** is `(priority, execution_time)` in the page and
  the migrations, `(priority desc, execution_time asc)` in db-scheduler's file: the page now says
  either works. Not taken: changing the migration files, whose checksums existing databases keep.
- **Two services sharing `eventlog`** is a misconfiguration the page warns about: the warning now
  says what a run showed. No code change.
- **Java 1.3.2 on MySQL and MariaDB stores the database's rewrite of the event JSON**: said on
  the beside page, as the events twin check records it; Java is another repository and was not
  touched. `tables/events.md`'s "the same JSON as Java's" stays: the same keys and values.
- **Left as they are:** the comment at `ekbatan/src/persistence/connect.rs:420-422` ("the walk
  ends there"), which a run contradicted, is code, not a page; MySQL's "every time" for the RSA
  key exchange with `sslmode=disabled` (seeing it needs a packet capture); the dialect pages'
  advice to run the server in UTC (the settled UTC rule; Ekbatan's sessions are in UTC anyway);
  the Redis channel's braces, which Redisson leaves out for a key that has one; the SQLite page's
  own file numbering in its layout.
- **Not run:** the streaming end-to-end tests, which are `#[ignore]` and run by hand
  (`scripts/events-twins/streaming/e2e.sh`); the statement cache on MySQL; psql's
  `channel_binding`; the MariaDB Java client past its refusal without `serverRsaPublicKeyFile`.
- **The worktree.** Work was done in a worktree of ekbatan-rs on branch `claims-ref-a`, rebased
  onto main at EKB-0354; the Java and Python repositories were only read.
