# Distributed jobs

DistributedJob and JobRegistry: background work that runs once per slot across a cluster - on a schedule, on one instance of your service rather than on all of them. The schedule and the claim live in one database table.

The scheduling underneath is the `db-scheduler` crate in this repository, reachable as
`ekbatan::db_scheduler`. A registry is one of its schedulers, and each job is one of its recurring
tasks, so a job gets its schedules and its `ExecutionContext`.

## Defining a job

A job is a type with three methods. Blocking, from the job worker example:

```rust
use std::sync::Arc;
use std::time::Duration;
use ekbatan::blocking::{DistributedJob, Repository};
use ekbatan::distributed_jobs::{ExecutionContext, IntoSchedule, Schedules};
use ekbatan::Error;

pub struct WalletReportJob {
    wallets: Arc<WalletRepository>,
}

impl DistributedJob for WalletReportJob {
    fn name(&self) -> String {
        "wallet-report".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(Schedules::fixed_delay(Duration::from_secs(5))?)
    }

    fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        let wallets = self.wallets.find_all()?;
        let total: Decimal = wallets.iter().map(|w| *w.balance()).sum();
        tracing::info!("{} wallets, total balance = {total}", wallets.len());
        Ok(())
    }
}
```

Async, the same with `AsyncDistributedJob` and an `async fn execute`:

```rust
use ekbatan::aio::AsyncDistributedJob;

impl AsyncDistributedJob for WalletReportJob {
    fn name(&self) -> String {
        "wallet-report".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(Schedules::fixed_delay(Duration::from_secs(5))?)
    }

    async fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        let wallets = AsyncRepository::find_all(&*self.wallets).await?;
        // ...
        Ok(())
    }
}
```

- `name()` is the job's id across the cluster: the key of its row in
  [`scheduled_tasks`](/reference/tables/scheduled-tasks/). Keep it the same on every instance and
  across deploys. It is asked once, when the registry is built.
- `schedule()` says when it runs. Also asked once, when the registry is built. It returns a
  `Result` because some schedules can fail to build (a cron pattern from a config file that does
  not parse); `build()` then fails, naming the job.
- `execute(ctx)` is the work. `Ok(())` is a success; an `Err` is a failure.

