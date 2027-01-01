# SQLite

One file, no server: no Docker, no login, one writer at a time. SQLite is fully supported, with a few things to know: writes take turns, money is kept as exact text and times as UTC text, the event tables sit in your own file, and a keyed lock is a row.

## Quick reference

| | |
| --- | --- |
| dialect | `Dialect::Sqlite` |
| driver | SQLite 3.54.1, built into the binary (Diesel's `libsqlite3-sys`); each call runs on tokio's blocking threads |
| url | `sqlite://<path to the file>`, in code and in a config file alike |
| login | none: a `username` or `password` is refused |
| uuid | `CHAR(36)`, the hyphenated text |
| json | `TEXT` |
| timestamps | `TIMESTAMP`, holding UTC as text |
| money | `DECIMAL_TEXT(p, s) COLLATE decimal`: every digit, as text |
| `RETURNING` | not used: `add` gives back the model as given, `update` the model's next version |
| keyed lock | `SqlKeyedLockProvider`: a row of your `keyed_locks` table |
| migration lock | the file's write lock, waited for as long as it takes |
| TLS | none: a file has no network |
| tested against | SQLite 3.54.1, on files in a temporary folder |

## The file

`sqlite://wallet.db` is `wallet.db` in the working directory;
`sqlite:///var/lib/wallet/wallet.db` (three slashes: the third is the path's own) names it in
full. The URL is written as sqlx and Diesel write it. The file is made the first time it is
opened. Its folder has to exist: a missing one fails the first connection with SQLite's reason,
`unable to open database file`.

Refused, each with the reason:

- `sqlite://:memory:`. An in-memory database lives inside one connection, and Ekbatan opens
  several to one database (its pools' and the migrator's): each would get an empty one of its
  own. In tests, use a file in a temporary folder.
- a `file:` URI (`sqlite://file:wallet.db?mode=ro`): name the path, and put the settings in
  `data_source_properties`.
- `sqlite:wallet.db`, without `//`, and Java's `jdbc:sqlite:wallet.db`.
- a `username` or `password`: SQLite has no login.

Settings may come in the URL (`sqlite://wallet.db?busy_timeout=10000`): a config file and
`DataSourceConfig::from_url` read them as `data_source_properties`. `DataSourceConfig::new`
takes the path alone.

## Settings

`data_source_properties` are SQLite's PRAGMAs, each set on every new connection, the migrator's
included. Ekbatan reads the ones below itself and sets them on every connection anyway:

| name | unless set |
| --- | --- |
| `busy_timeout` | `5000`: how many milliseconds a write waits for another before `database is locked` |
| `journal_mode` | `wal` (SQLite's write-ahead log): readers go on while a write runs. Also `delete`, `truncate`, `persist`, `memory`, `off` |
| `synchronous` | SQLite's own. The examples set `normal`: with `wal` the file stays whole and each commit saves a disk flush, but a power cut may lose the last commits |
| `foreign_keys` | on, so SQLite checks your `FOREIGN KEY`s (it skips them when off). `true`/`false`, `on`/`off`, `1`/`0`, `yes`/`no` |
| `cache_size` | SQLite's own: a number of pages, or of KiB when negative |
| `statement-cache-capacity` | on; `0` turns off each connection's cache of prepared statements |

**Any other PRAGMA SQLite knows** goes to SQLite as it is: `PRAGMA name = 'value'` on every new
connection, before the journal mode: `mmap_size`, `temp_store`, `query_only` for a read-only
pool, `page_size` or `auto_vacuum` for a new file, and the rest of `PRAGMA pragma_list`. A name
is read in any letter case, as SQLite reads it (`Cache_Size` is `cache_size`); one SQLite doesn't
know is refused, since SQLite would skip it in silence. `page_size`, `encoding` and `auto_vacuum`
run first, so a new file takes them. A few do nothing here or can hurt - `defer_foreign_keys`
ends with each transaction, `full_column_names` breaks rows read by column name, `schema_version`
can corrupt the file - see [Settings to know about](/reference/connecting/#settings-to-know-about).

## Migration order

SQLite has no schemas, so the two event tables are plain tables in your own file, beside yours:
`events` and `event_notifications`. No file has to make a place for them first:

```
migrations/
  V0001__eventlog.sql          # events + event_notifications + indexes, in your own file
  V0002__scheduled_tasks.sql   # only with distributed jobs or the local event handler
  V0003__wallets.sql           # your own tables
  V0004__keyed_locks.sql       # only with SqlKeyedLockProvider
```

Copy the framework's files from `wallet-example/migrations/sqlite`; each table's DDL is on its
page under [Framework tables](/reference/tables/). The lock table is
`ekbatan::keyed_lock::SQLITE_KEYED_LOCKS_TABLE`, as the examples' `V0005__keyed_locks.sql` has
it.

Each shard is a file of its own, with its own event tables.

## Your own tables

| column | type | role |
| --- | --- | --- |
| `id` | `CHAR(36) NOT NULL PRIMARY KEY` | read as `ekbatan::DbUuid` |
| `version` | `BIGINT NOT NULL` | optimistic locking |
| `state` | `VARCHAR(24) NOT NULL` | `DELETED` marks a soft-deleted row |
| money | `DECIMAL_TEXT(19, 4) NOT NULL COLLATE decimal` | read as an exact `rust_decimal::Decimal` |
| `created_date` | `TIMESTAMP NOT NULL` | UTC, from the model |
| `updated_date` | `TIMESTAMP NOT NULL` | UTC, from the model |

Name every uuid column `id` or `..._id`: [schemagen](/reference/schemagen/) reads a `CHAR(36)` as
a uuid only there.

## Things to know

**One writer at a time.** A SQLite file takes one write at a time; other writers wait their
turn. Every transaction Ekbatan opens starts with `BEGIN IMMEDIATE`, which takes the write lock
first, so a transaction that reads and then writes can't fail half way because another writer
got in. A writer waits up to `busy_timeout` (5 seconds unless set), then fails with
`database is locked`; nothing retries it for you. Keep transactions short. Readers don't wait:
with `wal`, they read what was last committed.

**A file another program is writing can't be switched to `wal` until it's done.** The first
connection switches the file to `wal`, and SQLite can't do that while another program writes to
it in SQLite's default mode. SQLite refuses the switch at once there, without waiting, and so it
does when several connections open a new file at the same moment. So the connection tries again
until `busy_timeout` has passed, then fails with `database is locked`. Once switched, the file
stays in `wal`. While it tries, the connection reads the file every 10 ms, so the other program
needs a busy timeout of its own: without one, its commit fails with `database is locked` when it
lands on one of those reads, as it would beside any other reader.

**Money is text.** SQLite has no exact decimal: a `DECIMAL` column turns a number with a fraction
into a float (`10.50` comes back as `10.5`), which loses digits past 15, and money would lose cents.
So declare money columns `DECIMAL_TEXT(p, s) COLLATE decimal`. SQLite keeps a column whose type name
holds `TEXT` as text, so every digit stays as written (`10.50` stays `10.50`). The `decimal`
collation, which Ekbatan adds to each of its connections, makes the column compare by value
(`'9.5' < '10'`, `'10.5' = '10.50'`). A float found where money belongs is refused, never rounded.
[schemagen](/reference/schemagen/) refuses a `DECIMAL` or `NUMERIC` column, and a `DECIMAL_TEXT` one
without `COLLATE decimal`, saying what to write. A connection opened outside Ekbatan needs the
collation too: `ekbatan::persistence::sqlite::register_decimal_collation`.

**Add money up in Rust.** SQLite's `SUM` and `AVG` count in floats, so read the amounts and add
them up as `Decimal`s, as the wallet example's `total_balance_by_currency` does. Sorting and
comparing a money column in SQL are exact. In `with_connection`, bind money as
`ekbatan::DbDecimalSql` (`.bind::<DbDecimalSql, _>(DbDecimal(amount))`): Diesel's own `Numeric`
is a float on SQLite, and Ekbatan refuses it there rather than round. Queries through `Db` and
`AsyncDb` bind money right on their own.

**Times are UTC text.** SQLite has no date-time type. A `TIMESTAMP` column holds the UTC time as
text, such as `2026-12-13 10:15:30.123456`, written as given, never shifted. It sorts and
compares as time. SQLite's own clock (`CURRENT_TIMESTAMP`) is UTC too.

**The event tables commit with your rows.** They are in your own file, so an action's rows and its
events are written in one transaction, as on the other databases. (A second file attached to the
connection would commit on its own; that is why they are not in one.) The framework names them
`eventlog.events` and `eventlog.event_notifications` on every database, and Ekbatan's SQLite
connection sends those names as `events` and `event_notifications`. In SQL of your own, write
`events`. The `sharding.eventlog_schema` setting changes nothing here: with any name, the tables
are these two, in your file. It is not refused, so one config file can serve PostgreSQL in
production and SQLite in tests. The same holds for `jobs.schema`: the jobs table stays
`scheduled_tasks`, in your file.

**A keyed lock is a row.** SQLite has no lock a connection holds, so `SqlKeyedLockProvider` keeps
each held key as a row of the `keyed_locks` table your migrations create. Without the table,
taking a lock fails with an error that gives the `CREATE TABLE`. A held lock still keeps one
connection. A process that dies holding a lock leaves its row until `max_hold` runs out, as a
Redis lock does. A waiter asks again after a short pause (5 ms, doubling up to 50 ms), so
waiters are not served in the order they came. See [Keyed locks](/reference/keyed-locks/).

**Migrations take the file's write lock.** Flyway takes no lock on SQLite ("No concurrent
migration supported"). This migrator takes the file's write lock for each migration and waits
for it as long as it takes, so two processes starting together don't both apply a file. A
schema change runs inside the migration's transaction: a failing file is rolled back as a whole,
and no row is written to the history. The history is Flyway's SQLite table, in the schema `main`;
`installed_by` is empty, as SQLite has no user. See [Migrations](/reference/migrations/).

**`RETURNING` is not used.** SQLite stores every value as it is bound, so `add` gives back the
model as you gave it, and `update` the model's next version. The `_no_result` forms skip even
that.

**A batch carries at most 32766 values per statement** (65535 on the other three): 4095 rows of
an 8-column table. A bigger one goes in several statements, as on the others; no transaction is
opened for them.

**A failed query never throws its connection away.** A file has no connection to lose, as with
HikariCP over the SQLite JDBC driver.

**Jobs** use db-scheduler's SQLite support, ported from the Java library's: SQLite has no row
locks, so due jobs are read, then each is picked by its version. The table is db-scheduler's
`sqlite_tables.sql`, as it is. See [`scheduled_tasks`](/reference/tables/scheduled-tasks/).

## See also

- [Multi-database](/reference/multi-database/) - where the four disagree
- [Framework tables](/reference/tables/) · [Connecting](/reference/connecting/)
- [`axum-wallet-rest-async-sqlite`](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples/axum-wallet-rest-async-sqlite)
