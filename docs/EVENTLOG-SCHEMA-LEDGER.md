# Event tables' schema setting: ledger (Java, Python, Rust) - worries 1 and 2

Asked by the user: worries 1 and 2 "need to be addressed" (2026-12-25), then "do the option 1"
(2026-12-26). Built from the research below. Every row is settled only by a run.

**Status 2026-12-26: DONE in all three ports** (progress table below). The twin lines agree: Python's
and Rust's are identical; Java's differ only in the key's spelling in the message and have no SQLite
block.

## Decisions (2026-12-26) - these override anything below that disagrees

1. **Sharing: option 1 only.** The setting plus docs: each app (module) and its jobs get a schema of
   their own. The jobs do NOT filter by `namespace` (the user: "we don't need to plan for un-happy
   mistake scenario"). The docs must say loudly, on the MySQL and MariaDB pages and the events pages:
   there `eventlog` is a database of its own beside the app databases, so a separate app database is
   not enough - each service sets its own name (for example `wallet_eventlog`). On PostgreSQL the
   default schema lives inside each app's own database. Fix Java's streaming page, which says services
   sharing one events table is why `namespace` exists (`docs/events/event-streaming.md:228`,
   `website/.../streaming.mdx:229`).
2. **Key:** `ekbatan.sharding.eventlog-schema` (Java and Python docs spelling; camelCase also read as
   for every key), `sharding.eventlog_schema` in Rust's docs spelling. Names: Java
   `ShardingConfig.eventlogSchema` / builder `eventlogSchema(String)`, `DatabaseRegistry.eventlogSchema`
   / `withEventlogSchema(String)`; Python and Rust the same in snake_case (`eventlog_schema`,
   `with_eventlog_schema`).
3. **Migrations: no placeholders.** Example migrations keep `eventlog`; no migrator fills anything;
   Python's migration tool is NOT touched. The docs show how to write another name in your own
   migrations, and how to move an existing log to a new name by hand. Tests create the tables under
   the custom name with their own test DDL. Drop every placeholder step and test in the research below
   (sections 5.2, build steps "migrator fills the placeholder" and "Examples: SQL files", and the
   placeholder tests in section 10).
4. **Rust:** rename the SQL text of Ekbatan's own queries, the way Ekbatan already does for SQLite;
   plain SQL for the two tables is the fallback if that fails.
5. **Not now:** a name per shard; config keys for db-scheduler's `scheduled_tasks` and the migration
   history table.
6. **SQLite:** the setting has no effect there (documented, not refused).
7. **Who wins:** Java: the app's own bean, then the config file, then `eventlog`. Python and Rust: code
   set after loading wins, then the config file, then `eventlog`. No DI in Python or Rust.
8. **Also in this work:**
   - **Worry 2 docs**, in all three ports (research section 8): one Ekbatan app per process, one
     `ekbatan` section per config file, no hierarchical config; a second app reads its own file;
     modules that share one database and namespace are one app; documented, not enforced.
   - **"Nothing deletes old rows"** in Java's and Python's events and event-notifications pages (Rust's
     pages already say it: `docs/reference/tables/events.md:256`, `event-notifications.md:213`).

9. **Moving an existing log** (settled 2026-12-26 after the Java and Rust helpers' runs): move only the
   two tables, never the whole `eventlog` (an app's own tables there stay), and do it in a new
   migration of the app's own, not by hand - by hand, a database the migrations build later (new
   environment, CI, tests) still gets `eventlog` while the config names the new schema. Steps: let
   Debezium and the handler finish; stop every running copy; the migration (PostgreSQL
   `CREATE SCHEMA IF NOT EXISTS` + `ALTER TABLE ... SET SCHEMA` for each table; MySQL/MariaDB
   `CREATE DATABASE IF NOT EXISTS` + one `RENAME TABLE` of both); in the same release the config and
   the Debezium include lists, and on MySQL/MariaDB the grant on the new database first. `IF NOT
   EXISTS` because MySQL DDL can't be rolled back: checked on MySQL 8.4 - after a failed rename the
   database exists, the tables stay put (the rename is all-or-nothing), and the fixed migration runs
   again cleanly; without `IF NOT EXISTS` the re-run fails "Can't create database ...; database exists".
   Re-checked 2026-12-26 with Flyway 13.10.3 on MySQL 8.4: the failed move is recorded, "Detected failed migration to
   version 2" until `repair`; after `repair` the `IF NOT EXISTS` version moves the tables, the version without it
   stops at "database exists". Python's migrator likewise needs `repair()` first; the docs say so per port.

10. **New users first** (the user, 2026-12-26: "this move we did should be transparent for new users ...
    first we want to focus on them .. we dont have any existing users that much"; then "yes. do it in
    background"):
    - **Setup guides** (the pages a new user follows first, in all three ports: getting started, Java's
      complete project setup, Rust's wiring-a-service / going-to-production, Python's equivalents): at
      the step that creates the event tables, one short paragraph: the two tables go in `eventlog`
      unless you choose another name; on MySQL and MariaDB name it after your service
      (`wallet_eventlog`), set `ekbatan.sharding.eventlog-schema` (Rust `sharding.eventlog_schema`), and
      write the same name in those migration files; on PostgreSQL the default is fine (each database
      has its own schema). Where the guide shows the MySQL/MariaDB files, they show the service name.
    - **The MySQL and MariaDB pages** show the service-named setup as the normal way (database, grant,
      config key), not as an option on the side.
    - **MySQL and MariaDB examples** use a service-named schema from the start: `wallet_eventlog` for
      the wallet examples; any other MySQL/MariaDB example `<its service>_eventlog`. Set in the
      example's config file, its migrations, its database init/grant scripts, its build files (jOOQ
      codegen, schemagen config), its tests, and any Debezium config. PostgreSQL and SQLite examples
      keep `eventlog`. Each changed example family is run once end to end on its database, and the
      events are checked to land in `wallet_eventlog`.
    - **The long "Moving an existing log to a new name" part shrinks** to a short "Renaming it later"
      note at the end of the schema's-name section: choose the name before your first migration; to
      rename later, move the two tables in a new migration of your own, shipped together with the new
      name in the config, every running copy of the app stopped first; on MySQL/MariaDB grant the new
      database first, and a failed rename needs the migrator's repair before it runs again; Debezium's
      include lists and topic names follow. The SQL blocks stay exactly as they are (decision 9, run
      and guarded by Rust's test).
    - Nowhere any "new in", "before this release" or upgrade wording.

    **Done 2026-12-26** in all three ports:
    - Java (uncommitted): 24 MySQL/MariaDB examples on `wallet_eventlog` (config key spelled
      `eventlogSchema` like their files), grants narrowed to `wallet_eventlog.*`; complete project
      setup, getting started, MySQL/MariaDB/multi-database/codegen pages; "Renaming it later"; the
      due-index upgrade section folded into "Indexes". Runs: spring-boot gradle mysql 5/5, quarkus maven
      mariadb 5/5, events + handled notification in `wallet_eventlog`, no `eventlog` database.
    - Python EKB-0641..0644: 12 MySQL/MariaDB examples on `wallet_eventlog` (+ schemagen setting, +
      a test per example); setup guide followed end to end on 3 databases; FIXED a guide bug (two
      hand-built registries without the name: the handler never saw the events) and a wrong claim
      that `namespace` keeps apps sharing a database apart. Examples log in as root (left as is).
    - Rust EKB-0248..0251: 4 MySQL/MariaDB examples on `wallet_eventlog`, grants narrowed (EKB-0251);
      wiring-a-service, going-to-production, MySQL/MariaDB/multi-database pages; "Renaming it later";
      due-index section reworded (EKB-0250). Runs: mysql + async mariadb examples, events + SUCCEEDED
      notification in `wallet_eventlog`, no `eventlog` database, no "denied" with the narrow grant.
    - Java and Rust guides don't have Python's bug: their jobs use the one registry built from the
      config (confirmed by the handled notification in `wallet_eventlog`).
    - Still open (asked the user): other "upgrading" notes in the main pages (Java 6, Python 3, Rust 1).

## Exact message (same rule in all three ports)

Name rule: 1 to 63 characters, lowercase letters, digits and `_`, not starting with a digit.

- Java: `eventlogSchema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'`
- Python and Rust: `eventlog_schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'`

## Twin check

Each port writes these lines to
`/private/tmp/claude-501/-Users-mike-workspace-ekbatan/638f43a9-7b33-41da-b60d-c7f576e756fb/scratchpad/eventlog-schema-twins/<java|python|rust>.txt`,
one block per database (`pg`, `mysql`, `mariadb`, and `sqlite` for Python and Rust), with the setting
`orders_eventlog` and the app's own `eventlog` schema/database holding a table `events` of another
shape (the clash case):

```
PROBE <db>.events_in_custom: 1
PROBE <db>.events_in_eventlog_app_table_untouched: yes
PROBE <db>.rolled_back_action_events: 0
PROBE <db>.notifications_in_custom: 1
PROBE <db>.notification_state: SUCCEEDED
PROBE validate.message: <the message for 'Orders'>
PROBE validate.refused: Orders, orders-log, 1x, <empty>, <64 chars>
PROBE config.eventlog_schema: orders_eventlog       (read from a real config file)
PROBE default.eventlog_schema: eventlog
```

On SQLite the first lines say where the rows are (the plain `events` / `event_notifications` tables
in the app's file).

## Progress

| Port | Code | Tests | Docs and website | Twin lines | Commits |
|---|---|---|---|---|---|
| Java | done: `EventlogSchema` (jOOQ RenderMapping on a derived context, only in the 3 event-table repositories), `ShardingConfig.eventlogSchema`, `DatabaseRegistry.withEventlogSchema` | 1,867 run, 0 failed (core 1,408; local handler PG/MySQL/MariaDB 23/25/23; core-repo 13/15/13; starters 53/69/59; DI apps 5/5/31; SMT 62); renaming off -> all 12 new DB tests fail; the move-by-hand steps run on all 3 | 12 pages + 12 website twins + AGENTS.md; website 50 pages | `java.txt`, 19 lines | uncommitted (the user commits Java) |
| Python | done: registry `eventlog_schema` + `with_eventlog_schema`, `schema.py` tables per name, the four sites read the registry's tables; schemagen `eventlog-schema` / `--eventlog-schema`; the 21 hand-built example registries carry the name | lint (mypy 226 files) clean; unit 2408; integration 5063 on SQLite/PG/MySQL/MariaDB, 0 failed; renaming off -> event lands in the app's `eventlog.events`; example `fastapi-wallet-rest-uv-async-mariadb` run renamed; the move run as a migration twice on 3 DBs | docs + website twins, AGENTS.md, DECISIONS-TO-REVIEW; website 59 pages, 0 broken | `python.txt`, 24 lines, == rust.txt | EKB-0639, EKB-0640 |
| Rust | done: renames the two tables' names in Ekbatan's own SQL (no fallback needed); `ShardingConfig.eventlog_schema`, `with_eventlog_schema` on both registries, db handles and transactions carry the name | library 414; wallet-example events on PG/MySQL/MariaDB/SQLite 74, 0 failed (one PG container reset, rerun 2/2); renaming off -> 8 DB tests fail; the move as migration V0006 through the migrator on 3 DBs, incl. failed rename -> refused -> `repair()` -> moved; docs SQL == test SQL guarded by a test | 15 pages + twins, AGENTS.md; website 52 pages, 0 broken; twins 41 | `rust.txt`, 24 lines, == python.txt | EKB-0242..0245 |

---

# Research (written before the decisions; read with the decisions above)


Date: 2026-12-26. Status: draft, for the user to decide section 9, then to build.
Repos: Java `/Users/mike/workspace/ekbatan`, Python `/Users/mike/workspace/ekbatan-py`,
Rust `/Users/mike/workspace/ekbatan-rs`. Nothing in the three repos was changed.

Labels used below:
- **[RUN]** checked by running something (all runs were outside the repos, in the scratchpad).
- **[READ]** found by reading code or docs only.

Line numbers are from the working trees on 2026-12-25/26. Files under the handler time limit work
(handling jobs, LEH config classes, DI starters, LEH docs) were changing while this was written;
where that matters the line is from `HEAD` and says so.

---

## 0. In one page

**What we build.** One setting, the name of the schema that holds `events` and
`event_notifications`. Left out, it is `eventlog`, so nothing changes for existing apps.

**Where the one value lives (all three ports): on the `DatabaseRegistry`.** Everything that
touches the two tables already holds the registry: the event writer (through the executor), the
fan-out job and the handling job. The registry gets it from `ShardingConfig` when built from config,
or from a builder method when built in code.

**Recommended way per port:**
- **Java:** the three repositories run their own queries through a jOOQ context that renames
  `eventlog` to the setting. Only their own queries. The app's jOOQ queries are not touched.
  Rendering checked [RUN].
- **Python:** the four places that use the two `Table` objects take them from the registry,
  built with the setting's schema. The app's own tables are not touched.
- **Rust:** Diesel fixes the schema at compile time. Rename the SQL text of Ekbatan's own queries,
  the way Ekbatan already does on SQLite today. Needs a short spike first; plain SQL for the two
  tables is the fallback.

**Config key (recommended):** `ekbatan.sharding.eventlog-schema` (Java and Python docs spelling),
`eventlog_schema` (Rust docs spelling). Placed under `sharding` because `ShardingConfig` already
reaches every registry and every migrator, so the Java DI starters need no code change.

**Migrations:** the example DDL says `${eventlog_schema}`; each port's migrator fills it from the
same setting. Java (Flyway) and Rust (own migrator) already support placeholders. Python's
migrator does not yet.

**SQLite:** the setting has no effect (the tables live in the app's file, as today).

**Found on the way:** the handling job, not only the fan-out job, ignores `namespace`. Two
services sharing `event_notifications` fail each other's notifications (section 7).

---

## 1. Where the names appear today

Counted with a script over `git ls-files` of each repo, matching `eventlog`, `event_notifications`
and `events` used as a table name. Some noise (fields called `events`) is included. [RUN]
Full per-file lists: `scratchpad/inv/java-inventory.txt`, `python-inventory.txt`,
`rust-inventory.txt` (folder `/private/tmp/claude-501/-Users-mike-workspace-ekbatan/638f43a9-7b33-41da-b60d-c7f576e756fb/scratchpad/inv/`).

### 1.1 Java: 384 files, 1239 lines

| Group | Files / lines |
|---|---|
| Library code | 24 / 49. Only 3 files decide the name; the rest are comments and messages |
| DI starters | 5 / 11 (comments only) |
| Library unit tests | 4 / 10 (SMT tests name `eventlog.events.Value`) |
| Integration tests | code 19 / 65, SQL 19 / 51, build files 7 / 15 |
| Examples | migrations 64 / 280 (40 `V0001__eventlog.sql`, 24 `V0000__create_eventlog_database.sql`); build files 35 / 84; READMEs 31 / 50; other 104 / 137 |
| docs/ | 26 / 207 |
| website/ | 25 / 216 |
| Meta (AGENTS.md 23 lines, README 7, openspec, skill copies) | 20 / 58 |

The code that decides the name [READ]:
- `ekbatan-core/src/main/java/io/ekbatan/core/action/persister/event/single_table_json/EventEntityRepository.java:36-39`
  (`SCHEMA_NAME`, `TABLE_NAME`, `EVENTS`), field constants `:42-97`, per-dialect `fieldsFor` `:226`.
- `ekbatan-events/local-event-handler/src/main/java/io/ekbatan/events/localeventhandler/repository/EventEntityRepository.java:37-40`, fields `:43-55`.
- `.../repository/EventNotificationRepository.java:42-45`, fields `:100-111`.
- All these constants are `private static`; nothing outside the files uses them. [RUN: grep]
- No plain SQL names the tables in library code. [READ]

Other places that carry the name:
- Flyway codegen in examples: `ekbatan-examples/spring-boot-wallet-rest-gradle-pg/build.gradle.kts:96`
  (`schemas.set(listOf("public", "eventlog"))`), `:100` (`placeholderReplacement=false`), `:104`.
  40 example build files set `placeholderReplacement` to false. [RUN: grep] No `.sql` file in the
  repo contains `${`. [RUN: grep]
- Debezium in docs: `website/src/pages/learn/consuming-events.mdx:217-218` (include lists),
  `docs/events/event-streaming.md:349` and `website/src/pages/reference/events/streaming.mdx:350`
  (dead-letter topic `dbserver1.eventlog.events.errors`). Integration tests set include lists in
  `EventStreamingIntegrationTest.java:119-120` and the Avro, Protobuf, MySQL, MariaDB and
  unwrapped SMT tests. The SMTs find the outbox by its columns, not its name; the name appears only
  in messages (`OutboxRecords.java:131, :203, :205`). So they work with another name. [READ]
- MySQL/MariaDB GRANT lines on `eventlog.*`: integration test init SQL, 4 Gradle MySQL/MariaDB
  example READMEs, `docs/maven/jooq-codegen.md`, `docs/database/jooq-codegen.md`, `README.md`.
- MySQL/MariaDB pages: `docs/database/mysql.md:24, :30-31, :56-120, :258`,
  `docs/database/mariadb.md:22, :28-29, :54-116, :252` (these two files have other uncommitted edits).

### 1.2 Python: 341 files, 1693 lines

| Group | Files / lines |
|---|---|
| Library code | 17 / 109 (`schema.py` 42, `schemagen/_reflect.py` 17, `migrations.py` 14, `events/repository.py` 6, `persistence.py` 4, `action/outbox.py` 3, ...) |
| Tests | code 33 / 150, DDL 5 / 52 |
| parity-probes | 45 / 296 |
| Examples | migrations 48 / 348 (36 `V0001__eventlog.sql`, 12 `V0000__create_eventlog_database.sql`); READMEs 12 / 48; other 99 / 135 (handlers, app.py, generated schema.py) |
| docs/ | 39 / 292 |
| website/ | 34 / 239 |
| scripts, meta | 3 / 11, 6 / 13 |

The code that decides the name [READ]:
- `src/ekbatan/schema.py:87` `EVENTLOG_SCHEMA = "eventlog"`; `:90-101` `eventlog_translation`
  (SQLite only: `{eventlog: None}`); `:382-399` `_EVENTLOG_CREATES` (raw `CREATE SCHEMA` /
  `CREATE DATABASE` text); `:402-441` `outbox_table` (schema at `:439`); `:444-486`
  `notifications_table` (`:484`); `:517-518` the module tables `_EVENTS`, `_EVENT_NOTIFICATIONS`.
- Only four places use those two module tables [RUN: grep]: `action/outbox.py:227`,
  `aio/outbox.py:43`, `events/repository.py:74` and `:118`. All four receive the registry.
- `persistence.py:670-701` `_engine_kwargs` puts the SQLite translate map on every engine built
  from config (`:689-691`).
- `migrations.py:1766-1789` `migrate_registry` and `:1792-1825` `emit_ddl` (dev path, `create_all`).
- Schemagen: `schemagen/_reflect.py:25, 31-32, 36-44, 182-191, 212, 360`; `_render.py:100-103`.
- Debezium in docs: `website/src/pages/learn/consuming-events.mdx:269, :285`.

### 1.3 Rust: 145 files, 656 lines

| Group | Files / lines |
|---|---|
| Library code | 9 / 39 (`local_event_handler/notification.rs` 20, `persistence/sqlite.rs` 6, `action/event_persister.rs` 4, `persistence/tables.rs` 3, ...) |
| Library tests | 7 / 16 |
| Schemagen, db-scheduler port | 2 / 6, 1 / 1 |
| Examples | SQL 22 files outside SQLite + 5 in `wallet-example/` [RUN: grep]; tests 13 / 34; READMEs 5 / 5; other 5 / 7 |
| docs/ | 35 / 206 |
| website/ | 29 / 170 |
| Meta | 7 / 20 |

The code that decides the name [READ]:
- `ekbatan/src/persistence/tables.rs:9-24` and `:30-51`: `diesel::table!` with `eventlog.events`
  and `eventlog.event_notifications`. The module is `pub(crate)` (`persistence/mod.rs:20`), so apps
  can't use these definitions.
- `ekbatan/src/persistence/sqlite.rs:23-26` `EVENTLOG_TABLES`: on SQLite the SQL text
  `` `eventlog`.`events` `` is rewritten to `` `events` `` (passed in at `:70`).
- The rewriting itself: `db-scheduler/src/jdbc/sqlite.rs:40-46` (`Rename`, the wrapper),
  `:189-209` (`renamed`: render, replace, collect binds), used at `:236-245` and `:263-293`.
- Callers of the two repositories: `action/event_persister.rs:143`, `local_event_handler/jobs.rs:135,
  :175, :177, :349, :386-404` (HEAD `8d9bbc5`). All go through `AsyncDb`.
- Schemagen reads only the app's own schema; on SQLite it skips the framework tables
  (`ekbatan-schemagen/src/lib.rs:67`). It needs no change. [READ]
- No Debezium include lists in Rust docs. [RUN: grep]

---

## 2. Making the name a runtime setting

### 2.1 Java

| Option | Where it hooks | What it does to the app's own jOOQ queries | Cost |
|---|---|---|---|
| **G.** jOOQ `RenderMapping` on every context | `DatabaseRegistry.java:69-70` and `Transaction.java:23` (made by `TransactionManager.java:164`) | Renames **every** query that names a schema `eventlog`, the app's too. That breaks the main use case: an app with its own `eventlog` schema. Plain SQL is not renamed. | The value must reach every `TransactionManager`, which apps build before the registry. |
| **J1.** Pass the name; repositories build their `Table`/`Field` objects per instance | the 3 repositories | None | About 25 constants in 3 files become instance fields; the per-dialect field sets follow. |
| **J2.** Pass the name; each repository derives its own context with a `RenderMapping`, for its own queries only | the 3 repositories + one field on the registry | None | One small helper per repository. Constants stay as they are. |

**Recommendation: J2, J1 as fallback.** [RUN, rendering only, jOOQ 3.21.9, no database]
`scratchpad/jooqcheck/Render.java` and `Derive.java` showed:
- With the mapping, every statement shape Ekbatan uses (insert, insert ignore / on conflict do
  nothing, update, select with where/order/limit, count) rendered `orders_eventlog` on POSTGRES,
  MYSQL, MARIADB and SQLITE, both for `DSL.table(DSL.name("eventlog", "events"))` and for
  three-part field names.
- An app table (`public.wallets`) was unchanged. Plain SQL text (`select ... from eventlog.events`)
  was **not** renamed.
- A context made with `configuration().derive(settings)` renamed; the original context in the same
  run still said `eventlog`; the dialect was kept.

Not checked by a run: that a derived context uses the same JDBC connection, so the event insert
stays in the action's transaction. jOOQ's `derive` keeps the connection provider [READ]. The first
integration test (section 10) proves it; if it fails, use J1.

Skip the mapping entirely when the name is `eventlog` (zero cost for existing apps).

### 2.2 Python

| Option | Hook | App's own queries | What bypasses it | Places that need the value |
|---|---|---|---|---|
| **A.** Engine-level `schema_translate_map` `{eventlog: name}` | `persistence.py:670-701` `_engine_kwargs` (today SQLite only) | The app's own tables in a schema called `eventlog` move too [RUN] | `text()` raw SQL [RUN]; `DDL()` text such as `_EVENTLOG_CREATES` [RUN]; the inspector / reflection [RUN]; schemagen [READ]; the yoyo migrator (runs SQL files as text) [READ] | Every `DataSource` / `AsyncDataSource`. `DataSourceConfig` doesn't know the name, and examples build several data sources. |
| **B.** Per-registry `Table` objects with the setting's schema | the 4 sites (`action/outbox.py:227`, `aio/outbox.py:43`, `events/repository.py:74`, `:118`) | None | Nothing: the four sites are all of the library's event-table queries [RUN: grep] | The registry |

**Recommendation: B.** Same reach as Java and Rust (only Ekbatan's two tables move), and the value
lives in one object. Details:
- `outbox_table(metadata, *, schema=EVENTLOG_SCHEMA)` and the same for `notifications_table`,
  like `scheduled_tasks_table(..., schema=None)` (`schema.py:489`) already does.
- A small helper returns the two tables for a name, built once per name. For `eventlog`, and on
  SQLite, it returns today's module tables, so the SQLite map keeps working unchanged.

Measured precedence [RUN, SQLAlchemy 2.1.9, `scratchpad/sacheck/`]: a statement-level map works on
an engine without a map, but an engine-level map wins over a statement-level one. So a
per-statement map would fight the SQLite engine map. That rules out a third option.

### 2.3 Rust

Diesel's `table!` writes the schema into the type at compile time
(`StaticQueryFragmentInstance<table>`). Columns render their table from that constant, not from a
value. [READ]

| Option | Verdict |
|---|---|
| **R1.** `diesel-dynamic-schema` | No. Select only: its columns don't implement `diesel::Column`, nothing implements `Insertable` / `AsChangeset`, and its table lacks `HasTable` / `IntoUpdateTarget`. [READ: crate source on GitHub, master] |
| **R2.** Plain SQL (`sql_query`) for the two tables | Fallback. About 20 statements, written per dialect (`$1` vs `?`, `RETURNING`, `INSERT IGNORE` vs `ON CONFLICT`), binds by hand, no compile-time checks. |
| **R3.** Per-connection `search_path` / `USE` | No. It changes how the app's own unqualified names resolve; MySQL only has `USE`, which changes the app's database. |
| **R4.** Rename the SQL text, as SQLite already does | **Recommended, after a spike.** Typed queries and `table!` stay as they are. Exact matches only (`"eventlog"."events"`, `` `eventlog`.`event_notifications` ``); `"eventlog"."events_archive"` can't match because the closing quote is part of the pattern. No work when the name is `eventlog`. |
| **R5.** Hand-written `table!` expansion reading a process-wide name | No. Copies Diesel internals; a global breaks two apps in one test process. |
| **R6.** Name fixed at build time (`build.rs`) | No. Not a config-file setting; differs from Java and Python. |

R4 comes in two shapes; the spike decides:
- **R4b (first choice): query level.** Only the two repository modules wrap their queries. The
  wrapper renders the query for the real backend, replaces, and runs it with its binds (Diesel's
  `CollectedQuery`, as `db-scheduler/src/jdbc/sqlite.rs:189-209` does). Only Ekbatan's queries
  move. Open question: rendering a `MultiBackend` query for the concrete backend inside the
  wrapper.
- **R4a (second choice): connection level.** Wrapper connection types for PostgreSQL, MySQL and
  MariaDB, like the SQLite one. Renames those exact names on every query of Ekbatan's connections,
  the app's own too (only matters if the app has its own `eventlog.events`). Costs three wrapper
  types implementing diesel-async's connection traits.

Spike pass criteria: the default name passes today's tests on all four databases; a renamed
schema passes write, fan-out and handling on PostgreSQL, MySQL and MariaDB; nothing lands in
`eventlog`; SQLite unchanged. If neither R4b nor R4a works in one session, build R2.

The PostgreSQL custom types use fixed OIDs (`json.rs:22`, `instant.rs:30`, `decimal.rs:57`,
`uuid.rs:37`), so no type lookup depends on the table's schema. [READ]

---

## 3. What the name means on each database

| Database | Meaning | Created by | Same transaction as the app's rows | Notes |
|---|---|---|---|---|
| PostgreSQL | A schema in the app's database | `CREATE SCHEMA IF NOT EXISTS ${eventlog_schema};` | Yes | Debezium `schema.include.list`; topics become `<prefix>.<name>.events` |
| MySQL | A database on the same server | `CREATE DATABASE IF NOT EXISTS ${eventlog_schema};` (V0000) | Yes, as today with `eventlog` [READ] | The user needs `GRANT ... ON <name>.*`; `database.include.list` |
| MariaDB | Same as MySQL | Same | Same | Same |
| SQLite (Python, Rust) | **No effect.** Tables stay plain `events` / `event_notifications` in the app's file | The app's migration / `create_all` | Yes | Python maps `eventlog` to no schema (`schema.py:90-101`); Rust rewrites the SQL (`sqlite.rs:23-26`). An attached file would commit on its own. |
| SQLite (Java) | Not supported by Java | | | |

**Settled (reasons):**
- **SQLite ignores the setting; it doesn't refuse it.** One config file often serves PostgreSQL
  in production and SQLite in tests. Documented on the SQLite pages.
- **Name rule:** lowercase letters, digits and `_`, not starting with a digit, at most 63
  characters (PostgreSQL's limit; MySQL's is 64). Refused otherwise, naming the key. Why: the
  migration text is unquoted while Ekbatan's queries are quoted, so `Orders` would be created as
  `orders` on PostgreSQL and then not found. It also stops config text from being pasted into DDL.
  Same rule and same message in all three ports.
- **Per-shard names: not now** (see decision 5). The name is one per registry.

---

## 4. The config setting

### 4.1 Key and spellings

| Port | Recommended key (K2) | Spellings accepted | Alternative (K1) |
|---|---|---|---|
| Java (Spring, Quarkus, Micronaut) | `ekbatan.sharding.eventlog-schema` | kebab and camel (`eventlogSchema`); snake refused, as for every key | `ekbatan.eventlog-schema` |
| Python | `sharding.eventlog-schema` in the `ekbatan` section (docs spelling, like Java) | kebab, camel, snake (`_canonical` turns all into `eventlog_schema`) | `ekbatan.eventlog-schema` |
| Rust | `sharding.eventlog_schema` (docs spelling) | snake, camel, kebab (`canonical_key` → `eventlogSchema`) | `ekbatan.eventlog_schema` |

Field and method names (Python follows Java's names in snake case):
- Java: `ShardingConfig.eventlogSchema`, builder `eventlogSchema(String)`; `DatabaseRegistry.eventlogSchema`
  (public final, like `unknownShardPolicy` at `DatabaseRegistry.java:53`), builder
  `withEventlogSchema(String)` (beside `withUnknownShardPolicy`, `:264`).
- Python: `ShardingConfig.eventlog_schema` (`config.py:281-300`, builder `:610-635`); registry
  attribute `eventlog_schema` (`persistence.py:507` slots, `:509-552`), builder
  `with_eventlog_schema` (`:727-761`).
- Rust: `ShardingConfig.eventlog_schema` (`config/sharding.rs:116-121`); `Shards` field
  (`persistence/registry.rs:42-83`); `with_eventlog_schema` on both registries (beside
  `with_unknown_shard_policy`, `:186`, `:263`) and a getter.

**Why K2 (under `sharding`):** `ShardingConfig` already goes to `DatabaseRegistry.fromConfig`
(Java `:170`), `from_config` (Python `:546-552`), `from_sharding_config` (Rust `:70-83`), and to
all three migrators (`FlywayMigrator.migrate(ShardingConfig)` `:115`, Python `migrate(layout, ...)`,
Rust `Migrator::with_sharding_config` `migration.rs:319`). All three Java starters bind the whole
`ekbatan.sharding.*` tree into `ShardingConfig` with Jackson (Spring
`EkbatanCoreConfiguration.java:83-105`, Quarkus `:73-`, Micronaut `:67-`), so a new builder method
is all the starters need. K1 reads better next to `namespace`, but needs one more parameter on each
`fromConfig` and each migrator, plus a field in each starter's properties class (Spring
`EkbatanProperties` record, Quarkus `@ConfigMapping`, Micronaut `@ConfigurationProperties`).

### 4.2 Who wins

- **Java plain code:** `ShardingConfig.builder()...eventlogSchema("orders_eventlog")` or
  `DatabaseRegistry.builder()...withEventlogSchema("orders_eventlog")`.
- **Java starters:** the key fills the starter's `ShardingConfig` bean, which builds the starter's
  `DatabaseRegistry` bean (Spring `:207-211`, Quarkus `:291-294`, Micronaut `:192-195`).
  An app's own `ShardingConfig` or `DatabaseRegistry` bean replaces the starter's (Spring:
  `@ConditionalOnMissingBean`; Quarkus and Micronaut by their own replacement rules). So: your
  bean, then the config file, then `eventlog`, as WORRIES.md asks.
- **Python and Rust:** code (builder method, or the field on `ShardingConfig`) or the config file;
  code set after loading wins; then `eventlog`. No DI.

**A trap to document (Python especially):** every registry an app builds by hand must get the same
name. Python examples build three per process (`ekbatan-py-examples/fastapi-wallet-rest-uv-async-mariadb/src/*/app.py:145`
from the layout, `:178` a handler registry from `handlersConfig`, `:213` a jobs registry from
`jobsConfig`), and all three touch the event tables. Examples pass `layout.eventlog_schema` to the
hand-built ones. Not policed (as worry 2 says for similar cases). Rust examples build one registry
each; Java starters build one.

---

## 5. Migrations

### 5.1 Today
- **Java:** apps copy the DDL into their own Flyway files; examples migrate at startup with
  `FlywayMigrator.migrate(shardingConfig)` (38 example startup classes). Flyway's placeholder
  replacement is on at runtime, off in the 40 example codegen builds. [RUN: grep]
- **Python:** yoyo-based, Flyway-like migrator. **No placeholders.** Checksum = sha256 of the raw
  text (`migrations.py:222-231`). History table fixed as `ekbatan_schema_history` (`:164`).
- **Rust:** own Flyway-like migrator. **Placeholders already supported**, Flyway's rules:
  `placeholder(name, value)` (`migration.rs:395`), replacement on by default (`:752`), names
  case-insensitive (`placeholders.rs`). Versioned files are checksummed as written, repeatables
  after filling (`resolver.rs:388-401`; test at `:677`).

### 5.2 Plan
- Placeholder name `${eventlog_schema}` in all three ports (one DDL text for every port's docs).
- Each migrator fills it from `ShardingConfig` unless the app already set that placeholder
  itself (the app wins):
  - Java: `FlywayMigrator.migrateOne` (`:202-209`) adds it; the app's `customize(...)` (`:439`)
    can override. Flyway's `placeholders(Map)` replaces the whole map, so add ours only if absent
    after the app's customizer ran.
  - Rust: `with_sharding_config` (`migration.rs:319`) adds it unless `placeholder(...)` named it.
  - Python: needs Flyway-style `${...}` placeholders first (decision 3). The natural place is where
    each SQL file is loaded (`_yoyo.py` `load_sql`, `:545`), before yoyo splits statements;
    a missing value fails like Flyway ("No value provided for placeholder"); versioned checksums
    stay over the raw text, like Rust.
- Python's dev path: `migrate_registry` and `emit_ddl` create `<name>` instead of `eventlog`
  (`_EVENTLOG_CREATES` becomes a function of dialect and name) and translate `eventlog` to the
  name while creating (a connection/statement map works when the engine has none [RUN]; SQLite
  unchanged).
- Python schemagen: a schemagen option `eventlog_schema` (default `eventlog`) used at
  `_reflect.py:182-191, :212, :360` and `_render.py:100-103`, so it finds the tables under the
  new name and still names them `EVENTS` / `EVENT_NOTIFICATIONS`. Without it, schemagen notes
  "schema orders_eventlog has 2 table(s), not generated" and skips them [READ: `:352-366`].
- Java example codegen: replace `placeholderReplacement=false` with the placeholder's value
  (`eventlog`) in 40 build files; `docs/gradle/jooq-codegen.md:119` explains why `false` was
  used (`${` in JSON literals and `$$`). Today no `.sql` file has `${` [RUN], so turning it on is
  safe for the examples.
- Example churn if examples switch (decision 3): Java 64 SQL + 40 build files; Python 48 SQL;
  Rust about 27 SQL (SQLite files unchanged; MySQL/MariaDB `init.sql` keep their GRANT lines in
  sync).

### 5.3 Changing the name later (docs only)
A versioned migration is checksummed as written, so a new value does not re-run it, and the old
tables stay where they are. Choose the name before the first migrate. To move an existing log:
drain the outbox, stop the app, then PostgreSQL `ALTER SCHEMA eventlog RENAME TO <name>`, or
MySQL/MariaDB `CREATE DATABASE <name>` + `RENAME TABLE eventlog.events TO <name>.events,
eventlog.event_notifications TO <name>.event_notifications`; then update GRANTs, the config and
the Debezium include lists, and start again. No tool for this.

---

## 6. Other shared tables

| Table | Java | Python | Rust |
|---|---|---|---|
| db-scheduler `scheduled_tasks` | Code only: `JobRegistry.Builder.customizeScheduler(b -> b.tableName(...))` (`JobRegistry.java:327`). Not in config. The DI starters have no hook; replace the `JobRegistry` bean (`EkbatanDistributedJobsConfiguration.java:85`). | Code only: `customize_scheduler` (`distributedjobs/__init__.py:526`) → `table_name` (`db-scheduler/src/db_scheduler/builder.py:231`). | Code only: `customize_scheduler(\|b\| b.table_name(...))` (`distributed_jobs/registry.rs:329-335`; `db-scheduler/src/scheduler/builder.rs:164`). |
| Migration history | Code only: `FlywayMigrator.builder().customize(c -> c.table(...))` (`:439`); Flyway's default `flyway_schema_history`. | **Not renamable**: `HISTORY_TABLE = "ekbatan_schema_history"` (`migrations.py:164`) is used as a constant throughout. | Code only: `Migrator::builder().table(...)` (`migration.rs:343`); default `flyway_schema_history`. |

[READ] `scheduled_tasks` and the history table live in the app's own database (not in
`eventlog`), so two services with their own databases don't share them, even on one MySQL server.
Only `eventlog` was server-wide. So this setting is enough for "two services on one server".

---

## 7. `namespace`: confirmed ignored

[READ] In all three ports the fan-out job picks undelivered events by `delivered = false` and event
type only, and marks them delivered:
- Java: `EventFanoutJob.java:142` (find), `:180` (notifications), `:181` (mark); query
  `EventEntityRepository.java:157-161`.
- Python: `events/fanout.py:104`, `:140`; query `events/repository.py:98`.
- Rust: `local_event_handler/jobs.rs:135`, `:177` (HEAD `8d9bbc5`); query
  `action/event_persister.rs:393-394`.

**New finding:** the handling job's due query also ignores namespace and handler:
Java `EventNotificationRepository.java:246-247`, Python `events/repository.py:142-145`, Rust
`local_event_handler/notification.rs:246-250`. A notification for a handler this process doesn't
have fails with "No handler registered with name" (Java `EventHandlingJob.java` HEAD `:439-442`,
Python `dispatch.py` HEAD `:249-256`, Rust `jobs.rs` HEAD `:645`), is retried and ends `EXPIRED`.
So two services sharing `event_notifications` would expire each other's notifications.

Also: Java's streaming docs say services sharing one `eventlog.events` is "the reason the
`namespace` column exists" (`docs/events/event-streaming.md:228`, website `streaming.mdx:229`).
That holds for Debezium consumers, not for the local event handler.

Options:
- **O1 (recommended): don't share.** With the new setting each service picks its own name, even on
  one MySQL server. Docs: sharing is fine for streaming only; with the local event handler, give
  each service its own name. Fix the sentence at `event-streaming.md:228` / `streaming.mdx:229`.
- **O2: make the handler namespace-aware.** Fan-out filters `namespace = ?`; handling filters
  `namespace` (or handler names) too; both indexes change (`events_pending_fanout`,
  `event_notifications_due`) in DDL, docs and examples; all three ports. Bigger.

---

## 8. Worry 2: where the note goes

The note: one Ekbatan app per process; one `ekbatan` section per config file; a second app reads
its own file in its own process; several modules sharing one database are one app (one executor
runs both); modules needing their own database or namespace are two services; documented, not
checked.

| Port | docs/ | website/ |
|---|---|---|
| Java | `docs/wiring/spring.md` (§"4. The configuration", `:186`), `quarkus.md` (`:191`), `micronaut.md` (`:195`), `without-di.md` | `src/pages/reference/di/spring-boot.mdx` (`:195`), `quarkus.mdx` (`:194`), `micronaut.mdx` (`:198`), `without-di.mdx` |
| Python | `docs/database/config-files.md` (§"The whole `ekbatan` section", `:133`); one line + link in `docs/wiring.md` | `src/pages/reference/config-files.mdx` (same section); `reference/wiring.mdx` |
| Rust | `docs/reference/config-files.md` (§"The whole section", `:94`); one line + link in `docs/learn/wiring-a-service.md` | `src/pages/reference/config-files.mdx`; `learn/wiring-a-service.mdx` |

[RUN: grep] No page in any port says this today.

The schema setting itself goes in the same config pages (Java: the "Optional knobs" tables,
`spring.md:425-437`, `quarkus.md:428`, `micronaut.md:474`, and website twins), the database pages,
the table pages (DDL with the placeholder), the streaming pages, and these "one `eventlog` per
server" passages, which change from "give each a server" to "give each its own name":
- Python: `docs/database/mariadb.md:113-117`, `mysql.md:49-53`, `multi-database.md:276`,
  `beside-java.md:31`, `concepts/outbox.md:78`, and website twins.
- Rust: `docs/learn/sharding.md:236-239`, `reference/dialects/mysql.md:47-49`,
  `reference/dialects/mariadb.md:29, :41`, `learn/outbox.md:87`, and website twins.
- Java: `docs/database/mysql.md:24, :258`, `mariadb.md:22, :252`.

---

## 9. Decisions for the user

1. **Key place:** `ekbatan.sharding.eventlog-schema` (recommended: no DI code, migrators get it
   for free) or `ekbatan.eventlog-schema` (next to `namespace`).
2. **Sharing and `namespace`:** O1 "don't share, give each service its own name" (recommended,
   docs only) or O2 "make fan-out and handling namespace-aware" (code, DDL and index changes in
   all three ports).
3. **Placeholders:** give Python's migrator Flyway-style `${...}` placeholders (recommended: the
   agreed design says "a placeholder", Java and Rust have them), and switch example and docs DDL to
   `${eventlog_schema}` (churn in 5.2).
4. **Rust:** approve a one-session spike of the SQL-text rename (R4b, then R4a), with plain SQL
   for the two tables (R2) as the fallback.
5. **Not now unless you want them:** a per-shard name (only helps two shards of one app on one
   MySQL server; the docs' "a server per shard" stays), and config-file keys for the
   `scheduled_tasks` table and the migration history table (code only today; Python's history
   table can't be renamed at all).

Settled by me, with reasons above: the value lives on the registry; Java J2 (scoped mapping) over
a global mapping; Python B over the engine map; SQLite ignores the setting; the name rule; the
placeholder name `eventlog_schema`; renaming later is a manual, documented step.

---

## 10. Tests

Same scenario names in all three ports, so the results can be compared side by side.

**Unit**
- Default is `eventlog`; a valid custom name is kept; invalid names are refused with the key named
  (`Orders`, `orders-log`, `1x`, empty, 64 characters).
- Config files: every accepted spelling binds; snake refused where every key refuses it (Java
  Spring/Quarkus); unknown keys still refused; `${ENV}` placeholders in the value work.
- Java: each repository's statements render the custom name for PostgreSQL, MySQL and MariaDB;
  the registry's own contexts still render `eventlog`.
- Python: compiled SQL of each repository statement shows the custom name; SQLite unchanged.
- Rust: the rename covers every query of the two repositories per dialect; no rename for the
  default; `"eventlog"."events_archive"` untouched.

**Java DI**
- Spring, Quarkus, Micronaut: the key reaches `DatabaseRegistry.eventlogSchema`; an app's own
  `ShardingConfig` / `DatabaseRegistry` bean wins over the key.

**Integration, every database each port supports**
(Java: PostgreSQL, MySQL, MariaDB. Python and Rust: those plus SQLite.)
- Migrate with the placeholder: tables exist under the custom name, nothing under `eventlog`.
- Clash case: the app has its own `eventlog` schema/database with its own `events` table of
  another shape; Ekbatan writes, fans out and handles in the custom name; the app's table is
  untouched.
- End to end: an action writes an event in the same transaction (rolled back action → no event);
  fan-out creates notifications; handling marks them done; all rows under the custom name.
- MySQL and MariaDB: two apps on one server with different names don't see each other's events
  (the motivating case).
- Migrators: the placeholder is filled from the layout; the app's own value wins; a missing value
  fails with Flyway's message; changing the value later doesn't re-run a versioned file.
- SQLite (Python, Rust): with the setting set, tables are still plain `events` in the app's file.
- Java streaming: the Debezium pipeline test with include lists on the custom name; SMT output as
  before.
- Python examples: one example run end to end with a renamed schema (its three registries).

**Twin run**
- One scenario (`orders_eventlog`, write → fan-out → handle → check every row's place) run in
  Java, Python and Rust on PostgreSQL, MySQL and MariaDB, plus SQLite for Python and Rust; outputs
  compared.

---

## 11. Build order (per port, once decided)

**Java**
1. `ShardingConfig` field + builder + rule; `DatabaseRegistry` field, `withEventlogSchema`,
   `fromConfig` copies it.
2. The three repositories: the scoped mapping helper; every query uses it.
3. `FlywayMigrator` fills the placeholder.
4. Examples (if decision 3): SQL files, codegen builds.
5. Docs and website (section 8); AGENTS.md mentions.
6. Tests (section 10).

**Python**
1. `ShardingConfig` + config reader + rule; registry attribute, `from_config`, builders.
2. `schema.py`: `schema=` on the two table functions; the per-name helper; `_EVENTLOG_CREATES` by
   name.
3. The four sites read the tables from the registry.
4. Migrator placeholders (if decision 3) + auto-fill; `migrate_registry`, `emit_ddl`.
5. Schemagen option.
6. Examples: SQL files; hand-built registries get the layout's name.
7. Docs, website, tests, parity probes.

**Rust**
1. Spike (decision 4).
2. `ShardingConfig` + reader + rule; `Shards` field, builders, getter.
3. Executor, persister and both jobs pass the name to the repository calls.
4. `Migrator::with_sharding_config` fills the placeholder.
5. Examples, docs, website, tests.

---

## Appendix: what was run

All outside the three repos; nothing built, formatted or tested inside them.
- Inventory: `scratchpad/inv/classify.py` over `git ls-files -co --exclude-standard` of each repo;
  outputs `inv/*-inventory.txt`.
- jOOQ: `scratchpad/jooqcheck/Render.java`, `Derive.java`, run with `java` (Java 25) against
  jOOQ 3.21.9 from the Gradle cache, rendering only, no database.
- SQLAlchemy: `scratchpad/sacheck/translate_check.py`, `stmt_level.py`, SQLAlchemy 2.1.9 from
  ekbatan-py's virtualenv (`python -I`, no bytecode written), on SQLite with attached files;
  ekbatan itself not imported.
- `diesel-dynamic-schema`: read its `table.rs` and `column.rs` on GitHub (master); not compiled.
- Everything else: reading and `grep`.
