//! `AsyncDistributedJob`: a distributed job whose work is awaited. `blocking::DistributedJob` is its
//! blocking twin; every `DistributedJob` is also an `AsyncDistributedJob`.

use std::future::Future;

use crate::Error;
use crate::distributed_jobs::{ExecutionContext, IntoSchedule};

/// A job whose `execute` is awaited: the async twin of `DistributedJob` (Java's
/// `DistributedJob`). It runs on one instance per scheduled slot.
///
/// `execute` must be idempotent: a slot can run twice (see the module docs).
pub trait AsyncDistributedJob: Send + Sync + 'static {
    /// Cluster-wide unique and stable: the primary key of the job's row in `scheduled_tasks`,
    /// and how every instance knows it is the same job. A name made from a UUID, today's date or
    /// a setting not read yet writes a new row on each start, and the job never recurs. Asked
    /// once, when the registry is built; a blank one is refused there.
    fn name(&self) -> String;

    /// When the job runs: any of db-scheduler's schedules, as Java's `schedule()`
    /// (`Schedules::fixed_delay`, `Schedules::daily`, `Schedules::cron`, `DisabledSchedule` to
    /// register the job and never run it). Asked once, when the registry is built; an error
    /// fails the build, naming the job.
    fn schedule(&self) -> Result<impl IntoSchedule, Error>;

    /// The work. An `Err` is a failed execution: `consecutive_failures` goes up and the job is
    /// rescheduled by its schedule, as for a success. A panic is a failed execution too.
    ///
    /// `ctx` says whether the scheduler is stopping (`ctx.scheduler_state().is_shutting_down()`:
    /// a job that loops should end its loop) and how alive this run's heartbeat is
    /// (`ctx.currently_executing().heartbeat_state().fraction_dead()`: 0.0 just after a
    /// heartbeat, 1.0 when another instance may take the row over). A long job can check it and
    /// stop early; returning counts as a normal completion.
    fn execute(&self, ctx: &ExecutionContext) -> impl Future<Output = Result<(), Error>> + Send;
}
