# Jobs table's schema setting: ledger (Java, Python, Rust)

Asked by the user on 2026-12-27: "remember we fixed the schema problem for event schema? i guess we
would have the same problem for jobs as well.. i want you to come up with similar solution for job
tables.. for all python java rust .. pg mysql mariadb and sqlite .. and configs and also programmatic
solution and ..."

The event tables got `eventlog-schema` (see `EVENTLOG-SCHEMA-LEDGER.md`, whose decision 5 left the
jobs table for later). This does the same for db-scheduler's `scheduled_tasks` table, which holds
the app's own jobs and Ekbatan's two event jobs (fanout and handling).

## Today (by reading; step 0 proves it by a run)

All three ports use the table unqualified, `scheduled_tasks`, so it lives wherever the jobs
connection's default schema points:

- **PostgreSQL:** the connection's `search_path`, normally `public`. Several services sharing one
  database, each with its own schema for its tables, would all use `public.scheduled_tasks`. Their
  built-in event jobs have the same names, so they would share rows: expected, one service's fanout
  job runs and the other's never does. Also expected: a migration that creates `scheduled_tasks` while
  Flyway's default schema is the app's schema puts it there, but the app then looks in `public`.
- **MySQL and MariaDB:** the database named in the connection URL, which is each service's own. No
  clash expected unless services share one database.
- **SQLite:** the app's own file.

## Decisions (2026-12-27)

These mirror the event-tables setting. Any later change is recorded here.

1. **Key:** `ekbatan.jobs.schema` (Java and Python docs spelling; camelCase is read as for every
   key), `jobs.schema` in Rust's docs spelling, beside `polling-interval` and the other jobs keys.
2. **Names:** Java `JobsConfig.schema` (`Optional<String>`) and builder `schema(String)`, and the
   same on `JobRegistry`'s builder. Python and Rust use the same names (`schema`). The value flows
   from the config file or the code into the jobs registry, and from there into db-scheduler's table
   name as `<schema>.scheduled_tasks`.
3. **Left out:** the table stays unqualified, exactly as today, so nothing changes for anyone who
   doesn't set it.
4. **The name rule is the event setting's:** `[a-z_][a-z0-9_]{0,62}`. The message, the same in all
   three ports: `schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a
   digit; got 'Orders'`. A config file value breaks the same rule with the same message, plus the key,
   the way the port already reports config errors.
5. **Code and config:** the port's existing rule for jobs settings applies, unchanged. Item 15 of
   `OPEN-ITEMS.md` (which one wins) is still the user's to decide.
6. **SQLite (Python, Rust):** the setting has no effect. This is documented, not refused, as for the
   event tables.
7. **Migrations: no placeholders.** Example migrations stay as they are. The docs show the app's own
   migration for a named schema: `CREATE SCHEMA IF NOT EXISTS orders_jobs` on PostgreSQL, or `CREATE
   DATABASE IF NOT EXISTS orders_jobs` plus the grant on MySQL and MariaDB, then the table in it. Tests
   create the table under the custom name with their own DDL.
8. **db-scheduler ports:** Java's db-scheduler accepts a schema-qualified table name as it is. If the
   Python or Rust port refuses a dot in `table_name`, it is made to accept `schema.table` exactly as
   upstream does, checked against upstream by a run. This is not an Ekbatan-only workaround.
9. **Examples are not changed.** Every example has a database of its own, so the default is right
   there. The docs say when to set it: several services sharing one PostgreSQL database, each in its
   own schema (and, on MySQL and MariaDB, services sharing one database).
10. **Docs, new users first:** the jobs pages, the `scheduled_tasks` table page, the config reference,
    the wiring pages (Java starters), the setup guides where they create the table, and the website
    twins. A short note covers moving an existing table to a new schema: it's a migration of the
    app's own, like the event tables' note.
