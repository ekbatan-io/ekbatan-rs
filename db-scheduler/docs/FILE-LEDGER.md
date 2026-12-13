# File ledger

Every Java source file in kagkarlsson/db-scheduler@e2c911b (the commit ekbatan-py's port is of), and
where it went in this crate. The unit of work is the file: each is read whole and ported whole, so
completeness is counted, not hoped for (ekbatan-py's `docs/FILE-LEDGER.md` is the model).

**159 source files** (13013 lines). Status: **done** (read in full,
ported, tested), **partial** (what is missing is named), **todo**, or **n/a** (not ported; the reason
is given).

| Java file | lines | Rust | status |
| --- | --- | --- | --- |
| **`jdbc`** | | | |
| BatchPreparedStatementSetter | 22 | - | n/a - micro-jdbc (Java's JDBC helper) is replaced by Diesel: a batch is multi-row INSERTs (`JdbcTaskRepository::create_batch`) |
| ConnectionSupplier | 25 | `jdbc::DataSource` | done |
| DataSourceConnectionSupplier | 43 | `jdbc::DataSource`, `jdbc::PooledDataSource` | done - the crate's own pool, bb8 over diesel-async, with Hikari's half-second rule |
| DoInTransaction | 20 | - | n/a - micro-jdbc (Java's JDBC helper) is replaced by Diesel: diesel-async's `transaction` |
| ExternallyManagedConnection | 40 | - | n/a - for scheduling inside the caller's transaction, which is not built (scheduling only, decided 2026-09-07) |
| IntegrityConstraintViolation | 22 | - | n/a - micro-jdbc (Java's JDBC helper) is replaced by Diesel: as Java's repository, `create_if_not_exists` reads the row again after a failed insert |
| JdbcRunner | 317 | `jdbc::sql::execute`, `jdbc::sql::load` | done - statements as text through `diesel::sql_query` |
| Mappers | 68 | `jdbc::sql::Row`, `SummaryRow`, `TextRow` (Diesel's `QueryableByName`) | done |
| PreparedStatementExecutor | 38 | - | n/a - micro-jdbc (Java's JDBC helper) is replaced by Diesel |
| PreparedStatementSetter | 28 | `jdbc::sql::Value`, `Statement` | done |
| ResultSetMapper | 22 | `jdbc::sql::Row` (Diesel's `QueryableByName`) | done |
| RowMapper | 22 | `jdbc::sql::Row` (Diesel's `QueryableByName`) | done |
| SQLRuntimeException | 35 | `error`: `Error::Database` (`From<diesel::result::Error>`) | done |
| ThreadLocalTransactionContextProvider | 33 | - | n/a - for scheduling inside the caller's transaction, which is not built (scheduling only, decided 2026-09-07) |
| TransactionContext | 28 | - | n/a - for scheduling inside the caller's transaction, which is not built (scheduling only, decided 2026-09-07) |
| TransactionContextProvider | 23 | - | n/a - for scheduling inside the caller's transaction, which is not built (scheduling only, decided 2026-09-07) |
| TransactionManager | 113 | - | n/a - micro-jdbc (Java's JDBC helper) is replaced by Diesel: diesel-async's `transaction` (`create_batch`, the generic claim) |
| **`scheduler`** | | | |
| ClientEvent | 61 | `client::ClientEvent`, `ClientEventContext`, `ClientEventType` | done - Java raises it nowhere; kept as data, as ekbatan-py keeps it |
| Clock | 20 | `clock::Clock` | done |
| CurrentlyExecuting | 55 | `executor::CurrentlyExecuting` | done - `heartbeat_state()` gives a copy; the duration is zero if the clock went back |
| DueExecutionsBatch | 80 | `poll::DueExecutionsBatch` | done - the countdown reads the count its own step left, so it asks for the next fetch at most once |
| ExceptionUtils | 29 | `executor::describe` | done - the message in quotes, without the type's name (Rust cannot name it); a panic is `panic: '...'` |
| ExecutePicked | 177 | `executor::ExecutePicked` | done - the data is read before the body runs; a panic is a failure; a completion handler for another data type is a completion error (PORTING.md) |
| ExecutionTimeAndId | 60 | `repository::ExecutionTimeAndId` (`From<&ScheduledExecution>` is Java's `from`) | done - a cursor before 1970, or with a line break in its id, reads back (PORTING.md) |
| Executor | 110 | `executor::Executor` | done - a tokio task per execution, a permit per thread; work cancelled by a stop still runs its callback; the manual scheduler's holds the work for the poll to run (PORTING.md) |
| ExecutorUtils | 71 | `Executor::stop`, `shutdown_and_await_termination`, `await_termination` | done - the thread-name prefix is n/a: there are no threads of its own |
| FetchCandidates | 167 | `poll::FetchCandidates` | done |
| HeartbeatConfig | 30 | `heartbeat::HeartbeatConfig` | done |
| HeartbeatState | 81 | `heartbeat::HeartbeatState` | done - Java's unused start time is dropped; `missed_heartbeats_limit` is a `u32` |
| ImmediateCheckForDueExecutions | 52 | `scheduler::ImmediateCheckForDueExecutions` (crate-private) | done - in the listener list from the start, where Java registers it once the scheduler is built; whole milliseconds compared, as Java |
| LockAndFetchCandidates | 125 | `poll::LockAndFetchCandidates` | done |
| PollStrategy | 16 | `poll::PollStrategy` | done |
| PollingStrategyConfig | 65 | `poll::PollingStrategyConfig`, `PollingStrategyType` | done - fields read through getters; Java's messages |
| Resolvable | 39 | `resolver::Resolvable`, `SimpleResolvable` | done |
| RunAndLogErrors | 40 | `scheduler::run_and_log_errors` | done - a function over one pass; a panic is caught and logged too |
| RunUntilShutdown | 63 | `scheduler::RunUntilShutdown` (crate-private) | done - asks whether it is stopping before it waits (ekbatan-py's), so a stop during a poll ends it then; a panic is caught and logged |
| ScheduledExecution | 101 | `client::ScheduledExecution` | done - `data::<T>()` reads the stored bytes into the type asked for, and `raw_data()` always gives them, so Java's two refusals are gone (PORTING.md) |
| ScheduledExecutionsFilter | 84 | `repository::ScheduledExecutionsFilter` | done - `limit` returns a `Result` (PORTING.md) |
| Scheduler | 484 | `scheduler::Scheduler`, `TRIGGER_NEXT_BATCH_WHEN_AVAILABLE_THREADS_RATIO` | done - three tokio tasks for Java's executor services; `client()` for the client methods Java's scheduler implements; `start()` and `stop()` act once; dropping a running scheduler stops its loops; Java's protected `stop(Duration, Duration)` is the crate-private `stop_waiting`; `THREAD_PREFIX` names no threads here (DECISIONS-TO-REVIEW, layer 10) |
| SchedulerBuilder | 368 | `scheduler::SchedulerBuilder` | done - `build()` is async (it may ask the database which it is); it refuses zero intervals and zero threads and warns when the pool cannot outnumber the threads; the executor-service options, `registerShutdownHook`, `commitWhenAutocommitDisabled` and `alwaysPersistTimestampInUTC` are not ported; `stats_registry` came with layer 11 (DECISIONS-TO-REVIEW, layers 10 and 11) |
| SchedulerClient | 655 | `client::SchedulerClient` (with `StandardSchedulerClient`), `SchedulerClientBuilder`, `ScheduleOptions`, `WhenExists`, `DEFAULT_BATCH_SIZE`, `SchedulerClient::NAME` (`SchedulerClientName`) | done - a struct, not an interface; overloads became named methods; listings return a `Vec`; the deprecated forms and `defaultOptions()` are not ported (PORTING.md) |
| SchedulerName | 63 | `scheduler_name::SchedulerName`, `Fixed`, `Hostname` | done - the host name from `whoami`; Java's dummy name and slow-lookup warning (the client's name is `SchedulerClient::NAME`) |
| SchedulerState | 65 | `state::SchedulerState`, `SettableSchedulerState` | done |
| StreamUtils | 39 | `SchedulerClient::schedule_batch_in_chunks` | done - the chunking is in the two `_in_chunks` methods |
| StringUtils | 29 | the repository's `picked_by` (`chars().take(50)`) | done - Java's one use: the scheduler's name cut to the column's 50 characters |
| SystemClock | 24 | `clock::SystemClock` | done - truncated to microseconds (PORTING.md) |
| TaskRepository | 110 | `repository::TaskRepository` | done - async; listings return a `Vec` (PORTING.md) |
| TaskResolver | 110 | `resolver::TaskResolver`, `UnresolvedTask` | done - as in Java, two tasks with one name are refused |
| TaskSummary | 27 | `repository::TaskSummary` | done |
| Waiter | 105 | `waiter::Waiter` | done - async; a wake-up while nobody waits makes the next wait return at once, as Java's |
| **`scheduler/concurrent`** | | | |
| LoggingRunnable | 32 | - | n/a - nothing in Java uses it; each run here catches and logs its own panics |
| **`scheduler/event`** | | | |
| AbstractSchedulerListener | 44 | `event::SchedulerListener` (its methods do nothing unless overridden) | done |
| ExecutionChain | 45 | `event::ExecutionChain` | done |
| ExecutionInterceptor | 23 | `event::ExecutionInterceptor` | done - sees the stored bytes (`TaskInstance<TaskData>`) and returns an `AnyCompletionHandler`: one chain serves every task (PORTING.md) |
| SchedulerListener | 128 | `event::SchedulerListener`, `SchedulerEventType`, `CandidateEventType` | done |
| SchedulerListeners | 123 | `event::SchedulerListeners` | done - a listener's panic is caught and logged with Java's method name |
| **`scheduler/exceptions`** | | | |
| DataClassMismatchException | 30 | - | n/a - `ScheduledExecution::data` reads the stored bytes into the type asked for; a type they do not read into is an `Error::Serialization` (layer 8, PORTING.md) |
| DbSchedulerException | 28 | `error`: the `Error` enum itself | done |
| ExecutionException | 41 | `error`: `Error::TaskInstance` with `version` | done |
| FailedToScheduleBatchException | 28 | `error`: `Error::FailedToScheduleBatch` | done |
| MissingRawDataException | 26 | - | n/a - `ScheduledExecution::raw_data` always has the stored bytes (layer 8, PORTING.md) |
| SerializationException | 24 | `error`: `Error::Serialization` | done |
| TaskInstanceCurrentlyExecutingException | 27 | `error`: `Error::TaskInstanceCurrentlyExecuting` | done |
| TaskInstanceException | 44 | `error`: `Error::TaskInstance`; its getters are `Error::task_name()` and `Error::instance_id()` | done |
| TaskInstanceNotFoundException | 24 | `error`: `Error::TaskInstanceNotFound` | done |
| **`scheduler/jdbc`** | | | |
| AndCondition | 23 | `jdbc::query_builder::AndCondition` | done - a struct of the text and its values |
| AutodetectJdbcCustomization | 171 | `JdbcCustomization::autodetect`, `for_database` | done - asks `SELECT VERSION()` on MySQL and MariaDB; the repository's builder asks when no customization is given |
| DefaultJdbcCustomization | 142 | `jdbc::JdbcCustomization` (what the three share) | done - no `setInstant`/`getInstant`: times are always UTC (PORTING.md) |
| ExecutionUpdate | 212 | `jdbc::execution_update::ExecutionUpdate` | done |
| JdbcConfig | 18 | - | n/a - three fields the repository holds itself |
| JdbcCustomization | 51 | `jdbc::JdbcCustomization` | done - a closed enum of the three databases (PORTING.md) |
| JdbcTaskRepository | 1137 | `jdbc::JdbcTaskRepository`, `JdbcTaskRepositoryBuilder` | done - the differences are in PORTING.md |
| JdbcTaskRepositoryContext | 43 | - | n/a - the one-statement claim is a method of the repository |
| MariaDBJdbcCustomization | 47 | `JdbcCustomization::MariaDb` | done |
| MssqlJdbcCustomization | 73 | - | n/a - SQL Server is not ported |
| MySQL8JdbcCustomization | 46 | `JdbcCustomization::MySql8` | done |
| MySQLBaseJdbcCustomization | 59 | `JdbcCustomization::MySql`, `MySql8`, `MariaDb` | done |
| MySQLJdbcCustomization | 26 | `JdbcCustomization::MySql` | done |
| OracleJdbcCustomization | 47 | - | n/a - Oracle is not ported |
| PostgreSqlJdbcCustomization | 105 | `JdbcCustomization::PostgreSql` | done |
| Queries | 53 | `JdbcCustomization::generic_select_for_update_query`, `query_limit_part`, `order_part` | done - no SQL Server or Oracle forms, no ANSI limit |
| QueryBuilder | 85 | `jdbc::query_builder::QueryBuilder` | done |
| SqliteJdbcCustomization | 33 | `JdbcCustomization::Sqlite` | done |
| **`scheduler/logging`** | | | |
| ConfigurableLogger | 85 | `logging::ConfigurableLogger` | done - logs under `db_scheduler::scheduler`; the stack trace is the cause and its `Caused by:` chain (PORTING.md) |
| LogLevel | 23 | `logging::LogLevel` | done |
| **`scheduler/serializer`** | | | |
| GsonSerializer | 74 | `serializer::JsonSerializer`; the schedules' stored forms in `task::schedule::stored` | done - one JSON form, Gson's tags and milliseconds; times written as ISO `HH:MM:SS` (PORTING.md) |
| Jackson3Serializer | 77 | `serializer::JsonSerializer` | done - one JSON serializer stands for Gson, Jackson and Jackson 3 |
| JacksonSerializer | 79 | `serializer::JsonSerializer` | done - one JSON serializer stands for Gson, Jackson and Jackson 3 |
| JavaSerializer | 46 | - | n/a - Java-native serialization (PORTING.md) |
| Serializer | 23 | `serializer::Serializer` | done |
| SerializerWithFallbackDeserializers | 46 | `serializer::SerializerWithFallbackDeserializers`, `Serializer::fallback_deserializer` | done |
| **`scheduler/serializer/gson`** | | | |
| DurationAdapter | 33 | `task::schedule::stored`: a fixed delay's `duration` in milliseconds | done - a fraction of a millisecond is refused, not dropped (PORTING.md) |
| InstantAdapter | 36 | chrono's serde form (ISO 8601 in UTC) | done |
| LocalTimeAdapter | 38 | `task::schedule::stored`: a daily schedule's `times` | done - ISO `HH:MM:SS`, not the machine's locale (PORTING.md) |
| RuntimeTypeAdapterFactory | 326 | `task::schedule::stored`: `Serialize for dyn Schedule`, `Deserialize for Box<dyn Schedule>` | done - only the schedule tagging it is used for; the rest is Gson's machinery |
| ZoneIdAdapter | 33 | `ZoneId`'s serde form (the id) | done |
| **`scheduler/serializer/jackson`** | | | |
| InstantDeserializer | 37 | chrono's serde form (ISO 8601 in UTC) | done |
| InstantSerializer | 40 | chrono's serde form (ISO 8601 in UTC) | done |
| ScheduleMixin | 35 | `task::schedule::stored` | done |
| **`scheduler/serializer/jackson3`** | | | |
| InstantDeserializer | 28 | chrono's serde form (ISO 8601 in UTC) | done |
| InstantSerializer | 31 | chrono's serde form (ISO 8601 in UTC) | done |
| **`scheduler/stats`** | | | |
| MicrometerStatsRegistry | 131 | `stats`: `OpenTelemetryStatsRegistry` | done - on OpenTelemetry, the metrics API of the rest of ekbatan-rs, in place of Micrometer; Java's four metrics, names and descriptions (DECISIONS-TO-REVIEW, layer 11) |
| StatsRegistry | 68 | `stats`: `StatsRegistry`, `DefaultStatsRegistry`, `SchedulerStatsEvent`, `CandidateStatsEvent`, `ExecutionStatsEvent` | done - Java's three `register` methods are one per kind of event; `NOOP` is `DefaultStatsRegistry` |
| StatsRegistryAdapter | 74 | `stats`: `StatsRegistryAdapter` | done - it always has a registry (Java's may be null) |
| **`scheduler/task`** | | | |
| AbstractTask | 92 | `task::AbstractTask` (what each shipped task holds) | done |
| CompletionHandler | 125 | `task::handler`: `CompletionHandler`, `OnCompleteRemove`, `OnCompleteReschedule`, `OnCompleteReplace` | done |
| DeadExecutionHandler | 46 | `task::handler`: `DeadExecutionHandler`, `ReviveDeadExecution`, `CancelDeadExecution` | done |
| Execution | 122 | `task::Execution` | done |
| ExecutionComplete | 91 | `task::ExecutionComplete` | done |
| ExecutionContext | 57 | `task::ExecutionContext` | done - the scheduler state, the execution, the client and what is currently executing, as Java |
| ExecutionFailed | 41 | `task::ExecutionFailed` | done |
| ExecutionHandler | 18 | `task::Task::execute`; a custom task's body is the closure given to `TaskBuilder::execute` | done - async, returning a `Result` (PORTING.md) |
| ExecutionOperations | 89 | `task::ExecutionOperations` | done |
| FailureHandler | 246 | `task::handler`: `FailureHandler`, `MaxRetriesBuilder`, `MaxRetries`, `ExponentialBackoffFailureHandler`, `OnFailureRetryLater`, `OnFailureReschedule`, `OnFailureRescheduleUsingTaskDataSchedule` | done (the deprecated `MaxRetriesFailureHandler` is not ported) |
| HasTaskName | 36 | `task::HasTaskName`, `SimpleTaskName` | done |
| MaxRetriesExceededListener | 39 | `task::handler`: `MaxRetriesExceededListener`, `OnMaxRetriesLogWarn` | done |
| NewValue | 18 | `task::NewValue` | done |
| NextExecutionTime | 26 | `task::NextExecutionTime` | done |
| OnStartup | 21 | `task::OnStartup` (in `task::helper`) | done - async, returning a `Result`; the scheduler's start-task list comes with layer 10 |
| Priority | 21 | `task::Priority` | done |
| RescheduleUpdate | 75 | `task::RescheduleUpdate`, `RescheduleUpdateBuilder` | done |
| SchedulableInstance | 74 | `task::SchedulableInstance` (its `Builder` is `TaskInstanceBuilder`) | done |
| SchedulableTaskInstance | 41 | `task::SchedulableTaskInstance` | done |
| ScheduledTaskInstance | 52 | `task::ScheduledTaskInstance` | done |
| StateReturningExecutionHandler | 27 | the closure given to `execute_stateful` / `execute_stateful_blocking` | done |
| Task | 50 | `task::Task`; `task::AnyTask` is Java's `Task<?>` | done - the instance makers are each task kind's own methods; `getDataClass` is the type parameter |
| TaskDescriptor | 58 | `task::TaskDescriptor`, `SimpleTaskDescriptor` | done |
| TaskInstance | 135 | `task::TaskInstance`, `TaskInstanceBuilder` | done |
| TaskInstanceId | 60 | `task::TaskInstanceId`, `StandardTaskInstanceId` | done |
| TaskWithDataDescriptor | 43 | - | n/a - deprecated in Java; `SimpleTaskDescriptor::<T>` does it |
| TaskWithoutDataDescriptor | 41 | - | n/a - deprecated in Java; `SimpleTaskDescriptor::<()>` does it |
| VoidExecutionHandler | 18 | the closure given to `execute` / `execute_blocking` | done |
| **`scheduler/task/helper`** | | | |
| CustomTask | 86 | `task::helper::CustomTask` | done - its startup scheduling with layer 8 |
| OneTimeTask | 78 | `task::helper::OneTimeTask` | done |
| PlainScheduleAndData | 69 | `task::helper::PlainScheduleAndData` | done |
| RecurringTask | 130 | `task::helper::RecurringTask` | done - an instance it makes gets the task's default priority (PORTING.md); its startup scheduling with layer 8 |
| RecurringTaskWithPersistentSchedule | 78 | `task::helper::RecurringTaskWithPersistentSchedule` | done - no instance without data, by not compiling (PORTING.md) |
| ScheduleAndData | 27 | `task::helper::ScheduleAndData` | done |
| ScheduleOnStartup | 22 | `task::helper::ScheduleOnStartup` | done - async, returning a `Result` |
| ScheduleOnceOnStartup | 54 | `task::helper::ScheduleOnceOnStartup` | done - public (Java's is package-private), as ekbatan-py's |
| ScheduleRecurringOnStartup | 165 | `task::helper::ScheduleRecurringOnStartup` | done - public, as ekbatan-py's; `differenceGreaterThan` counts whole milliseconds as Java's |
| Tasks | 387 | `task::helper::Tasks`; `OneTimeTaskBuilder`, `RecurringTaskBuilder`, `RecurringTaskWithPersistentScheduleBuilder`, `TaskBuilder` | done - `scheduleOnStartup`'s two forms are `schedule_on_startup` and `schedule_on_startup_with_schedule` |
| **`scheduler/task/schedule`** | | | |
| CompositeParser | 46 | `parser::CompositeParser` | done |
| CronSchedule | 207 | `cron::CronSchedule` | done - patterns read here, times found by the `croner` crate; differences measured (PORTING.md "Cron") |
| CronStyle | 24 | `cron::CronStyle` | done |
| Daily | 98 | `daily::Daily` | done |
| DailyParser | 51 | `parser::DailyParser` | done |
| DisabledSchedule | 45 | `disabled::DisabledSchedule` | done - `is_deterministic` is false (PORTING.md) |
| DisabledScheduleParser | 33 | `parser::DisabledScheduleParser` | done |
| FixedDelay | 100 | `fixed_delay::FixedDelay` | done - zero refused by every constructor (PORTING.md) |
| FixedDelayParser | 33 | `parser::FixedDelayParser` | done |
| Parser | 23 | `parser::Parser` | done |
| PersistentCronSchedule | 58 | `task::schedule::PersistentCronSchedule` | done - the pattern is read when made (PORTING.md) |
| RegexBasedParser | 53 | `parser::RegexBasedParser` | done |
| Schedule | 35 | `task::schedule::Schedule`, `NEVER` | done - returns `Result` (PORTING.md) |
| Schedules | 73 | `schedules::Schedules` | done |
| **`scheduler/testhelper`** | | | |
| ManualScheduler | 102 | `testhelper::ManualScheduler` | done - derefs to the `Scheduler` (Java's extends it); its start marks it started, and the scheduler's own start is refused (PORTING.md) |
| SettableClock | 41 | `clock::SettableClock` | done - starts at 2024-01-01 12:00 UTC (PORTING.md) |
| TestHelper | 228 | `testhelper::TestHelper`, `testhelper::ManualSchedulerBuilder`, `executor::Executor::direct` | done - Java's `DirectExecutorService` is the executor's direct mode; the builder's listeners hear the scheduler too; a settable clock unless one is given (PORTING.md) |
