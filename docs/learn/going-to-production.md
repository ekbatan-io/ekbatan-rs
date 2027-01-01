# Going to production

Migrations at deploy, TLS, pools, shutdown, what to watch in traces and metrics, and what ekbatan does not do for you yet.

## First, the one way to use this wrongly

If you read one thing on this page, read this: **never call `ekbatan::blocking` from async
code.** In an axum handler, or anything else running on tokio, a blocking call holds a runtime
thread until the database answers. On the multi-threaded runtime that slows every request that
was going to run on that thread; on a single-threaded runtime it panics. Nothing catches it at
compile time.

Use `ekbatan::aio` in async code, and the blocking API only where there is no async code at
all. [Blocking or async?](/learn/blocking-or-async/) has the whole rule.

## Count your connections

Each running copy of your service opens its own pools. With the wiring from
[Wiring a service](/learn/wiring-a-service/), one copy opens up to:

```
for every shard:          primary_config.maximum_pool_size
on the default shard:   + jobs_config.maximum_pool_size + lock_config.maximum_pool_size
```

The examples use 20 + 5 + 30 = 55 on a single database. Three replicas make that 165, against
the default shard's `max_connections`. **Size per copy, then multiply by the number of copies**
before you compare with what the database allows. A pool opens connections only as they are
needed, so you may not see the total until the first busy hour.

**On SQLite** there is no server limit to count against, but one write runs at a time: more
connections don't make writes faster, they wait in turn, each up to `busy_timeout`. And every
copy of the service has to run on the machine that holds the file: SQLite's `wal` mode does not
work over a network file system.

What happens when a pool is empty:

