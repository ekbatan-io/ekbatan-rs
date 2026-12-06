//! A port of [db-scheduler](https://github.com/kagkarlsson/db-scheduler) (kagkarlsson/db-scheduler
//! at e2c911b): persistent, cluster-friendly task scheduling on the database you already have.
//! Tasks are rows in one table, `scheduled_tasks`; any number of instances share it, and each due
//! execution runs on exactly one of them.
//!
//! The table lives on PostgreSQL, MySQL or MariaDB, reached through `jdbc::JdbcTaskRepository`
//! (Diesel underneath; `jdbc::schema` has the table for each database). A process that only
//! schedules work uses a `client::SchedulerClient`. A test drives a scheduler by hand with
//! `testhelper::TestHelper`: its due executions run only when asked, on a clock the test moves.
//!
//! The Java names are kept: `Scheduler`, `SchedulerClient`, `Tasks`, `Schedules`, `TaskInstance`,
//! `Execution`, ... in modules shaped like Java's packages. `docs/PORTING.md` has the plan and
//! every deliberate difference from Java; `docs/FILE-LEDGER.md` and `docs/TEST-LEDGER.md` account
//! for every Java file and test.

pub mod client;
pub mod clock;
#[cfg(test)]
mod db_tests;
pub mod error;
pub mod event;
pub mod executor;
pub mod heartbeat;
mod java_fmt;
pub mod jdbc;
pub mod logging;
pub mod poll;
pub mod repository;
pub mod resolver;
pub mod scheduler;
pub mod scheduler_name;
pub mod serializer;
pub mod state;
pub mod stats;
pub mod task;
#[cfg(test)]
mod test_support;
pub mod testhelper;
pub mod waiter;
pub mod zone;

pub use clock::{Clock, SettableClock, SystemClock};
pub use error::Error;
pub use zone::ZoneId;

/// A point in time, in UTC: Java's `Instant`.
pub type Instant = chrono::DateTime<chrono::Utc>;
