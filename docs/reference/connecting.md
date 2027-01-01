# Connecting

DataSourceConfig: URLs, logins, pools, driver settings, and TLS. One DataSourceConfig describes how to reach one database and how big its pool may grow.

Every entry of a shard member's `configs` - `primary_config`, `secondary_config`, `jobs_config`,
`lock_config` or any name you add - is one `DataSourceConfig`. The pools, the migrator and the
schema generator all connect the same way, from the same values. The pools are
[bb8](https://github.com/djc/bb8) pools of [Diesel](https://diesel.rs) connections
(diesel-async): tokio-postgres for PostgreSQL, mysql_async for both MySQL and MariaDB, and
SQLite itself, built into the binary, for SQLite, each of its calls run on tokio's blocking
threads.

## The fields

```rust
use std::time::Duration;
use ekbatan::{DataSourceConfig, Dialect};

let config = DataSourceConfig {
    username: Some("wallet".to_owned()),
    password: Some(std::env::var("DB_PASSWORD")?),
    minimum_idle: Some(2),
    pool_timeout: Some(Duration::from_secs(5)),
    data_source_properties: vec![("application_name".to_owned(), "wallet-service".to_owned())],
    ..DataSourceConfig::new(Dialect::Postgres, "postgres://db:5432/wallet", 20)
};
```

`DataSourceConfig::new(dialect, url, maximum_pool_size)` sets what every pool needs; the rest
start empty and keep the pool's defaults.

| field | default | what it is |
| --- | --- | --- |
| `dialect` | - | `Dialect::Postgres`, `Dialect::MySql`, `Dialect::MariaDb` or `Dialect::Sqlite` |
| `url` | - | `postgres://host:port/database` (or `postgresql://`), `mysql://host:port/database` for MySQL, `mariadb://host:port/database` (or `mysql://`) for MariaDB. No login and no secret in it. PostgreSQL's, MySQL's and MariaDB's may name [several hosts](#several-hosts). For SQLite, `sqlite://<path>` - see [A SQLite file](#a-sqlite-file). No other form is read - see [From a URL](#from-a-url) |
| `username` | `None` | the user to log in as. A blank one is refused. Left out, see [No username](#no-username). SQLite has no login: refused there |
| `password` | `None` | the login password. Leave it out for a login that has none, and on SQLite |
| `maximum_pool_size` | - (10 in a config file) | the most connections the pool opens. At least 1 |
| `minimum_idle` | `None`: 0 | connections kept open even while unused. Not above `maximum_pool_size` |
| `idle_timeout` | `None`: 10 minutes | how long an unused connection stays open |
| `pool_timeout` | `None`: 30 seconds | how long a caller waits for a free connection before failing. HikariCP's `connectionTimeout`, Java's `poolTimeout` |
| `max_lifetime` | `None`: 30 minutes | how old a connection may get before the pool closes it and opens a fresh one. More than zero. HikariCP's and Java's `maxLifetime`. See [Connection age](#connection-age) |
| `data_source_properties` | empty | extra driver settings, by the driver's own names. See [Driver settings](#driver-settings) |
| `leak_detection_threshold` | `None`: off | how long a connection may be held before it is reported as leaked; zero is off. See [Leak detection](#leak-detection) |

The defaults in the table are the pool's. One more rule applies and cannot be changed here: a
connection is checked before it is handed out, the way Java's HikariCP does it:

- one its driver knows is broken - closed, or left mid-command by a query cut off halfway (a
  timeout) - is thrown away, without asking the database. The same check runs when a connection
  comes back;
- one that has reached its `max_lifetime` is thrown away, also without asking the database (see
  [Connection age](#connection-age));
- one whose query failed because the connection is gone is thrown away when it comes back, even
  if its driver hasn't noticed yet. "Gone" is decided as HikariCP decides it: the driver lost the
  connection, or the database answered with a SQLSTATE of class `08`, `0A000`, `01002`, or
  PostgreSQL's `57P01` to `57P03` (sent when the server ends the session or shuts down);
- one given back within the last half second is handed out as it is;
- one unused for longer is asked `SELECT 1` first, so one the server closed meanwhile is
  replaced, not lent.

So a busy service pays no extra round trip per call. The price, as in Java: if the server closes
a connection within half a second of its last use, the next query on it can fail once, and the
connection is thrown away when it comes back.

On SQLite there is no server to lose: a failed query never throws its connection away, as with
HikariCP over the SQLite JDBC driver.

**The pool opens no connection when it is built.** The first use opens one (with
`minimum_idle` set, it starts opening those in the background, without waiting). So a service
can start while its database is still coming up, and a wrong password shows up on the first
query, not at startup.

### From a URL

A config file's `url` is read by `from_url`, which tells the database by how the URL starts. It
works in code too:

```rust
let config = DataSourceConfig::from_url(
    "mariadb://db:3306/wallet?charset=utf8mb4",
    20, // maximum_pool_size
)?;
// config.dialect == Dialect::MariaDb
// config.url == "mysql://db:3306/wallet"
// config.data_source_properties == [("charset", "utf8mb4")]
```

| URL starts with | dialect |
| --- | --- |
| `postgres://`, `postgresql://` | `Postgres` |
| `mysql://` | `MySql` |
| `mariadb://` | `MariaDb` |
| `sqlite://` | `Sqlite` |

No other form is read, in code or in a config file. Anything else is refused, and the message
lists the forms that are. It shows how the URL starts and nothing after:

```
The URL starts 'oracle://', which is not read here. A URL is written postgres://host:5432/db
(or postgresql://), mysql://host:3306/db, mariadb://host:3306/db or sqlite://<path to the file>,
with the login in username and password.
```

Java's JDBC URLs - `jdbc:postgresql://`, `jdbc:mysql://`, `jdbc:mariadb://`, `jdbc:sqlite:`,
and the drivers' other forms such as `jdbc:mysql:aurora://` - get a message of their own, which
names the form for that database:

```
The URL is a JDBC URL (jdbc:mysql://...), which is the Java port's form. Here a MySQL URL is
written mysql://host:3306/db, with the login in username and password.
```

`DataSourceConfig::new` is given the dialect, and its checks refuse the same forms, and a URL of
another database than its dialect. There, MariaDB takes `mysql://` too, its driver's scheme, and
PostgreSQL takes a libpq `key=value` string (`host=db dbname=wallet`). A config file has only the
URL to tell the database by: there `mysql://` is MySQL, and a `key=value` string is refused.

The URL's query settings become `data_source_properties`, in order, and are checked as such.
`%XX` escapes are decoded (`application_name=wallet%20service` is `wallet service`); a `+` stays
a `+`. The URL kept is the address alone, and an empty login (`//@host`) is dropped from it.

### Several hosts

On PostgreSQL the URL may name several hosts, as Java's driver and libpq read them. Each is tried
in turn until one connects:

- `postgres://db1:5432,db2:5433/wallet` (or `postgresql://`), in code or in a config file. A
  host written without a port is on 5432.
- a libpq `key=value` string as the URL, in code: `host=db1,db2 port=5432,5433 dbname=wallet`,
  with one port for every host or one for each.
- the `host` and `port` driver settings, `db1,db2`, in place of the URL's (see
  [Driver settings](#driver-settings)).

The app's connections, the migrator's and the distributed jobs' all try them in turn, as libpq
does: each host with its own port and address, its own name for the certificate check
(`sslmode=verify-full`), and its own `.pgpass` line. A host name with several addresses has each
one tried in turn too (`localhost` is often two: `::1` and `127.0.0.1`). The driver's own settings
choose among them: `target_session_attrs=read-write` passes over a server that only reads, and
`load_balance_hosts=random` tries the hosts in a random order.

**When the next host is tried.** As with libpq (measured against libpq 18):

| what happened | what is tried next |
| --- | --- |
| no server reached: the connection refused, no answer within `connect_timeout`, no address found | the host's next address, then the next host |
| a server reached that is starting up, or is not the kind `target_session_attrs` asks for | the next host |
| a server reached, and connecting then failed: a wrong password, no such database, too many clients, no TLS where TLS is required, a certificate that fails the check, the server hanging up | nothing: connecting stops there, and the hosts after it are not tried |

The last row is libpq's rule: those are answers from a server that is up, not signs that it is
down.

When no host connects, the error gives each try's reason, naming each host by its place in the
list (a host's name can be a setting's value, and no value is printed):

```
no database connection: connecting failed on each of the 2 hosts, tried in turn:
host 1 - error connecting to server: Connection refused (os error 111); host 2 - ...
```

and when a server stopped it:

```
no database connection: connecting stopped at host 1: its server was reached but the
connection failed, so the host after it was not tried (as with libpq): host 1 - db error:
FATAL: password authentication failed for user "wallet"
```

**Set `connect_timeout` with several hosts.** It bounds each address's try, as libpq's does, so
a host that takes the connection and never answers is given up on and the next one is tried. It
can be a setting or written in the URL, as libpq reads it: `?connect_timeout=5`, or
`connect_timeout=5` in a `key=value` string. A setting wins. Without it nothing gives up on such
a host: the hosts after it are never tried, and a caller's wait ends at `pool_timeout`.

Two differences from libpq remain, both in the driver (tokio-postgres):

- a port that answers with something that is not PostgreSQL: libpq stops at once; here the try
  waits for `connect_timeout`, then the next host is tried.
- `sslmode=prefer` and a TLS handshake that fails: libpq tries the same server again without TLS;
  here the next host is tried.

Tested on PostgreSQL 17 (`wallet-example/tests/connection_urls.rs`, `tls.rs`,
`pg_environment.rs`): a first host that refuses the connection, one no DNS finds, and one that
never answers (with `connect_timeout` as a setting and in the URL), each followed by a live one,
in each form, for the app and the migrator; a name whose first address never answers or gives no
reply at all, its second address live; a first host without the database (connecting stops
there), and a first address starting up or only reading (the next host is used); the distributed
jobs past a dead first host; every host dead; each host's own certificate name (one that fails
the check stops connecting) and `.pgpass` line; `target_session_attrs` and `load_balance_hosts`
on two servers. The other stop and next-host cases (a wrong password, too many clients, no TLS
where it is required, a server starting up) against a fake server: `ekbatan`'s unit tests.

MySQL and MariaDB take several hosts too, in a `mysql://` or `mariadb://` URL, in code or in a
config file: `mysql://db1:3306,db2:3307/wallet`. A host written without a port is on 3306.
mysql_async, their driver here, reads one host from a URL, so Ekbatan reads the list and gives
mysql_async one host at a time. The app's connections, the migrator's and the distributed jobs'
all try them in turn: each host with its own name for the certificate check
(`sslmode=verify_identity`), and a host name's addresses each tried in turn, each with its own
`connect_timeout`. Set `connect_timeout` here too, for the same reason as above.

**When the next host is tried** on MySQL and MariaDB, as Java's two drivers go when they fail
over (MySQL Connector/J after the first host, MariaDB Connector/J's `sequential:` form; measured
against both):

| what happened | what is tried next |
| --- | --- |
| no server reached: the connection refused, no answer within `connect_timeout`, no address found | the host's next address, then the next host |
| a server reached that failed before it answered the login: it hung up, it is not MySQL, TLS failed or is missing where `sslmode` requires it, a certificate failed the check | the next host |
| a server that says "not now": too many connections, shutting down (SQLSTATE class `08`), MySQL's offline mode | the next host |
| a server that only reads, for a pool that writes (below) | the next host |
| any other answer from the server: a wrong password, no such database | nothing: connecting stops there, and the hosts after it are not tried |

**A server that only reads is passed over** by a pool that writes, when the URL names several
hosts. After connecting, Ekbatan asks `SELECT @@global.read_only, @@global.innodb_read_only`; if
either is on, it closes the connection and tries the next host. So after a failover, when the old
primary has become a replica that only reads, the app finds the new primary wherever it is in the
list. The app's pools, the migrator and the jobs write. A shard's `secondary_config`, a replica,
reads, and takes a server that only reads. The `target_session_attrs` setting, libpq's name as on
PostgreSQL, changes this: `read-write` checks (with one host too), `any` doesn't. A replica's pool
made in code with `ConnectionProvider::from_config` needs `target_session_attrs: any`.

When no host connects, the error gives each try's reason, as on PostgreSQL. When a server stopped
it:

```
no database connection: connecting stopped at host 1: its server was reached but the
connection failed, so the host after it was not tried: host 1 - Server error: `ERROR 1045
(28000): Access denied for user 'wallet'@'10.0.0.7' (using password: YES)'
```

Where Java's drivers differ: Connector/J goes on past any error at the first host, and MariaDB's
plain form (`jdbc:mariadb://h1,h2`) past any error anywhere; both try the whole list again, up to
120 times, and MariaDB's skips hosts that failed lately. Connector/J makes a connection to a later
host read-only (`failOverReadOnly`). Ekbatan stops at a login turned down wherever it is, goes
through the list once per new connection (when no host connects, the caller gets each host's
reason at once, without waiting for `pool_timeout`), checks whether the server only reads instead,
and has no random order (their
`loadbalance:`; `load_balance_hosts` is PostgreSQL's).

Tested on MySQL 8.4 and MariaDB 11.8 (`wallet-example/tests/mysql_hosts.rs`, `tls.rs`): a first
host that refuses the connection, one no DNS finds, and one that never answers, each followed by
a live one, from a YAML and a TOML file and in code, for the app and the migrator; the
distributed jobs past a dead first host; a wrong password, an unknown database, and a refused
host then a wrong password (connecting stops); too many connections, said during the login and
in place of the server's greeting (the next host); a server that only reads, passed over by the
app and the migrator, taken with `target_session_attrs=any` and by a shard's secondary; a name
whose first address never answers, gives no reply, or turns the login down; every host dead; each
host's own certificate name. The other cases against fake servers: `ekbatan`'s unit tests.

### A SQLite file

A SQLite URL names a file, as sqlx and Diesel write it, in code and in a config file alike:
`sqlite://` and the file's path. `sqlite://wallet.db` is `wallet.db` in the working directory, and
`sqlite:///var/lib/wallet/wallet.db` - three slashes, the third the path's own - names it in full.
The file is made the first time it is opened; its folder has to exist (`unable to open database
file` otherwise). Refused, each with the reason:

- `sqlite://:memory:`: an in-memory database lives inside one connection, and Ekbatan opens
  several to one database (its pools' and the migrator's), so each would get an empty one. In
  tests, use a file in a temporary folder;
- a `file:` URI (`sqlite://file:wallet.db?mode=ro`): name the path, and put the settings in
  `data_source_properties`;
- `sqlite:wallet.db`, without `//`, and Java's `jdbc:sqlite:wallet.db`;
- settings after the path in `DataSourceConfig::new`: they go in `data_source_properties`.
  `from_url` and config files read them from the URL, as on the other databases;
- a `username` or `password`: SQLite has no login.

See [SQLite](/reference/dialects/sqlite/).

## The login

**The login goes in `username` and `password`, never in the URL.** A URL gets logged and passed
around, so a URL with a login or a secret in it is refused - in a config file, by `from_url`,
and by the checks every pool and the migrator run, so a URL built in code with
`DataSourceConfig::new` too. Refused, in Java's words:

- a user, a password or both before an `@` (`app:secret@db`). An empty one (`//@db`) is no login;
- a `user` or `password` setting in the query, in any letter case, and the secrets a driver could
  read there (`sslpassword`, `keyPassword`, `trustStorePassword`, `password1` ...). A setting
  with no value carries nothing and is let through.
- the same words in a PostgreSQL `key=value` string given as the URL
  (`host=db user=app password=...`): tokio-postgres reads them as the login, as it reads a URL's;
- the same words where Java's drivers read settings outside the query: MySQL's host settings in
  parentheses (`address=(host=db)(password=...)`), settings after a `;` behind the host or in the
  path, and a URL held inside another (`?tunnel=jdbc:mysql://app:secret@...`).

```
The URL carries the login password (its 'password' setting). Set password instead: a URL is
logged and repeated where user names and secrets must never be. The URL is not repeated here.
```

The error names the setting and never repeats the URL or the value. Several are named in one
message.

Both are optional: leave out `password` for a login that needs none.

### No username

Left out, the driver logs in as the operating-system user the service runs as - on PostgreSQL,
as `PGUSER` when it is set, as libpq does. The app's connections and the migrator's log in as the
same user, and each pool (and the migrator) logs a warning when it starts:

```
WARN No username is configured: the driver logs in as PGUSER, or as the operating-system user
```

Set `username` to log in as anyone else.

SQLite has no login, so there is no warning there either.

**The password is never printed.** `Debug` on a `DataSourceConfig`, or on anything that holds one -
a `ShardingConfig`, a member, a migration target - shows `<redacted>` for the password, for a
password written into the URL by mistake, for **every** value in the URL's query
(`?sslmode=<redacted>`), for **every** value of a PostgreSQL `key=value` connection string given
as the URL (`host=<redacted> password=<redacted>`), for settings written in the host part or
after a `;`, and a `#` part, and for **every** `data_source_properties` value. Only the names
are shown. `tracing::info!("{layout:?}")` is safe to write. No error message repeats a value
either.

## Driver settings

`data_source_properties` are extra settings for the connection, as `(name, value)` text pairs,
by the drivers' own names: Java's `dataSourceProperties`. As in Java and Python, **every name
goes to the driver**, which reads it or refuses it. Ekbatan reads a few names itself. It refuses
only what Java refuses: `user` and `password`, in any letter case, and a blank name. Some
settings a driver reads do nothing here, or can hurt: [Settings to know about](#settings-to-know-about)
says which, as measured.

```yaml
data_source_properties:
  application_name: wallet-service   # Ekbatan's own
  target_session_attrs: read-write   # tokio-postgres's
  keepalives_idle: 30
```

### The drivers' names

| database | read by | names it reads, besides Ekbatan's own below |
| --- | --- | --- |
| PostgreSQL | tokio-postgres, as libpq names them | `host`, `hostaddr`, `port`, `dbname`, `target_session_attrs`, `keepalives`, `keepalives_idle`, `keepalives_interval`, `keepalives_retries`, `tcp_user_timeout`, `sslnegotiation`, `load_balance_hosts`, `channel_binding` |
| MySQL, MariaDB | mysql_async, its URL parameters | `compression`, `tcp_keepalive`, `tcp_nodelay`, `max_allowed_packet`, `prefer_socket`, `secure_auth`, `enable_cleartext_plugin`, `client_found_rows`, `stmt_cache_size`, `wait_timeout`, `require_ssl`, `verify_ca`, `verify_identity`, `built_in_roots`, and its own pool's: `pool_min`, `pool_max`, `inactive_connection_ttl`, `ttl_check_interval`, `conn_ttl`, `abs_conn_ttl`, `abs_conn_ttl_jitter`, `reset_connection` |
| SQLite | SQLite itself: its PRAGMAs | any PRAGMA it knows (`PRAGMA pragma_list` lists them), in any letter case: `mmap_size`, `temp_store`, `page_size`, `auto_vacuum`, `query_only`, `trusted_schema`, ... |

How each one gets there:

- **PostgreSQL**: added to the URL's settings, so tokio-postgres reads them as libpq reads a URL's.
  A property replaces the URL's setting of the same name. That holds for `host`, `hostaddr` and
  `port` too, where tokio-postgres alone would add a second host after the URL's: given one, the
  URL's own is not used. `host` may list several hosts, `db1,db2`, as libpq's does: each is
  tried in turn (see [Several hosts](#several-hosts)).
- **MySQL and MariaDB**: added to the URL as mysql_async's parameters
  (`mysql://host/db?compression=true`). A property wins over the URL's. They are read together,
  as mysql_async reads them.
- **SQLite**: each runs as `PRAGMA name = 'value'` on every new connection, after `busy_timeout`
  and before Ekbatan's `journal_mode`, `foreign_keys`, `synchronous` and `cache_size`.
  `page_size`, `encoding` and `auto_vacuum` run first, in that order, so they shape a new file:
  SQLite takes them only before the file is first written. SQLite checks few values: most
  PRAGMAs quietly ignore one they can't use (`locking_mode=sometimes`); a value it refuses fails
  the connection, naming the PRAGMA. The value goes quoted, which SQLite reads as a number or a
  keyword where the PRAGMA wants one.

### Ekbatan's own names

Ekbatan reads these itself, as it always has.

**PostgreSQL** (`POSTGRES_PROPERTIES`):

| name | what it does |
| --- | --- |
| `sslmode` | `disable`, `allow`, `prefer` (the default), `require`, `verify-ca`, `verify-full` |
| `sslrootcert` | a CA certificate file to trust; with it, it is the only one trusted, as with libpq |
| `sslcert`, `sslkey` | a client certificate and its key, for a certificate login |
| `statement-cache-capacity` | `0` turns off each connection's cache of prepared statements; any other number leaves it on (it has no size limit) |
| `application_name` | the name the server shows for the session |
| `options` | settings sent when the session starts, as libpq's: `-c statement_timeout=5000 -c search_path=wallet`. A `TimeZone` here is overridden: each session is in UTC - see [Always UTC](/reference/multi-database/#always-utc) |
| `connect_timeout` | the most seconds one connect may take - TCP, TLS and the login together. `0` or none: no limit. With several hosts, or a host name with several addresses, it bounds each address's try. On PostgreSQL it can be written in the URL too (a setting wins) |

**MySQL and MariaDB** (`MYSQL_PROPERTIES`):

| name | what it does |
| --- | --- |
| `sslmode` | `disabled`, `preferred` (the default), `required`, `verify_ca`, `verify_identity` - any letter case. Or mysql_async's own `require_ssl`, `verify_ca`, `verify_identity` instead - not both (see [TLS](#tls)) |
| `sslca` | a CA certificate file to trust, beside the built-in ones |
| `sslcert`, `sslkey` | a client certificate and its key |
| `charset`, `collation` | the session's character set and collation |
| `statement-cache-capacity` | as above |
| `socket` | a Unix socket path, instead of host and port |
| `timezone` | the session's `time_zone`. Each session is set to `+00:00` (UTC) unless told otherwise; leave it - see [Always UTC](/reference/multi-database/#always-utc) |
| `init_command` | one SQL statement run on every new connection, after the settings above: `SET SESSION wait_timeout = 600` |
| `connect_timeout` | as above |
| `target_session_attrs` | `read-write`: pass over a server that only reads; `any`: don't. Left out, a pool that writes checks when the URL names several hosts, a replica's doesn't - see [Several hosts](#several-hosts) |

**SQLite** (`SQLITE_PROPERTIES`), each set on every new connection, its name in any letter case:

| name | what it does |
| --- | --- |
| `busy_timeout` | how many milliseconds a write waits for another before `database is locked`. **5000** unless set |
| `journal_mode` | `delete`, `truncate`, `persist`, `memory`, `wal`, `off` - any letter case. **`wal`** unless set: readers go on while a write runs |
| `synchronous` | `off`, `normal`, `full`, `extra`, or `0` to `3`. SQLite's own unless set |
| `foreign_keys` | `true` or `false` (`on`/`off`, `1`/`0`, `yes`/`no`). **On** unless set, so SQLite checks your `FOREIGN KEY`s |
| `cache_size` | SQLite's page cache: a number of pages, or of KiB when negative. SQLite's own unless set |
| `statement-cache-capacity` | as above (not a PRAGMA: written as here) |

### Settings to know about

Each goes to the driver; until 2026-12-13 Ekbatan refused them. What each does here was measured
where it shows, on PostgreSQL 17, MySQL 8.4, MariaDB 11.8 and SQLite 3.54
(`wallet-example/tests/driver_properties.rs` and `tls.rs`), for the app's connections and the
migrator's alike; the rest is the driver's own word.

| database | name | what it does here |
| --- | --- | --- |
| PostgreSQL | `host`, `hostaddr`, `port`, `dbname` | the server and database to reach, each replacing the URL's. The URL a log shows is then not where the app connects |
| PostgreSQL | `channel_binding` | **`require` refuses every login**: tokio-postgres binds no login over the TLS Ekbatan gives it (tokio-postgres-rustls) - psql binds on the same server - and Ekbatan's message says so. `prefer`, the default, and `disable` change nothing. To make sure of the server, use `sslmode=verify-full` |
| MySQL, MariaDB | `pool_min`, `pool_max`, `inactive_connection_ttl`, `ttl_check_interval`, `conn_ttl`, `abs_conn_ttl`, `abs_conn_ttl_jitter`, `reset_connection` | **nothing**: they set mysql_async's own pool, and Ekbatan's pool is its own. With `pool_min: 0` and `pool_max: 1`, three connections were held at once; with every timer at 1 second and `reset_connection` on, a connection left idle past them all was the same connection, its session variables kept. mysql_async still checks them: it refuses a `pool_max` below its `pool_min` (10 unless set). Set `maximum_pool_size`, `minimum_idle` and `idle_timeout` |
| MySQL, MariaDB | `wait_timeout` | **nothing**: only mysql_async's own pool reads it. The server's `wait_timeout` stays as it was (28800 on both). To change the server's: `init_command: SET SESSION wait_timeout = 600` |
| MySQL, MariaDB | `stmt_cache_size` | **brings back "Unknown prepared statement handler"**: it wins over Ekbatan's `0`, and mysql_async then closes the statements past its cache while Diesel's own cache still holds them. With `2`, the first statement failed once a connection had run three. Leave it out; `statement-cache-capacity` sets Diesel's cache |
| MySQL, MariaDB | `require_ssl`, `verify_ca`, `verify_identity` | **TLS as mysql_async reads it, instead of `sslmode`**: TLS only with `require_ssl=true`. Ekbatan's default, `preferred`, then no longer applies: `require_ssl=false`, or `verify_ca` without `require_ssl`, connects without TLS. See [TLS](#tls) |
| MySQL, MariaDB | `built_in_roots` | `false`: only `sslca` is trusted, not the built-in CAs (mysql_async's word: no test server here has a certificate from a built-in CA). Goes with `sslmode` or with mysql_async's own switches |
| SQLite | `defer_foreign_keys` | **nothing**: SQLite turns it off at the end of every transaction, the PRAGMA's own too, so a new connection has it off. Declare the foreign key `DEFERRABLE INITIALLY DEFERRED`, or run the PRAGMA inside your transaction |
| SQLite | `read_uncommitted` | **nothing**: it works only on SQLite's shared cache, which Ekbatan never opens |
| SQLite | `empty_result_callbacks` | **nothing**: it changes only `sqlite3_exec`'s callbacks, which Ekbatan never passes |
| SQLite | `full_column_names` | **breaks rows read by column name**: a column selected by name comes back as `table.column` ("Column `seen` was not present in query"). The distributed jobs' summary by task fails so (3 of db-scheduler's 267 cases on SQLite). `SELECT *`, `AS` names and Diesel's typed queries are not affected. Leave it off |
| SQLite | `schema_version` | **can corrupt the file**: it is written into the file's header on every new connection. SQLite uses it to notice a schema change: set back, it hides the migrations' changes from connections already open, and SQLite warns that this can corrupt the file. Leave it off |
| SQLite | `temp_store_directory` | a setting the whole process shares, changed again by each new connection while others are open, which SQLite says is not safe; SQLite has deprecated it. A folder that doesn't exist fails the connection. The `SQLITE_TMPDIR` environment variable does the same safely |
| SQLite | a PRAGMA that only reports: `table_info`, `integrity_check`, `pragma_list`, ... | runs on every new connection, its report unread. `integrity_check` reads the whole file each time, and reads the quoted value as a table's name: `1` is refused |

### The rules

- **Names are exactly as the driver reads them**, letter case included, except SQLite's: SQLite
  reads a PRAGMA's name in any letter case (`Cache_Size`), so Ekbatan does. A Java driver's name
  is refused by the driver: Java's `ApplicationName` is `application_name` here, Connector/J's
  `sessionVariables` is `init_command`.
- **Refused, as in Java**: `user` and `password`, in any letter case - they would quietly win over
  the login; set `username` and `password` - and a blank name. No other name is read as the login:
  tokio-postgres reads `user` and `password`, mysql_async no login among its settings.
- **A name or a value the driver can't read** is refused when the config is checked - on
  PostgreSQL, MySQL and MariaDB the driver itself is asked, as it will read them (tokio-postgres
  about each setting, mysql_async about all of them at once, since it reads some against each
  other) - naming the setting, never the value. On SQLite, a name SQLite doesn't know is
  refused, since SQLite would skip it in silence; SQLite reads the value as each connection
  opens.
- **A config file's `true` and `false`** are written as the driver reads them: `1` and `0` on
  PostgreSQL, as libpq writes them (`keepalives: false`), `true` and `false` on the others.
- **Where Ekbatan sets something itself, a setting given wins**: `client_found_rows=false` over
  Ekbatan's `true` (MySQL, MariaDB: Ekbatan counts the rows an `UPDATE` finds, not only those it
  changes, as PostgreSQL does, for its distributed jobs), `stmt_cache_size` over Ekbatan's `0`,
  `prefer_socket` beside `socket`, and on PostgreSQL `host`, `hostaddr`, `port` and `dbname` over
  the URL's. Two settings that would replace each other are refused: `sslmode` with mysql_async's
  `require_ssl`, `verify_ca` or `verify_identity`.
- **The migrator's connection and the distributed jobs' read them too**: they are opened by the
  same code from the same config, so `target_session_attrs`, `compression` or a PRAGMA apply to
  them as to the app's.
- **Every value is treated as a secret** and never printed: not in `Debug`, not in an error, not
  even where the driver's own message would repeat it (mysql_async's and SQLite's do). Ekbatan's
  message names the setting only.

## PostgreSQL's environment and `.pgpass`

On PostgreSQL, what the config leaves out is read from libpq's environment variables, as psql
reads them, for the app's connections and the migrator's alike: both are made by the same code.

| variable | used for |
| --- | --- |
| `PGUSER` | the user, when `username` is left out |
| `PGPASSWORD` | the password, when `password` is left out |
| `PGPASSFILE`, else `~/.pgpass` | then the password from that file: the first `host:port:database:user:password` line that matches, `*` matching anything; with several hosts, each host's own line. On Linux, a file that others can read is ignored |
| `PGSSLMODE` | `sslmode`, when neither a property nor the URL sets it |
| `PGSSLROOTCERT`, `PGSSLCERT`, `PGSSLKEY` | `sslrootcert`, `sslcert`, `sslkey`, when neither a property nor the URL sets them |
| `PGAPPNAME` | `application_name`, when not set |
| `PGOPTIONS` | `options`, sent before the URL's and the property's (a later `-c` wins) |
| `PGHOST`, `PGPORT`, `PGHOSTADDR`, `PGDATABASE` | the parts the URL leaves out |

The config and the URL always win. MySQL and MariaDB read no environment.

## Connection age

`max_lifetime` is how old a connection may get: once it is that old, the pool closes it and
opens a fresh one. Left out, it is 30 minutes, as in Java's HikariCP.

A connection that has reached it is never lent again, as in HikariCP: the check before lending
looks at its age first, without asking the database. One in use at that age is closed once it is
given back, never in the middle of a query. An unused one is thrown away when it would be lent,
or at the pool's clean-up every 30 seconds, whichever comes first.

Set it shorter than any limit your database or the network puts on a connection's age (a proxy,
a firewall or a load balancer that cuts connections after a fixed time) by a few seconds plus the
longest your code holds a connection, since one in use is closed only once it is given back.
Then connections are replaced between uses, instead of being cut in the middle of a query.

Each connection is closed at its own age, with nothing taken off at random, so connections
opened together are replaced together. (HikariCP takes up to a quarter off each one, so they
spread out.)

Zero is refused: bb8 can't take it, and pools disagree on what it means - no limit in HikariCP, a
new connection on every use in Python's SQLAlchemy. For practically no limit, write a long one,
such as `P30D`. Any duration above zero is taken: HikariCP's 30-second minimum is HikariCP's,
and no HikariCP runs here.

Tested on PostgreSQL, MySQL, MariaDB and SQLite (`wallet-example/tests/max_lifetime.rs`), with a
1-second `max_lifetime`: a connection held past it is closed when it is given back; one that
passes it unused is not lent again, before the pool's clean-up and even if it was given back
within the last half second; left out, a connection held as long is kept.

## Leak detection

With `leak_detection_threshold` set, a connection held longer than that is reported, as HikariCP
reports it: one warning, with where the connection was taken, and an INFO line if it is given
back later.

```
WARN Connection leak detection triggered: a connection taken 2s ago (leak_detection_threshold)
     has not been given back to the pool. It was taken here:
        ...
INFO A connection reported as leaked was given back to the pool after 2.6s (unleaked)
```

Nothing is closed or taken back: the report only shows where to look. Where it was taken comes
from a backtrace captured each time a connection is lent, only while this is on: it names the
functions, and the files and lines too when the binary has debug info.

Any duration works, and zero is off. Keep it longer than your slowest normal query, or normal work
is reported as a leak: set it in development and tests, or in production at a few times the
longest a connection should be held. Ekbatan for Java refuses less than 2 seconds, because HikariCP
turns the alarm off below that; no HikariCP runs here.

## TLS

SQLite is a file, with no network, so this section is about the other three.

Connections are encrypted with [rustls](https://github.com/rustls/rustls). There is no OpenSSL to
install. The trusted certificate authorities are Mozilla's list, built into the binary; the
operating system's own store is **not** read. To trust another CA - a company CA, or a cloud
provider's - name its file in `sslrootcert` (PostgreSQL) or `sslca` (MySQL, MariaDB). On
PostgreSQL it is then the only one trusted, as with libpq; on MySQL and MariaDB it is trusted
beside the built-in ones.

**By default TLS is used when the server offers it, and the certificate is not checked**
(`prefer` / `preferred`). That stops someone reading the traffic, but not someone pretending to
be the server. To check the certificate and the host name:

```rust
// PostgreSQL
config.data_source_properties = vec![
    ("sslmode".to_owned(), "verify-full".to_owned()),
    ("sslrootcert".to_owned(), "/run/secrets/db/ca.pem".to_owned()),
];
// MySQL and MariaDB
config.data_source_properties = vec![
    ("sslmode".to_owned(), "verify_identity".to_owned()),
    ("sslca".to_owned(), "/run/secrets/db/ca.pem".to_owned()),
];
```

**`sslmode`, `sslrootcert`, `sslcert` and `sslkey` can also be written into a PostgreSQL URL**
(`postgres://host/db?sslmode=verify-full`), as libpq reads them, and a property wins over them.

**`sslnegotiation=direct`** (PostgreSQL 17): TLS from the first byte, without first asking the
server for it. It needs `sslmode` `require` or stricter; tokio-postgres refuses it with `prefer`.
Ekbatan names the protocol in the TLS handshake (ALPN `postgresql`), as libpq 17 does, which
PostgreSQL 17 asks of a direct connection.

**Channel binding is not available**: with `channel_binding=require`, every login is refused, as
tokio-postgres binds none over the TLS Ekbatan gives it (see
[Settings to know about](#settings-to-know-about)).

**MySQL and MariaDB: `sslmode`, or mysql_async's own switches.** Instead of `sslmode`, TLS can be
set by mysql_async's `require_ssl`, `verify_ca` and `verify_identity`, read as mysql_async reads
them: TLS only with `require_ssl=true`; the chain and the host name are then checked, against the
built-in CAs and `sslca`, unless `verify_ca=false` or `verify_identity=false`. Ekbatan's
`preferred` default does not apply then: `require_ssl=false`, or `verify_ca` alone, connects
without TLS. `sslca`, `sslcert`, `sslkey` and `built_in_roots` go with either way; `sslmode` with
one of the three switches is refused, since each would replace the other.

**On MySQL and MariaDB, the host name is always checked** when the certificate is:
`verify_identity=false` and `sslmode=verify_ca` mean to check the chain alone, but mysql_async
0.37 skips the name check only for an error rustls 0.23.46 no longer gives. A certificate without
the host's name is refused, even with its CA trusted (measured on MySQL 8.4, whose own certificate
names no host).

**Migrations use the same settings.** They run on a connection of their own, made by the same
code from the same `DataSourceConfig`, and each setting means the same there.

Tested on the three databases (`wallet-example/tests/tls.rs`), for the app's connections and the
migrations' alike: password logins over TLS 1.3 on MySQL 8.4 and MariaDB 11.8, and mysql_async's
own switches. On PostgreSQL with TLS on, `require`, `prefer` and `allow` encrypt; `verify-full`
refuses a self-signed certificate; `require` with an `sslrootcert` checks the chain; an `sslmode`
in the URL counts, `verify-full` too; with several hosts, `verify-full` checks each host's own
name; `sslnegotiation=direct` encrypts from the first byte; and `channel_binding=require` is
refused. Without TLS, `require` is refused. No password appears in any error.

### MySQL 8.4 and logins without TLS

MySQL 8.4's default login method, `caching_sha2_password`, sends a password in one of two ways:
over TLS, or encrypted with the server's RSA key. So:

- **With TLS on** (the default, `preferred`), a password login works, as MySQL 8.4 sets up TLS
  for itself.
- **With `sslmode=disabled`**, a password login works too, for the app's connections and the
  migrations' alike, even before the server has seen the password (a new user, or after the
  server restarts): the driver asks the server for its key and sends the password encrypted
  with it. It always does this; no setting turns it off. Java's MySQL drivers do it only with
  `allowPublicKeyRetrieval=true`, because on an unencrypted connection a fake server can hand
  over its own key and read the password.

Keep TLS on for MySQL, and check the certificate (`verify_identity`) where someone could sit
between the service and the database. MariaDB's default login method does not use the key.

## The pool itself: `ConnectionProvider`

`ConnectionProvider::from_config(&config)` builds one pool from one `DataSourceConfig`. A
`DatabaseRegistry` builds these for each shard's `primary_config` and `secondary_config`; build the
others (`lock_config`, `jobs_config`) yourself:

```rust
let member = layout.member(layout.default_shard).expect("the default shard is configured");
let lock_pool = ConnectionProvider::from_config(
    member.config_for("lock_config").unwrap_or(member.primary_config()),
)?;
let locks = SqlKeyedLockProvider::new(lock_pool);
```

| | |
| --- | --- |
| `db()` | statements that each borrow a connection only while they run |
| `acquire().await` | one connection, held until it is dropped (back to the pool) |
| `connection.evict()` | close that connection instead of returning it, when its session is in doubt |
| `size()`, `idle()` | connections open now, and how many of them are free |
| `close().await` | close every connection; nothing can be borrowed after |
| `dialect()` | the pool's dialect |

Cloning a `ConnectionProvider` is cheap and shares the same pool. Its `Debug` shows the dialect
and the counts, never the login.

`from_config` runs the checks above and returns `Error::Config` naming the field, never the
URL's, the login's or a setting's value (a pool size is shown:
`minimum_idle (5) can't exceed maximum_pool_size (2)`). A `DataSourceConfig` read from a config file has been checked once already, when the file
was read.

Made from code that is not async, a pool lives on the blocking API's own runtime - see
[Blocking and async](/reference/runtime/blocking-and-async/).

## How migrations connect

The migrator connects with the same `DataSourceConfig`: the same URL, login and driver settings,
TLS, `connect_timeout`, `options` and `init_command` included, and on PostgreSQL the same
environment and `.pgpass`, on one connection (two on PostgreSQL with the default lock: one holds
the lock, the other runs the files), closed when it is done. It runs the same
checks first, and warns the same way when no username is set. See
[Migrations](/reference/migrations/).

## See also

- [Config files](/reference/config-files/) - the same settings, read from YAML, TOML or JSON
  with Java's key names, but `url` for the URL
- [Sharding](/reference/sharding/) - where each `DataSourceConfig` sits in the layout
- [MySQL](/reference/dialects/mysql/) · [MariaDB](/reference/dialects/mariadb/) ·
  [PostgreSQL](/reference/dialects/postgresql/) · [SQLite](/reference/dialects/sqlite/)