A blocking `DistributedJob` is also an `AsyncDistributedJob`, so both kinds go into the same
registry. A blocking job runs on a runtime thread that is first moved out of the way of async
work (tokio's `block_in_place`), so it needs a multi-threaded tokio runtime - the blocking API's
own runtime is one.

Nothing about being a job makes the work special. A job that changes data does it through an
ordinary action, so the event rows it writes look exactly like ones written during a request.
From the worker example, depositing into each wallet under its keyed lock:

```rust
fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
    for wallet in self.wallets.find_open_with_balance_below(THRESHOLD)? {
        let id = *wallet.id();
        let deposited = self
            .locks
            .acquire(&format!("wallet:{}", id.uuid()), Duration::from_secs(10))
            .and_then(|_lease| {
                self.executor.execute::<WalletDepositMoneyAction>(Some("wallet-stipend-job"), params(id))
            });
        if let Err(e) = deposited {
            tracing::warn!("deposit failed for wallet {} - skipping: {e}", id.uuid());
        }
    }
    Ok(())
}
```

## Schedules

All from `ekbatan::distributed_jobs`:

| | runs |
| --- | --- |
| `Schedules::fixed_delay(d)` (or `FixedDelay::of(d)`) | first when the job's row is written, then `d` after each run **ends**. Zero is refused |
| `Schedules::daily_in_zone(ZoneId::utc(), [time, ...])` | at each of these times of day, in that zone. At least one time |
| `Schedules::daily([time, ...])` | the same, in **the machine's zone** |
| `Schedules::cron_in_zone(pattern, ZoneId::utc())` | by a cron pattern with a seconds field (`"0 0 2 * * *"` is 02:00 every day), in that zone |
| `Schedules::cron(pattern)` | the same, in the machine's zone. The pattern `-` is a disabled schedule |
| `Schedules::parse_schedule(text)` | a schedule from a config string: `FIXED_DELAY\|120s`, `DAILY\|12:00,13:45`, `DAILY\|12:00\|Europe/Rome`, or `-` |
| `DisabledSchedule` | never. The job writes no row, and a row it already has is **deleted** when the registry starts, so switching a job off stops it everywhere |

```rust
use chrono::NaiveTime;
use ekbatan::distributed_jobs::{Schedules, ZoneId};

// 02:00 UTC every day
Schedules::daily_in_zone(ZoneId::utc(), [NaiveTime::from_hms_opt(2, 0, 0).unwrap()])?
```

Prefer the `_in_zone` forms with UTC: `daily` and `cron` follow the machine's zone, so the same
code runs at different times on machines set to different zones. The machine's zone is the one
the `TZ` environment variable names (`TZ=America/New_York`), or else the system's setting
(`/etc/localtime` on Linux), or else UTC, as in Java. A `TZ` that names no zone is passed over,
with a warning in the log.

**A job runs when it is due *and* the scheduler polls.** Polling is every 10 seconds by default,
so a job due at 12:00:00 may start at 12:00:09, and a 2-second fixed delay runs about every 10
seconds. The job worker example polls every second for that reason
(`polling_interval = "PT1S"` under `[ekbatan.jobs]`).

## How instances share the work

- Every instance polls `scheduled_tasks` for rows that are due.
- When a slot comes due, **exactly one instance wins the claim** - an update that checks the
  row's version, which only one instance's update can match - and runs it.
- While it runs, that instance stamps the row's heartbeat. If the heartbeat goes stale, another
  instance makes the row due again **and runs the job again**, while the first may still be part
  way through `execute()`.
- A job that returns `Err` is logged, its row's `consecutive_failures` goes up, and it is
  rescheduled **by its schedule**, as after a success. There is no extra backoff.
  `consecutive_failures` is the column to alert on.

**The claim is per slot.** If every instance is down when a slot comes due, the next instance to
poll runs it, once. One instance never runs the same job twice at the same time, unless the
run's heartbeat goes stale: then any instance, that one included, runs it again.

Tested on PostgreSQL 17, MySQL 8.4 and 26.7, MariaDB 11.8, and SQLite 3.54.1
(`wallet-example/tests/distributed_jobs.rs`): two instances running a 1-second job for 8 seconds
make about 8 runs, with no slot run twice; failures are counted; a dead run is revived; a run taken
over mid-way is not recorded; `stop()` waits for a running job; `start()` fails when a job's row
could not be written. The scheduler underneath has its own tests on the same databases.

### The rule every job has to obey

**A slot can run twice.** The claim protects the row, not your code. An instance that was taken
over does not record its result, but it cannot undo what it already did.

Write `execute()` so that running the same slot twice is harmless: an insert that ignores a
duplicate, an update whose `WHERE` checks the state it expects, an idempotency key on an outside
call. The worker example re-reads the balances on each run, and its deposit is guarded by the
keyed lock and the version check.

### Stopping before you are taken over

A run is declared dead after **60 seconds** without a heartbeat (heartbeat interval 10s x 6).
The instance being replaced is **not told and not interrupted**. The heartbeat is written by the
scheduler, not by the job, so a slow job keeps its row alive; what stops the heartbeat is the
scheduler failing to reach the database - a pool with no free connection, or a database that
will not take the write.

A job that loops over many items can check its own heartbeat:

```rust
fn execute(&self, ctx: &ExecutionContext) -> Result<(), Error> {
    for invoice in self.invoices()? {
        // 0.0 just after a good heartbeat, 1.0 when another instance may take the row over
        if ctx.currently_executing().heartbeat_state().fraction_dead() > 0.5 {
            tracing::warn!("heartbeats failing; stopping before another instance takes over");
            return Ok(());
        }
        self.send(invoice)?;
    }
    Ok(())
}
```

Returning early counts as a normal run; the rest is picked up next time. This only shortens the
overlap. A job that is safe to run twice is the only complete answer.

### What `ExecutionContext` gives a job

| | |
| --- | --- |
| `execution().execution_time()` | the slot this run was due at |
| `scheduler_state().is_shutting_down()` | whether the registry is stopping. A job that loops should end its loop |
| `currently_executing().heartbeat_state().fraction_dead()` | how close the run is to being declared dead |
| `scheduler_client()` | the scheduler's client, to list its executions |

There is no sleep that wakes when the registry stops. A job that waits should wait in short
steps and check `is_shutting_down()` between them; the local event handler's jobs wait in steps
of 100 ms.

## Wiring

From the async job worker example:

```rust
use ekbatan::distributed_jobs::{JobRegistry, JobsConfig};

let jobs_config = match &config.jobs {
    Some(section) => JobsConfig::from_value(section)?,
    None => JobsConfig::default(),
};
let jobs = JobRegistry::builder()
    .connection_provider(pool_for("jobs_config")?) // a pool of its own
    .jobs_config(&jobs_config)
    .with_job(WalletReportJob::new(wallets.clone()))
    .with_job(WalletStipendJob::new(executor.clone(), locks, wallets.clone()))
    .build()
    .await?;
jobs.start().await?;
// ...
jobs.stop().await;
```

`build()`, `start()` and `stop()` are async; from blocking code, `block_on(jobs.build())?`,
`block_on(jobs.start())?` and `block_on(jobs.stop())`. They must run inside a tokio runtime:
`start()` starts the scheduler's polling and heartbeat tasks there. The local event handler's two
jobs are added here too - they are distributed jobs. See
[Local event handler](/reference/events/local-event-handler/#wiring).

**`build()` opens no connection**: the database type comes from the pool's config, so an app can
start while its database is still coming up. It refuses, with `Error::Config`: no pool, no job, a
blank job name (the message names the job's type), two jobs with the same name, a job whose
`schedule()` failed, and a zero polling or heartbeat interval. What the scheduler's own builder
refuses, such as a missed-heartbeats limit below 4, comes back as `Error::Scheduler`.

**`start()`** writes each job's row if it has none, then checks that every enabled job has one.
The scheduler only logs a row it could not write, so without this check a missing
`scheduled_tasks` table, or a pool that cannot write to it, would leave jobs that never run while
the app looks healthy. Instead `start()` fails with `Error::Unexpected`, saying either that it
could not check (the table is missing) or which jobs have no row, and naming the table. The scheduler is left running
when that happens: call `stop()` if you give up starting.

### The settings

| builder method | `ekbatan.jobs` key | default | what it controls |
| --- | --- | --- | --- |
| `poll_interval(d)` | `polling_interval` | 10s | how often each instance asks for due work, and so how late a job may start |
| `heartbeat_interval(d)` | `heartbeat_interval` | 10s | how often a running job's row is stamped |
| `shutdown_max_wait(d)` | `shutdown_max_wait` | 30 minutes | how long `stop()` waits for running jobs, in each of its two steps |
| `schema(name)` | `schema` | none: the table is named without a schema | the schema (a database on MySQL and MariaDB) that holds `scheduled_tasks`, for services sharing one database. No effect on SQLite. See [Services sharing one database](/reference/tables/scheduled-tasks/#services-sharing-one-database) |
| `customize_scheduler(f)` | - | - | anything else on the scheduler's builder (`SchedulerBuilder`): `missed_heartbeats_limit` (6, at least 4), `clock`, listeners, `threads`, your own stats registry in place of the [job metrics](/reference/runtime/observability/#distributed-jobs), ... Applied last, so what it sets wins |

A run is declared dead after `heartbeat_interval x` the missed-heartbeats limit: 60 seconds on the
defaults. The short window is on purpose: the local event handler runs on two jobs, and a job is
a single row, so a crashed instance freezes that job until its row is revived. Lengthen it if
your jobs run long and a second run costs more than a delay.

### Services sharing one database

Two services on one database, each with jobs, need a jobs table each: set `schema` for each, as
`schema = "orders_jobs"` under `[ekbatan.jobs]`. Left out, they share one `scheduled_tasks`: one
service's event jobs never run, and each service's scheduler deletes the other's jobs as unknown.
See [Services sharing one database](/reference/tables/scheduled-tasks/#services-sharing-one-database) for the migration.

### Give the jobs a pool of their own

The registry polls all the time and stamps heartbeats from its own tasks. On the request pool, a
burst of traffic could starve the heartbeat, and a starved heartbeat means a job runs twice. So
the examples build the registry on the shard member's `jobs_config` pool. Size it for the
polling, the heartbeats, and whatever your jobs do on that pool: at least one connection per job
plus three for the scheduler's own tasks. The scheduler logs a warning at `build()` when the pool
is not larger than the number of jobs. Jobs that write through the executor use the executor's
pools, not this one.

**One thread per job.** The registry lets as many runs go at once as it has jobs. A job is one
row, so unless its heartbeat goes stale it never runs twice at once on one instance, and every
due job can start at once. Each run is a tokio task of its own.

## Stopping

`stop()`:

1. stops polling, and marks the registry as stopping (`is_shutting_down()` turns true);
2. waits for running jobs, up to `shutdown_max_wait`;
3. cancels a job still running after that, and waits up to `shutdown_max_wait` again. So
   `stop()` can take twice `shutdown_max_wait`. A cancelled job's row stays claimed with a frozen
   heartbeat, and another instance revives it after the dead-run window, as after a crash.

An async job is cancelled at its next `.await`. A blocking job cannot be cancelled; it runs on to
its end.

**Nothing stops the registry for you.** There is no signal handling: call `stop()` from your own
shutdown path. The examples do it after Ctrl-C or SIGTERM, whichever comes first: running jobs
finish, then the pools close.

**A panic is a failed run.** A panic in `execute()` is logged and recorded as a failed run
(`consecutive_failures` goes up), the row is released, and the job runs again at its next slot.
Still, return an `Err` for anything that can fail and keep panics for bugs.

## Testing jobs

`build_manual(clock)` gives a registry whose scheduler runs nothing until asked, on a clock the
test moves:

```rust
use ekbatan::distributed_jobs::SettableClock;

let clock = Arc::new(SettableClock::new()); // 2024-01-01 12:00 UTC
let jobs = JobRegistry::builder()
    .connection_provider(pool)
    .with_job(WalletReportJob::new(wallets))
    .build_manual(clock.clone())
    .await?;
jobs.start().await?; // writes the rows; runs nothing
jobs.scheduler().run_any_due_executions().await?; // runs what is due, here, before returning
jobs.scheduler().tick(Duration::from_secs(24 * 3600)); // a day passes
jobs.scheduler().run_any_due_executions().await?;
```

The jobs, the pool, the heartbeat interval and the checks are those of `build()`. The polling
interval, the shutdown wait and the customizer are not used: there is nothing to poll, and the
clock is the one given. It reports no job metrics either.

## The `scheduled_tasks` table

One row per job. The row *is* the coordination, not a log of it: the next due time, which
instance holds the job, and its heartbeat. The layout is db-scheduler's, unchanged; its
PostgreSQL time columns are `timestamp with time zone`, and on SQLite they hold UTC text. With
`schema` set, it is `<schema>.scheduled_tasks`. See
[`scheduled_tasks`](/reference/tables/scheduled-tasks/) for the DDL and every column.

## See also

- [`scheduled_tasks`](/reference/tables/scheduled-tasks/) - the table, and what happens to a row
- [Local event handler](/reference/events/local-event-handler/) - two jobs on this registry
- [Config files](/reference/config-files/#jobs) - `ekbatan.jobs`
- [`job-worker-pg`](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples/job-worker-pg) -
  a worker with no HTTP at all, on the blocking API
