# scheduled_tasks

Optional. One row per distributed job: the slot, the claim, the heartbeat. Needed only if you use distributed jobs - or the local event handler, whose fan-out and handling are jobs too.

**Needed when:** you use [distributed jobs](/reference/jobs/distributed-jobs/), or the
[local event handler](/reference/events/local-event-handler/).
**Written by:** the `JobRegistry`, on the pool you give it.
**Created by:** your migration (`V0002__scheduled_tasks.sql` in the examples).
**Where:** `scheduled_tasks`, in your own schema or database (on SQLite, your file), beside your
tables, unless `jobs.schema` puts it in a schema of its own: see
[Services sharing one database](#services-sharing-one-database). The table's own name is fixed.

The table's layout is **[db-scheduler](https://github.com/kagkarlsson/db-scheduler)'s**, the
scheduling library Ekbatan for Java runs its jobs on. This framework runs its jobs on
`db-scheduler`, this repository's port of that library, on db-scheduler's table, unchanged. So
copy db-scheduler's schema for your database as it is.

## DDL

### PostgreSQL

```sql
create table scheduled_tasks (
    task_name text not null,
    task_instance text not null,
    task_data bytea,
    execution_time timestamp with time zone not null,
    picked BOOLEAN not null,
    picked_by text,
    last_success timestamp with time zone,
    last_failure timestamp with time zone,
    consecutive_failures INT,
    last_heartbeat timestamp with time zone,
    version BIGINT not null,
    priority SMALLINT,
    PRIMARY KEY (task_name, task_instance)
);

CREATE INDEX execution_time_idx ON scheduled_tasks (execution_time);
CREATE INDEX last_heartbeat_idx ON scheduled_tasks (last_heartbeat);
CREATE INDEX priority_execution_time_idx ON scheduled_tasks (priority desc, execution_time asc);
```

**On PostgreSQL the time columns are `timestamp with time zone`**, as db-scheduler has them.
The scheduler writes and reads them as UTC moments. This is the one framework table that steps off
the [zone-less rule](/reference/multi-database/#always-utc): its layout is db-scheduler's, not the
framework's.

### MySQL and MariaDB

```sql
create table scheduled_tasks (
    task_name VARCHAR(100) NOT NULL,
    task_instance VARCHAR(100) NOT NULL,
    task_data BLOB,
    execution_time DATETIME(6) NOT NULL,
    picked BOOLEAN NOT NULL,
    picked_by VARCHAR(50),
    last_success DATETIME(6) NULL,
    last_failure DATETIME(6) NULL,
    consecutive_failures INT,
    last_heartbeat DATETIME(6) NULL,
    version BIGINT NOT NULL,
    priority SMALLINT,
    PRIMARY KEY (task_name, task_instance),
    INDEX execution_time_idx (execution_time),
    INDEX last_heartbeat_idx (last_heartbeat),
    INDEX priority_execution_time_idx (priority, execution_time)
);
```

`DATETIME(6)`, as in db-scheduler's current schema and in every other ekbatan table on MySQL and
MariaDB: a UTC time to the microsecond, good until the year 9999. Older copies of this table use
`TIMESTAMP(6)`, which ends in January 2038 (on MariaDB 11.5 and later, in 2106); don't. It fails
sooner than that, too: db-scheduler writes the year 2500 as "never" when a cron pattern has no next
time, and a `TIMESTAMP` refuses it. The `(6)` matters: the times compared are not whole seconds.

db-scheduler's own file has the last index as `(priority desc, execution_time asc)`. Either works:
jobs are not ordered by priority.

### SQLite

```sql
create table scheduled_tasks (
    task_name varchar(100),
    task_instance varchar(100),
    task_data blob,
    execution_time TIMESTAMP,
    picked BIT,
    picked_by varchar(50),
    last_success TIMESTAMP,
    last_failure TIMESTAMP,
    consecutive_failures INT,
    last_heartbeat TIMESTAMP,
    version BIGINT,
    priority SMALLINT,
    PRIMARY KEY (task_name, task_instance)
);

CREATE INDEX execution_time_idx ON scheduled_tasks (execution_time);
CREATE INDEX last_heartbeat_idx ON scheduled_tasks (last_heartbeat);
CREATE INDEX priority_execution_time_idx on scheduled_tasks (priority desc, execution_time asc);
```

db-scheduler's `sqlite_tables.sql`, as it is. SQLite keeps the `TIMESTAMP` columns as text: the
scheduler writes UTC times there, as Ekbatan writes them elsewhere on SQLite, and they sort as
time. SQLite has no row locks, so due jobs are read first, then each is picked by its version.

## Columns

| column | null | meaning |
| --- | :---: | --- |
| `task_name` | no | which job: its `name()` |
| `task_instance` | no | always `recurring`: every job here is a recurring one, with exactly one row |
| `task_data` | yes | not used; left null |
| `execution_time` | no | when the job is next due |
| `picked` | no | whether an instance has claimed it |
| `picked_by` | yes | which one: the host name of the machine it runs on |
| `last_success`, `last_failure` | yes | when the last run ended, by outcome |
| `consecutive_failures` | yes | how many runs in a row have failed; back to 0 after a success. **The column to alert on** |
| `last_heartbeat` | yes | **the sign of life.** A claimed row whose heartbeat is too old is declared dead and made due again |
| `version` | no | raised by every claim, completion and revival. Every update checks it, heartbeats included, so of two instances acting on one row, exactly one wins |
| `priority` | yes | 90, db-scheduler's high priority, on every row; jobs are not ordered by it |

`task_name` plus `task_instance` is the primary key, and that is what runs each job on only one
instance at a time across the cluster: a job is one row, so only one instance can hold it.

## What happens to a row

1. **`start()` writes it**, if there is none: due now for a fixed-delay job, at the next time
   for a daily or cron one. A row already there keeps its state, so a restart does not reset the
   schedule. A schedule changed between deploys is applied when an instance starts: a daily or
   cron job's next run moves to the new schedule (unless it is less than 10 seconds away), and a
   fixed delay only ever moves it earlier. A job whose schedule is disabled writes no row, and
   the row it had is deleted.
2. **An instance claims it** when it is due: `picked = true`, `picked_by`, `last_heartbeat`, and
   `version + 1`, all in one `UPDATE ... WHERE version = <what it read>`. Only one instance's
   update matches.
3. **While the job runs**, its instance stamps `last_heartbeat` every heartbeat interval (10
   seconds by default).
4. **When the job returns**, the row is let go: `picked = false`, the next `execution_time` from
   the schedule, `last_success` or `last_failure`, and `consecutive_failures`. Only if the row is
   still at the version this instance wrote; otherwise the result is not recorded.
5. **A claimed row whose heartbeat is older than** heartbeat interval x missed-heartbeats limit
   (10 seconds x 6 by default) is dead: an instance makes it due now, and the next poll claims
   it.

A job removed from the code leaves its row behind. The scheduler logs a warning when it finds
it, and deletes it once its `execution_time` is 14 days past and the job still unknown
(`delete_unresolved_after`, settable through `customize_scheduler`). Delete it by hand to be rid
of it sooner.

## Services sharing one database

When two services use one database and both run jobs, give each one's jobs a schema of their own.
Left out, both use the one `scheduled_tasks`, and:

- the local event handler's two jobs have the same names in every service, so the services share
  one row each. The service that started first holds both rows for as long as it runs, and the
  other service's events are never handled;
- each service's scheduler finds the other's rows, jobs it doesn't know, and deletes them once it
  has seen them for 14 days (`delete_unresolved_after`). Those jobs then never run again.

Name the schema in the [config file](/reference/config-files/#jobs):

```toml
[ekbatan.jobs]
schema = "orders_jobs"
```

or in code, `.schema("orders_jobs")` on `JobRegistry::builder()`; set in code after
`jobs_config(...)`, it replaces the file's. The registry then uses `orders_jobs.scheduled_tasks`,
for your jobs and the event handler's alike. Left out, nothing changes: the table is named
without a schema.

The name follows the event tables' rule: 1 to 63 lowercase letters, digits or underscores, not
starting with a digit. Anything else is refused when the config is read or the registry is built:

```
schema must be 1 to 63 lowercase letters, digits or underscores, not starting with a digit; got 'Orders'
```

From a file, the message starts with the key: `ekbatan.jobs.schema must be ...`.

**Create the schema and the table in your migrations yourself.** The framework fills nothing in:
write the name where the DDL above writes `scheduled_tasks`. On PostgreSQL:

```sql
CREATE SCHEMA IF NOT EXISTS orders_jobs;

create table orders_jobs.scheduled_tasks (
    ...
);

CREATE INDEX execution_time_idx ON orders_jobs.scheduled_tasks (execution_time);
...
```

On MySQL and MariaDB a schema is a database of the server:

```sql
CREATE DATABASE IF NOT EXISTS orders_jobs;

create table orders_jobs.scheduled_tasks (
    ...
);
```

and the jobs pool's login needs that database: `GRANT ALL PRIVILEGES ON orders_jobs.* TO
'orders'@'%';`. If the table isn't there, `start()` fails, naming the table it looked for.

On SQLite the setting has no effect: the table stays `scheduled_tasks` in your file. It is not
refused there, so one config file can serve PostgreSQL in production and SQLite in tests.

### Moving an existing table

A migration that has run is not run again, so setting `jobs.schema` later doesn't move the
table. Move it in a new migration of your own, released with the setting, with every running
copy of the service stopped first. On PostgreSQL:

```sql
CREATE SCHEMA IF NOT EXISTS orders_jobs;
ALTER TABLE scheduled_tasks SET SCHEMA orders_jobs;
```

On MySQL and MariaDB, once the login has the new database:

```sql
CREATE DATABASE IF NOT EXISTS orders_jobs;
RENAME TABLE scheduled_tasks TO orders_jobs.scheduled_tasks;
```

The rows move with the table, so each job keeps its schedule. If another service's jobs were in
the same table, their rows move too: delete the rows of that service's own jobs from the moved
table. That service writes them again in its own table when it starts with its own schema.

## The heartbeat is why the jobs pool is separate

`last_heartbeat` is written by its own loop, over and over, for every job this instance is
running. If that loop cannot get a connection, the heartbeat stops, and the job is declared dead
and **run again somewhere else** - while it is still running here.

So give the job registry a pool of its own (`jobs_config` in the examples), not the request pool,
and big enough for the polling, the heartbeats and whatever your jobs do on it.

## See also

- [Distributed jobs](/reference/jobs/distributed-jobs/) - the registry that writes this table
- [Another schema name](/reference/tables/#another-schema-name) - the same setting for the event
  tables
- [Framework tables](/reference/tables/) - the map
