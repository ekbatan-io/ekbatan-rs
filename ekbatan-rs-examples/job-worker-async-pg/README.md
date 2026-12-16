# job-worker-async-pg

A worker process with **no HTTP at all**, on Ekbatan's **async** API: `#[tokio::main]`, async
actions, an async repository, async jobs (`AsyncDistributedJob`) and an async event handler, each
call awaited. It is the Rust counterpart of Java's `spring-boot-job-worker-gradle-pg`.

## Blocking or async

This is the async twin of [`job-worker-pg`](../job-worker-pg): the same jobs, handler and test. Here the jobs
are `AsyncDistributedJob`s, the actions, repository and handler are on `ekbatan::aio`, and every
call is awaited on the app's own tokio runtime (`#[tokio::main]`). The blocking twin does the
same in plain `fn`s on `ekbatan::blocking`.

## What it shows

| Piece | Where |
|---|---|
| A scheduled query | `WalletReportJob` in `src/jobs.rs`: counts the wallets and sums their balances, every 5s |
| A job that runs an action | `WalletStipendJob`: tops up every open wallet under 100.00 by 10.00, every 2s, under each wallet's keyed lock |
| Async actions | `src/action/`: `perform` is an `async fn` (`ekbatan::aio::AsyncAction`) |
| Async repository query | `WalletRepository::find_open_with_balance_below` in `src/repository/wallet_repository.rs` |
| Async event handler | `src/handler.rs`: each deposit becomes a `Notification` |
| Wiring | `src/app.rs`: migrations, pools, the executor and the job registry, each awaited |

## Once per slot, across every instance

Run three copies of this worker against one database and each job still runs **once per
slot**, not three times. Each job is one row in `scheduled_tasks`; an instance claims a due row
with a conditional update, and only one claim can win. While a job runs, its instance stamps a
heartbeat. If the instance dies, another one takes the row over once the heartbeat is a minute
old.

A slot can still run twice in one case: an instance that stalls (or briefly loses the database)
can be taken over while it is still running. So a job should be harmless to repeat. Here the
stipend re-reads the balances on every run, and the deposit itself is guarded by the keyed lock
and the optimistic lock.

A job runs when its next time has come **and** the scheduler polls. This worker polls every
second (`ekbatan.jobs.polling_interval` in `ekbatan.toml`). With the default of 10 seconds, a
2-second job would run about every 10 seconds.

## Run it

```bash
cd ekbatan-rs-examples/job-worker-async-pg
docker compose up -d
cargo run -p job-worker-async-pg
```

The worker logs each run (`RUST_LOG` changes how much). With no wallets nothing gets topped up,
so add one below the threshold:

```bash
docker compose exec postgres psql -U wallet -d wallet -c \
  "insert into wallets values (gen_random_uuid(), 1, 'OPENED', gen_random_uuid(), 'USD', 0, now(), now())"
```

Within a few seconds the stipend deposits 10.00, the report counts it, and the handler records
a notification for each deposit. Ctrl-C (or SIGTERM) stops it: no new slot starts, running jobs
finish, then the pools close.

## Test

```bash
cargo test -p job-worker-async-pg
```

Async code (`#[tokio::test]`) against a PostgreSQL in Docker. The worker is built from the shipped
`ekbatan.toml`, read as `main` reads it (with the container's address in its placeholders), and the
file's driver setting (`application_name`) is checked on a live connection. It opens one wallet at 0
and one at 500, then checks that the stipend tops up the first only and that each top-up leaves a
notification. It also checks that `stop()` returns promptly.
