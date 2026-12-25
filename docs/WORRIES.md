# Worries

Things the user wants kept in mind for Java, Python and Rust. Not decided, not scheduled: each entry
says what is true today (checked in the code) and what to look at when it is picked up.

## 1. The event tables' schema can't be renamed (raised 2026-12-25)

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

## 2. One Ekbatan app per process, one `ekbatan` section per config file (raised 2026-12-25)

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

## Next release: one release that collects the fixes

The user's plan (2026-12-25): fix the open issues first, then publish them together. Java 1.3.2 (on
Sonatype, waiting for the user's Publish) goes out as it is.

| Fix | Java | Python | Rust (not published) |
|---|---|---|---|
| MySQL event columns as checked text | working tree, uncommitted | EKB-0633, EKB-0634 | EKB-0225 to EKB-0227 |
| Every number exact on every step | working tree, uncommitted | EKB-0635, EKB-0636 (docs only) | EKB-0228, EKB-0229 |
| The `eventlog` schema setting (worry 1) | not started | not started | not started |
| Fan-out ignoring `namespace` when services share tables (worry 1, optional) | not started | not started | not started |
| serde 1.0.229 in the workspace is yanked on crates.io | - | - | not started |

Proposed version numbers, not decided: **Java 1.4.0** and **Python 0.4.0**. The middle number,
because Java's JSON converters now give exact decimals for the app's own JSON columns too, and `-0.0`
in a `double` field comes back as `0.0`.