- a request waits for a free connection up to `pool_timeout` (ISO-8601, such as `PT5S`; 30
  seconds by default), then fails with `Error::Pool` ("no database connection: timed out waiting
  for a connection from the pool after 5s (pool_timeout)"). The examples turn that into a 500. In your service, answer 503 with `Retry-After` instead: it is
  load, not a bug;
- a keyed lock waits for a connection from the lock pool the same way. Every held lock keeps
  one, so `lock_config.maximum_pool_size` is the most locks held at once, per copy;
- the job scheduler needs very few connections, but needs them on time. Keep its pool apart
  from requests, as the examples do: a job whose heartbeat cannot be written for 60 seconds is
  taken for dead and run again on another copy.

Three settings help here:

- **`connect_timeout`**, a driver setting in `data_source_properties` (whole seconds), bounds one
  connect: TCP, TLS and the login together. Without it, a database that takes the connection and
  never answers holds that attempt - and a migration at deploy - until the operating system
  gives up, which can take minutes;
- **`max_lifetime`** (30 minutes by default) is how old a connection may get; one that old is
  never lent again. If a proxy, a firewall or a load balancer between the service and the
  database cuts connections after a fixed time, set it shorter than that by a few seconds plus
  the longest your code holds a connection, since one in use is closed only once it is given
  back: connections are then replaced between uses, not cut in the middle of a query. See
  [Connection age](/reference/connecting/#connection-age);
- **`leak_detection_threshold`** logs a warning, with where the connection was taken, for any
  connection held longer. Code that keeps a connection across a slow call shows up there before
  it drains the pool. Keep it longer than your slowest normal query, or normal work shows up too.
  See [Leak detection](/reference/connecting/#leak-detection).

**Cap the requests in flight.** axum sets no limit of its own: in a burst, every request waits
for a connection, each up to `pool_timeout`, and those that get none fail only then, while more
keep arriving. Put a cap in front, a small multiple of the request pool's size, with tower's
`limit` and `load-shed` features. A request past the cap gets a 503 at once and never touches the
pool:

```rust
use axum::error_handling::HandleErrorLayer;
use axum::http::{StatusCode, header};
use tower::limit::GlobalConcurrencyLimitLayer;
use tower::load_shed::LoadShedLayer;
use tower::{BoxError, ServiceBuilder};

// Past 50 requests in flight: a 503 at once, instead of a wait for the pool.
let router = router.layer(
    ServiceBuilder::new()
        .layer(HandleErrorLayer::new(|_: BoxError| async {
            (StatusCode::SERVICE_UNAVAILABLE, [(header::RETRY_AFTER, "1")])
        }))
        .layer(LoadShedLayer::new())
        .layer(GlobalConcurrencyLimitLayer::new(50)),
);
```

Use `GlobalConcurrencyLimitLayer`, not `ConcurrencyLimitLayer`: axum puts a layer on each route
on its own, and only the global one keeps one count for all of them. Without `LoadShedLayer`, a
request past the cap waits for a place instead of being refused. Measured on all four databases
(`wallet-example/tests/request_cap.rs`: a pool of 2 kept busy, 10 requests at once over two
routes, `pool_timeout` 2 seconds): with no cap all 10 waited the 2 seconds and then failed; with a
cap of 4, 6 were refused at once and 4 waited. With `ConcurrencyLimitLayer` in its place, each
route kept a count of its own, so only 2 were refused; on a router with no state, where axum makes
the layer again for every request, none was, even with a cap of 1.

Every copy also runs the job scheduler. That is fine, and it is the point: each job runs once
per slot across all copies, whichever claims it first. If you would rather not have every web
server run jobs, start the `JobRegistry` only in a separate worker process, like
`job-worker-pg`.

## Migrations

Running them at startup, as the examples do, is safe with several copies: each database is
locked while it is migrated, one copy migrates and the others wait.

Once you are past the first deploys, consider a separate step instead: a small binary, or a flag
on your service, that calls `Migrator::builder()...migrate()` and exits. Then a migration that
fails stops the deploy, not the service, and the service starts only against a schema that is
ready.

Either way:

- on MySQL and MariaDB, give each service on a server its own event tables' schema before its
  first migration (`eventlog_schema = "wallet_eventlog"` under `[ekbatan.sharding]`, and the same
  name in the migrations): there a schema is a database of the whole server, and two services
  that both keep `eventlog` would take each other's events. Renaming later means moving the two
  tables: see [Renaming it later](/reference/tables/#renaming-it-later);
- if several services share one database, give each one's jobs a schema of their own before its
  first migration (`schema = "wallet_jobs"` under `[ekbatan.jobs]`, and
  `wallet_jobs.scheduled_tasks` in the migration): on one table, one service's event jobs never
  run, and each scheduler deletes the other's jobs. Moving the table later: see
  [Moving an existing table](/reference/tables/scheduled-tasks/#moving-an-existing-table);
- `migrate` visits shards in config order, **stops at the first failure, and logs the shards it
  had already migrated**. Half-migrated shards are a state an operator has to reason about, so
  the log says which half;
- an applied file that has since been edited, renamed or deleted is refused, and so is a new
  file numbered below one already applied, as Flyway refuses them. Fix forward with a new file;
  when a change was meant, `repair()` records it;
- an older release starts against a database a newer release migrated further, and logs a `WARN`
  naming the newer version, so a rollback is not blocked by the newer release's migrations;
- migrate each primary over a **direct connection** if you set
  `postgresql_transactional_lock(false)`: the migration's lock is then a session lock, which a
  pooler in front of the database, such as PgBouncer in transaction mode, drops. By default the
  lock is held in a transaction;
- the history is kept in Flyway's table, `flyway_schema_history`, row for row as Flyway keeps
  it, so a database migrated by Java's Flyway is carried on here, and the other way round. On a
  database migrated by a release before this one, the first start moves the history there. The
  old tables are kept, with a row that still lets that release's instances start during a
  rolling deploy, but stops them applying migrations;
- build the files into the binary with `embed_migrations!("migrations")`, so the deployed
  service does not need a `migrations` folder beside it. Add
  `println!("cargo:rerun-if-changed=migrations");` to `build.rs`, or a file added later is left
  out of the build.

See [Migrations](/reference/migrations/).

## TLS

SQLite is a file, with no network: this section is about the other three.

Connections are encrypted with rustls. There is no OpenSSL to install, and the trusted root
certificates are Mozilla's, built into the binary: the operating system's certificate store is
not read.

The settings go in each pool's `data_source_properties`, by the database driver's own names:

| | PostgreSQL | MySQL and MariaDB |
| --- | --- | --- |
| mode | `sslmode` | `sslmode` |
| default | `prefer` | `preferred` |
| encrypt, do not check the certificate | `require` | `required` |
| encrypt and check the certificate and host | `verify-full` | `verify_identity` |
| your own certificate authority | `sslrootcert` | `sslca` |
| client certificate and key | `sslcert`, `sslkey` | `sslcert`, `sslkey` |

**The default encrypts when the server offers it, without checking the certificate.** That stops
someone reading the traffic, but not someone pretending to be the database. In production, set
`verify-full` (PostgreSQL) or `verify_identity` (MySQL, MariaDB), and `sslrootcert` / `sslca`
when your database's certificate comes from a private authority:

```json
"primary_config": {
  "url": "${DATABASE_URL}",
  "username": "${DATABASE_USER}",
  "password": "${DATABASE_PASSWORD}",
  "data_source_properties": {
    "sslmode": "verify-full",
    "sslrootcert": "/etc/ssl/db/ca.pem"
  }
}
```

**Keep TLS on for MySQL 8.4.** With TLS turned off (`sslmode: disabled`), its default login
method still works, by sending the password encrypted with a key the server hands over, and the
driver always accepts that key. On an unencrypted connection, a fake server can hand over its
own. Migrations log in the same way; Java's drivers take that key only with
`allowPublicKeyRetrieval=true`. Leave TLS on, with `verify_identity` where the network is not
yours.

Passwords are never printed: not in a `Debug` output, a log line or an error. Every
`data_source_properties` value is treated as a secret too. See [Connecting](/reference/connecting/)
and [MySQL](/reference/dialects/mysql/).

## Shutdown

A container platform stops a program with SIGTERM, then kills it after a grace period
(Kubernetes gives 30 seconds by default). Three settings have to agree with that.

**Handle SIGTERM.** A Rust program that does not handle it is ended at once: requests in flight
are cut, `jobs.stop()` never runs, and connections are dropped. Ekbatan installs no signal
handler of its own. Every example that runs until stopped waits for SIGTERM and Ctrl-C,
whichever comes first:

```rust
/// Ctrl-C (SIGINT) or SIGTERM, whichever comes first.
async fn stop_signal() {
    let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .expect("a SIGTERM handler");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
}
```

**Set `shutdown_max_wait` below the grace period.** `jobs.stop()` lets running jobs finish, for
up to `ekbatan.jobs.shutdown_max_wait`, then cancels those still running and waits as long again:
it can take twice that. **It is 30 minutes unless you set it.** Set it so that twice the wait,
plus closing the pools, fits in the grace period:

```json
"jobs": { "shutdown_max_wait": "PT20S" }
```

**Write jobs that are safe to run twice.** A job still running when the wait ends is
cancelled. Its row keeps the last heartbeat, and once that is 60 seconds old (a heartbeat every
10 seconds, dead after 6 missed) another copy runs the slot again. The same happens after a
crash, or when a copy stalls long enough to miss its heartbeats while still running.

The local event handler's jobs end on their own when the registry stops: they check between
rounds, and while they wait for work. A handler in the middle of a delivery finishes it, or is
cut off and delivered again later. Handlers are at least once anyway.

A blocking handler stuck past its
[time limit](/reference/events/local-event-handler/#handler-time-limit) is the exception:
nothing can stop it, and when `main` returns the runtime waits for its thread, so the process
does not exit until the call returns. A runtime you build yourself can end with
`Runtime::shutdown_timeout`, which waits only as long as you say.

## What to watch

ekbatan reports through OpenTelemetry. It depends only on OpenTelemetry's API, which does
nothing until your program installs an SDK
(`opentelemetry::global::set_tracer_provider` and `set_meter_provider`). Until then, the spans
and metrics go nowhere. The names are the same as in Ekbatan for Java, so one dashboard reads
both.

**Traces** (scope `io.ekbatan.core`): `ekbatan.action.execute` around each action, with its
name, principal, outcome and retry count; `ekbatan.action.perform` and `ekbatan.action.persist`
inside it; `ekbatan.transaction` per shard, with the shard; `ekbatan.event.persist`; and
`ekbatan.repository` on batch inserts and updates. A failed span has status `ERROR` and the
error recorded on it.

**Metrics** (scope `io.ekbatan.events.localeventhandler`): `ekbatan.events.fanned_out`,
`ekbatan.events.notifications_created`, `ekbatan.events.handled` (by `outcome` and `handler`),
`ekbatan.events.handler.duration`, and `ekbatan.events.delivery.lag`.

**Logs** go through the `tracing` crate. Your program chooses where they go, with a subscriber;
the examples use `tracing-subscriber` and `RUST_LOG`.

Three alerts are worth more than any dashboard:

- **`ekbatan.events.delivery.lag` rising steadily.** A shard falling behind still reports
  healthy success counts, so **no counter shows a growing backlog**. Only the lag does.
- **`ekbatan.events.handled{outcome="expired_postfailure"}` above zero means events were given
  up on.** A delivery reaches that state only after failing for the whole retention window,
  7 days by default.
- **A steady stream of `failed_retry` on one handler** usually means that handler cannot succeed
  at all. Catching it here takes minutes; the alert above fires only a week later, when the
  events are already lost.

Also look for the log line `CRITICAL: Cross-shard action ... PARTIALLY COMMITTED!`, and its
span attribute `ekbatan.shard.partial_commit_failure`. It appears only if you allowed a
cross-shard action, and it means some shards committed and one did not. See
[Observability](/reference/runtime/observability/).

## Time

Keep everything in UTC: the code, the columns and the database server. ekbatan's `Instant` is
UTC, the framework's tables use time columns without a time zone (`TIMESTAMP` on PostgreSQL,
`DATETIME(6)` on MySQL and MariaDB, `TIMESTAMP` holding UTC text on SQLite), and the examples'
databases run with `TZ: UTC`.

## What ekbatan does not do for you yet

- **It is not on crates.io yet.**
- **No Kafka client, and no Avro or Protobuf encoding in your service.** Streaming events to
  other services means a tool such as Debezium reading `eventlog.events`; for Avro or Protobuf,
  Java Ekbatan's Kafka Connect transforms encode the rows. The `ekbatan-action-event` crate reads
  what arrives. See [Consuming events](/learn/consuming-events/#path-b---streaming-the-table-out).
- **The Redis keyed lock takes one server, or a primary with replicas.** Not Redis Cluster or
  Sentinel, which Java's Redisson takes. See
  [Keyed locks](/reference/keyed-locks/#the-redis-provider).
- **Keyed locks are not re-entrant.** A task that takes a key it already holds waits for itself.
- **`Schedules::daily` and `Schedules::cron` follow the machine's zone**: the one `TZ` names, or
  else the system's setting. Use `daily_in_zone` and `cron_in_zone` with `ZoneId::utc()` so every
  machine runs a job at the same moment.
- **A changed schedule applies when an instance starts.** A daily or cron job's next run moves
  to the new schedule; a fixed delay only ever moves its next run earlier, never later.
- **No sharding strategy of your own.** `NoSharding` and `EmbeddedBits` are the two there are.
- **Some calls are async only.** Migrations, building, starting and stopping the `JobRegistry`,
  and a few event-log functions have no blocking twin; blocking code runs them with
  `ekbatan::blocking::block_on`.
- **A panic in a job or a handler is caught** and counts as a failure: a job's run is recorded
  as failed and its next slot is scheduled; a handler's delivery is retried with backoff. Still,
  return an `Err` for anything that can fail and keep panics for bugs.

**And one thing that is not a gap in the code:** this port has not run in production yet. Its
tests pass on PostgreSQL, MySQL, MariaDB and SQLite, against real databases, but a passing test
suite is not the same as a service proven under real load.

## See also

- [Wiring a service](/learn/wiring-a-service/) - the pools, the start and the stop
- Reference: [Connecting](/reference/connecting/), [Config files](/reference/config-files/),
  [Migrations](/reference/migrations/), [Distributed jobs](/reference/jobs/distributed-jobs/),
  [Keyed locks](/reference/keyed-locks/), [Observability](/reference/runtime/observability/)
