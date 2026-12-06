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
| BatchPreparedStatementSetter | 22 | - | todo |
| ConnectionSupplier | 25 | - | todo |
| DataSourceConnectionSupplier | 43 | - | todo |
| DoInTransaction | 20 | - | todo |
| ExternallyManagedConnection | 40 | - | todo |
| IntegrityConstraintViolation | 22 | - | todo |
| JdbcRunner | 317 | - | todo |
| Mappers | 68 | - | todo |
| PreparedStatementExecutor | 38 | - | todo |
| PreparedStatementSetter | 28 | - | todo |
| ResultSetMapper | 22 | - | todo |
| RowMapper | 22 | - | todo |
| SQLRuntimeException | 35 | - | todo |
| ThreadLocalTransactionContextProvider | 33 | - | todo |
| TransactionContext | 28 | - | todo |
| TransactionContextProvider | 23 | - | todo |
| TransactionManager | 113 | - | todo |
| **`scheduler`** | | | |
| ClientEvent | 61 | - | todo |
| Clock | 20 | `clock::Clock` | done |
| CurrentlyExecuting | 55 | - | todo |
| DueExecutionsBatch | 80 | - | todo |
| ExceptionUtils | 29 | - | todo |
| ExecutePicked | 177 | - | todo |
| ExecutionTimeAndId | 60 | - | todo |
| Executor | 110 | - | todo |
| ExecutorUtils | 71 | - | todo |
| FetchCandidates | 167 | - | todo |
| HeartbeatConfig | 30 | - | todo |
| HeartbeatState | 81 | - | todo |
| ImmediateCheckForDueExecutions | 52 | - | todo |
| LockAndFetchCandidates | 125 | - | todo |
| PollStrategy | 16 | - | todo |
| PollingStrategyConfig | 65 | - | todo |
| Resolvable | 39 | - | todo |
| RunAndLogErrors | 40 | - | todo |
| RunUntilShutdown | 63 | - | todo |
| ScheduledExecution | 101 | - | todo |
| ScheduledExecutionsFilter | 84 | - | todo |
| Scheduler | 484 | - | todo |
| SchedulerBuilder | 368 | - | todo |
| SchedulerClient | 655 | - | todo |
| SchedulerName | 63 | - | todo |
| SchedulerState | 65 | - | todo |
| StreamUtils | 39 | - | todo |
| StringUtils | 29 | - | todo |
| SystemClock | 24 | `clock::SystemClock` | done - truncated to microseconds (PORTING.md) |
| TaskRepository | 110 | `repository::TaskRepository` | partial - `remove`, `replace`, `reschedule`; the rest with layer 6 |
| TaskResolver | 110 | - | todo |
| TaskSummary | 27 | - | todo |
| Waiter | 105 | - | todo |
| **`scheduler/concurrent`** | | | |
| LoggingRunnable | 32 | - | todo |
| **`scheduler/event`** | | | |
| AbstractSchedulerListener | 44 | `event::SchedulerListener` (its methods do nothing unless overridden) | partial - with `SchedulerListener` |
| ExecutionChain | 45 | - | todo |
| ExecutionInterceptor | 23 | - | todo |
| SchedulerListener | 128 | `event::SchedulerListener` | partial - `on_execution_scheduled`; the rest with layer 11 |
| SchedulerListeners | 123 | `event::SchedulerListeners` | partial - `on_execution_scheduled`; the rest with layer 11 |
| **`scheduler/exceptions`** | | | |
| DataClassMismatchException | 30 | `error`: `Error::DataClassMismatch` | done |
| DbSchedulerException | 28 | `error`: the `Error` enum itself | done |
| ExecutionException | 41 | `error`: `Error::TaskInstance` with `version` | done |
| FailedToScheduleBatchException | 28 | `error`: `Error::FailedToScheduleBatch` | done |
| MissingRawDataException | 26 | `error`: `Error::MissingRawData` | done |
| SerializationException | 24 | `error`: `Error::Serialization` | done |
| TaskInstanceCurrentlyExecutingException | 27 | `error`: `Error::TaskInstanceCurrentlyExecuting` | done |
| TaskInstanceException | 44 | `error`: `Error::TaskInstance` | done |
| TaskInstanceNotFoundException | 24 | `error`: `Error::TaskInstanceNotFound` | done |
| **`scheduler/jdbc`** | | | |
| AndCondition | 23 | - | todo |
| AutodetectJdbcCustomization | 171 | - | todo |
| DefaultJdbcCustomization | 142 | - | todo |
| ExecutionUpdate | 212 | - | todo |
| JdbcConfig | 18 | - | todo |
| JdbcCustomization | 51 | - | todo |
| JdbcTaskRepository | 1137 | - | todo |
| JdbcTaskRepositoryContext | 43 | - | todo |
| MariaDBJdbcCustomization | 47 | - | todo |
| MssqlJdbcCustomization | 73 | - | todo |
| MySQL8JdbcCustomization | 46 | - | todo |
| MySQLBaseJdbcCustomization | 59 | - | todo |
| MySQLJdbcCustomization | 26 | - | todo |
| OracleJdbcCustomization | 47 | - | todo |
| PostgreSqlJdbcCustomization | 105 | - | todo |
| Queries | 53 | - | todo |
| QueryBuilder | 85 | - | todo |
| SqliteJdbcCustomization | 33 | - | todo |
| **`scheduler/logging`** | | | |
| ConfigurableLogger | 85 | - | todo |
| LogLevel | 23 | - | todo |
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
| MicrometerStatsRegistry | 131 | - | todo |
| StatsRegistry | 68 | - | todo |
| StatsRegistryAdapter | 74 | - | todo |
| **`scheduler/task`** | | | |
| AbstractTask | 92 | `task::AbstractTask` (what each shipped task holds) | done |
| CompletionHandler | 125 | `task::handler`: `CompletionHandler`, `OnCompleteRemove`, `OnCompleteReschedule`, `OnCompleteReplace` | done |
| DeadExecutionHandler | 46 | `task::handler`: `DeadExecutionHandler`, `ReviveDeadExecution`, `CancelDeadExecution` | done |
| Execution | 122 | `task::Execution` | done |
| ExecutionComplete | 91 | `task::ExecutionComplete` | done |
| ExecutionContext | 57 | `task::ExecutionContext` | partial - the execution only; the scheduler's client, state and currently-executing come with layers 8-10 |
| ExecutionFailed | 41 | `task::ExecutionFailed` | done |
| ExecutionHandler | 18 | `task::Task::execute`; a custom task's body is the closure given to `TaskBuilder::execute` | done - async, returning a `Result` (PORTING.md) |
| ExecutionOperations | 89 | `task::ExecutionOperations` | done |
| FailureHandler | 246 | `task::handler`: `FailureHandler`, `MaxRetriesBuilder`, `MaxRetries`, `ExponentialBackoffFailureHandler`, `OnFailureRetryLater`, `OnFailureReschedule`, `OnFailureRescheduleUsingTaskDataSchedule` | done (the deprecated `MaxRetriesFailureHandler` is not ported) |
| HasTaskName | 36 | `task::HasTaskName`, `SimpleTaskName` | done |
| MaxRetriesExceededListener | 39 | `task::handler`: `MaxRetriesExceededListener`, `OnMaxRetriesLogWarn` | done |
| NewValue | 18 | `task::NewValue` | done |
| NextExecutionTime | 26 | `task::NextExecutionTime` | done |
| OnStartup | 21 | - | todo - layer 8: scheduling on startup goes through the client |
| Priority | 21 | `task::Priority` | done |
| RescheduleUpdate | 75 | `task::RescheduleUpdate`, `RescheduleUpdateBuilder` | done |
| SchedulableInstance | 74 | `task::SchedulableInstance` (its `Builder` is `TaskInstanceBuilder`) | done |
| SchedulableTaskInstance | 41 | `task::SchedulableTaskInstance` | done |
| ScheduledTaskInstance | 52 | `task::ScheduledTaskInstance` | done |
| StateReturningExecutionHandler | 27 | the closure given to `execute_stateful` / `execute_stateful_blocking` | done |
| Task | 50 | `task::Task` | done - the instance makers are each task kind's own methods; `getDataClass` is the type parameter |
| TaskDescriptor | 58 | `task::TaskDescriptor`, `SimpleTaskDescriptor` | done |
| TaskInstance | 135 | `task::TaskInstance`, `TaskInstanceBuilder` | done |
| TaskInstanceId | 60 | `task::TaskInstanceId`, `StandardTaskInstanceId` | done |
| TaskWithDataDescriptor | 43 | - | n/a - deprecated in Java; `SimpleTaskDescriptor::<T>` does it |
| TaskWithoutDataDescriptor | 41 | - | n/a - deprecated in Java; `SimpleTaskDescriptor::<()>` does it |
| VoidExecutionHandler | 18 | the closure given to `execute` / `execute_blocking` | done |
| **`scheduler/task/helper`** | | | |
| CustomTask | 86 | `task::helper::CustomTask` | done |
| OneTimeTask | 78 | `task::helper::OneTimeTask` | done |
| PlainScheduleAndData | 69 | `task::helper::PlainScheduleAndData` | done |
| RecurringTask | 130 | `task::helper::RecurringTask` | partial - an instance it makes gets the task's default priority (PORTING.md); its startup scheduling (`initialData`, `doNotScheduleOnStartup`) comes with layer 8 |
| RecurringTaskWithPersistentSchedule | 78 | `task::helper::RecurringTaskWithPersistentSchedule` | done - no instance without data, by not compiling (PORTING.md) |
| ScheduleAndData | 27 | `task::helper::ScheduleAndData` | done |
| ScheduleOnStartup | 22 | - | todo - layer 8, with the client |
| ScheduleOnceOnStartup | 54 | - | todo - layer 8, with the client |
| ScheduleRecurringOnStartup | 165 | - | todo - layer 8, with the client |
| Tasks | 387 | `task::helper::Tasks`; `OneTimeTaskBuilder`, `RecurringTaskBuilder`, `RecurringTaskWithPersistentScheduleBuilder`, `TaskBuilder` | partial - the startup methods (`initialData`, `doNotScheduleOnStartup`, `scheduleOnStartup`) come with layer 8 |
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
| ManualScheduler | 102 | - | todo |
| SettableClock | 41 | `clock::SettableClock` | done - starts at 2024-01-01 12:00 UTC (PORTING.md) |
| TestHelper | 228 | - | todo |
