# Blocking or async?

ekbatan has two APIs over one engine: `ekbatan::blocking`, with plain functions, and `ekbatan::aio`, where every database call is awaited. They write the same rows and follow the same rules. This page says how to pick, what is the same in both, and the one mistake to avoid.

## How to choose

Pick **async** (`ekbatan::aio`) when the service is already async: an axum server, or anything
else on a tokio runtime, where many requests wait on the database at the same time. The REST
examples, the sharded one and the saga all use it.

Pick **blocking** (`ekbatan::blocking`) when the program has no async code of its own:

- a worker with a plain `fn main` and no HTTP;
- a command-line tool, a batch job, a script;
- a test or a small service where `async` would only add noise.

Every example comes as twins, one per API: `axum-wallet-rest-pg` is blocking from top to
bottom (axum's handlers hand each request to `spawn_blocking`), `axum-wallet-rest-async-pg` is
async throughout. The same goes for the sharded, saga, job-worker and start-here examples:
the plain name is blocking, `-async-` is async.

The blocking API is not a second, slower database driver. Every blocking call waits on the same
async code underneath, so the queries and the transactions are the same. What differs is the
waiting: a blocking call holds its thread until the database answers, while an awaited one lets
the thread do other work in the meantime.

## The one mistake: the blocking API inside async code

Never call the blocking API from inside an `async fn`.

```rust
// Wrong, inside an async fn: holds a tokio worker thread until the database answers.
let wallet = ekbatan::blocking::Repository::get_by_id(&*wallets, &id)?;

// Right: the async twin, awaited.
let wallet = ekbatan::aio::AsyncRepository::get_by_id(&*wallets, &id).await?;
```

What happens depends on the runtime:

- on tokio's **multi-threaded** runtime (what `#[tokio::main]` gives you) the call works, but it
  holds one of the runtime's worker threads while it waits. Under load, every request that was
  going to run on that thread waits too;
- on a **single-threaded** runtime it **panics**. That includes `#[tokio::test]` with no
  arguments, which is single-threaded.

For transactions and the registry, the compiler catches it. An async app holds an
`AsyncDatabaseRegistry`, whose transaction managers are `AsyncTransactionManager`s, and neither
has a blocking method: `manager.in_transaction(|tx| ...)` without `.await` doesn't compile. A
repository has both kinds of methods, so there the import decides: a module that imports only
`AsyncRepository` can't call a blocking one by accident. Past that, nothing checks it; it is the
same rule as `reqwest::blocking`.

If async code really has to run something blocking of your own, hand it to
`tokio::task::spawn_blocking`.

### The other way round is allowed

A blocking `Action`, `DistributedJob` or `EventHandler` is also an async one: ekbatan implements
the async trait for every blocking one. So a blocking action can be registered with an
`AsyncActionExecutor`, and a blocking job or handler can run in a `JobRegistry` an async
service started.

While it runs, it steps off the runtime's thread first (`tokio::task::block_in_place`), so it
does not stall other tasks. That needs a multi-threaded runtime: on a single-threaded one it
panics too. The examples' async tests use `#[tokio::test(flavor = "multi_thread")]` for that
reason.

## What is the same in both

- models, entities, events, ids, and the `ActionPlan` your action stages on: the same types, the
  same files;
- what the executor writes: one transaction per shard, holding the rows and their events;
- retries, the optimistic lock, the cross-shard refusal, sharding: one copy of every rule;
- `ActionRegistry`, `RepositoryRegistry`, `EventHandlerRegistry`, `JobRegistry`,
  `EkbatanConfig` and `ekbatan.json`;
- the pools: the blocking and the async registry are two sides of one set;
- the migrations and the generated schema;
- **the repository**. You implement `AbstractRepository` once (`from_record`, `to_record`, the
  sharding strategy) and both `Repository` (blocking) and `AsyncRepository` (async) methods
  come with it. A module that imports both traits has to say which one it means:
  `AsyncRepository::find_by_id(&*wallets, &id)`;
- the keyed locks: one `SqlKeyedLockProvider` serves both, and a blocking holder and an async
  one wait for each other on the same key;
- handlers and jobs run after the action has committed, never inside it, at least once;
- the OpenTelemetry spans and metrics.

## What differs

| | blocking | async |
| --- | --- | --- |
| import from | `ekbatan::blocking` | `ekbatan::aio` |
| action | `Action`, `fn perform` | `AsyncAction`, `async fn perform` |
| executor | `ActionExecutor`, `executor.execute::<A>(principal, params)?` | `AsyncActionExecutor`, `executor.execute::<A>(principal, params).await?` |
| repository methods | `Repository` | `AsyncRepository` |
| registry | `DatabaseRegistry`: `registry.primary(shard)`, `registry.close()` | `AsyncDatabaseRegistry`: `registry.primary(shard)`, `registry.close().await` |
| transaction | `TransactionManager`: `manager.in_transaction(...)` | `AsyncTransactionManager`: `manager.in_transaction(...).await` |
| keyed lock | `KeyedLockProvider::acquire` gives a `Lease`, released when dropped | `AsyncKeyedLockProvider::acquire(...).await` gives an `AsyncLease`, `lease.release().await` |
| distributed job | `DistributedJob`, `fn execute` | `AsyncDistributedJob`, `async fn execute` |
| event handler | `EventHandler`, `fn handle` | `AsyncEventHandler`, `async fn handle` |
| testing an action | `ekbatan_test_support::blocking::ActionSpec` | `ekbatan_test_support::aio::AsyncActionSpec` |
| migrations, starting and stopping jobs | `block_on(...)` | `.await` |

The names follow one rule: plain in `blocking`, `Async` in front in `aio`. The registry and the
transaction manager come in both kinds too, on the same pools, each with only its own kind of
methods. An app with both kinds of code switches on purpose: `as_async()` on the blocking ones,
`blocking()` on the async ones.

A deposit, both ways:

**Blocking**

```rust
use ekbatan::blocking::{Action, Repository};

impl Action for WalletDepositMoneyAction {
    type Params = Params;
    type Result = Wallet;

    fn perform(
        &self,
        plan: &mut ActionPlan,
        _principal: Option<&str>,
        params: &Params,
    ) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id)?;
        let updated = wallet.deposit(params.amount)?;
        plan.update(updated)
    }
}

let wallet = executor.execute::<WalletDepositMoneyAction>(Some("alice"), params)?;
```

**Async**

```rust
use ekbatan::aio::{AsyncAction, AsyncRepository};

impl AsyncAction for WalletDepositMoneyAction {
    type Params = Params;
    type Result = Wallet;

    async fn perform(
        &self,
        plan: &mut ActionPlan,
        _principal: Option<&str>,
        params: &Params,
    ) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id).await?;
        let updated = wallet.deposit(params.amount)?;
        plan.update(updated)
    }
}

let wallet = executor.execute::<WalletDepositMoneyAction>(Some("alice"), params).await?;
```

The model, `deposit`, the plan and what gets written are the same. Only `perform` and the call
around it change.

## What always runs on the async engine

The async code is the engine. The blocking API is a thin layer that waits on it, on a tokio
runtime of ekbatan's own: `ekbatan::blocking::runtime()`, multi-threaded, started the first
time something needs it. A connection pool made outside any runtime lives on it.

So even in a blocking program, some things are async underneath:

- **the jobs.** A `JobRegistry` runs on the runtime it was started on. In a blocking program you
  start it with `block_on(jobs.start())`, which puts it on ekbatan's runtime. That includes
  the two jobs of the local event handler ([Consuming events](/learn/consuming-events/), later
  in this path);
- **calls with no blocking twin.** Migrations (`Migrator::migrate`), building the
  `JobRegistry`, its `start` and `stop`, `ConnectionProvider::acquire` and `close`, the event log's own repository functions,
  and the event jobs' `drain_one_round` are async only. From blocking code, run them with
  `ekbatan::blocking::block_on`:

```rust
use ekbatan::blocking::block_on;

// Migrations have no blocking twin: block_on runs the async call to its end.
block_on(
    Migrator::builder()
        .with_sharding_config(sharding)
        .locations([concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")])
        .migrate(),
)?;
```

`block_on` is safe to call from inside a blocking action, job or handler: it steps off the
runtime's thread before it waits.

## Where to go next

- [Wiring a service](/learn/wiring-a-service/) - every object, built from one config file, in
  both APIs
- [Blocking and async](/reference/runtime/blocking-and-async/) - the reference: the runtime,
  `block_on`, and every twin
- [The examples](https://github.com/ekbatan-io/ekbatan-rs/tree/main/ekbatan-rs-examples) -
  every one in two twins: the plain name on the blocking API (`axum-wallet-rest-pg`), `-async-`
  on the async one (`axum-wallet-rest-async-pg`)
