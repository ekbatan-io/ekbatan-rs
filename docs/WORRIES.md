# Worries

Things the user wants kept in mind for Java, Python and Rust. Not decided, not scheduled: each entry
says what is true today (checked in the code) and what to look at when it is picked up.

## 1. The event tables' schema can't be renamed (raised 2026-12-25; fixed 2026-12-26)

**Fixed 2026-12-26** in all three ports, built from `docs/EVENTLOG-SCHEMA-LEDGER.md`: the setting
`ekbatan.sharding.eventlog-schema` (Rust's spelling `sharding.eventlog_schema`), `eventlog` when left
out, set in code or in the config file. The user's choices: each app gets a schema of its own, and the
docs say so (loudly on MySQL and MariaDB, where a separate app database is not enough); the jobs don't
filter by `namespace`; the example migrations keep `eventlog`, and the docs show how to write another
name and how to move an existing log in a new migration of the app's own. Java: working tree,
uncommitted; Python EKB-0639, EKB-0640; Rust EKB-0242 to EKB-0245. The text below is the worry as
raised.

**The worry.** Someone may need another name than `eventlog`: to avoid a clash with a schema or
database of that name, or because several services (several Ekbatan apps) share one database. The
user's idea: rather than renaming each table, let an app rename the schema that holds them, so
`events`, `event_notifications` and anything added later move together.

**Today, in all three ports, the names are fixed:**
- **Java:** private constants `SCHEMA_NAME = "eventlog"` and the table names in the three
  repositories (`ekbatan-core/.../single_table_json/EventEntityRepository.java:36-37`,
  `ekbatan-events/local-event-handler/.../repository/EventEntityRepository.java:37-38`,
  `.../EventNotificationRepository.java:42-43`). jOOQ is set up without settings
  (`DatabaseRegistry.java:69-70`, `Transaction.java:23`), so an app can't use jOOQ's own schema
  renaming either.
- **Python:** `EVENTLOG_SCHEMA: Final = "eventlog"` (`src/ekbatan/schema.py:87`). It already renames
  the schema internally on SQLite, through SQLAlchemy's `schema_translate_map`
  (`eventlog_translation`), so the mechanism exists; there's just no setting for it.
- **Rust:** compiled into Diesel's `table!` definitions as `eventlog.events` and
  `eventlog.event_notifications` (`ekbatan/src/persistence/tables.rs`); SQLite renames them.

**Why it matters more on MySQL and MariaDB.** There, `eventlog` is a database of its own on the
server. Two services on one MySQL server, each with its own app database, already share the same
`eventlog.events` today, without choosing to.

**What goes wrong when two services share the tables** (Java's code; to be run in all three ports):
the fan-out job takes every undelivered event whose type name one of its handlers subscribes to and
marks it delivered (`EventFanoutJob.java:142`, `:181`). It doesn't look at `namespace`. So if both
services have an event type with the same simple name (`OrderCreatedEvent`), each can take the
other's events, and the other service's handlers never see them. Debezium also sees both services'
events in one table.

**To look at when picked up:**
- A schema setting, one per app, default `eventlog`, in all three ports: Java (config + jOOQ),
  Python (the existing `schema_translate_map`), Rust (Diesel's `table!` names are fixed at compile
  time, so this needs another way to name the table).
- What the setting means per database: a schema on PostgreSQL, a database on MySQL and MariaDB, and
  nothing on SQLite (one file).
- The other shared tables: db-scheduler's `scheduled_tasks` (the fan-out and handling jobs are
  recurring tasks by name) and the migration history table. Check what each port lets an app rename.
- Whether `namespace` should also keep services apart when they do share the tables.
- Twin runs (Java and the ports) with a renamed schema, on every database.

**Proposed design (2026-12-25, the user's ideas, not built):**
- Nothing chosen: `eventlog`, as today, so no existing app breaks. Something chosen: that name.
- One setting, held in one place, which everything else only fills in:
  - **Java:** a plain setting in code (for example `.eventlogSchema("orders_eventlog")`); the
    starters fill it from `ekbatan.` config; the app's own bean replaces the starter's. Your bean,
    then the config file, then the default.
  - **Python and Rust:** the same setting in code and in the config file, and **no DI** (the user
    wants no DI in Python or Rust).
- The same name must reach every place that touches the tables: the event writer, the local event
  handler (fan-out, handling, notifications), the migrations that create the tables (a placeholder),
  and the app's Debezium config (docs). Otherwise events are written to one schema and read from
  another.

## 2. One Ekbatan app per process, one `ekbatan` section per config file (raised 2026-12-25; documented 2026-12-26)

**Documented 2026-12-26** in all three ports' docs and websites, with worry 1's commits: Java's wiring
pages (Spring, Quarkus, Micronaut, without DI), Python's and Rust's config-file pages, and Rust's
wiring page. Nothing checks it, as decided.

**Today, in all three ports**, a config has one `ekbatan` section, and it holds `ekbatan.namespace`,
the app's name:
- **Java:** the starters read the `ekbatan.` keys of the app's own config (Spring, Quarkus,
  Micronaut); plain Java has no config file, only code.
- **Python:** `load_ekbatan_config(path)`; the file's other keys are left alone.
- **Rust:** `EkbatanConfig::load(path)`, the same.

**The user's view:** keep it that way. A second Ekbatan app reads its own file. Don't run two Ekbatan
apps in one process; keep them in separate processes so their configs can't get mixed. Don't make the
config hierarchical (`order:` and `inventory:` keys, each with its own Ekbatan section): it would add
a level to every key, doc and example, only for a setup we don't want.

**Notes for when it's written up in the docs:**
- Several modules in one service that share one database (orders and inventory in one app) need
  one Ekbatan, not two: one executor runs both modules' actions. Modules that need their own
  database or their own namespace are really two services: two processes.
- Documented, not policed: no check that refuses a second Ekbatan in one process.

## 3. On MySQL and MariaDB the handling job slows down as history grows (Java, Rust; found and fixed 2026-12-25)

**Measured** (1,000,000 finished notifications plus 100 due ones; the handling job's own query,
`state IN ('PENDING','FAILED') AND next_retry_at <= now ORDER BY next_retry_at LIMIT 100`):

| Index on `event_notifications` | MySQL 8.4 | MariaDB 11.8 |
|---|---|---|
| `(next_retry_at)`: Java and Rust | about 1.9 s per poll (482,258 rows examined, estimate) | about 1.85 s per poll (964,516 rows, estimate) |
| `(state, next_retry_at)`: Python | 0.3-0.4 ms (101 rows) | 0.6-0.8 ms (101 rows) |

Finished rows keep a `next_retry_at` in the past, so with Java's and Rust's index each poll walks
past every finished row before it finds a due one. The job polls every second by default
(`EventHandlingJob.DEFAULT_POLL_DELAY`), so the cost grows with history and never stops.
PostgreSQL is not affected: its index is partial (`WHERE state IN ('PENDING','FAILED')`). The fan-out
job's index is fine on every database.

**Fixed (2026-12-25):** Python's index, `(state, next_retry_at)`, is now in Java's and Rust's MySQL
and MariaDB DDL (examples, test migrations, docs): Java in the working tree, uncommitted; Rust in
EKB-0233. An existing database changes with one statement (the docs' upgrade section):
`ALTER TABLE eventlog.event_notifications DROP INDEX event_notifications_due, ADD INDEX event_notifications_due (state, next_retry_at);`

## 4. Nothing deletes old event rows, in any port (found 2026-12-25)

`events` and `event_notifications` grow with every action forever. Rust's docs say so ("Removing
delivered rows you no longer need is up to you"); Java's docs don't mention it. Worry 3 makes it
worse on MySQL and MariaDB. To decide: document safe cleanup SQL per database (and what it means for
Debezium: deletes are skipped by the transforms), or offer a cleanup job.

## 5. A handler that never returns stops all local handling (found by reading, proven by a run in all three ports, 2026-12-25; fixed 2026-12-26)

**Fixed 2026-12-26** in all three ports, built from `docs/HANDLER-TIMEOUT-LEDGER.md`: each handler
call has a time limit, one minute (`PT1M`) unless set, with a switch to turn it off and a handler's
own `timeout()` taking precedence; a call past its limit is recorded as failed and retried, and the
batch goes on. Proven by runs in each port, and the three ports' twin lines agree (the ledger's
"Progress" and "Twin result"). Java: working tree, uncommitted; Python EKB-0637, EKB-0638; Rust
EKB-0237 to EKB-0240. What was left as it is is in the ledger's last section. The text below is the
worry as raised.

Each port's handling job runs a batch's handlers side by side, waits for every one of them with no
time limit, and saves the batch's results only after the last one returns. The job takes its next
batch only after that. So one handler stuck on, say, an HTTP call without a timeout stops every other
handler's events too.

The run (scratch tests, removed afterwards; PostgreSQL in all three, MySQL once in Rust): handler
`stuck` waits until the test lets it go; handler `quick` takes another event type and only records
its calls. `stuck` was held 15 s each time.

| Port | Same batch as `stuck` | A later event, in the real job loop | After `stuck` is let go | `stop()` while stuck |
|---|---|---|---|---|
| Java | the round never returned; `quick` ran, but its row stayed PENDING (not saved); nothing logged | never handled in the 15 s; nothing logged; the job's heartbeat kept moving | all done within 55 ms; nothing ran twice | did not return in 5 s; ended at once after release. Default wait 30 min, applied twice ("Will wait up to 2xPT30M") |
| Python (async and blocking `stuck`) | same as Java | same as Java | all done within 60 ms; nothing ran twice | same; default wait 30 min, once |
| Rust (async and blocking `stuck`; also MySQL) | same as Java | same as Java | all done within 60 ms; nothing ran twice | same; default wait 30 min, applied twice |

Where it waits: Java `EventHandlingJob.java:237` (`futures.get(i).get()`), results saved from `:288`;
Python `_across.py:56` (`future.result()`), for an async handler also `loop.py:91`
(`done.result()`), results saved from `dispatch.py:226`; Rust `jobs.rs:333` (`task.await`), results
saved from `jobs.rs:370`.

No other node takes over while the handler is stuck: the job's heartbeat keeps moving (seen in all
three), so db-scheduler counts the run as alive. A takeover comes only when heartbeats stop. Java,
with a `stop()` that gave up (2 s wait, applied twice), left the handling row picked; a second
registry found it dead about 3 s later and ran the whole batch again, so `quick` ran twice for the
same event. That `stop()` did not interrupt the stuck handler itself.

