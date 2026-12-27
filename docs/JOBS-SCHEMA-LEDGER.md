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

## Progress

| Port | Status | Proof | Commits |
|---|---|---|---|
| Java | | | uncommitted (the user commits Java) |
| Python | | | |
| Rust | | | |
