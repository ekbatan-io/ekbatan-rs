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
