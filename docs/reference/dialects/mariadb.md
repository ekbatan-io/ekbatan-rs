# MariaDB

Close enough to MySQL to share a driver, and where it is not: MariaDB has a uuid type, has RETURNING on inserts, and its default login does not need TLS. The rest of the MySQL page applies.

## Quick reference

| | |
| --- | --- |
| dialect | `Dialect::MariaDb` |
| driver | mysql_async, through diesel-async (the same as MySQL's) |
| url | `mariadb://host:3306/db`, in code and in a config file alike; `mysql://host:3306/db` with `Dialect::MariaDb` in code; [several hosts](/reference/connecting/#several-hosts): `mariadb://db1,db2:3307/db` |
| login | `username` and `password`, never in the url |
| uuid | `UUID`, native (10.7 and later); `CHAR(36) CHARACTER SET ascii` works too |
| json | `JSON`: a `LONGTEXT` with a JSON check, so numbers read back as written (MySQL's `JSON` rewrites them) |
| timestamps | `DATETIME(6)`, holding UTC |
| event tables | a database of their own beside yours, named after your service (`wallet_eventlog`): see [Migration order](#migration-order) |
| `RETURNING` | on inserts, yes; on updates, no |
| keyed lock | `SqlKeyedLockProvider`: `GET_LOCK`, server-wide names |
| migration lock | Flyway's `GET_LOCK`, named after the database and the history table |
| TLS | used when the server offers it (`sslmode=preferred`); MariaDB 11.8 offers it by default |
| tested against | `mariadb:11.8` |

**The driver is MySQL's.** MariaDB is read through the MySQL driver. A `mariadb://` URL names
MariaDB, in code and in a config file; in code a `mysql://` URL with `Dialect::MariaDb` works
too, but in a config file `mysql://` names MySQL. Use `Dialect::MariaDb`, not `MySql`: the
framework writes some statements differently for it.

## Migration order

As on MySQL: the event tables' schema is a database of its own, beside yours on the same server,
created by the first migration on your login's connection, and it belongs to the server. Name it
after your service, as the MariaDB examples do, in `ekbatan.toml`:

```toml
[ekbatan.sharding]
eventlog_schema = "wallet_eventlog"
```

and with the same name in your migrations:

```
migrations/
  V0000__create_eventlog_database.sql   # CREATE DATABASE IF NOT EXISTS wallet_eventlog;
  V0001__eventlog.sql                   # wallet_eventlog.events + wallet_eventlog.event_notifications + indexes
  V0002__scheduled_tasks.sql            # only with distributed jobs or the local event handler
  V0003__wallets.sql                    # your own tables
```

The login needs the right to create `wallet_eventlog` and use it; the examples grant it in an
`init.sql`, as on [MySQL](/reference/dialects/mysql/#migration-order). One name serves every
shard of an app, so give each shard its own server. Left out, the name is `eventlog`, shared by
every service on the server that leaves it out too, and each one's fan-out job takes the other's
events. See [Another schema name](/reference/tables/#another-schema-name).

Copy the framework's files (V0000 to V0002) from an example's `migrations/`, such as
`ekbatan-rs-examples/axum-wallet-rest-mariadb/migrations/`, with your service's name in place of
`wallet`.

## Your own tables

| column | type | role |
| --- | --- | --- |
| `id` | `UUID PRIMARY KEY` | read as `ekbatan::DbUuid` |
| `version` | `BIGINT NOT NULL` | optimistic locking |
| `state` | `VARCHAR(24) NOT NULL` | `DELETED` marks a soft-deleted row |
| `created_date` | `DATETIME(6) NOT NULL` | UTC, from the model |
| `updated_date` | `DATETIME(6) NOT NULL` | UTC, from the model |

From these, [schemagen](/reference/schemagen/) writes the module your repository uses: the
`wallets` table and `WalletsRecord`.

## Where MariaDB differs from MySQL

**A uuid type.** MariaDB's `UUID` stores 16 bytes and reads back as the usual hyphenated text;
`DbUuid` reads it, and schemagen maps it to `DbUuid` whatever the column is called. The framework
writes uuids to it as text, which MariaDB accepts. The examples' MariaDB migrations use it.

**`RETURNING` on inserts.** `add` gives back the row as MariaDB stored it, as on PostgreSQL.
`update` has no `RETURNING` on MariaDB, so it gives back the model's next version, as on MySQL.

**A lock wait keeps its fraction.** MariaDB's `GET_LOCK` waits the fraction of a second it is
given, so a 300 ms `try_acquire` waits 300 ms; MySQL rounds a wait to a whole second. Tested
(`wallet-example/tests/keyed_locks.rs`).

**The default login does not need TLS.** MariaDB's default login method is not MySQL 8.4's
`caching_sha2_password`, so a password login works with or without TLS. MariaDB 11.8 sets up TLS
for itself, and the driver uses it when offered. Tested (`wallet-example/tests/tls.rs`).

## Shared with MySQL

Everything else on the [MySQL page](/reference/dialects/mysql/#things-to-know) applies:

- `DATETIME(6)`, never a bare `DATETIME`, in `scheduled_tasks` too;
- each session's `time_zone` is set to `+00:00`: leave the `timezone` setting alone;
- no partial indexes: composite ones, flag first;
- every schema change commits on its own: one per migration file;
- lock names are server-wide: two databases on one server share them;
- the same driver settings: Ekbatan's own (`sslmode`, `sslca`, `sslcert`, `sslkey`, `charset`,
  `collation`, `statement-cache-capacity`, `socket`, `timezone`, `init_command`,
  `connect_timeout`, `target_session_attrs`), and mysql_async's (`compression`, `tcp_keepalive` ...).

## See also

- [MySQL](/reference/dialects/mysql/) - the shared ground
- [SQLite](/reference/dialects/sqlite/) - the database that is a file
- [Framework tables](/reference/tables/) · [Multi-database](/reference/multi-database/)
- [`axum-wallet-rest-async-mariadb`](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples/axum-wallet-rest-async-mariadb)
