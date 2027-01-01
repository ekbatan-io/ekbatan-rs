# Local event handler

Handling your own events in your own service: the fan-out and handling jobs. Events are delivered to handlers inside your application, with no broker; delivery survives restarts, retries on failure, and works across several instances.

This path suits a service that does not need to send its events to other services: a small
monolith, an internal tool, anywhere a Kafka cluster would be too much. Two background jobs read
the outbox and do the delivery:

- **Fan-out** (`EventFanoutJob`) turns each new event into one *notification* row per handler that
  subscribes to it, in [`event_notifications`](/reference/tables/event-notifications/).
- **Handling** (`EventHandlingJob`) picks up the notifications that are due and calls their
  handlers, retrying with a growing wait when a handler fails.

```
Your service
   │  one transaction per action
   ▼
 ┌──────────────────────────────────────────────┐
 │  wallets, notifications, …  +  events        │  committed together,
 └──────────────────────────────────────────────┘  delivered = FALSE
   │
   ▼
 ┌──────────────────────────────────────────────┐
 │  EventFanoutJob                              │  reads undelivered events,
 │                                              │  writes one notification per
 │                                              │  (event x subscribed handler),
 │                                              │  marks the events delivered
 └──────────────────────────────────────────────┘
   │
   ▼
 ┌──────────────────────────────────────────────┐
 │  event_notifications                         │  state = PENDING
 └──────────────────────────────────────────────┘
   │
   ▼
 ┌──────────────────────────────────────────────┐
 │  EventHandlingJob                            │  reads due notifications,
 │                                              │  calls the typed handler,
 │                                              │  SUCCEEDED / FAILED / EXPIRED
 └──────────────────────────────────────────────┘
   │
   ▼
 your handlers
```

Both are ordinary [distributed jobs](/reference/jobs/distributed-jobs/) on your `JobRegistry`, so
they get the cluster-wide claim, the heartbeat and the crash recovery. Normally one instance runs
fan-out and one runs handling. That is not a promise - a stalled instance can be taken over while
it still runs - so both are safe to repeat.

## Defining a handler

Blocking, from the job worker example:

```rust
use ekbatan::blocking::{ActionExecutor, EventHandler};
use ekbatan::local_event_handler::EventEnvelope;
use ekbatan::Error;

pub struct WalletMoneyDepositedEventHandler {
    executor: Arc<ActionExecutor>,
}

impl EventHandler for WalletMoneyDepositedEventHandler {
    type Event = WalletMoneyDepositedEvent;

    fn name(&self) -> String {
        "wallet-money-deposited-notification".to_owned()
    }

    fn handle(&self, envelope: EventEnvelope<WalletMoneyDepositedEvent>) -> Result<(), Error> {
        let event = &envelope.event; // the typed event
        // ...
        Ok(())
    }
}
```

Async, the same with `ekbatan::aio::AsyncEventHandler` and an `async fn handle`.

- `type Event` is the event type it subscribes to: a `#[model_event]` type, read from the row's
  JSON with serde.
