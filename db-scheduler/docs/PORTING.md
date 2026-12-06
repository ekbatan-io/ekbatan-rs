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
| 1 | Clock | `Clock`, `SystemClock`, `SettableClock` | todo |
| 1 | Schedules | `Schedule`, `FixedDelay`, `Daily`, `CronSchedule`, `CronStyle`, `DisabledSchedule`, `PersistentCronSchedule`, `Schedules`, the parsers | todo |
| 2 | Task model | `TaskInstance`, `TaskInstanceId`, `Execution`, `ExecutionComplete`, `Priority`, `SchedulableInstance`, ... | todo |
| 3 | Handlers | `CompletionHandler`, `FailureHandler`, `DeadExecutionHandler`, `MaxRetriesExceededListener` | todo |
| 4 | Tasks | `AbstractTask`, `OneTimeTask`, `RecurringTask`, `CustomTask`, `RecurringTaskWithPersistentSchedule`, `Tasks` | todo |
| 5 | Serializer | `Serializer`, `JsonSerializer` | todo |
| 6 | Repository | `TaskRepository`, `JdbcTaskRepository`, `JdbcCustomization` per database, the schema | todo |
| 7 | Resolution | `TaskResolver`, `Resolvable` | todo |
| 8 | Client | `SchedulerClient`, `ScheduledExecution`, `ScheduledExecutionsFilter`, `TaskSummary` | todo |
| 9 | Execution | `Executor`, `DueExecutionsBatch`, `FetchCandidates`, `LockAndFetchCandidates`, `ExecutePicked`, `PollingStrategyConfig` | todo |
| 10 | Scheduler | `Scheduler`, `SchedulerBuilder`, `SchedulerState`, `Waiter`, `HeartbeatConfig`, `HeartbeatState`, `CurrentlyExecuting` | todo |
| 11 | Events | `SchedulerListener`, `SchedulerListeners`, `ExecutionInterceptor`, `ExecutionChain`, `StatsRegistry` | todo |
| 12 | Test helpers | `TestHelper`, `ManualScheduler` | todo |
| 13 | ekbatan | `distributed_jobs` on this crate (Java's `JobRegistry` over db-scheduler) | todo |

## The Rust shape

- **Databases**: PostgreSQL, MySQL and MariaDB, the three ekbatan-rs supports (not Oracle, SQL
  Server, HSQLDB or SQLite).
- **Database access**: Diesel and diesel-async, as the rest of ekbatan-rs. The seam is a
  `DataSource`, as in Java: something that lends a connection, here a PostgreSQL or a MySQL one
  (MariaDB speaks MySQL's protocol). ekbatan lends its pools through it; the crate has its own
  pooled `DataSource` for use without ekbatan, and for its tests.
- **Async**: the scheduler runs on tokio. Java's thread pool of `threads` becomes that many
  permits; a task's handler is async, with a blocking form run off the async threads.
- **Times**: `chrono::DateTime<Utc>`. Named zones (Java's `ZoneId`) with chrono-tz.

## Deliberate differences, and why

Recorded as they are made, not at the end.

| Java | here | why |
| --- | --- | --- |
| `DataSource` (JDBC) | `DataSource` lending a Diesel async connection | Rust has no JDBC; Diesel is ekbatan-rs's database layer |
| `Serializable` / `JavaSerializer` | not ported | as ekbatan-py: no Rust counterpart, and Java-native serialization is a deserialization risk. JSON (serde) is the default |
| Oracle, SQL Server, HSQLDB, SQLite customizations | not ported | ekbatan-rs supports PostgreSQL, MySQL and MariaDB only |

## Verification

Every layer, on every commit:

    cargo test -p db-scheduler          # unit and database tests (Docker for the databases)
    cargo clippy -p db-scheduler --all-targets
    cargo fmt --check

The database tests run on PostgreSQL, MySQL 8.4 (the LTS), the current MySQL, and MariaDB, as
ekbatan-py's do.

## Verification status

Filled in as layers land.
