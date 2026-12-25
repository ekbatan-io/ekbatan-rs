# Handler time limit: ledger (Java, Python, Rust)

Asked by the user on 2026-12-25, after the stuck-handler runs: "implement it now ... for both java
python and rust". One handler that never returns used to stop all local handling (proven in all
three ports). This adds a time limit per handler call. Every row below is settled only by a run.

## The design (agreed with the user)

- **A global limit** for every handler call, default **1 minute** (`PT1M`). ISO-8601 duration like
  every other Ekbatan duration. Zero or negative is refused.
- **An on/off switch**, on unless set. Off means off: no handler is ever cut off, including handlers
  that declare their own limit. The job then waits exactly as it did before this change.
- **A limit per handler**: a method on the handler, beside `aliases()`, that returns "nothing" by
  default. Nothing = use the global limit. A value = this handler's own limit, shorter or longer.
  Zero or negative is refused when the handler is registered (startup), naming the handler.
- **Set in code or config**: the global limit and the switch in code (the handling job's builder,
  beside the retention window) and in the config file (beside `handling-retention-window`), in all
  three ports, plus Java's three starters. The per-handler limit only in code, on the handler.
- **Which wins**: switch off -> no limit at all. Otherwise the handler's own limit, else the global
  one, else 1 minute.

## Names (Python and Rust names are Java's in snake_case)

| What | Java | Python | Rust |
|---|---|---|---|
| Global limit on the job builder | `handlerTimeout(Duration)` | `handler_timeout(timedelta)` | `handler_timeout(Duration)` |
| Switch on the job builder | `handlerTimeoutEnabled(boolean)` | `handler_timeout_enabled(bool)` | `handler_timeout_enabled(bool)` |
| Config holder fields | `handlingHandlerTimeout`, `handlingHandlerTimeoutEnabled` (Optional) | `handling_handler_timeout`, `handling_handler_timeout_enabled` (None = not set) | `handling_handler_timeout`, `handling_handler_timeout_enabled` (`Option`) |
| Config keys | `ekbatan.local-event-handler.handling-handler-timeout`, `...handling-handler-timeout-enabled` (camelCase also read, as today) | the spellings Python's config reads today for its other `handling-*` keys | `handling_handler_timeout`, `handling_handler_timeout_enabled` (camel and kebab also read, as today) |
| Per-handler method | `default Optional<Duration> timeout()` returning `Optional.empty()` | `def timeout(self) -> timedelta \| None` returning `None`, on both handler kinds | `fn timeout(&self) -> Option<Duration>` returning `None`, on both traits |

## What happens when a call runs past its limit

1. The limit counts from the moment the handler actually starts (not from when it was queued).
2. The job stops waiting for it and asks it to stop: Java interrupts its virtual thread
   (`Future.cancel(true)`); an async handler in Python or Rust is cancelled. A blocking handler in
   Python or Rust cannot be stopped: it runs on in the background and its late result is ignored.
3. Its row is recorded exactly like a handler that threw: `FAILED`, attempts + 1, `next_retry_at`
   from the usual backoff - or `EXPIRED` (with the usual DISCARDED line) if that retry would land past
   the retention window.
4. One WARN line, the same level as a handler that threw, worded:
   `Handler '{name}' timed out after {limit} while processing event {event_id} (attempts={attempts})`
   with the limit written as Java's `Duration.toString()` writes it (`PT1M`, `PT1S`, `PT0.5S`) and
   `attempts` the row's count before this try, as in the existing "threw" line.
5. The per-call duration metric (`ekbatan.events.handler.duration`) gets a third `outcome` value,
   `timed_out`, recorded when the job gives up, with the time waited. The `ekbatan.events.handled`
   counter is unchanged (the row's outcome is `failed_retry` or `expired_postfailure`).
6. The rest of the batch is saved as usual and the job moves on.
7. When an abandoned handler ends later: nothing is logged, recorded, or written. Exactly one log
   line per timeout (Java's "interrupted" WARN must not appear as a second line for it).
8. A stuck handler must not hold back later rounds or shutdown: no waiting on it when the batch's
   executor/pool is closed; no pool that stuck threads can fill up so that later handlers never start.

## Exact messages

| Case | Java | Python and Rust |
|---|---|---|
| Global zero or negative (job build) | `handlerTimeout must be more than zero (left out, it is 1 minute); to turn the limit off, set handlerTimeoutEnabled to false` | `handler_timeout must be more than zero (left out, it is 1 minute); to turn the limit off, set handler_timeout_enabled to false` |
| Per-handler zero or negative (registration) | `Handler '{name}' returned a timeout() of {value}; it must be more than zero, or Optional.empty() to use the job's handlerTimeout` | `Handler '{name}' returned a timeout() of {value}; it must be more than zero, or None to use the job's handler_timeout` |

`{value}` is written as Java's `Duration.toString()` writes it.

## Tests each port adds (on every database the port's local-handler tests run on)

- A stuck handler (blocks until the test releases it) and a quick one in one batch, global limit 1 s:
  the round returns in about 1 s; stuck = `FAILED`, attempts 1, `next_retry_at - updated_date` =
  30 s; quick = `SUCCEEDED`; one timeout line; the stuck handler saw the stop request where the port
  can deliver one.
- A handler's own limit wins: own `PT5S` sleeping 2 s under a 1 s global -> `SUCCEEDED`; own 1 s
  under a 1 minute global -> cut off after 1 s.
- Switch off: the round does not return while the stuck handler waits (bounded check, e.g. 3 s);
  after release everything is saved as before.
- In the real job loop, with a handler stuck: a later event for another handler is handled.
- A timed-out row whose next retry would pass the retention window becomes `EXPIRED`.
- Validation: both messages above; null/None where the port has it; a bare number in config
  refused as today.
- Config-file tests: the two keys read from a real config file (each Java starter, Python, Rust),
  zero refused, switch off honoured.
- A regression proof: with the change reverted the stuck-handler test hangs or fails.

## Twin check

Each port writes the same probe lines (PostgreSQL) to
`/private/tmp/claude-501/-Users-mike-workspace-ekbatan/638f43a9-7b33-41da-b60d-c7f576e756fb/scratchpad/handler-timeout-twins/<java|python|rust>.txt`:

```
PROBE twin.round_seconds: 2
PROBE twin.stuck: FAILED attempts=1 retry_in=PT30S
PROBE twin.quick: SUCCEEDED attempts=0
PROBE twin.patient: SUCCEEDED attempts=0
PROBE twin.log: Handler 'stuck' timed out after PT1S while processing event <id> (attempts=0)
PROBE twin.stuck_stopped(blocking): yes|no
PROBE twin.stuck_stopped(async): yes|no        (Python and Rust only)
PROBE off.round_returned_before_release: no
PROBE off.quick_after_release: SUCCEEDED
PROBE later.new_event_handled_while_stuck: yes
PROBE validate.global_zero: <message>
PROBE validate.handler_zero: <message>
PROBE config.timeout: PT2S
PROBE config.enabled: false
```

Scenario: global limit `PT1S`, switch on; handlers `stuck` (event A, no own limit, blocks until
released), `quick` (event B), `patient` (event C, own limit `PT5S`, sleeps 2 s); one action emits
A, B and C; fan-out once; one round on one shard. `round_seconds` is whole seconds, rounded down.
Expected differences: setting names in messages (camelCase vs snake_case), and a blocking handler
in Python and Rust can't be stopped.

## Progress

| Port | Code | Tests | Docs and website | Twin lines | Commits |
|---|---|---|---|---|---|
| Java | | | | | uncommitted (the user commits Java) |
| Python | | | | | |
| Rust | | | | | |
