# Connecting

DataSourceConfig: URLs, logins, pools, driver settings, and TLS. One DataSourceConfig describes how to reach one database and how big its pool may grow.

Every entry of a shard member's `configs` - `primaryConfig`, `secondaryConfig`, `jobsConfig`,
`lockConfig` or any name you add - is one `DataSourceConfig`. The pools, the migrator and the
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
    connection_timeout: Some(Duration::from_secs(5)),
    data_source_properties: vec![("application_name".to_owned(), "wallet-service".to_owned())],
    ..DataSourceConfig::new(Dialect::Postgres, "postgres://db:5432/wallet", 20)
};
```

`DataSourceConfig::new(dialect, url, maximum_pool_size)` sets what every pool needs; the rest
start empty and keep the pool's defaults.

| field | default | what it is |
| --- | --- | --- |
| `dialect` | - | `Dialect::Postgres`, `Dialect::MySql`, `Dialect::MariaDb` or `Dialect::Sqlite` |
| `url` | - | `postgres://host:port/database`, or `mysql://host:port/database` for MySQL **and** MariaDB. One host; no login and no secret in it. For SQLite, `jdbc:sqlite:<path>` - see [A SQLite file](#a-sqlite-file) |
| `username` | `None` | the user to log in as. A blank one is refused. Left out, see [No username](#no-username). SQLite has no login: refused there |
| `password` | `None` | the login password. Leave it out for a login that has none, and on SQLite |
| `maximum_pool_size` | - (10 in a config file) | the most connections the pool opens. At least 1 |
| `minimum_idle` | `None`: 0 | connections kept open even while unused. Not above `maximum_pool_size` |
| `idle_timeout` | `None`: 10 minutes | how long an unused connection stays open |
| `connection_timeout` | `None`: 30 seconds | how long a caller waits for a free connection before failing |
| `data_source_properties` | empty | extra driver settings, by the driver's own names. See [Driver settings](#driver-settings) |
| `leak_detection_threshold` | `None`: off | how long a connection may be held before it is reported as leaked: 0 (off) or at least 2 seconds. See [Leak detection](#leak-detection) |

The defaults in the table are the pool's. Two more rules apply and cannot be changed here. A
connection is closed after 30 minutes however busy it is. And a connection is checked before it
is handed out, the way Java's HikariCP does it:

- one its driver knows is broken - closed, or left mid-command by a query cut off halfway (a
  timeout) - is thrown away, without asking the database. The same check runs when a connection
  comes back;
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

### From a JDBC URL

A config file gives the URL in Ekbatan for Java's form, and `from_jdbc_url` reads it in code too:

```rust
let config = DataSourceConfig::from_jdbc_url(
    "jdbc:mariadb://db:3306/wallet?charset=utf8mb4",
    20, // maximum_pool_size
)?;
// config.dialect == Dialect::MariaDb
// config.url == "mysql://db:3306/wallet"
// config.data_source_properties == [("charset", "utf8mb4")]
```

| URL starts with | dialect |
| --- | --- |
| `jdbc:postgresql://`, `postgres://`, `postgresql://` | `Postgres` |
| `jdbc:mysql://`, `mysql://` | `MySql` |
| `jdbc:mariadb://`, `mariadb://` | `MariaDb` |
| `jdbc:sqlite:` | `Sqlite` |

Anything else is refused: PostgreSQL, MySQL, MariaDB and SQLite are the only databases. The
message tells two mistakes apart, as Java's does: a URL that names another database ("The URL
names 'oracle', which Ekbatan does not support"), and one nothing can be read from ("Cannot
determine the database dialect"). A Java driver's other forms - `jdbc:mysql:aurora://`,
`jdbc:mariadb:sequential://`, `jdbc:postgresql:database` with no host - are refused by name,
with the form that is read.

**One host.** A URL with several (`jdbc:postgresql://h1:5432,h2:5432/wallet`) is refused: there is
no failover between hosts, and the migrator's driver reads only one.

The URL's query settings become `data_source_properties`, in order, and are checked as such.
`%XX` escapes are decoded (`application_name=wallet%20service` is `wallet service`); a `+` stays
a `+`. The URL kept is the address alone, and an empty login (`//@host`) is dropped from it.

### A SQLite file

A SQLite URL names a file, as the SQLite JDBC driver and Flyway write it, in code and in a
config file alike: `jdbc:sqlite:wallet.db` is `wallet.db` in the working directory, and
`jdbc:sqlite:/var/lib/wallet/wallet.db` names it in full. The file is made the first time it is
opened; its folder has to exist (`unable to open database file` otherwise). Refused, each with
the reason:

- `jdbc:sqlite::memory:`: an in-memory database lives inside one connection, and Ekbatan opens
  several to one database (its pools' and the migrator's), so each would get an empty one. In
  tests, use a file in a temporary folder;
- a `file:` URI (`jdbc:sqlite:file:wallet.db?mode=ro`): name the path, and put the settings in
  `data_source_properties`;
- `sqlite://...`, without `jdbc:`;
- settings after the path in `DataSourceConfig::new`: they go in `data_source_properties`.
  `from_jdbc_url` and config files read them from the URL, as on the other databases;
- a `username` or `password`: SQLite has no login.

See [SQLite](/reference/dialects/sqlite/).

## The login

**The login goes in `username` and `password`, never in the URL.** A URL gets logged and passed
around, so a URL with a login or a secret in it is refused - in a config file, by
`from_jdbc_url`, and by the checks every pool and the migrator run, so a URL built in code with
`DataSourceConfig::new` too. Refused, in Java's words:

- a user, a password or both before an `@` (`app:secret@db`). An empty one (`//@db`) is no login;
- a `user` or `password` setting in the query, in any letter case, and the secrets a driver could
  read there (`sslpassword`, `keyPassword`, `trustStorePassword`, `password1` ...). A setting
  with no value carries nothing and is let through.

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
(`?sslmode=<redacted>`), and for **every** `data_source_properties` value. Only the names are
shown. `tracing::info!("{layout:?}")` is safe to write. No error message repeats a value either.

## Driver settings

`data_source_properties` are extra settings for the connection, as `(name, value)` text pairs,
by the names below. Only those names are accepted; anything else is refused with the list of
names that are.

**PostgreSQL** (`POSTGRES_PROPERTIES`):

| name | what it does |
| --- | --- |
| `sslmode` | `disable`, `allow`, `prefer` (the default), `require`, `verify-ca`, `verify-full` |
| `sslrootcert` | a CA certificate file to trust, beside the built-in ones |
| `sslcert`, `sslkey` | a client certificate and its key, for a certificate login |
| `statement-cache-capacity` | `0` turns off each connection's cache of prepared statements; any other number leaves it on (it has no size limit) |
| `application_name` | the name the server shows for the session |
| `options` | settings sent when the session starts, as libpq's: `-c statement_timeout=5000 -c search_path=wallet`. A `TimeZone` here is overridden: each session is in UTC - see [Always UTC](/reference/multi-database/#always-utc) |
| `connect_timeout` | the most seconds one connect may take - TCP, TLS and the login together. `0` or none: no limit |

**MySQL and MariaDB** (`MYSQL_PROPERTIES`):

| name | what it does |
| --- | --- |
| `sslmode` | `disabled`, `preferred` (the default), `required`, `verify_ca`, `verify_identity` - any letter case |
| `sslca` | a CA certificate file to trust |
| `sslcert`, `sslkey` | a client certificate and its key |
| `charset`, `collation` | the session's character set and collation |
| `statement-cache-capacity` | as above |
| `socket` | a Unix socket path, instead of host and port |
| `timezone` | the session's `time_zone`. Each session is set to `+00:00` (UTC) unless told otherwise; leave it - see [Always UTC](/reference/multi-database/#always-utc) |
| `init_command` | one SQL statement run on every new connection, after the settings above: `SET SESSION wait_timeout = 600` |
| `connect_timeout` | as above |

**SQLite** (`SQLITE_PROPERTIES`), each set on every new connection:

| name | what it does |
| --- | --- |
| `busy_timeout` | how many milliseconds a write waits for another before `database is locked`. **5000** unless set |
| `journal_mode` | `delete`, `truncate`, `persist`, `memory`, `wal`, `off` - any letter case. **`wal`** unless set: readers go on while a write runs |
| `synchronous` | `off`, `normal`, `full`, `extra`, or `0` to `3`. SQLite's own unless set |
| `foreign_keys` | `true` or `false` (`on`/`off`, `1`/`0`, `yes`/`no`). **On** unless set, so SQLite checks your `FOREIGN KEY`s |
| `cache_size` | SQLite's page cache: a number of pages, or of KiB when negative. SQLite's own unless set |
| `statement-cache-capacity` | as above |

The rules:

- **Names are exactly as written above.** A name from a Java driver is refused, with the list:
  Java's `ApplicationName` is `application_name` here.
- **`user` and `password` are refused**, in any letter case. They would quietly win over
  `username` and `password`; set those instead.
- **A value that does not parse** (`sslmode=sometimes`, `journal_mode=fast`, a cache size or a
  `connect_timeout` that is not a whole number) is refused, naming the setting and not the value.
- **The migrator's connection reads them too**, each meaning the same: `options` and
  `init_command` shape its session, `connect_timeout` bounds its connect, and SQLite's settings
  are set on it as on the app's.
- **Every value is treated as a secret** and never printed, so a key path or anything else
  sensitive is safe here.

## PostgreSQL's environment and `.pgpass`

On PostgreSQL, what the config leaves out is read from libpq's environment variables, as psql
reads them, for the app's connections and the migrator's alike: both are made by the same code.

| variable | used for |
| --- | --- |
| `PGUSER` | the user, when `username` is left out |
| `PGPASSWORD` | the password, when `password` is left out |
| `PGPASSFILE`, else `~/.pgpass` | then the password from that file: the first `host:port:database:user:password` line that matches, `*` matching anything. On Linux, a file that others can read is ignored |
| `PGSSLMODE` | `sslmode`, when neither a property nor the URL sets it |
| `PGSSLROOTCERT`, `PGSSLCERT`, `PGSSLKEY` | `sslrootcert`, `sslcert`, `sslkey`, when not set as properties |
| `PGAPPNAME` | `application_name`, when not set |
| `PGOPTIONS` | `options`, sent before the URL's and the property's (a later `-c` wins) |
| `PGHOST`, `PGPORT`, `PGHOSTADDR`, `PGDATABASE` | the parts the URL leaves out |

The config and the URL always win. MySQL and MariaDB read no environment.

## Leak detection

With `leak_detection_threshold` set, a connection held longer than that is reported, as HikariCP
reports it: one warning, with where the connection was taken, and an INFO line if it is given
back later.

```
WARN Connection leak detection triggered: a connection taken 2s ago (leakDetectionThreshold)
     has not been given back to the pool. It was taken here:
        ...
INFO A connection reported as leaked was given back to the pool after 2.6s (unleaked)
```

Nothing is closed or taken back: the report only shows where to look. Where it was taken comes
from a backtrace captured each time a connection is lent, only while this is on: it names the
functions, and the files and lines too when the binary has debug info. Set it in development and
tests, or in production at a few times the longest a connection should be held.

## TLS

SQLite is a file, with no network, so this section is about the other three.

Connections are encrypted with [rustls](https://github.com/rustls/rustls). There is no OpenSSL to
install. The trusted certificate authorities are Mozilla's list, built into the binary; the
operating system's own store is **not** read. To trust another CA - a company CA, or a cloud
provider's - name its file in `sslrootcert` (PostgreSQL) or `sslca` (MySQL, MariaDB); it is
trusted beside the built-in ones.

**By default TLS is used when the server offers it, and the certificate is not checked**
(`prefer` / `preferred`). That stops someone reading the traffic, but not someone pretending to
be the server. To check the certificate and the host name:

```rust
// PostgreSQL
data_source_properties: vec![
    ("sslmode".to_owned(), "verify-full".to_owned()),
    ("sslrootcert".to_owned(), "/run/secrets/db/ca.pem".to_owned()),
],
// MySQL and MariaDB
data_source_properties: vec![
    ("sslmode".to_owned(), "verify_identity".to_owned()),
    ("sslca".to_owned(), "/run/secrets/db/ca.pem".to_owned()),
],
```

**`sslmode` can also be written into a PostgreSQL URL** (`postgres://host/db?sslmode=require`),
and a property wins over it. Only `disable`, `prefer` and `require` are read there; a URL with
another value is refused, so set the others as a property.

**Migrations use the same settings.** They run on a connection of their own, made from the same
`DataSourceConfig`, and each setting means the same there. There is one difference, on MySQL 8.4
with TLS off; see below.

Tested on the three databases (`wallet-example/tests/tls.rs`), for the app's connections and the
migrations' alike: password logins over TLS 1.3 on MySQL 8.4 and MariaDB 11.8. On PostgreSQL with
TLS on, `require`, `prefer` and `allow` encrypt; `verify-full` refuses a self-signed certificate;
`require` with an `sslrootcert` checks the chain; and an `sslmode` in the URL counts. Without TLS,
`require` is refused. No password appears in any error.

### MySQL 8.4 and logins without TLS

MySQL 8.4's default login method, `caching_sha2_password`, sends a password in one of two ways:
over TLS, or encrypted with the server's RSA key. So:

- **With TLS on** (the default, `preferred`), a password login works, as MySQL 8.4 sets up TLS
  for itself.
- **With `sslmode=disabled`**, a password login works too: the driver asks the server for its
  key and sends the password encrypted with it. It always does this; no setting turns it off.
  Java's MySQL drivers do it only with `allowPublicKeyRetrieval=true`, because on an unencrypted
  connection a fake server can hand over its own key and read the password.

- **Migrations, with `sslmode=disabled`**, do not take the key, as Java's drivers by default:
  their login is refused ("RSA auth backend disabled") until the server has seen the password
  once. Any TLS login with that user, or one through the app's connections, does that; a server
  restart forgets it. So with TLS off, migrations can fail at the first start after a restart.

Keep TLS on for MySQL, and check the certificate (`verify_identity`) where someone could sit
between the service and the database. MariaDB's default login method does not use the key.

## The pool itself: `ConnectionProvider`

`ConnectionProvider::from_config(&config)` builds one pool from one `DataSourceConfig`. A
`DatabaseRegistry` builds these for each shard's `primaryConfig` and `secondaryConfig`; build the
others (`lockConfig`, `jobsConfig`) yourself:

```rust
let member = layout.member(layout.default_shard).expect("the default shard is configured");
let lock_pool = ConnectionProvider::from_config(
    member.config_for("lockConfig").unwrap_or(member.primary_config()),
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
value. A `DataSourceConfig` read from a config file has been checked once already, when the file
was read.

Made from code that is not async, a pool lives on the blocking API's own runtime - see
[Blocking and async](/reference/runtime/blocking-and-async/).

## How migrations connect

The migrator connects with the same `DataSourceConfig`: the same URL, login and driver settings,
TLS, `connect_timeout`, `options` and `init_command` included, and on PostgreSQL the same
environment and `.pgpass`, on one connection that it closes when it is done. It runs the same
checks first, and warns the same way when no username is set. See
[Migrations](/reference/migrations/).

## See also

- [Config files](/reference/config-files/) - the same settings, read from YAML, TOML or JSON
  with Java's key names
- [Sharding](/reference/sharding/) - where each `DataSourceConfig` sits in the layout
- [MySQL](/reference/dialects/mysql/) · [MariaDB](/reference/dialects/mariadb/) ·
  [PostgreSQL](/reference/dialects/postgresql/) · [SQLite](/reference/dialects/sqlite/)
