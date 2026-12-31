# Porting plan

A dedicated crate, `db-scheduler`: a port of kagkarlsson/db-scheduler@e2c911b, the commit
ekbatan-py's port (`ekbatan-py/db-scheduler`) is of. The user's request (2026-12-06): the Rust
version gets a dedicated and very thorough implementation, as Python's, with as many tests as it
takes to make it reliable. ekbatan's `distributed_jobs` then runs on it, as Java's ekbatan runs on
db-scheduler and Python's on its port.

The checklists are `FILE-LEDGER.md` (every Java source file) and `TEST-LEDGER.md` (every Java test
method, then every test in ekbatan-py's port). `java-api-inventory.md` and `java-test-inventory.md`
are ekbatan-py's machine extraction of the same commit. The Java source is at
`~/workspace/db-scheduler` (checked out at e2c911b).

## How each layer is done

Bottom-up, so each layer is tested against layers already proven, not against mocks. For each
layer: read the Java files whole, and the Java tests and ekbatan-py's tests for them; write the
Rust tests; watch them fail; implement; mark the ledgers. ekbatan-py's port is the second
reference: where it found a Java bug or a trap (its "deliberate differences"), the Rust port
starts from what it learned.

## Layers

| # | Layer | Java classes | State |
| --- | --- | --- | --- |
| 1 | Clock | `Clock`, `SystemClock`, `SettableClock` | done |
| 1 | Schedules | `Schedule`, `FixedDelay`, `Daily`, `CronSchedule`, `CronStyle`, `DisabledSchedule`, `Schedules`, the parsers | done (`PersistentCronSchedule` came with layer 4) |
| 2 | Task model | `TaskInstance`, `TaskInstanceId`, `Execution`, `ExecutionComplete`, `ExecutionFailed`, `Priority`, `SchedulableInstance`, `TaskDescriptor`, `RescheduleUpdate`, `ScheduleAndData` | done |
| 3 | Handlers | `CompletionHandler`, `FailureHandler`, `DeadExecutionHandler`, `MaxRetriesExceededListener`, `ExecutionOperations` | done (with the parts of `Serializer`, `TaskRepository` and `SchedulerListener` they use) |
| 4 | Tasks | `Task`, `AbstractTask`, `ExecutionContext`, `OneTimeTask`, `RecurringTask`, `CustomTask`, `RecurringTaskWithPersistentSchedule`, `Tasks`, `PersistentCronSchedule` | done (scheduling on startup moves to layer 8; `ExecutionContext` holds the execution until the scheduler exists) |
| 5 | Serializer | `Serializer`, `JsonSerializer`, `SerializerWithFallbackDeserializers`, the schedules kept in data (Java's `ScheduleMixin` and Gson adapters) | done |
| 6 | Repository | `TaskRepository`, `JdbcTaskRepository`, `JdbcCustomization` per database, the schema, the `DataSource` and the crate's pool | done (with `ScheduledExecutionsFilter`, `ExecutionTimeAndId` and `TaskSummary`, which the repository's listings need) |
| 7 | Resolution | `TaskResolver`, `Resolvable` | done (with layer 6: the repository resolves each row it reads) |
| 8 | Client | `SchedulerClient`, `ScheduledExecution`, `ClientEvent`; scheduling on startup: `OnStartup`, `ScheduleOnStartup`, `ScheduleOnceOnStartup`, `ScheduleRecurringOnStartup` and the builders' `initialData`, `doNotScheduleOnStartup`, `scheduleOnStartup` | done (`SchedulerName` moves to layer 10, with the scheduler that names itself; running what the client scheduled is tested again with the manual scheduler, layer 12) |
| 9 | Execution | `Executor`, `ExecutorUtils`, `DueExecutionsBatch`, `FetchCandidates`, `LockAndFetchCandidates`, `ExecutePicked`, `ExceptionUtils`, `PollStrategy`, `PollingStrategyConfig` | done (with what running an execution needs from layers 10 and 11: `SchedulerState`, `HeartbeatConfig`, `HeartbeatState`, `CurrentlyExecuting`, `ExecutionInterceptor`, `ExecutionChain`, `ConfigurableLogger`, `LogLevel` and the listeners' other callbacks; the scheduler wires it all in layer 10) |
| 10 | Scheduler | `Scheduler`, `SchedulerBuilder`, `SchedulerName`, `Waiter`, `RunUntilShutdown`, `RunAndLogErrors`, `ImmediateCheckForDueExecutions`, `StringUtils` | done (`StringUtils` came with layer 6, as the 50-character cut of `picked_by`; the tests that drive Java's manual scheduler wait for layer 12) |
| 11 | Events | `StatsRegistry`, `StatsRegistryAdapter`, `MicrometerStatsRegistry` | done (the listeners and interceptors came with layers 3, 7 and 9; Micrometer's registry is on OpenTelemetry) |
| 12 | Test helpers | `TestHelper`, `ManualScheduler` | done (`SettableClock` came with layer 1; Java's `DirectExecutorService` is the executor's direct mode) |
| 13 | ekbatan | `distributed_jobs` on this crate (Java's `JobRegistry` over db-scheduler) | done (steps and test map in `LAYER-13.md`; the old claim code is gone; judgement calls in DECISIONS, layer 13) |

## The Rust shape

- **Databases**: PostgreSQL, MySQL, MariaDB and SQLite, the four ekbatan-rs supports (not
  Oracle, SQL Server or HSQLDB).
- **Database access**: Diesel and diesel-async, as the rest of ekbatan-rs. The seam is a
  `DataSource`, as in Java: something that lends a connection, here a PostgreSQL, MySQL,
  MariaDB or SQLite one. ekbatan lends its pools through it; the crate has its own pooled `DataSource`
  (`PooledDataSource`, bb8) for use without ekbatan, and for its tests. A lent connection must
  report the rows a statement found, not only those it changed (diesel-async's connections do;
  the heartbeat relies on it), and, on MySQL and MariaDB, run its session in UTC if the time
  columns are `TIMESTAMP` (diesel-async's connections do).
- **Statements**: Java's SQL, as text through `diesel::sql_query`, so the table name can be chosen
  at run time (Java's `tableName`); it must be an identifier, perhaps with a schema.
- **Async**: the scheduler runs on tokio. Java's thread pool of `threads` becomes that many
  permits; a task's handler is async, with a blocking form run off the async threads.
- **Times**: `chrono::DateTime<Utc>`. Named zones (Java's `ZoneId`) with chrono-tz.

## Deliberate differences, and why

Recorded as they are made, not at the end.

| Java | here | why |
| --- | --- | --- |
| `DataSource` (JDBC) | `DataSource` lending a Diesel async connection | Rust has no JDBC; Diesel is ekbatan-rs's database layer |
| `Serializable` / `JavaSerializer` | not ported | as ekbatan-py: no Rust counterpart, and Java-native serialization is a deserialization risk. JSON (serde) is the default |
| Oracle, SQL Server, HSQLDB customizations | not ported | ekbatan-rs supports PostgreSQL, MySQL, MariaDB and SQLite only |
| SQLite through xerial's JDBC driver; Java's `SqliteCompatibilityTest` runs on `jdbc:sqlite:memory:myDb` with a pool of one | Diesel's SQLite (`jdbc::sqlite`), each call on tokio's blocking threads; every transaction starts `BEGIN IMMEDIATE`; the crate's pool opens a file (`sqlite://jobs.db`), several connections to it; all of Java's `CompatibilityTest` and every other database case run on such a file | SQLite blocks its thread while it reads or writes, so it must not run on the async ones. A plain `BEGIN` fails at once ("database is locked") when a reader turns writer after another writer got in; `BEGIN IMMEDIATE` takes the write lock first and waits up to `busy_timeout`. A file, not memory: an in-memory database is one connection's own |
| `Schedule.getNextExecutionTime` returns an `Instant` and may throw | returns `Result<Instant, Error>` | Rust has no exceptions; asking a disabled schedule for a time is an error value |
| `DisabledSchedule.isDeterministic()` throws | `false` | a `bool` has no room for an error, and nothing asks: a disabled schedule is checked for being disabled first |
| `FixedDelay.of(Duration.ZERO)` is allowed (the task runs back to back); `ofSeconds(0)` and the others refuse it | every constructor refuses zero | one rule for all; a zero delay is a mistake |
| `SystemClock` gives nanoseconds where the platform has them | truncated to microseconds | the precision of every database column it is written to, so a time read back equals the one held |
| `SettableClock` starts at 2024-01-01 12:00 in the machine's zone | at 2024-01-01 12:00 UTC | the same instant on every machine |
| `ZoneId.systemDefault()`, the zone of a daily or cron schedule given none, with a `TZ` that names no zone: the C library's offset at that moment, as a fixed zone (`GMT`, `GMT+01:00`); for Java's own three-letter ids (`PST`), the zone Java maps them to | a warning, then the system's setting (`/etc/localtime`), then UTC. A `TZ` that names a zone comes first, as in Java, `:` and `posix/` passed over, on Unix only | as ekbatan-py: a fixed offset is an hour out after the next clock change, and the warning says the setting was not understood |
| cron-utils finds the cron times | `cron.rs` reads the patterns as cron-utils does; the `croner` crate finds the times | see "Cron" below |
| `TaskInstance` holds a data supplier, so a fetched row is deserialized only when read | holds the data; an `Execution` carries the stored bytes | the same saving: a task turns the bytes into its type only for the executions it runs |
| `TaskInstance.Builder.build()` without data gives null; `scheduledAccordingToData()` throws if the data has no schedule | the first needs `T: Default`, the second `T: ScheduleAndData`, both checked when compiling | a mistake found by the compiler, not at run time (doc tests prove both refusals) |
| `SchedulableInstance.Builder` | `TaskInstanceBuilder` (same methods) | one builder |
| `TaskWithDataDescriptor`, `TaskWithoutDataDescriptor` (deprecated) | not ported | `SimpleTaskDescriptor::<T>` / `::<()>` do the same |
| `PlainScheduleAndData.toString()` uses the data's `toString()` | the data's `Debug` form | data types rarely implement `Display` |
| `Serializer`: `byte[] serialize(Object)`, `<T> T deserialize(Class<T>, byte[])` | data goes through a `serde_json::Value`; the trait turns `Value`s into bytes and back | object-safe without a new dependency, so the scheduler holds any serializer; a custom one deals only in `Value`s. Null data is NULL both ways. JSON object keys come out sorted, where Jackson keeps field order |
| handlers return `void` and may throw | async, returning `Result` | they run statements; the scheduler logs an error as Java logs a throw |
| a handler can be a lambda | `handler_fn(closure)` | Rust infers a closure's signature only from a direct `Fn` bound |
| `ReviveDeadExecution` and `OnCompleteReplace` read `Instant.now()` | the scheduler's clock (the completion's time, the operations' clock) | as ekbatan-py: a test clock moves them too |
| `MaxRetriesBuilder` throws when no retry behaviour was chosen | does not compile | a mistake found by the compiler |
| `MaxRetriesFailureHandler` (deprecated) | not ported | `max_retries(...)` does it |
| `consecutiveFailures + 1` wraps past `Integer.MAX_VALUE` | stops at `i32::MAX` | a negative count is nonsense |
| `TaskRepository` has three `reschedule` forms | one, taking a `RescheduleUpdate` | Java's two shorter forms only build one |
| `SchedulerListeners` catches what a listener throws | catches a listener's panic | the Rust form of a throw |
| `Task.execute` returns a `CompletionHandler` and may throw | async, returning `Result<Box<dyn CompletionHandler<T>>, _>`; a body returns `Result`, so errors convert with `?` | as the handlers |
| a task's body (`VoidExecutionHandler`, `StateReturningExecutionHandler`) is a lambda run on the scheduler's threads | `execute(async closure)`, or `execute_blocking(closure)`, run on tokio's blocking threads; the body takes the instance by value | blocking work on the async threads would hold up the scheduler. A panic in a blocking body comes through as a panic, as in an async one |
| `Tasks.oneTime(name, Class<T>)`, `recurring(name, schedule, Class<T>)`, `recurringWithPersistentSchedule(name, Class<T>)`, `custom(name, Class<T>)` | `one_time_with_data::<T>`, `recurring_with_data::<T>`, `recurring_with_persistent_schedule::<T>`, `custom::<T>` | Rust has no class objects; the type parameter is the data class |
| `RecurringTask.schedulableInstance(id)` makes the instance at MEDIUM | at the task's default priority (HIGH unless set) | Java's `OneTimeTask` and `CustomTask` already do so, and Java's own `AbstractTaskTest` says an instance gets the task's default priority. ekbatan-py keeps MEDIUM so its rows match Java's; this port shares nothing with Java at run time |
| `RecurringTaskWithPersistentSchedule.instance(id)` and `schedulableInstance(id)` throw | not there | a mistake found by the compiler (a doc test proves it); so is data that carries no schedule |
| after a plain run, `RecurringTaskWithPersistentSchedule` reads the schedule from the instance it ran | reads it again from the execution's stored data | the body takes the instance by value, and keeping a copy would need `T: Clone`. The bytes are the ones the instance was made from, so the time is the same; it costs one more read of the data per run |
| `RecurringTaskWithPersistentSchedule.toString()` starts with the class's package (`com.github...RecurringTaskWithPersistentSchedule name=t`) | `RecurringTaskWithPersistentSchedule name=t` | the package path is Java's; the other tasks' texts are Java's exactly |
| `PersistentCronSchedule` reads its pattern each time the schedule is asked for, so a bad pattern fails each run | reads it when made, and when read from a row | a mistake found at once |
| Gson, Jackson and Jackson 3 serializers, each with its own form for a duration (Gson milliseconds, Jackson seconds) | one JSON serializer; a schedule in data is kept in Gson's form (`{"type": "fixedDelay", "duration": 3600000}`), as ekbatan-py keeps it | nothing else reads the rows, so one form is enough |
| Gson writes a daily schedule's times in the machine's locale, short form (`8:00 AM` in one, `08:00` in another), dropping seconds | ISO `HH:MM:SS`, with a fraction of a second if there is one; `HH:MM` is read too | the same text on every machine, and no time cut short |
| Gson keeps a fixed delay as `toMillis()`, dropping a fraction of a millisecond | a delay with such a fraction is refused when written | a delay read back is the one written, or there is an error |
| a `DisabledSchedule` in data is written with a type name no reader knows | refused when written, with the reason; the cron pattern `-`, Java's way of pausing a schedule kept in data, is kept | the error comes when the data is written, not when it is read back |
| a data field of the abstract type `Schedule` takes any schedule | `Box<dyn Schedule>` takes the three that can be kept (cron, fixed delay, daily); `PlainScheduleAndData<Box<dyn Schedule>, D>` is a `ScheduleAndData` | Rust needs a concrete type to read into; a box of the trait is the open one |
| `scheduledAccordingToData()` and a persistent task's `schedulableInstance(id, data)` capture the data's schedule | the instance reads its time from its own data when asked | so the data need not be cloned (a `Box<dyn Schedule>` cannot be) |
| `JdbcTaskRepository` builds its statements as text for JDBC | the same text through Diesel's `sql_query`; the table name must be an identifier (perhaps `schema.table`) | the name is chosen at run time, which Diesel's typed tables do not allow; the check keeps the text safe to build |
| `JdbcCustomization` is an interface, with Oracle, SQL Server, SQLite and HSQLDB forms | a closed enum: PostgreSQL (the one-statement claim, or the generic one when told), MySQL before 8, MySQL 8 and later, MariaDB, SQLite | the four databases ekbatan-rs supports; MariaDB's and SQLite's lock-and-fetch stay off, as in Java (SQLite has no `SELECT ... FOR UPDATE`) |
| `persistTimestampInUTC`, `setInstant`/`getInstant`: times go through a calendar or the JVM's zone, and the MySQL forms warn when UTC is off | no such setting: a time is written and read as UTC (`timestamptz` on PostgreSQL, a zone-less UTC value on MySQL and MariaDB, UTC text on SQLite, which has no time type: `2026-12-13 06:30:00.123456`, which sorts as time) | one rule, and nothing can shift a time; tested with the session in another zone |
| `AutodetectJdbcCustomization` wraps the detected form and asks on first use | `JdbcCustomization::autodetect` asks (`SELECT VERSION()` on MySQL and MariaDB) when the repository is built without one | the answer, or the error, comes before the first statement |
| `priority` is written only when ordering by priority, and read as 0 otherwise | always written and read; NULL reads as MEDIUM; a priority outside SMALLINT is refused | a row holds what it is whatever the reader's setting (as ekbatan-py); the column is a SMALLINT |
| `replace` keeps the old row's priority | writes the new instance's | the new instance is what was asked for |
| `createBatch` is a JDBC batch: after a failure some rows may be in | one transaction of multi-row INSERTs, 1000 rows each: all or nothing | a failed batch leaves nothing half-written; Java's log line and error are kept |
| the summary counts with `SUM(CASE ...)` | `COUNT(CASE ...)`, ordered by task name | MySQL's `SUM` is a DECIMAL; the same numbers, in a stable order |
| listings take a `Consumer`; `getScheduledExecutions(filter, taskName, consumer)` is an overload | they return a `Vec`; `get_scheduled_executions_for_task` | Rust has no overloads; a listing is bounded by its filter's limit |
| `ScheduledExecutionsFilter.limit(0)` throws | returns a `Result` | a value from outside is an error, not a panic |
| `picked_by` is the scheduler's name cut to 50 UTF-16 units | 50 characters | the column's limit counts characters |
| `ExecutionTimeAndId.fromEncodedString` reads `(\d+),(\d+):(.*)`: a cursor before 1970, or with a line break in its id, does not read back | both read back; Java's form is written | a cursor it wrote reads back |
| Hikari pools the connections | `PooledDataSource`: bb8 over diesel-async; no connection until one is asked for; one idle for more than half a second is checked before it is lent (Hikari's rule); a failed connect fails the call at once with the database's reason; the URL and the password are never shown | no TLS options yet (DECISIONS-TO-REVIEW) |
| `SchedulerClient` is an interface, `StandardSchedulerClient` its implementation | one struct, `SchedulerClient` | its methods take each task's data type, which a trait object cannot; the startup code takes the client itself |
| `schedule`, `scheduleIfNotExists`, `scheduleBatch`, `reschedule` are overloaded (an instance and a time, or a schedulable instance; a list or a stream) | one name per form: `schedule_if_not_exists` / `_schedulable`, `schedule_batch` / `_schedulable` / `_in_chunks`, `reschedule` / `_with_data` / `_schedulable` | Rust has no overloads |
| the deprecated `schedule(instance, time)` and `schedule(schedulableInstance)` | not ported | `schedule_if_not_exists` does the same, and returns what they drop |
| `ScheduleOptions.defaultOptions()` has no policy, so scheduling an instance that is there fails (`Unknown WhenExists value: null`) | not ported: an option always has a policy (`WHEN_EXISTS_DO_NOTHING`, `WHEN_EXISTS_RESCHEDULE`) | a failure that only shows when the row exists |
| `scheduleBatch(List)` is one JDBC batch | `schedule_batch`: all or nothing (the repository's one transaction); the stream forms are `_in_chunks`: 100 at a time, each chunk all or nothing | as the repository's batch |
| a batch holds instances of any data type (`List<TaskInstance<?>>`) | one data type per batch; tasks of different types go in one batch with their data as `serde_json::Value` | a typed batch; the escape is tested |
| listings take a `Consumer` (`fetchScheduledExecutions...`) and have forms with a data class | they return a `Vec`; the type is named when reading the data | as the repository's listings |
| `ScheduledExecution<T>` holds data already read when the client knows the task, bytes when not; `getData()` refuses another type (`DataClassMismatchException`), `getRawData()` refuses typed data (`MissingRawDataException`) | holds the stored bytes: `data::<T>()` reads them (a type they do not read into is an `Error::Serialization`), `raw_data()` gives them; the two exceptions are gone | one form of the data, and both ways to read it always work |
| `SchedulerClient.Builder.enablePriority()` says listings come in priority order | the same flag, documented as what it does: due executions are fetched by priority; listings stay by time | Java's listing orders by time; its comment is wrong |
| `OnStartup.onStartup` and `ScheduleOnStartup.apply` return `void` and may throw | async, returning a `Result` | they run statements |
| `ScheduleOnceOnStartup` and `ScheduleRecurringOnStartup` are package-private | public | a task written by hand can use them (ekbatan-py makes them public too) |
| `Tasks.TaskBuilder.scheduleOnStartup` takes a function or a schedule | `schedule_on_startup` and `schedule_on_startup_with_schedule` | Rust has no overloads |
| `Executor` runs each execution on a thread of a fixed pool (`ExecutorService`) | a tokio task per execution; a semaphore with a permit per thread caps how many run at once | the scheduler runs on tokio; the cap is the same |
| `shutdownNow` interrupts the pool's threads; a body notices only where it checks, or blocks in a way that can be interrupted | the stop's second step cancels each task at its next `.await`; a body that blocks without one cannot be cancelled, and is named in the stop's warning, as Java names what did not finish | Rust's way to stop a task |
| work that `shutdownNow` takes off the queue never runs its `finally`: its callback never runs and the in-flight count stays up | work cancelled, queued or running, still runs its callback and is counted done | the count is right after a stop; the callback only counts a batch down |
| an `afterDone` that throws escapes into the pool's thread | its panic is caught and logged (`Unhandled exception after an execution. Will keep running.`) | it runs in a drop, where a second panic would abort the process |
| `ExceptionUtils.describe` gives `Type: 'message'`, so a failure is logged as `Unhandled exception IOException: 'timed out' during ...` | `'message'`, so `Unhandled exception 'timed out' during ...`; a panic is `panic: 'message'`, logged with Java's `Error` prefix | Rust cannot name the type behind a `dyn Error` |
| a task's data is read when the body asks for it (`getData()`) | read before the body runs; data that does not read fails the run, even for a body that would not have read it | the body takes a typed instance |
| interceptors see `TaskInstance<?>` and may return any `CompletionHandler` | they see the stored bytes (`TaskInstance<TaskData>`) and return an `AnyCompletionHandler`; one for another data type than the task's is a completion error, logged as Java logs one | one chain serves tasks of every data type |
| a failure handler's exception goes to the log as the stack trace of Java's message | its description is added to Java's message: `(The failure handler failed with '...'.)` | a tracing line carries no exception |
| `ConfigurableLogger`, with the stack trace on, logs the exception's trace under `Scheduler`'s logger | logs the cause and each `Caused by:` source after the line, under the target `db_scheduler::scheduler` | a Rust error has a chain of sources, not a trace |
| the hint after a long stop names `executionContext.getSchedulerState().isShuttingDown()` | names `execution_context.scheduler_state().is_shutting_down()` | what a Rust body calls |
| `DueExecutionsBatch` checks its "asked" flag, asks for the next fetch, then sets the flag, so two executions finishing at once can both ask (its comment calls that harmless) | the flag is claimed before asking: one ask per batch | exact costs nothing more |
| `CurrentlyExecuting.getDuration()` goes negative if the clock went back | zero | a `std::time::Duration` cannot be negative |
| `SchedulerListener` is an interface; `AbstractSchedulerListener` gives it methods that do nothing | a trait whose methods do nothing unless overridden | one type does both |
| the scheduler runs on three executor services: one thread polling, a scheduled pool for the heartbeats and the dead-execution check, and the execution pool | three tokio tasks beside the executor; the builder's `executorService`, `dueExecutor` and `housekeeperExecutor` are not ported | the crate runs on tokio and owns no threads |
| `RunUntilShutdown` waits after every run, even the one during which a stop came | asks whether it is stopping before it waits | a stop during a poll ends the loop at once, even when its wake-up was missed (ekbatan-py's) |
| `stop()` interrupts the polling thread | wakes the polling loop; a poll under way gets Java's second to finish, then is cancelled | a sleeping loop wakes as fast, and picks under way reach the executor |
| a second `start()`, or one after `stop()`, starts the loops again | logs a warning and does nothing | two polling loops over one scheduler serve no one |
| a scheduler nobody stops keeps its threads, and the JVM, running | dropping a running scheduler stops its loops, without waiting for running executions | after the drop nothing else can stop them |
| the builder takes a polling interval and a heartbeat interval of zero | refuses them, and zero threads | a zero poll queries without pause; Java's heartbeat loop fails to start at zero |
| the builder trusts the pool it is given | warns when the pool holds no more connections than there are threads, saying how many it needs (`DataSource::max_connections`) | tasks holding every connection starve the heartbeat, and another instance runs the work again (measured, and tested both ways) |
| `registerShutdownHook()`, `commitWhenAutocommitDisabled`, `alwaysPersistTimestampInUTC` | not ported | no shutdown hooks in Rust (the application calls `stop()`); Diesel's autocommit; times are always UTC |
| `ImmediateCheckForDueExecutions` is registered after the scheduler is built | is in its listener list from the start | it needs only the state and the waiter; it acts only once started, as Java's |
| `Scheduler` implements `SchedulerClient` | `client()` gives the scheduler's client | a struct, not an interface (as layer 8) |
| a failed loop pass, start task or dead-execution handler is logged with its stack trace | with its description (`('message')`, `(panic: 'message')`) after Java's message | as layer 9's failures |
| `MicrometerStatsRegistry` reports to Micrometer, an optional dependency | `OpenTelemetryStatsRegistry` reports to an OpenTelemetry meter; `opentelemetry` is a plain dependency | OpenTelemetry is what the rest of ekbatan-rs reports metrics to; Java's metric names, descriptions and attributes are kept (DECISIONS-TO-REVIEW, layer 11) |
| the builder, resolver and scheduler share one list of listeners | the resolver gets the builder's listeners, the registry's adapter and the scheduler's list of those registered later | the same listeners hear the same events, in Java's order |
| the manual scheduler's executor runs each execution as the poll hands it over | holds them, and the poll runs them, in order, before it reports | handing work over cannot wait for it here; the picks, the runs and the events come in Java's order (DECISIONS-TO-REVIEW, layer 12) |
| `ManualScheduler` extends `Scheduler` and overrides `start()` | derefs to the `Scheduler`; its own `start` marks it started, and the scheduler's `start` called on it is refused with a warning | no inheritance in Rust: Java's override is reached however it is called, a deref is not (DECISIONS-TO-REVIEW, layer 12) |
| the manual builder's listeners hear only the resolver; the manual scheduler tells only its stats registry | they hear the scheduler too | a test that adds a listener expects to hear the runs; ekbatan-py's do too (DECISIONS-TO-REVIEW, layer 12) |
| the manual builder has no clock until one is given | a settable clock at 2024-01-01 12:00 UTC unless one is given | Java's fails where the missing clock is first used; ekbatan-py's gives one too |
| the manual builder inherits every setter of the real one, and its build ignores most of them | has only the settings its build uses | a setting that does nothing would mislead |

## Cron

Java reads cron patterns with cron-utils 9.2.1. Here `task/schedule/cron.rs` reads them itself, the
way cron-utils reads them: the fields of each style, the values and special characters each field
takes, how the days of the week are numbered and named, what a step or a range covers, and how
`a || b` and `a|b` patterns split. It hands the `croner` crate (pinned, `=5.0.1`) each field as a
plain list of values, plus the special days croner knows (`L`, `W`, `LW`, `#`, `nL`); croner finds
the times. `L-n`, cron-utils' 100-year search limit and QUARTZ's last year, 2099, are done around
croner.

`tests/cron_oracle.rs` replays 131,914 answers Java gave (`tests/cron_cases/*.jsonl.gz`, written by
`scripts/cron-oracle/`, which runs the real cron-utils): the five styles' pattern catalogues, every
field swept, zones with odd offsets, the clock changes of ten zones, the calendar specials, and
60,000 random patterns. A case must give Java's answer or differ in one of the ways below, each
checked by a rule (for a refused pattern, the reading Java uses must give exactly Java's times here);
the count of cases that match Java exactly is pinned per suite. Currently 117,023 match exactly; the
rest are the differences below.

Where Java and this port differ, and why:

| case | Java | here | why |
| --- | --- | --- | --- |
| A range that runs backwards, outside the days of the week: `22-2`, `NOV-FEB`, `20-10/3` | reads only its first value (with a step, in the day of month, not in months where that day is the last); in a list, nothing | refused, with the reason | a silent misreading: the task would run at times nobody wrote |
| `L`, `LW`, `L-n` or `nW` in a list of days of the month (`L,15`) | drops `L`, `LW`, `L-n`; reads `15W` as 15 | refused | the same |
| `?` in a list (`?,2`) | drops it from the day of week; throws on it in the day of month | refused | the same |
| Malformed pieces: `1-5/2/3`, `6#3#2`, `+5`, `15WW`, `LWLW`, `5LL`, `15L` (day of month), `L-2` (day of week), `1-5/MON` | reads part of it | refused | the same |
| A piece that can never match: `L-31`, `n#0`, `n#6` and up, CRON4J's day of month 0, both day fields `?` (SPRING, SPRING53) | accepts it; the task never runs | refused | a mistake, said when the task is made rather than found later. Fields that only happen never to meet (`0 0 0 29 2 MON#1`, `30W` in February) give NEVER, as in Java |
| A time in the hour the clocks skip: 02:30 when 02:00 becomes 03:00 | skips that day | runs at 03:00 | a daily task should not lose a day |
| On that day, the times in the same hour that do exist: 02:45 on Lord Howe (02:00 becomes 02:30); 02:00 and 02:30 in Pacific/Chatham (02:45 becomes 03:45) | skipped | run | they exist |
| A pattern that runs less often than hourly, in the hour the clocks repeat (`0 0 */2 * * *`) | runs once in it (when the run before ended exactly on time) | runs on both passes | croner's rule: the pattern matches both |
| A fixed time in the hour the clocks repeat, in Pacific/Chatham (03:00, 03:15) | the second pass | the first pass | croner's rule, the same in every zone |
| `nW` when the n-th is the month's last day and a Sunday (`31W` in January 2027) | that Sunday | the Friday before | Quartz's rule: `W` stays in the month and on a weekday |
| `29W`, `30W`, `31W` reaching a month without that day | throws | skips that month | |
| A run that ended part-way through a second | the next time keeps the fraction (13:00:01.300) | the whole second (13:00:01) | |

The same as Java, and tested: the fields of each style; days of the week numbered and named per
style (`SUN` is 7 in SPRING, SPRING53 and UNIX, so `MON-SUN` is the whole week; 0 in CRON4J; 1 in
QUARTZ); week ranges wrapping past Saturday (QUARTZ, SPRING, SPRING53; refused in UNIX and CRON4J, as
Java refuses them); `7/2` read as `0/2`; the step limits; `L` alone in the day of week (7); `FRIL`
for the last Friday; `L-n`; CRON4J's day of month counting from 0; UNIX's day-of-month-or-week rule;
`a || b` and `a|b`; SPRING53's nicknames; QUARTZ's years 1970-2099; and NEVER for a pattern with no
time in the next 100 years.

## Verification

Every layer, on every commit:

    cargo test -p db-scheduler          # unit and database tests (Docker for the databases)
    RUSTC_BOOTSTRAP=1 cargo test -p db-scheduler --doc
    cargo clippy -p db-scheduler --all-targets
    cargo fmt --check

The second line is for the doc tests that must not compile: stable rustdoc does not check the error
code written on them (`compile_fail,E0599`), so one failing for a different reason would pass;
`RUSTC_BOOTSTRAP=1` makes rustdoc check it. Found in layer 4, when a new one carried the wrong code;
the earlier ones had the right codes, and each was then compiled by hand to see it fails for the
reason it states.

The database tests run on PostgreSQL, MySQL 8.4 (the LTS), the current MySQL, and MariaDB, as
ekbatan-py's do.

## Verification status

Filled in as layers land.

| layer | run | result |
| --- | --- | --- |
| 1: clock, schedules (2026-12-06) | `cargo test -p db-scheduler`; clippy `-D warnings`; fmt | 105 unit tests and the 6 cron oracle suites (131,914 Java answers, about 12 s in a debug build) pass; clippy and fmt clean |
| 2: task model (2026-12-06) | `cargo test -p db-scheduler`; clippy `-D warnings`; fmt | 151 unit tests, 2 doc tests (two refusals that must not compile) and the 6 cron oracle suites pass; clippy and fmt clean |
| 3: handlers (2026-12-06) | `cargo test -p db-scheduler`; clippy `-D warnings`; fmt | 210 unit tests, 5 doc tests (one example, four refusals that must not compile) and the 6 cron oracle suites pass; clippy and fmt clean |
| 4: tasks (2026-12-06) | `cargo test -p db-scheduler`; the doc tests with `RUSTC_BOOTSTRAP=1` (error codes checked); clippy `-D warnings`; fmt | 263 unit tests, 8 doc tests (two examples, six refusals that must not compile, each failing for the reason it states) and the 6 cron oracle suites pass; clippy and fmt clean |
| 5: serializer (2026-12-06) | the same | 294 unit tests, 8 doc tests (error codes checked) and the 6 cron oracle suites pass; clippy and fmt clean |
| 6 and 7: repository, resolution (2026-12-06) | the same, Docker running | 354 unit tests, among them the 68 repository cases on each of PostgreSQL 17, MySQL 8.4, MySQL 26.7 and MariaDB 11.8 (a version check removed from `pick` on purpose made one fail, as it should); 8 doc tests (error codes checked) and the 6 cron oracle suites pass; clippy and fmt clean |
| 8: client (2026-12-06) | the same, Docker running | 371 unit tests, among them 127 database cases (the 68 repository cases and 59 client and startup cases) on each of PostgreSQL 17, MySQL 8.4, MySQL 26.7 and MariaDB 11.8 (the client's refusal of a running execution removed by hand: 4 cases fail), 9 doc tests (three examples, the client's new, and six refusals that must not compile, error codes checked) and the 6 cron oracle suites pass; clippy and fmt clean |
| 9: execution (2026-12-06) | the same, Docker running | 446 unit tests, among them 142 database cases (the 68 repository cases, 59 client and startup cases and 15 poll cases) on each of PostgreSQL 17, MySQL 8.4, MySQL 26.7 and MariaDB 11.8, five full runs in a row; six changes made by hand to break it were each caught (the stale-batch check, the room left for lock-and-fetch, asking for the next fetch only once, Java's order for that flag, the in-flight count, the completion event after a failure); 9 doc tests (error codes checked) and the 6 cron oracle suites pass; clippy and fmt clean |
| 10: scheduler (2026-12-06) | the same, Docker running | 514 unit tests, among them 212 database cases (the 68 repository cases, 59 client and startup cases, 15 poll cases and 70 scheduler cases) on each of PostgreSQL 17, MySQL 8.4, MySQL 26.7 and MariaDB 11.8; eight full runs in a row (in the five before them, one failure: the MySQL 8.4 cluster case, not explained, DECISIONS layer 10 item 20); 47 changes made by hand to break it were each caught (a first round of 42 caught 41; the miss, the grace period for unknown task names, got a new case); 10 doc tests (four examples, the scheduler's new, and six refusals that must not compile, error codes checked) and the 6 cron oracle suites pass; clippy and fmt clean |
| the older ledger rows (2026-12-06) | the same, Docker running | 562 unit tests (new: ekbatan-py's Quartz rules, 45 tests; the error getters; a time in task data; a persistent cron schedule scheduling an instance), the 7 cron oracle suites (new: the guard on the case files) and 10 doc tests pass; three changes made by hand to the error getters were each caught; the test ledger's only todo rows left are layers 11 and 12; clippy and fmt clean |
| 11: stats registry (2026-12-06) | the same, Docker running | 586 unit tests (new: the stats events and how the scheduler's events map to them, the adapter, the OpenTelemetry registry, the registry's place among the listeners, and the resolver hearing the listeners registered later) with 214 cases per server (new: a stats registry and the OpenTelemetry registry on a real scheduler; the cluster cases count through a stats registry, as Java's do), the 7 cron oracle suites and 11 doc tests pass; 23 changes made by hand to the new code were each caught; clippy and fmt clean |
| 12: manual scheduler (2026-12-06) | the same, Docker running | 602 unit tests (new: the manual scheduler's executor holding the work for the poll, and the manual scheduler without a database) with 267 cases per server (new: Java's manual-scheduler cases from SchedulerTest, DeadExecutionsTest, CompatibilityTest, DisabledCronTaskTest, DeleteUnresolvedTest, SchedulerClientTest, DynamicRecurringTaskTest, MaxRetriesFailureHandlerTest and RecurringTaskScheduleTest, ekbatan-py's testhelper cases, and the port's own; the client cases now run what they schedule, as Java's do), the 7 cron oracle suites and 13 doc tests pass; 45 changes made by hand to the new code were each caught; clippy and fmt clean |
| 13: ekbatan's distributed jobs on the crate (2026-12-06) | `cargo test --no-fail-fast` for the whole default workspace, Docker running; the 14 examples once each and `sync-examples.py --check`; the doc tests with `RUSTC_BOOTSTRAP=1`; clippy `-D warnings` on the workspace; fmt | 791 tests pass, none fail: db-scheduler's 602 unit tests (267 cases per server) and 7 cron oracle suites; ekbatan's 69 unit tests (new: 24 registry tests, Java's `JobRegistryBuilderTest` and `JobRegistryDialectPinningTest` among them, and 16 jobs-config tests, Java's among them); the 19 job scenarios on PostgreSQL 17, MySQL 8.4, MySQL 26.7 and MariaDB 11.8; the event handler, panic, blocking and found-rows tests on three. The 14 examples (56 tests) pass; 13 db-scheduler and 9 ekbatan doc tests pass. 39 changes made by hand to the new code (the registry, the jobs config, the pool, the found-rows setting, `Error::Scheduler`, the event jobs' wait, the builder's `Debug`) were each caught. Two full runs before the clean one each had one failure while a test database started (testcontainers' `PortNotExposed`, before any of this code ran: MariaDB in `config_file.rs`, then MySQL 26.7 in db-scheduler's tests); both files then passed twice each on their own; seven test containers left running by earlier runs were removed first. clippy and fmt clean |
| 13, settled with the user (2026-12-06, EKB-0067) | wallet-example's tests on all databases, Docker running; the six examples the change touches and `sync-examples.py --check`; clippy `-D warnings` on the workspace; fmt | every wallet-example test passes, among them the new `job_metrics.rs` (the job metrics on by default, ok and failed runs, an SDK installed after building, an app's own stats registry replacing them) and `job_logs.rs` (each run at INFO, a failure at ERROR), and the jobs scenarios with a scheduler clock in the year 2500 on PostgreSQL 17, MySQL 8.4, MySQL 26.7 and MariaDB 11.8 (`DATETIME(6)`); the six examples (24 tests) pass; 10 changes made by hand to the new code were each caught (among them `TIMESTAMP(6)` put back on MySQL and on MariaDB); clippy and fmt clean |
