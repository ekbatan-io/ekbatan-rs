# Framework tables

Which framework tables you need, where they live, and how they get into your database: the tables the framework itself reads and writes, beside your own.

An application has two kinds of table:

- **yours** - `wallets`, `orders`, `notifications`;
- **the framework's** - written by the action executor or by one of the framework's jobs.

This page is the map of the framework's tables. Each one also has a page of its own, with its DDL
for each database, column by column.

| table | needed when | written by |
| --- | --- | --- |
| [`eventlog.events`](/reference/tables/events/) | always: every action writes to it | the executor, inside the action's transaction |
| [`eventlog.event_notifications`](/reference/tables/event-notifications/) | only with the [local event handler](/reference/events/local-event-handler/) | the fan-out job creates rows; the handling job updates them |
| [`scheduled_tasks`](/reference/tables/scheduled-tasks/) | only with [distributed jobs](/reference/jobs/distributed-jobs/), or the local event handler | the job registry |

The local event handler is built on distributed jobs - fan-out and handling *are* jobs - so using
it means all three tables.

On SQLite, the SQL keyed lock provider needs one more: `keyed_locks`, a row per held key. See
[Keyed locks](/reference/keyed-locks/#the-sql-provider-on-sqlite).

## Do I need each table?

| what you are doing | `events` | `event_notifications` | `scheduled_tasks` |
| --- | :---: | :---: | :---: |
| actions only | yes | no | no |
| a change-data-capture tool (such as Debezium) reading committed events | yes | no | no |
| the local event handler | yes | yes | yes |
| distributed jobs only, with no actions | no | no | yes |
| your own `EventPersister` that writes somewhere else | up to you | no | only with jobs |

`events` belongs to the default event writer, `SingleTableJsonEventPersister`. Give the executor
your own `EventPersister` (`event_persister(...)` on its builder) and where the events go is
yours to decide. What you cannot change is *when* they are written: inside the action's
transaction, which is what makes the rows and their events commit together.

## Where they live

**The two event tables have fixed names, in a schema called `eventlog` unless you name another**
(see [Another schema name](#another-schema-name)). You never pass the tables to the framework:
the executor, the fan-out job and the handling job name them themselves.

| database | the two event tables |
| --- | --- |
| PostgreSQL | `eventlog.events`, `eventlog.event_notifications` - a schema of their own, in each database |
| MySQL, MariaDB | `wallet_eventlog.events`, `wallet_eventlog.event_notifications` - a database of their own, **beside yours, on the same server**, so named after your service (here `wallet`) |
| SQLite | `events`, `event_notifications` - plain tables in your own file, beside yours: SQLite has no schemas |

`scheduled_tasks` sits in your own schema or database, beside your tables, under that name,
unless [`jobs.schema`](/reference/tables/scheduled-tasks/#services-sharing-one-database) puts it in a schema of its own.

On MySQL and MariaDB a schema *is* a database, so the event tables' schema is a database of its
own, beside yours, and it belongs to the server, not to your database: every service on the
server that kept the name `eventlog` would share it. So name it after your service from the first
migration, as the MySQL and MariaDB examples do (`wallet_eventlog`, see
[Another schema name](#another-schema-name)). Your first migration creates it, and the login
needs the right to create it and to use it. See
[Multi-database](/reference/multi-database/#schema-and-database).

On SQLite, Ekbatan's connection sends the framework's `eventlog.events` as `events`, in your
file, so the event rows commit with your rows. Each file - each shard - has its own.

### Another schema name

Name the schema under `sharding` in the [config file](/reference/config-files/#sharding):

```toml
[ekbatan.sharding]
eventlog_schema = "orders_eventlog"
```

In code it is the `eventlog_schema` field of `ShardingConfig`, or `with_eventlog_schema(...)` on
the registry or on its builder. Set in code after the file is loaded, it replaces the file's.
Left out, it is `eventlog`. The registry hands the name to everything that reads or writes the
event tables: the executor, the fan-out and handling jobs, and `EventEntityRepository` and
`EventNotificationRepository` on a db or a transaction taken from it. Your own queries are never
changed.

The name is 1 to 63 lowercase letters, digits or underscores, and does not start with a digit.
Anything else is refused when the config is read or the registry is built:

```
eventlog_schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'
```

Your migrations write the name without quotes and the framework's queries with them, so
`Orders` would be created as `orders` on PostgreSQL and then not found. The rule rules that out.

**On MySQL and MariaDB, give each service its own name.** There `eventlog` is a database beside
yours, on the server, so a database of your own is not enough. Two services on one server that both
keep `eventlog` share its two tables: the second one's migrations stop at
`Table 'events' already exists`, and if they share them anyway, each one's fan-out job takes the
other's events of a type it handles, and each one's handling job fails the other's deliveries. Name
it after the service: `wallet_eventlog`, `orders_eventlog`. One name serves every shard of an app,
so two shards of one app still need a server each.

On PostgreSQL the default is safe: each database has its own `eventlog` schema. On SQLite the
setting has no effect: the tables stay plain `events` and `event_notifications` in your file. It
is not refused there, so one config file can serve PostgreSQL in production and SQLite in tests.

**Write the name in your migrations yourself.** The framework fills nothing in: write your name
where the examples' files write `eventlog`. On PostgreSQL:

```sql
CREATE SCHEMA IF NOT EXISTS orders_eventlog;

CREATE TABLE orders_eventlog.events (
    ...
);
```

On MySQL and MariaDB, in `V0000__create_eventlog_database.sql` and then `V0001__eventlog.sql`:

```sql
CREATE DATABASE IF NOT EXISTS orders_eventlog;
```

```sql
CREATE TABLE orders_eventlog.events (
    ...
);
```

and the login needs that database: `GRANT ALL PRIVILEGES ON orders_eventlog.* TO 'orders'@'%';`.

The name is one per registry, the same on every shard. The migrator's `flyway_schema_history`
keeps its name; `scheduled_tasks` has a setting of its own,
[`jobs.schema`](/reference/tables/scheduled-tasks/#services-sharing-one-database).

#### Renaming it later

Choose the name before your first migration: a migration that has run is not run again, so
changing the setting later doesn't move the tables. To rename later, move the two tables in a new
migration of your own, released together with the new name in the config, with every running
copy of the app stopped first. On PostgreSQL:

```sql
CREATE SCHEMA IF NOT EXISTS orders_eventlog;
ALTER TABLE eventlog.events SET SCHEMA orders_eventlog;
ALTER TABLE eventlog.event_notifications SET SCHEMA orders_eventlog;
```

On MySQL and MariaDB, once the app's login has the new database:

```sql
CREATE DATABASE IF NOT EXISTS orders_eventlog;
RENAME TABLE eventlog.events TO orders_eventlog.events,
             eventlog.event_notifications TO orders_eventlog.event_notifications;
```

Rows and indexes move with the tables, and tables of your own in `eventlog` stay where they are.
A rename that fails on MySQL or MariaDB is recorded as failed: fix the cause, run the migrator's
[`repair()`](/reference/migrations/#when-a-migration-fails), and migrate again (`IF NOT EXISTS`
gets past the database the first try made). Let Debezium catch up first: its include lists and
topic names follow the schema. On SQLite there is nothing to move.

## Getting them into your database

They come from **your own migration files**. The framework has no DDL helper: copy the files from
the examples - `wallet-example/migrations/postgres`, `.../mysql`, `.../mariadb` and `.../sqlite`,
or any example in `ekbatan-rs-examples` - and keep them with your own:

```
migrations/
  V0000__create_eventlog_database.sql   # MySQL and MariaDB only: CREATE DATABASE IF NOT EXISTS eventlog;
  V0001__eventlog.sql                   # eventlog.events, eventlog.event_notifications, their indexes
  V0002__scheduled_tasks.sql            # db-scheduler's table
  V0003__wallets.sql                    # your own tables
```

Three files rather than one, because they change for different reasons: the framework's when you
upgrade it, yours whenever your domain changes. The table pages have each file's DDL. With
[another schema name](#another-schema-name) - on MySQL and MariaDB, your service's, as in their
examples - write it where the files write `eventlog`.

These are the same table layouts as Ekbatan for Java's, so its migration files for these tables
copy over too.

The [migrator](/reference/migrations/) applies the same files to every shard, so each shard has
its own copy of all three tables (on MySQL and MariaDB, each server; on SQLite, each file). The
[schema generator](/reference/schemagen/) leaves all three out of the module it writes, and
SQLite's `keyed_locks` too: the framework reads and writes them itself.

## See also

- [The outbox](/learn/outbox/) - why `events` exists
- [Migrations](/reference/migrations/) - how they get created
- [Multi-database](/reference/multi-database/) - where the databases disagree