- `name()` is the handler's id. It is written on every notification row, so treat it as
  permanent; [Renaming a handler](#renaming-a-handler) shows how to change it.
- `handle(envelope)` does the work. `Ok(())` is a success; an `Err` is a failure, retried later.
- `aliases()` is optional: empty unless you override it.
- `timeout()` is optional: `None` unless you override it, which takes the job's limit, 1 minute
  unless set. See [Handler time limit](#handler-time-limit).

A blocking `EventHandler` is also an `AsyncEventHandler`, so one registry holds both kinds.

**The envelope** carries the event and where it came from:

| field | |
| --- | --- |
| `event` | the typed event |
| `event_id` | the `events` row's id: the same on every retry of this delivery. A natural idempotency key |
| `namespace` | the service that wrote it |
| `action_id`, `action_name` | the action that produced it |
| `action_params` | that action's params, as JSON text |
| `started_date`, `completion_date`, `event_date` | when, in UTC |
| `model_id`, `model_type` | the model it belongs to, as text |

Handlers are registered by hand, where you can read them:

```rust
use ekbatan::local_event_handler::EventHandlerRegistry;

let handlers = EventHandlerRegistry::builder()
    .with_handler(WalletMoneyDepositedEventHandler::new(executor.clone()))
    .build()?;
```

`build()` refuses, with `Error::Invalid`:

- a blank name or alias;
- a name or alias used twice, so the same handler registered twice is refused too;
- an alias that repeats the handler's own name;
- two event types with one short name, from two modules (`Event type simple name collision:
  ...`): handlers subscribe by that name, so it would mean two things;
- a `timeout()` of zero (`Handler 'h' returned a timeout() of PT0S; ...`).

Several handlers may subscribe to one event type; each gets its own notification row and its
own retries.

Subscriptions are by the event type's **short name**, which is what the outbox stores in
`events.event_type` (`WalletMoneyDepositedEvent`).

A handler runs **after** the action that emitted its event has committed: later, in the handling
job, never inside the action.

## Wiring

Three registries meet here: your `DatabaseRegistry`, the `EventHandlerRegistry`, and the
`JobRegistry` that runs the jobs. From the examples:

```rust
use ekbatan::local_event_handler::{
    EventFanoutJob, EventHandlerRegistry, EventHandlingJob, LocalEventHandlerConfig,
};

let handler_config = match &config.local_event_handler {
    Some(section) => LocalEventHandlerConfig::from_value(section)?,
    None => LocalEventHandlerConfig::default(),
};
let mut jobs = JobRegistry::builder()
    .connection_provider(pool_for("jobs_config")?)
    .jobs_config(&jobs_config);
if handler_config.handling_enabled {
    let handlers = || {
        EventHandlerRegistry::builder()
            .with_handler(WalletMoneyDepositedEventHandler::new(executor.clone()))
            .build()
    };
    jobs = jobs
        .with_job(handler_config.fanout_job(EventFanoutJob::new(registry.clone(), handlers()?)))
        .with_job(handler_config.handling_job(EventHandlingJob::new(registry.clone(), handlers()?)));
}
let jobs = jobs.build().await?;
jobs.start().await?;
```

Each job takes its own `EventHandlerRegistry`, hence the closure that builds one for each. The
executor already writes every event with `delivered = false`, so fan-out sees it with nothing
else to set.

**The jobs do not read `handling.enabled` themselves.** It is a switch for your wiring, as above.
A job you add to the registry runs. Some deployments want fan-out in one process and handling in
a separate worker: add only the job each process should run.

The jobs' own builder methods, if you do not go through the config:

| `EventFanoutJob` | `EventHandlingJob` |
| --- | --- |
| `.poll_delay(d)` (1s) | `.poll_delay(d)` (1s) |
| `.batch_size(n)` (200) | `.batch_size(n)` (100) |
| `.name("...")` (`ekbatan-event-fanout`) | `.name("...")` (`ekbatan-event-handling`) |
| `.clock(c)` | `.max_backoff_cap(d)` (5 minutes) |
| | `.retention_window(d)` (7 days) |
| | `.handler_timeout(d)` (1 minute) |
| | `.handler_timeout_enabled(b)` (on) |
| | `.clock(c)` |

The name is the job's row in `scheduled_tasks`. `.handler_timeout(d)` returns a `Result`: zero
is refused. A zero delay, size, cap or window is refused when the job registry takes the job, with
a message such as `batch_size must be positive`.

## Configuration

`ekbatan.local_event_handler` in the config file, read by `LocalEventHandlerConfig::from_value`;
`fanout_job(...)` and `handling_job(...)` apply what is set:

```json
"local_event_handler": {
  "fanout_poll_delay": "PT1S",
  "fanout_batch_size": 200,
  "handling_poll_delay": "PT1S",
  "handling_batch_size": 100,
  "handling_max_backoff_cap": "PT5M",
  "handling_retention_window": "P7D",
  "handling_handler_timeout": "PT1M",
  "handling_handler_timeout_enabled": true,
  "handling": { "enabled": true }
}
```

Durations are ISO-8601 text and must be positive; batch sizes are whole numbers above 0. A key
that means nothing is refused. See [Config files](/reference/config-files/#local_event_handler).

## Schema

This path needs [`event_notifications`](/reference/tables/event-notifications/) and
[`scheduled_tasks`](/reference/tables/scheduled-tasks/) beside
[`events`](/reference/tables/events/), and an index on `events` for the fan-out read - partial on
PostgreSQL and SQLite, composite on MySQL and MariaDB. The examples' migrations have all of it.
The two jobs are rows in the job registry's table, so they follow its
[`jobs.schema`](/reference/tables/scheduled-tasks/#services-sharing-one-database): give each service on one database its own, or the
second service's events are never handled.

## Fan-out

Each round, on **every shard at the same time**:

1. Read up to `batch_size` undelivered events whose `event_type` **currently has a handler**:
   `delivered = FALSE AND event_type IN (...)`, oldest `event_date` first. The read goes to the
   shard's replica if it has one, else to its primary.
2. In one transaction on the primary, insert one notification row per event and subscribed
   handler, with the event's columns copied: `PENDING`, `attempts = 0`,
   `next_retry_at = event_date`. So an older event fanned out late is still handled first.
3. Mark those events `delivered = TRUE`, and commit.
4. Go round again at once if anything was read on any shard; otherwise wait the poll delay.

**Safe to repeat.** A notification that is already there is skipped, not an error: the insert
ignores a row whose `(event_id, handler_name)` exists. So when two fan-outs read the same events
at once, or a replica that is behind still shows events fanned out already, nothing new is
written and no handler gets the event twice.

**Action rows are skipped.** An action that emitted no event still writes one row, with
`event_type` null. There is no handler to call for it.

**Events with no handler yet stay undelivered.** Deploy a handler for them later, and the next
round fans the older rows out too. No event is marked done while nobody could receive it.

## Handling

Each round, on **every shard at the same time**:

1. Read up to `batch_size` due notifications **from the shard's primary**:
   `state IN ('PENDING','FAILED') AND next_retry_at <= now`, oldest first.
2. **Already too old:** a row whose `event_date + retention_window` has passed goes straight to
   `EXPIRED`, without calling the handler.
3. Call the handlers for the rest of the batch:
   - it returns `Ok` → `SUCCEEDED`, `attempts + 1`;
   - it returns `Err`, and the next try would still fall inside the window → `FAILED`,
     `attempts + 1`, `next_retry_at = now + backoff`;
   - it returns `Err`, and the next try would fall past `event_date + retention_window` →
     `EXPIRED`, `attempts + 1`, at once;
   - it runs past its [time limit](#handler-time-limit) → as if it returned `Err`.
4. Write the outcomes, one `UPDATE` per group of rows with the same outcome. There is no
   transaction around them: if one write fails, the ones before it stay written.
5. Go round again if anything was read; otherwise wait the poll delay.

The wait before the next try doubles each time, up to the cap: `30s x 2^(attempts - 1)`, at most 5
minutes. So 30s, 1m, 2m, 4m, then 5m each time, until the 7-day window closes. `backoff_delay`
computes it.

Rows that expire are logged at `ERROR`, grouped by handler - `DISCARDED ... event
notification(s) for handler '...'` - with an example event id: those events will never be
delivered to that handler.

**The handlers of one batch run at the same time.** Each delivery runs in a task of its own, up
to `batch_size` at once, so your handler runs alongside other handlers and other calls to
itself. If it keeps state between calls, that is the thing to look at. A blocking handler runs
there through `block_in_place`, so it doesn't hold the others up; on a current-thread runtime,
which has no worker to spare, it runs on a thread of its own (`spawn_blocking`), side by side
all the same.

**A panic is a failed delivery.** A handler that panics is caught and treated as an `Err`: its
delivery is retried with backoff, then expired after the retention window. The rest of the
batch is recorded as usual. Still, return an `Err` for anything that can fail and keep panics
for bugs.

What the job logs (target `ekbatan::local_event_handler::jobs`):

| when | level | line |
| --- | --- | --- |
| a handler returns `Err` | `WARN` | `Handler 'h' failed while processing event <id> (attempts=n): <error>` |
| a handler panics | `ERROR` | `Handler 'h' panicked while processing event <id> (attempts=n): <message>` |
| a handler runs past its limit | `WARN` | `Handler 'h' timed out after PT1M while processing event <id> (attempts=n)` |
| rows expire | `ERROR` | `DISCARDED n event notification(s) for handler 'h' - each <reason> (PT168H). These events will never be delivered. Example event: <id> (attempts=n).` |

The window in the `DISCARDED` line and the limit in the `timed out` line are written as ISO-8601
durations, as in the config.

The jobs count their work in OpenTelemetry: see
[Observability](/reference/runtime/observability/).

## Handler time limit

Each handler call may run for **1 minute**. Past that, the job stops waiting for it, records it
as failed, and moves on. One stuck call can't hold up the rest of its batch, later events or
`stop()`.

| | in code | in the config file | unless set |
| --- | --- | --- | --- |
| the limit | `.handler_timeout(d)` on `EventHandlingJob` | `handling_handler_timeout` | 1 minute |
| the switch | `.handler_timeout_enabled(b)` | `handling_handler_timeout_enabled` | on |
| one handler's own limit | its `timeout()` | - | the job's limit |

A handler's own limit wins over the job's, longer or shorter:

```rust
fn timeout(&self) -> Option<Duration> {
    Some(Duration::from_secs(5 * 60)) // builds a big report
}
```

It is asked once, when the registry is built. `None`, the default, takes the job's limit. Zero
is refused in both places. Switched off, there is no limit at all, the handlers' own included:
the job waits for every call however long it takes, as it did before the limit existed.

**What happens past the limit.** The limit counts from when the call starts. The call is
recorded as if it returned `Err`: `FAILED`, `attempts + 1`, tried again after its backoff, or
`EXPIRED` if that would fall past the retention window. The rest of its batch is saved as usual.
The job logs one line at `WARN`,
`Handler 'h' timed out after PT1M while processing event <id> (attempts=n)`, and
`ekbatan.events.handler.duration` records the call with `outcome = timed_out`.

**An async handler is stopped**: it is dropped at the `.await` it is waiting on and never runs
again. **A blocking handler can't be stopped.** It keeps its thread and runs until it returns.
Whatever it does after the limit is ignored: no log line, no metric, no write to its row. The
runtime carries on without that thread, so later handlers still run, but each stuck call keeps
one. When your program ends, the runtime waits for those threads, so a blocking handler that
never returns keeps the process from exiting. A runtime you build yourself can end with
`Runtime::shutdown_timeout`, which waits only as long as you say.

**A call that timed out may still have done its work**, or be about to: a blocking one runs on,
and an async one may be dropped just after its outside call went through. Its retry does the
work again: one more reason [handlers must be safe to repeat](#handlers-must-be-safe-to-repeat).

**Give every outside call its own timeout** (HTTP, database, queue), shorter than the handler's
limit. The job's limit is the last resort: it frees the batch, but a blocking call it gives up on
still holds its thread.

## Handlers must be safe to repeat

Delivery is **at least once**: never less, occasionally more. A handler runs twice when:

- it succeeds, and the process dies before the row is marked `SUCCEEDED`;
- it partly succeeds (the email goes out, the next write fails) and returns `Err`;
- it runs past its [time limit](#handler-time-limit) after its work went through, or, being
  blocking, does its work after the limit;
- the handling job's run stops heartbeating for 60 seconds (on the defaults) and another instance
  takes it over. Running *long* does not cause this; the heartbeat has its own loop.

What works:

- **An insert that ignores a duplicate**, keyed on `envelope.event_id`.
- **An update whose `WHERE` checks the state it expects.** The first call moves the row on;
  repeats change nothing.
- **An idempotency key** on an outside call: pass `envelope.event_id`.
- **An action** whose params carry the source event id, so the next reader can drop duplicates.

What you must not rely on:

- the order **between** events: each shard drains its own backlog, and one batch runs together;
- the order between the handlers of one event;
- the handler being called *exactly* once. Plan for two.

## Starting another action from a handler

A handler may take the executor and run another action. From the examples, each deposit becomes
a notification:

```rust
fn handle(&self, envelope: EventEnvelope<WalletMoneyDepositedEvent>) -> Result<(), Error> {
    let wallet_id: Uuid = envelope
        .model_id
        .as_deref()
        .and_then(|id| id.parse().ok())
        .ok_or_else(|| Error::Unexpected("a deposit event without its wallet id".to_owned()))?;
    let params: serde_json::Value = serde_json::from_str(&envelope.action_params)?;
    let Some(recipient) = params["recipient"].as_str() else {
        return Ok(());
    };
    let message = format!(
        "Deposit of {} received. New balance: {}.",
        envelope.event.amount, envelope.event.new_balance
    );
    self.executor.execute::<CreateNotificationAction>(
        Some("wallet-handler"),
        create_notification_action::Params {
            wallet_id,
            kind: "MONEY_DEPOSITED".to_owned(),
            recipient: recipient.to_owned(),
            message,
        },
    )?;
    Ok(())
}
```

This is the right place for one action to follow from another's effect. The first action has
already committed, so the new one gets its own transaction, its own retries and its own event
rows. It is what a [saga](/learn/sagas/) is built from.

What a handler must **not** do is take a connection and write directly. A write outside an action
writes no event row, so the change has no event to explain it.

## Renaming a handler

A handler's `name()` is written on every notification row. Rename the type freely; rename
`name()`, and the rows already queued under the old name match no handler. Each try on them fails
with `No handler registered with name: <old name> (event <id>)`, logged as a warning and retried
like any failure, until the retention window passes and they expire.

Keep the old name in `aliases()`:

```rust
fn aliases(&self) -> Vec<String> {
    vec!["wallet-deposit-alert".to_owned()] // what it used to be
}
```

New rows carry the new name; queued rows under the old one still reach this handler. Aliases are
lookup only: they do not replay history or add a second subscription. Drop the alias once no row
is left waiting under the old name:

```sql
SELECT state, COUNT(*) FROM eventlog.event_notifications
WHERE handler_name = 'wallet-deposit-alert' AND state IN ('PENDING', 'FAILED')
GROUP BY state;
```

## Tested

On PostgreSQL, MySQL, MariaDB and SQLite (`wallet-example/tests/local_event_handler.rs`): one
notification per event and handler, typed delivery, events fanned out a second time skipped, a
failing handler retried after its backoff, a hopeless one expired, an old event expired without
calling its handler, unique names, both jobs running end to end in a `JobRegistry`, ended by
`stop()`, and both jobs waiting on a 30-second poll delay seeing `stop()` at once.

Ekbatan for Java's own scenarios run here too, by their names, on the same four databases
(`wallet-example/tests/local_event_handler_ported.rs`), and `events_twins` compares this port's
outbox, fan-out and handling with Java's, line by line, on PostgreSQL, MySQL and MariaDB.

The time limit has tests of its own on the same four databases
(`wallet-example/tests/handler_timeout.rs`): a stuck call given up on while the rest of its
batch is saved, async and blocking; a handler's own limit, longer and shorter; the limit off; a
later event handled and `stop()` quick while a handler is stuck; a timed-out row expiring; the
same limit on a current-thread runtime; zero refused; the settings read from YAML and TOML
files.

## See also

- [The outbox](/learn/outbox/) - where these events come from
- [Consuming events](/learn/consuming-events/) - the ways to read the outbox, this one among them
- [Types across ports](/reference/events/types-across-ports/) - what changes when another
  language's service reads your events
- [`event_notifications`](/reference/tables/event-notifications/) - the table and its states
- [Distributed jobs](/reference/jobs/distributed-jobs/) - what both jobs are
