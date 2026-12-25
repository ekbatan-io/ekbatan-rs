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
PROBE twin.quick: SUCCEEDED attempts=1
PROBE twin.patient: SUCCEEDED attempts=1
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

A success counts as an attempt in all three ports (Java's `markSucceededAll` adds 1), so `quick`
and `patient` show `attempts=1`. The first version of this ledger said 0; that was wrong. All three
ports used one event type with three handlers instead of A, B and C: still three rows in one batch.

## Progress (all done 2026-12-26)

| Port | Code | Tests (all pass) | Docs and website | Twin lines | Commits |
|---|---|---|---|---|---|
| Java | `EventHandler.timeout()`, job limit and switch, registry check, config holder and the three starters; retention-window description corrected | module 31; integration PostgreSQL 17, MySQL 19, MariaDB 17 (6 new each); starters Spring 46, Micronaut 53, Quarkus 65; DI apps with real config files 5, 28, 5; old code put back: 3 of 3 stuck tests fail; default limit run: cut off at 60.0 s | local event handler, Spring settings, observability, two learn pages; website twins | match | uncommitted (the user commits Java) |
| Python | both handler kinds, job limit and switch, config holder and config file; daemon-thread pool that replaces a stuck worker, so stuck threads never fill it and never hold `close()` or exit | unit 2370; event and handler integration on SQLite, PostgreSQL, MySQL, MariaDB 567; new 93; with the OpenTelemetry SDK 3583; gevent 22; old path forced back: the round takes 30 s | local event handler, config file, observability; website twins | identical to Rust | EKB-0637, EKB-0638 |
| Rust | both traits, job limit and switch, config holder and config file; a blocking handler runs with `block_in_place` on a multi-thread runtime and `spawn_blocking` on a current-thread one, so the limit holds on both | `handler_timeout` 6; `local_event_handler` on 4 databases; `_ported` 5; unit 14; config 34; two code breaks both caught; current-thread break caught | six pages with their website twins | identical to Python | EKB-0237, EKB-0238, EKB-0239 |

## Twin result

Python and Rust print identical lines. Java differs only where expected:
- Java stops a blocking handler (the interrupt ends its wait); Python and Rust can't stop one, only an
  async handler, which they cancel.
- Setting names in the two messages: `handlerTimeout` and `Optional.empty()` in Java,
  `handler_timeout` and `None` in Python and Rust.

The metric probes (Java, Python) agree: one `timed_out` call of about 1 s, one `failed_retry` row.

## Left as they are (reported to the user)

- **Rust only:** a blocking handler that never returns keeps the process from exiting, because
  tokio's runtime waits for it at the end of `main`; documented, with `Runtime::shutdown_timeout` as
  the way out. Java's virtual threads and Python's daemon threads don't hold the exit.
- **Rust, current-thread runtime:** stuck blocking calls take threads from tokio's blocking pool (512
  unless `max_blocking_threads` is set); once it is full, new blocking calls wait, time out without
  running and are retried. Not in the docs.
- **Code and config both set the limit** (each port follows its existing pattern for every handling
  setting, so this predates the change): Python's job builder wins over the config file; in Rust the
  app applies the file with `LocalEventHandlerConfig::handling_job(job)`, so whatever the app does
  last wins; Java's starters build the job from the config, and an app's own job bean replaces it.
  Worth settling for all settings with worry 1's "code, then config, then default".
- **Where zero is refused:** Python's and Rust's config readers refuse it naming the config key; Java's
  config passes it on and the job refuses it naming `handlerTimeout`. All three job builders refuse
  it.
- **Python:** `HandlerLoop.run` gained a `timeout=` argument (raises `TimeLimitReached`, a
  `TimeoutError`).
- **Java's "please stop" mark** (worry 5): separate, not part of this work; offered to the user.
