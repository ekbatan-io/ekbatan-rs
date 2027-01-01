# Multi-database

The four databases, the column-type cheatsheet, and the UTC rule. PostgreSQL, MySQL, MariaDB and SQLite are supported; this page is what differs between them, and what to write for the one you run on.

Four databases are supported: **PostgreSQL, MySQL, MariaDB and SQLite**, and no other. A
`DataSourceConfig`'s `Dialect` - `Postgres`, `MySql`, `MariaDb` or `Sqlite` - says which one a
pool talks to; MySQL and MariaDB share one driver (mysql_async), and SQLite is built into the
binary. SQLite is a file, not a server: no Docker, no login, one writer at a time - see
[SQLite](/reference/dialects/sqlite/).

Most of the framework works the same on every database. The differences sit in two places: **the
column types in your migrations**, and a few statements the framework writes differently per
database for you. Get the column types right and the rest follows.

## Column-type cheatsheet

| what | PostgreSQL | MySQL | MariaDB | SQLite | Rust type in the row |
| --- | --- | --- | --- | --- | --- |
| an id (uuid) | `UUID` | `CHAR(36) CHARACTER SET ascii` | `UUID`, or `CHAR(36) CHARACTER SET ascii` | `CHAR(36)` | `ekbatan::DbUuid` |
| a moment | `TIMESTAMP` | `DATETIME(6)` | `DATETIME(6)` | `TIMESTAMP` (UTC as text) | `ekbatan::Instant`, the column holding UTC |
| money, exact numbers | `DECIMAL(p, s)` | `DECIMAL(p, s)` | `DECIMAL(p, s)` | `DECIMAL_TEXT(p, s) COLLATE decimal` | `rust_decimal::Decimal` |
| the version | `BIGINT` | `BIGINT` | `BIGINT` | `BIGINT` | `i64` |
| a state, short text | `VARCHAR(n)` | `VARCHAR(n)` | `VARCHAR(n)` | `VARCHAR(n)` | `String` |
| true or false | `BOOLEAN` | `BOOLEAN` (`TINYINT(1)`) | `BOOLEAN` (`TINYINT(1)`) | `BOOLEAN` (0 or 1) | `bool` |
| JSON (the framework's own columns) | `JSONB` | `LONGTEXT` with a `JSON_VALID` check | `JSON` | `TEXT` | read by the framework as text |

The example's `wallets` table on PostgreSQL:

```sql
CREATE TABLE wallets (
    id           UUID           PRIMARY KEY,
    version      BIGINT         NOT NULL,
    state        VARCHAR(24)    NOT NULL,
    owner_id     UUID           NOT NULL,
    currency     CHAR(3)        NOT NULL,
    balance      DECIMAL(19, 4) NOT NULL,
    created_date TIMESTAMP      NOT NULL,
    updated_date TIMESTAMP      NOT NULL
);
```

On another database, take each column's type from the cheatsheet above;
[schemagen](/reference/schemagen/) reads it into the Rust type in the last column.

**Money on SQLite is text.** SQLite has no exact decimal: a `DECIMAL` column turns a number with a
fraction into a float (`10.50` comes back as `10.5`), which loses digits past 15. A `DECIMAL_TEXT`
column is kept as text, every digit as written, and `COLLATE decimal` makes it compare by value
(`'9.5' < '10'`). schemagen refuses a plain `DECIMAL` there. Add money up in Rust, not with SQLite's
`SUM`, which counts in floats. See [SQLite](/reference/dialects/sqlite/).

### Uuids on MySQL, MariaDB and SQLite

MySQL has no uuid type, so an id is `CHAR(36)`: the hyphenated text, 36 characters. Add
`CHARACTER SET ascii` in the migration. Under MySQL's default character set, `utf8mb4`, MySQL
reckons a `CHAR(36)` at 144 bytes, four per character, though InnoDB stores a uuid in 36 bytes
either way (200,000 rows on MySQL 8.4: a 5% larger table, the same secondary index).

The framework writes uuids to MySQL and MariaDB as that text, and `DbUuid` reads text, MariaDB's
own `UUID` type, and 16 raw bytes. MariaDB's `UUID` (10.7 and later) is stored in 16 bytes and
reads back the same; the MariaDB examples use it. `BINARY(16)` is not supported for writing: the
framework would write text into it.

SQLite has no uuid type either: an id is a `CHAR(36)`, the same text. It needs no character set.

**schemagen reads a MySQL, MariaDB or SQLite `CHAR(36)` as a uuid only on columns named `id` or
ending `_id`.** Name your id columns that way.

### JSON

The framework's own JSON columns - `action_params` and `payload` in the event tables - are
`JSONB` on PostgreSQL, text with a `JSON_VALID` check on MySQL (`LONGTEXT CHARACTER SET utf8mb4
COLLATE utf8mb4_bin`), `JSON` on MariaDB, which makes it that same text column, and `TEXT` on
SQLite. Each keeps every number exactly, `JSONB` in its own layout (`1E-7` comes back as
`0.0000001`); MySQL's own `JSON` type does not - see
[MySQL](/reference/dialects/mysql/#things-to-know). The framework reads and writes them itself.

A JSON column in your own tables (`JSONB` on PostgreSQL, `JSON` elsewhere) comes as a
`serde_json::Value`, by one of schemagen's
[built-in forced types](/reference/schemagen/#built-in-forced-types). On MySQL that `JSON` type
rewrites numbers with a fraction; where they must come back as written, use the text column the
event tables use - see [MySQL](/reference/dialects/mysql/#things-to-know).

## Always UTC

### What the clock gives is what is stored

**The framework never shifts a time.** A model's `created_date` is an `Instant` - chrono's
`DateTime<Utc>` - and so is the record's: the generated code writes its UTC digits into a
zone-less column, and reads them back as UTC. The repository just hands it over:

```rust
// to_record
WalletsRecord {
    created_date: wallet.created_date(),
    // ...
};
// from_record
WalletBuilder::new()
    .created_date(record.created_date)
    // ...
```

No zone is added, removed or moved anywhere: not in models, repositories, the outbox, the event
notifications or the job table. Every time the framework writes in the event tables comes from a
`Clock` it was given - `SystemClock` by default, `VirtualClock` in tests - never from the wall
clock read on the spot; the job table's come from db-scheduler's own clock.

**Times are cut to whole microseconds.** `SystemClock::instant()` gives UTC cut to microseconds,
and a model's dates are cut the same way when it is built. PostgreSQL, MySQL and MariaDB keep no
finer detail, and SQLite's text keeps what was written, so a value reads back equal to what was
written.

### The rule

UTC everywhere is **strongly recommended**. Nothing refuses another zone, but leaving it is where
time bugs come from. It has three parts:

1. **In your code, UTC.** Take the time from the framework's clock (`self.clock.instant()` in an
   action), not from the local time. Turn it into a person's local time only where you show it.
2. **In the columns, no zone.** `TIMESTAMP` (without time zone) on PostgreSQL, `DATETIME(6)` on
   MySQL and MariaDB, `TIMESTAMP` on SQLite (UTC as text, such as
   `2026-12-13 10:15:30.123456`), holding UTC.
   - **Not `TIMESTAMPTZ`** for your own columns: it makes the session's zone part of every write
     and read.
   - **Not a bare `DATETIME`** on MySQL and MariaDB: it silently drops the fraction of a second
     (MySQL rounds it, MariaDB cuts it), and the outbox's only ordering key is a timestamp.
3. **On the database, UTC.** What the framework writes does not depend on the server's zone. The
   database's **own** clock does: `NOW()`, `CURRENT_TIMESTAMP` and a column `DEFAULT` follow the
   session's zone, so SQL that mixes them with your columns is off by the zone's offset. Run the
   server in UTC (`TZ=UTC` on the container; `timezone = 'UTC'` on PostgreSQL). On MySQL and
   MariaDB, each session's `time_zone` is already set to `+00:00`; leave the `timezone` driver
   setting alone. On PostgreSQL each session's `TimeZone` is set to UTC too, whatever the
   database's default: a `-c TimeZone=...` in the `options` driver setting is overridden. SQLite
   has no session zone, and its own clock (`CURRENT_TIMESTAMP`, `datetime('now')`) is UTC.

The one framework table that steps off this rule is `scheduled_tasks`, whose layout is
db-scheduler's: its PostgreSQL times are `timestamp with time zone`. See
[`scheduled_tasks`](/reference/tables/scheduled-tasks/).

## Schema and database

The framework's two event tables, `events` and `event_notifications`, live in a place called
`eventlog`, unless the app names another with `sharding.eventlog_schema` (see
[Another schema name](/reference/tables/#another-schema-name)). What that place is depends on the
database.

**On PostgreSQL** `eventlog` is a schema **inside** the database you connect to, so the tables are
`eventlog.events` and `eventlog.event_notifications`. Your first migration creates it with
`CREATE SCHEMA IF NOT EXISTS eventlog;`, which the connecting user can normally do. Every database -
so every shard - has its own.

**On MySQL and MariaDB** a schema and a database are the same thing. So the event tables' schema
is a **separate database** beside yours, and it belongs to the **server**: every application on
it that kept the name `eventlog` would write into the same two tables, and the fan-out job picks
events by type alone. So **name it after the application** (`wallet_eventlog`,
`orders_eventlog`), as the MySQL and MariaDB examples do. Two things follow:

1. Your first migration creates it, in a file of its own before the tables:
   `CREATE DATABASE IF NOT EXISTS wallet_eventlog;` (`V0000__create_eventlog_database.sql`). It
   runs on your database's connection, so the login needs the right to create it and use it. The
   examples' MySQL and MariaDB containers grant it, and only it, in an `init.sql`, run as root
   when the container is first created:

   ```sql
   GRANT ALL PRIVILEGES ON wallet_eventlog.* TO 'wallet'@'%';
   FLUSH PRIVILEGES;
   ```

   A grant on a database works before the database exists.
2. One name serves every shard of an application, so give each shard a server of its own. The
   framework's own tests run one server per shard on MySQL and MariaDB for this reason.

**On SQLite** there are no schemas: a file is the whole database. So the two tables are plain
`events` and `event_notifications`, in your own file, beside your tables; Ekbatan's SQLite
connection sends the framework's `eventlog.events` as `events`. Nothing has to be created first,
and they commit with your rows, as elsewhere. Each file - each shard - has its own. (A second
file attached to the connection would commit on its own; that is why they are not in one.)

You never pass these tables to the framework: the executor, the fan-out job and the handling job
name them themselves, in the schema the registry was given. See
[Framework tables](/reference/tables/).

## Partial indexes (PostgreSQL and SQLite)

PostgreSQL and SQLite can index only the rows a `WHERE` picks:

```sql
CREATE INDEX events_undelivered ON eventlog.events (event_type, event_date)
    WHERE delivered = FALSE;
```

MySQL and MariaDB cannot, so their migrations put the column the `WHERE` tests first in the
index instead:

```sql
CREATE INDEX events_pending_fanout ON eventlog.events (delivered, event_type, event_date);
CREATE INDEX event_notifications_due ON eventlog.event_notifications (state, next_retry_at);
```

The partial one holds only the rows still waiting, so it stays small however large the table
grows. The examples use it on PostgreSQL and SQLite (where the table is plain `events`).

## What the framework does differently per database

| | PostgreSQL | MySQL | MariaDB | SQLite |
| --- | --- | --- | --- | --- |
| `INSERT ... RETURNING` | yes: `add` gives back the row as stored | **no**: `add` gives back the model as given | yes | not used: `add` gives back the model as given |
| `UPDATE ... RETURNING` | yes | no: `update` gives back the model's next version | no: the same | not used: the same |
| many ids in one read | `id = ANY($1)`, one array parameter | `id IN (...)` | `id IN (...)` | `id IN (...)` |
| values in one statement, at most | 65535 | 65535 | 65535 | 32766 |
| a transaction starts with | `BEGIN` | `BEGIN` | `BEGIN` | `BEGIN IMMEDIATE`: the file's write lock first; one writer at a time |
| keyed lock | `pg_advisory_lock` | `GET_LOCK`; waits rounded to whole seconds | `GET_LOCK` | a row of your `keyed_locks` table |
| migration lock | advisory lock | `GET_LOCK` | `GET_LOCK` | the file's write lock |
| schema changes in a migration | rolled back with it | commit on their own | commit on their own | rolled back with it |
| TLS by default | when the server offers it | when the server offers it | when the server offers it | none: a file has no network |
| a password login without TLS | works | works, with the server's key, unchecked - see [MySQL](/reference/dialects/mysql/) | works | no login |

## Adding another database

Only these four are supported. Another one takes a change to the framework itself: a Diesel
backend that diesel-async can drive, the migrator's part for that database (its history table,
its lock and how it runs a file, as Flyway's), the per-database statements above, the lock
provider, and schemagen's type mapping.

## See also

- [PostgreSQL](/reference/dialects/postgresql/) · [MySQL](/reference/dialects/mysql/) ·
  [MariaDB](/reference/dialects/mariadb/) · [SQLite](/reference/dialects/sqlite/) - one page
  each, for what only that database does
- [schemagen](/reference/schemagen/) - how it reads your database back
- [Framework tables](/reference/tables/) - the shape of `events` and its neighbours, per database
- [Migrations](/reference/migrations/) - one schema change per file on MySQL and MariaDB
