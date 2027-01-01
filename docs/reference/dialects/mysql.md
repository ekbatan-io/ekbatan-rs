# MySQL

CHAR(36) ids, no RETURNING, GET_LOCK, and why to keep TLS on. MySQL is fully supported, with a few things to know: there is no uuid type, there are no partial indexes, the event tables are a database of their own, and a lock wait is counted in whole seconds.

## Quick reference

| | |
| --- | --- |
| dialect | `Dialect::MySql` |
| driver | mysql_async, through diesel-async |
| url | `mysql://host:3306/db`, in code and in a config file alike; [several hosts](/reference/connecting/#several-hosts): `mysql://db1,db2:3307/db` |
| login | `username` and `password`, never in the url |
| uuid | `CHAR(36) CHARACTER SET ascii` |
| json | `LONGTEXT` with a `JSON_VALID` check, as in the event tables; MySQL's `JSON` rewrites numbers (see [Things to know](#things-to-know)) |
| timestamps | `DATETIME(6)`, holding UTC |
| event tables | a database of their own beside yours, named after your service (`wallet_eventlog`): see [Migration order](#migration-order) |
| `RETURNING` | **no** |
| keyed lock | `SqlKeyedLockProvider`: `GET_LOCK`, server-wide names |
| migration lock | Flyway's `GET_LOCK`, named after the database and the history table |
| TLS | used when the server offers it (`sslmode=preferred`); MySQL 8.4 offers it by default |
| tested against | `mysql:8.4` |

## Migration order

The framework's two event tables go in a database of their own, beside yours: on MySQL a schema
*is* a database. That database belongs to the server, not to yours, so every service on the
server would share one called `eventlog`. Name it after your service instead, as the MySQL
examples do, in `ekbatan.toml`:

```toml
[ekbatan.sharding]
eventlog_schema = "wallet_eventlog"
```

and with the same name in your migrations. The first creates it, the next puts the tables in it:

```
migrations/
  V0000__create_eventlog_database.sql   # CREATE DATABASE IF NOT EXISTS wallet_eventlog;
  V0001__eventlog.sql                   # wallet_eventlog.events + wallet_eventlog.event_notifications + indexes
  V0002__scheduled_tasks.sql            # only with distributed jobs or the local event handler
  V0003__wallets.sql                    # your own tables
```

One name serves every shard of an app, so give each shard a server of its own. Left out, the name
is `eventlog`, and two services on one server that both leave it out write into the same two
tables: the fan-out job picks events by type alone, so each would get the other's events. See
[Another schema name](/reference/tables/#another-schema-name).

The migrations run on your database's connection, so the login needs the right to create
`wallet_eventlog` and to use it. The examples grant it, and only it, from an `init.sql` that the
container runs as root when it is first created; the image has already given the login its own
database:

```sql
GRANT ALL PRIVILEGES ON wallet_eventlog.* TO 'wallet'@'%';
FLUSH PRIVILEGES;
```

A grant on a database works before the database exists.

Copy the framework's files (V0000 to V0002) from an example's `migrations/`, such as
`ekbatan-rs-examples/axum-wallet-rest-mysql/migrations/`, with your service's name in place of
`wallet`; each table's DDL is on its page under [Framework tables](/reference/tables/).

## Your own tables

| column | type | role |
| --- | --- | --- |
| `id` | `CHAR(36) CHARACTER SET ascii NOT NULL`, `PRIMARY KEY (id)` | read as `ekbatan::DbUuid` |
| `version` | `BIGINT NOT NULL` | optimistic locking |
| `state` | `VARCHAR(24) NOT NULL` | `DELETED` marks a soft-deleted row |
| `created_date` | `DATETIME(6) NOT NULL` | UTC, from the model |
| `updated_date` | `DATETIME(6) NOT NULL` | UTC, from the model |

Name every uuid column `id` or `..._id`: [schemagen](/reference/schemagen/) reads a `CHAR(36)` as
a uuid only there.

## Things to know

**No uuid type.** An id is the hyphenated text, `CHAR(36)`. Add `CHARACTER SET ascii`: under
the default `utf8mb4` MySQL reckons a `CHAR(36)` at 144 bytes, four per character, though InnoDB
stores a uuid in 36 bytes either way (200,000 rows on MySQL 8.4: a 5% larger table, the same
secondary index). `BINARY(16)` is not supported: the framework writes uuids as text.

**`DATETIME(6)`, never a bare `DATETIME`.** The bare form silently rounds times to whole seconds
(`10:15:30.654321` is stored as `10:15:31`), and `event_date` is the outbox's only ordering key.
`scheduled_tasks` too: a `TIMESTAMP` would end in 2038.

**The session is in UTC.** Each connection's `time_zone` is set to `+00:00`. Leave the `timezone`
driver setting alone, and run the server with `TZ=UTC` so `NOW()` agrees too.

**MySQL's `JSON` type rewrites numbers.** It keeps a number with a fraction as a double, and
sorts the keys by length:

```text
written:  {"amount": 120.50, "big": 12345678901234567890.123456789, "count": 7}
read:     {"big": 1.2345678901234567e19, "count": 7, "amount": 120.5}
```

The trailing zero and every digit past about 17 are gone before any reader sees the row. Where a
number in your own JSON must come back as written, money for one, use a text column with a JSON
check, as the event tables do
(`body LONGTEXT CHARACTER SET utf8mb4 COLLATE utf8mb4_bin NOT NULL CHECK (JSON_VALID(body))`), or
write the number as a JSON string (`"120.50"`). MariaDB's `JSON` is such a text column already.
Tested (`wallet-example/tests/mysql_json_column.rs`).

**No `RETURNING`.** An insert cannot read its own row back in one statement, so `add` gives back
the model as you gave it, and `update` the model's next version, rather than the row as stored.
The `_no_result` forms skip even that.

**No partial indexes.** Put the column you would filter on first in a composite index instead:
`(delivered, event_type, event_date)` on `events` and `(state, next_retry_at)` on
`event_notifications`, as the examples do. Leaving that column out is not a small loss:
see [the due index](/reference/tables/event-notifications/#the-due-index).

**Every schema change commits on its own**, the moment it runs, transaction or not. A migration
that fails after one leaves it behind and is recorded as failed; the next run refuses to go on
until you have put it right and run `repair()`, which removes the failed row. Keep **one schema
change per migration file**. See [Migrations](/reference/migrations/#when-a-migration-fails).

**A lock wait is counted in whole seconds.** `GET_LOCK` takes its wait in seconds, and MySQL rounds
a fraction to the nearest whole one, so a 300 ms `try_acquire` gives up at once and a 700 ms one
waits a second. Give `max_wait` in whole seconds. Lock names are server-wide: two databases on one
server share them.

**Keep TLS on.** MySQL 8.4's default login method, `caching_sha2_password`, sends a password
over TLS or encrypted with the server's RSA key. With TLS on - the default - it goes over TLS.
With `sslmode=disabled` the driver asks the server for its key and sends the password encrypted
with it, every time; no setting turns that off. Java's MySQL drivers do it only with
`allowPublicKeyRetrieval=true`: on an unencrypted connection, a fake server can hand over its own
key and read the password. Tested (`wallet-example/tests/tls.rs`).

**Driver settings**: Ekbatan reads `sslmode`, `sslca`, `sslcert`, `sslkey`, `charset`, `collation`,
`statement-cache-capacity`, `socket`, `timezone`, `init_command`, `connect_timeout`,
`target_session_attrs`; every other name goes to mysql_async as a URL parameter (`compression`,
`tcp_keepalive`, `max_allowed_packet`, `client_found_rows` ...). Its own pool's settings
(`pool_max`, `wait_timeout` ...) do nothing, since Ekbatan has its own pool (mysql_async still
refuses a `pool_min` above its `pool_max`, 10 and 100 unless set), and `stmt_cache_size` brings back
"Unknown prepared statement handler": see
[Settings to know about](/reference/connecting/#settings-to-know-about). With no `username`, the
login is the operating-system user's, as with the `mysql` client.

## See also

- [MariaDB](/reference/dialects/mariadb/) - close, and different in ways that matter
- [SQLite](/reference/dialects/sqlite/) - the database that is a file
- [Framework tables](/reference/tables/) · [Multi-database](/reference/multi-database/)
- [`axum-wallet-rest-async-mysql`](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples/axum-wallet-rest-async-mysql)
