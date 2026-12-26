//! Work that must run once across a cluster, not once per instance: Java's
//! `io.ekbatan.distributedjobs`. As in Java, the coordination is db-scheduler's (its port, the
//! `db-scheduler` crate, reachable as `ekbatan::db_scheduler`): a `JobRegistry` is one
//! `Scheduler`, and each job is a recurring task, one row in `scheduled_tasks`:
//!
//! - every instance polls for rows that are due, and claims one with a conditional update: only
//!   one instance's update matches, and only that instance runs the slot;
//! - while it runs, the scheduler stamps the row's `last_heartbeat`; a row whose heartbeat is
//!   older than `heartbeat_interval x missed_heartbeats_limit` (60s by default) is dead and is
//!   revived, so another instance takes it;
//! - when the job returns, the row gets its next time from the job's schedule.
//!
//! A job gets db-scheduler's own types, as Java's does: its `schedule()` is any of db-scheduler's
//! schedules ([`Schedules`]: fixed delay, daily, cron, or [`DisabledSchedule`]), and its
//! `execute` is told the run's [`ExecutionContext`].
//!
//! **A slot can still run twice**: an instance that stops writing heartbeats (it stalled, or
//! briefly lost the database) is taken over while it may still be running. The claim protects the
//! row, not the job's side effects. Write jobs so a repeat is harmless.

pub(crate) mod aio;
pub(crate) mod blocking;
mod config;
mod registry;

use std::time::Duration;

pub(crate) use config::{
    JAVA_DURATION_NANOS, iso_nanos, java_duration, java_duration_parse, java_duration_text,
    non_negative,
};
pub use config::{JobsConfig, parse_iso_duration};
pub use db_scheduler::heartbeat::HeartbeatState;
pub use db_scheduler::scheduler::{Scheduler, SchedulerBuilder};
pub use db_scheduler::task::ExecutionContext;
pub use db_scheduler::task::schedule::{
    CronSchedule, Daily, DisabledSchedule, FixedDelay, IntoSchedule, Schedule, Schedules,
};
pub use db_scheduler::testhelper::ManualScheduler;
pub use db_scheduler::{SettableClock, ZoneId};
pub use registry::{JobRegistry, JobRegistryBuilder, ManualJobRegistry};

/// The framework's heartbeat interval: Java's `EKBATAN_HEARTBEAT_INTERVAL`, not db-scheduler's
/// 5 minutes. With the missed-heartbeats limit of 6, a dead execution is revived after 60s.
pub const EKBATAN_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(10);
/// db-scheduler's polling interval.
pub const DEFAULT_POLLING_INTERVAL: Duration = SchedulerBuilder::DEFAULT_POLLING_INTERVAL;
/// db-scheduler's `missedHeartbeatsLimit`.
pub const DEFAULT_MISSED_HEARTBEATS_LIMIT: u32 = SchedulerBuilder::DEFAULT_MISSED_HEARTBEATS_LIMIT;
/// db-scheduler's `shutdownMaxWait`. `stop()` can wait twice this long: once for running jobs to
/// end, and once more after cancelling them.
pub const DEFAULT_SHUTDOWN_MAX_WAIT: Duration = SchedulerBuilder::SHUTDOWN_MAX_WAIT;