Java only, small: after a `stop()` that gives up, the job puts its interrupt flag back on its thread
(`EventHandlingJob.java:172`), and db-scheduler then failed to record the end of that run ("Closed by
interrupt"). It shows only if the process keeps running after such a stop.

Still to choose (options in the order discussed on 2026-12-25): a time limit per handler (suggested
default `PT1M`, with an optional per-handler override), a "still running" warning plus a stall
metric (with the limit, or first on its own), not waiting for the whole batch, or docs only. The
user isn't sure yet which default to pick.

## 6. Pulsar is mentioned but never tested (found 2026-12-25)

The streaming docs name Debezium Server with a Pulsar sink, and Pulsar IO, as options ("the SMTs and
the `ActionEvent` schemas are broker-agnostic"). Nothing runs it. Either test it once or word it as
untested.

Rust's docs and website never name Pulsar (searched 2026-12-27): the wording is in Java's and
Python's pages.

## Next release: one release that collects the fixes

The user's plan (2026-12-25): fix the open issues first, then publish them together. Java 1.3.2 (on
Sonatype, waiting for the user's Publish) goes out as it is.

| Fix | Java | Python | Rust (not published) |
|---|---|---|---|
| MySQL event columns as checked text | working tree, uncommitted | EKB-0633, EKB-0634 | EKB-0225 to EKB-0227 |
| Every number exact on every step | working tree, uncommitted | EKB-0635, EKB-0636 (docs only) | EKB-0228, EKB-0229 |
| The `eventlog` schema setting (worry 1) | working tree, uncommitted | EKB-0639, EKB-0640 | EKB-0242 to EKB-0245 |
| One app per process, in the docs (worry 2) | working tree, uncommitted | EKB-0640 | EKB-0244 |
| "Nothing deletes old rows" in the events and notifications pages (worry 4's docs gap) | working tree, uncommitted | EKB-0640 | already so |
| Fan-out ignoring `namespace` when services share tables (worry 1, optional) | not done: the user chose docs only (2026-12-26) | same | same |
| serde 1.0.229 in the workspace is yanked on crates.io | - | - | not started |
| MySQL/MariaDB handling index `(state, next_retry_at)` (worry 3) | working tree, uncommitted | already so | EKB-0233 |
| Cleanup of old event rows: docs or a job (worry 4) | not started | not started | not started |
| A stuck handler stops all handling (worry 5): proven 2026-12-25, fix or document still to choose | not started | not started | not started |

Proposed version numbers, not decided: **Java 1.4.0** and **Python 0.4.0**. The middle number,
because Java's JSON converters now give exact decimals for the app's own JSON columns too, and `-0.0`
in a `double` field comes back as `0.0`.