11. **Not included:** the migration history table (Flyway's `flyway_schema_history`, Rust's
    migrator, Python's yoyo); it can be asked for separately.

## Step 0: prove the problem first (each port, PostgreSQL)

Two "services" share one PostgreSQL database, each with its own schema for its own tables, both
running the local event handler, with the setting left out. Record what happens to each service's
events and jobs (rows in which table, which fanout job runs). Then the same with the setting
(`orders_jobs`, `payments_jobs`): each service's jobs land in its own schema and both services'
events are handled. Run the same on MySQL and MariaDB with two services sharing one database. Keep
these as integration tests.

## Twin check

The same scenario in all three ports prints `PROBE key: value` lines: rows per schema, which jobs
ran, the name-rule messages, and the config file and code paths. There is one block per database:
`pg`, `mysql`, `mariadb`, and `sqlite` for Python and Rust. Python's and Rust's lines must be
identical. Java's may differ only where the event setting's did (key spelling in a message, no
SQLite block). The scripts stay in each repo and can be run again.

## Twin keys (proposed by the Java helper, 2026-12-27; revised the same day after step 0)

So the three ports print the same lines. `<db>` is `pg`, `mysql`, `mariadb` (`sqlite` for Python and
Rust). Lists are task names, sorted, comma-separated; `-` for none.

**Revision.** The first version had `billing` delete `orders`' *event-job* rows. Step 0 showed that
scenario is misleading: the deletion only happened because billing's 1-second heartbeat made orders'
10-second-heartbeat rows look dead, and orders' fanout and handling loops, already running, kept
handling events without their rows. The two clean demonstrations are below; the Java tests print
exactly these (`BaseJobsSchemaIntegrationTest`).

1. **Event jobs** (`without.*_event_handled`, `with.*`): both services run the local event handler
   with default heartbeats. `orders` starts first; once its two event-job rows are picked, `billing`
   starts; each writes one event. Left out, the two services share one row per event job, `orders`
   holds both for as long as it runs, and `billing`'s event is never handled.
2. **Cleanup** (`*.orders_report_*`): `orders` runs only `orders-report` (fixed delay 200 ms);
   `billing` runs only `billing-report`, with db-scheduler's unknown-task cleanup shortened from 14
   days to 1 second and a 1-second heartbeat (so it looks every 2 seconds). Left out, `billing`
   deletes `orders-report`'s row and it never runs again; set, it is still there after 10 seconds and
   keeps running.

```
PROBE <db>.without.rows_in_default: ekbatan-event-fanout,ekbatan-event-handling
PROBE <db>.without.orders_event_handled: yes
PROBE <db>.without.billing_event_handled: no
PROBE <db>.with.rows_in_default: -
PROBE <db>.with.rows_in_orders_jobs: ekbatan-event-fanout,ekbatan-event-handling
PROBE <db>.with.rows_in_billing_jobs: ekbatan-event-fanout,ekbatan-event-handling
PROBE <db>.with.orders_event_handled: yes
PROBE <db>.with.billing_event_handled: yes
PROBE <db>.without.orders_report_deleted_by_billing: yes
PROBE <db>.with.orders_report_kept: yes
PROBE <db>.only_named.start_without_setting: fails
PROBE <db>.only_named.start_with_setting: ok
PROBE <db>.rule.message: schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'
```

`only_named`: the jobs table exists only under `payments_jobs`, reached from a database
(`payments_app`) whose default place has no `scheduled_tasks`.

**SQLite block (Python and Rust; proposed by the Rust helper).** The setting has no effect there, so
only `orders` runs, with `schema` set to `orders_jobs`, on the app's file:

```
PROBE sqlite.with.rows_in_default: ekbatan-event-fanout,ekbatan-event-handling
PROBE sqlite.with.orders_event_handled: yes
```

## Progress

| Port | Status | Proof | Commits |
|---|---|---|---|
| Java | done | Step 0 (today's code; `BaseJobsSchemaIntegrationTest` with Pg/Mysql/Mariadb subclasses in `ekbatan-integration-tests/local-event-handler`): on PostgreSQL, MySQL and MariaDB, two services on one shared table: the second service's event jobs never run (its event stays undelivered), billing's scheduler deletes `orders-report` (cleanup shortened to 1 s), and a table only under `payments_jobs` makes `start()` fail. Matches "Today". Built: `JobsSchema` (rule + message), `JobsConfig.schema`, `JobRegistry.Builder.schema`, table name in the start-failure messages, the key in Spring/Quarkus/Micronaut. Tests: integration 6/6 on each database (18); regression proof: setting ignored -> 3 of 6 fail on PostgreSQL; jobs module 67/67 (16 new `JobsConfigSchemaTest` + 2 builder); starters: key, bad value refused (all 3), own `JobsConfig` wins (Spring, Micronaut, Quarkus), key reaches the registry's table (Spring, Micronaut); DI integration on PostgreSQL with `ekbatan.jobs.schema=di_jobs` in each config file: Spring 9/9, Micronaut 33/33, Quarkus 21/21, and with the starters' line removed each fails its new test. Twin: `scripts/java-checks/jobs-schema/run.sh` prints the 13 keys x 3 databases, all as listed above. Docs: scheduled_tasks page (+ moving note, SQL run on all 3), distributed-jobs, wiring pages, setup guides, website twins, AGENTS.md. | uncommitted (the user commits Java) |
| Python | DONE | Step 0 (today's code, two services on one database, sync and async): PostgreSQL, MySQL, MariaDB all show it, 18/18 - both services' jobs are rows of one table with the event jobs once for the two; the service that starts first runs the only fan-out and the other's events are never handled; a scheduler deletes the other service's job rows once db-scheduler's `delete_unresolved_after` passes (14 days on a manual clock in the tests, 1 s in the twin). db-scheduler port: `table_name("orders_jobs.scheduled_tasks")` failed before (one quoted name), now split like Java's raw SQL; `db-scheduler/scripts/table-name-oracle/run.sh` runs Java db-scheduler 16.12.0 and the port on the same name, PostgreSQL and MySQL: same PROBE lines. Library: `JobsConfig.schema`, `JobsConfig.builder().schema()`, `job_registry().schema()`, `ekbatan.jobs.schema` (YAML/TOML/JSON/INI). Tests: `tests/integration/test_jobs_schema.py` 18/18 on each of PostgreSQL, MySQL, MariaDB (left out / set in code / set in a config file, sync and async) + SQLite 2/2; unit 41; schemagen reads it from `schemas` (PostgreSQL, MySQL, MariaDB; no schemagen change); db-scheduler port unit 4 + client test on 4 databases. Regression: with the setting switched off, all 12 set-cases on PostgreSQL and 8 unit tests fail. Move-the-table SQL in the docs run on all three databases (row and 4 indexes moved, registry carries on). Twin: `parity-probes/jobs-schema/probe_jobs_schema.py`, 41 lines; all 41 identical to Rust's (`rust.<db>.txt` in the twins folder, compared by diff), and the 39 server lines identical to Java's. Start-failure messages name the table as Java's now do. `emit_ddl` writes `CREATE SCHEMA` / `CREATE DATABASE` before the jobs table declared in a schema, as for the event tables: its output applied to an empty database makes the table and the jobs run there, 2/2 (sync, async) on each of PostgreSQL, MySQL, MariaDB; without the change 2/2 fail on each. Docs: scheduled_tasks page, jobs page, config reference, setup guide, website twins. | EKB-0653 db-scheduler, EKB-0654 setting + tests, EKB-0655 twin, EKB-0656 messages, EKB-0657 docs, EKB-0658 emit_ddl (not pushed) |
| Rust | DONE | Step 0 (today's code, the twin keys' scenarios, real schedulers): PostgreSQL, MySQL and MariaDB all show it - both services' event jobs are one row each, orders holds them and billing's event is never handled; billing's scheduler (cleanup shortened to 1 s) deletes `orders-report`'s row and it stops; a pool whose default place has no `scheduled_tasks` fails `start()`. The first, unrevised scenario showed the false deletion too (billing's 1 s heartbeat made orders' event-job rows look dead; orders' running loops went on handling). db-scheduler crate: no change needed - it already took `schema.table`; its `a_table_in_another_schema` case passes on PostgreSQL, two MySQLs, MariaDB (and the SQLite case set, rename wrapper untouched), and Java db-scheduler 16.12.0 itself does the same (`scripts/jobs-schema-twins/upstream/run.sh`). Library: `JobsConfig.schema`, `JobRegistryBuilder::schema()`, `jobs.schema` in TOML/YAML/JSON, the rule and message shared with `eventlog_schema`, event jobs follow it, SQLite unchanged; start-failure messages name the table as Java's now do. Tests: `wallet-example/tests/jobs_schema.rs` 5/5 (PostgreSQL, MySQL, MariaDB, SQLite, config files + rule without a database; code path and config-file path both in the `with` cases), unit 55 in `distributed_jobs`; the docs' table move and MySQL/MariaDB grant run there too. Regression: with the table naming switched off, PostgreSQL, MySQL and MariaDB fail at the `with` case. Twin (`scripts/jobs-schema-twins/run.sh`): 41/41 lines the same as Python's, 39/39 the same as Java's. Docs: scheduled_tasks page, jobs page, tables map, config reference, setup guide, production checklist, event handler and SQLite pages, website twins; check-twins, site build, npm check, sync-examples pass. | EKB-0273..0276 (not pushed) |

## Judgement calls

**Java helper (2026-12-27):**

1. **Twin keys revised** (above). The first proposal had billing delete orders' event-job rows; step 0
   showed that only happens because billing's 1 s heartbeat made orders' rows look dead, and orders kept
   handling events anyway. Python's and Rust's tests should print the revised keys.
2. **The DI integration tests now run their jobs under `di_jobs`**: `ekbatan.jobs.schema=di_jobs` in the
   Spring, Quarkus and Micronaut test apps' config files, and a shared migration `V0005` creating the
   schema and table. This proves the key from a real config file in each starter (and in CI's native
   runs). Left out is still covered: Quarkus's `OwnJobsConfigTest` (own bean, no schema, runs on
   `scheduled_tasks`), the unit tests, and every other integration test and example.
3. **The start-failure messages name the table**, so the first one reads "...were registered in
   scheduled_tasks. The scheduler is running..." even when the setting is left out (it used to stop at
   "registered."). No doc quoted the old text.
4. **A bad config value** fails with the library's message inside each starter's existing "Failed to
   bind 'ekbatan.jobs'" error, which carries the key (decision 4: "the way the port already reports config
   errors").
5. **Docs heading "Services sharing one database"** on the `scheduled_tasks` page, not "The schema's
   name" as on the events page: the reason to set it is the shared database. The moving note has two
   cases: other services still on the old table (create the new one, leave the old to them; the new one
   can start empty because `JobRegistry` writes each job's row at start), or none (move it: `ALTER TABLE
   ... SET SCHEMA` / `RENAME TABLE`, run on all three databases).
6. **The Java twin script runs the tests in the Java working tree** (no throwaway copy): the tests are
   part of the repo, and nothing is copied into it.

