# Multi-database

The four databases, the column-type cheatsheet, and the UTC rule. PostgreSQL, MySQL, MariaDB and SQLite are supported; this page is what differs between them, and what to write so the same code runs on each.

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
| a moment | `TIMESTAMP` | `DATETIME(6)` | `DATETIME(6)` | `TIMESTAMP` (UTC as text) | `chrono::NaiveDateTime`, holding UTC |
| money, exact numbers | `DECIMAL(p, s)` | `DECIMAL(p, s)` | `DECIMAL(p, s)` | `DECIMAL_TEXT(p, s) COLLATE decimal` | `rust_decimal::Decimal` |
| the version | `BIGINT` | `BIGINT` | `BIGINT` | `BIGINT` | `i64` |
| a state, short text | `VARCHAR(n)` | `VARCHAR(n)` | `VARCHAR(n)` | `VARCHAR(n)` | `String` |
| true or false | `BOOLEAN` | `BOOLEAN` (`TINYINT(1)`) | `BOOLEAN` (`TINYINT(1)`) | `BOOLEAN` (0 or 1) | `bool` |
| JSON (the framework's own columns) | `JSONB` | `JSON` | `JSON` | `TEXT` | read by the framework as text |

The example's `wallets` table, four ways:

```sql
-- PostgreSQL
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

-- MySQL
CREATE TABLE wallets (
    id           CHAR(36) CHARACTER SET ascii NOT NULL,
    version      BIGINT         NOT NULL,
    state        VARCHAR(24)    NOT NULL,
    owner_id     CHAR(36) CHARACTER SET ascii NOT NULL,
    currency     CHAR(3)        NOT NULL,
    balance      DECIMAL(19, 4) NOT NULL,
    created_date DATETIME(6)    NOT NULL,
    updated_date DATETIME(6)    NOT NULL,
    PRIMARY KEY (id)
);

-- MariaDB
CREATE TABLE wallets (
    id           UUID           PRIMARY KEY,
    version      BIGINT         NOT NULL,
    state        VARCHAR(24)    NOT NULL,
    owner_id     UUID           NOT NULL,
    currency     CHAR(3)        NOT NULL,
    balance      DECIMAL(19, 4) NOT NULL,
    created_date DATETIME(6)    NOT NULL,
    updated_date DATETIME(6)    NOT NULL
);

-- SQLite
CREATE TABLE wallets (
    id           CHAR(36)            NOT NULL PRIMARY KEY,
    version      BIGINT              NOT NULL,
    state        VARCHAR(24)         NOT NULL,
    owner_id     CHAR(36)            NOT NULL,
    currency     CHAR(3)             NOT NULL,
    balance      DECIMAL_TEXT(19, 4) NOT NULL COLLATE decimal,
    created_date TIMESTAMP           NOT NULL,
    updated_date TIMESTAMP           NOT NULL
);
```

From these four, [schemagen](/reference/schemagen/) writes **the same Rust module**, byte for
byte. So one schema module, one model and one repository serve every database.

**Money on SQLite is text.** SQLite has no exact decimal: a `DECIMAL` column turns a value into a
float past 15 digits. A `DECIMAL_TEXT` column is kept as text, every digit as written, and
`COLLATE decimal` makes it compare by value (`'9.5' < '10'`). schemagen refuses a plain
`DECIMAL` there. Add money up in Rust, not with SQLite's `SUM`, which counts in floats. See
[SQLite](/reference/dialects/sqlite/).

### Uuids on MySQL, MariaDB and SQLite

MySQL has no uuid type, so an id is `CHAR(36)`: the hyphenated text, 36 characters. Add
`CHARACTER SET ascii` in the migration. Under MySQL's default character set, `utf8mb4`, a
`CHAR(36)` reserves four bytes per character - 144 bytes per index entry where 36 would do, on a
primary key read by every request.

The framework writes uuids to MySQL and MariaDB as that text, and `DbUuid` reads text, MariaDB's
own `UUID` type, and 16 raw bytes. MariaDB's `UUID` (10.7 and later) is stored in 16 bytes and
reads back the same; the MariaDB examples use it. `BINARY(16)` is not supported for writing: the
framework would write text into it.

SQLite has no uuid type either: an id is a `CHAR(36)`, the same text. It needs no character set.

**schemagen reads a MySQL, MariaDB or SQLite `CHAR(36)` as a uuid only on columns named `id` or
ending `_id`.** Name your id columns that way.

### JSON

The framework's own JSON columns - `action_params` and `payload` in the event tables - are
`JSONB` on PostgreSQL, `JSON` on MySQL and MariaDB, and `TEXT` on SQLite, which keeps them
exactly as written. The framework reads and writes them itself.

For JSON columns in your own tables, there is no built-in Rust type: schemagen stops at one and
asks for a [forced type](/reference/schemagen/#forced-types).

## Always UTC

### What the clock gives is what is stored

**The framework never shifts a time.** A model's `created_date` is an `Instant` - chrono's
`DateTime<Utc>` - and the repository writes its UTC digits into a zone-less column, and reads them
back as UTC:

```rust
// to_record
created_date: wallet.created_date().naive_utc(),
// from_record
.created_date(record.created_date.and_utc())
```

No zone is added, removed or moved anywhere: not in models, repositories, the outbox, the event
notifications or the job table. Every time the framework writes comes from a `Clock` it was given -
`SystemClock` by default, `VirtualClock` in tests - never from the wall clock read on the spot.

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
   - **Not a bare `DATETIME`** on MySQL and MariaDB: it silently cuts to whole seconds, and the
     outbox's only ordering key is a timestamp.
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

The framework's two event tables, `events` and `event_notifications`, always live in a place
called `eventlog`. What that is depends on the database.

**On PostgreSQL** `eventlog` is a schema **inside** the database you connect to, so the tables are
`eventlog.events` and `eventlog.event_notifications`. Your first migration creates it with
`CREATE SCHEMA IF NOT EXISTS eventlog;`, which the connecting user can normally do. Every database -
so every shard - has its own.

**On MySQL and MariaDB** a schema and a database are the same thing. So `eventlog` is a
**separate database** beside yours. Two things follow:

1. Your first migration creates it, in a file of its own before the tables:
   `CREATE DATABASE IF NOT EXISTS eventlog;` (`V0000__create_eventlog_database.sql`). It runs on
   your database's connection, so the login needs the right to create `eventlog` and use it. The
   examples' MySQL and MariaDB containers grant it in an `init.sql`, run as root when the
   container is first created:

   ```sql
   GRANT ALL PRIVILEGES ON *.* TO 'wallet'@'%';
   FLUSH PRIVILEGES;
   ```

   A narrower grant, `GRANT ALL PRIVILEGES ON eventlog.* TO 'wallet'@'%';`, is enough for
   `eventlog` itself.
2. There is **one `eventlog` per server**, shared by every database on it. Two shards, or two
   applications, on one server would write into the same two tables, and the fan-out job picks
   events by type alone. So give each shard a server of its own. The framework's own tests run one
   server per shard on MySQL and MariaDB for this reason.

**On SQLite** there are no schemas: a file is the whole database. So the two tables are plain
`events` and `event_notifications`, in your own file, beside your tables; Ekbatan's SQLite
connection sends the framework's `eventlog.events` as `events`. Nothing has to be created first,
and they commit with your rows, as elsewhere. Each file - each shard - has its own. (A second
file attached to the connection would commit on its own; that is why they are not in one.)

You never tell the framework where these tables are: the executor, the fan-out job and the
handling job name them themselves. See [Framework tables](/reference/tables/).

## Partial indexes (PostgreSQL and SQLite)

PostgreSQL and SQLite can index only the rows a `WHERE` picks:

```sql
CREATE INDEX events_undelivered ON eventlog.events (event_type, event_date)
    WHERE delivered = FALSE;
```

MySQL and MariaDB cannot. The portable form puts the column the `WHERE` tests first in the index
instead:

```sql
CREATE INDEX events_pending_fanout ON eventlog.events (delivered, event_type, event_date);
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
| an insert that skips a duplicate, when you write one | `ON CONFLICT DO NOTHING` | `INSERT IGNORE` | `INSERT IGNORE` | `ON CONFLICT DO NOTHING` |
| a transaction starts with | `BEGIN` | `START TRANSACTION` | `START TRANSACTION` | `BEGIN IMMEDIATE`: the file's write lock first; one writer at a time |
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
