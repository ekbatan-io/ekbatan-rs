//! Java's `Execution`, `ExecutionComplete` and `ExecutionFailed`.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use super::{HasTaskName, TaskData, TaskInstance, TaskInstanceId};
use crate::{Instant, java_fmt};

/// A row of `scheduled_tasks`: Java's `Execution`. Equal when the execution time and the task
/// instance are (as in Java).
#[derive(Clone)]
pub struct Execution {
    pub task_instance: TaskInstance<TaskData>,
    pub execution_time: Instant,
    pub picked: bool,
    pub picked_by: Option<String>,
    pub consecutive_failures: i32,
    pub last_heartbeat: Option<Instant>,
    pub version: i64,
    pub last_failure: Option<Instant>,
    pub last_success: Option<Instant>,
}

impl Execution {
    /// Java's `new Execution(executionTime, taskInstance)`: not picked, version 1.
    pub fn new(execution_time: Instant, task_instance: TaskInstance<TaskData>) -> Self {
        Execution {
            task_instance,
            execution_time,
            picked: false,
            picked_by: None,
            consecutive_failures: 0,
            last_heartbeat: None,
            version: 1,
            last_failure: None,
            last_success: None,
        }
    }

    pub fn execution_time(&self) -> Instant {
        self.execution_time
    }

    pub fn is_picked(&self) -> bool {
        self.picked
    }

    /// The execution as the database holds it once picked: Java's `updateToPicked`. The version
    /// moves on by one, as the picking `UPDATE` moved it.
    pub fn update_to_picked(
        &self,
        new_picked_by: impl Into<String>,
        new_last_heartbeat: Instant,
    ) -> Self {
        Execution {
            picked: true,
            picked_by: Some(new_picked_by.into()),
            last_heartbeat: Some(new_last_heartbeat),
            version: self.version + 1,
            ..self.clone()
        }
    }
}

impl HasTaskName for Execution {
    fn task_name(&self) -> &str {
        self.task_instance.task_name()
    }
}

impl TaskInstanceId for Execution {
    fn id(&self) -> &str {
        self.task_instance.id()
    }
}

impl PartialEq for Execution {
    fn eq(&self, other: &Self) -> bool {
        self.execution_time == other.execution_time && self.task_instance == other.task_instance
    }
}

impl Eq for Execution {}

impl Hash for Execution {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.execution_time.hash(state);
        self.task_instance.hash(state);
    }
}

impl fmt::Display for Execution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Execution: task={}, id={}, executionTime={}, picked={}, pickedBy={}, \
             lastHeartbeat={}, version={}",
            self.task_instance.task_name(),
            self.task_instance.id(),
            java_fmt::instant(self.execution_time),
            self.picked,
            self.picked_by.as_deref().unwrap_or("null"),
            self.last_heartbeat
                .map_or_else(|| "null".to_owned(), java_fmt::instant),
            self.version
        )
    }
}

impl fmt::Debug for Execution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// How a run ended: Java's `ExecutionComplete.Result`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutionResult {
    Ok,
    Failed,
}

/// Why a run failed: a shared error, so an `ExecutionComplete` can be cloned (Java's `Throwable`).
pub type FailureCause = Arc<dyn std::error::Error + Send + Sync + 'static>;

/// A finished run: Java's `ExecutionComplete`. A successful one has no cause; Java checks that
/// in its constructor, here the constructors make it so.
#[derive(Clone, Debug)]
pub struct ExecutionComplete {
    execution: Execution,
    time_started: Instant,
    time_done: Instant,
    result: ExecutionResult,
    cause: Option<FailureCause>,
}

impl ExecutionComplete {
    pub fn success(execution: Execution, time_started: Instant, time_done: Instant) -> Self {
        ExecutionComplete {
            execution,
            time_started,
            time_done,
            result: ExecutionResult::Ok,
            cause: None,
        }
    }

    /// A failed run; a dead execution has no cause.
    pub fn failure(
        execution: Execution,
        time_started: Instant,
        time_done: Instant,
        cause: Option<FailureCause>,
    ) -> Self {
        ExecutionComplete {
            execution,
            time_started,
            time_done,
            result: ExecutionResult::Failed,
            cause,
        }
    }

    /// A successful run of a task that doesn't exist, ending at `time_done`: what a schedule's
    /// first execution time is computed from (Java's `simulatedSuccess`).
    pub fn simulated_success(time_done: Instant) -> Self {
        let instance = TaskInstance::new("non-existing-task", "non-existing-id", None);
        let execution = Execution {
            task_instance: instance,
            execution_time: time_done,
            picked: false,
            picked_by: Some("simulated-picked-by".to_owned()),
            consecutive_failures: 0,
            last_heartbeat: None,
            version: 1,
            last_failure: None,
            last_success: Some(time_done),
        };
        ExecutionComplete {
            execution,
            time_started: time_done - chrono::TimeDelta::seconds(1),
            time_done,
            result: ExecutionResult::Ok,
            cause: None,
        }
    }

    pub fn execution(&self) -> &Execution {
        &self.execution
    }

    pub fn time_started(&self) -> Instant {
        self.time_started
    }

    pub fn time_done(&self) -> Instant {
        self.time_done
    }

    /// How long the run took (zero if the clock went backwards).
    pub fn duration(&self) -> Duration {
        (self.time_done - self.time_started)
            .to_std()
            .unwrap_or_default()
    }

    pub fn result(&self) -> ExecutionResult {
        self.result
    }

    pub fn cause(&self) -> Option<&FailureCause> {
        self.cause.as_ref()
    }
}

/// A run that failed, as a failure handler sees it: Java's `ExecutionFailed`.
#[derive(Clone, Debug)]
pub struct ExecutionFailed {
    execution: Execution,
    time_done: Instant,
    cause: Option<FailureCause>,
}

impl ExecutionFailed {
    pub fn new(execution: Execution, time_done: Instant, cause: Option<FailureCause>) -> Self {
        ExecutionFailed {
            execution,
            time_done,
            cause,
        }
    }

    pub fn execution(&self) -> &Execution {
        &self.execution
    }

    pub fn time_done(&self) -> Instant {
        self.time_done
    }

    pub fn cause(&self) -> Option<&FailureCause> {
        self.cause.as_ref()
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use chrono::{TimeDelta, TimeZone, Utc};

    use super::*;

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn instance(task: &str, id: &str) -> TaskInstance<TaskData> {
        TaskInstance::new(task, id, None)
    }

    #[derive(Debug)]
    struct Boom;

    impl fmt::Display for Boom {
        fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("boom")
        }
    }

    impl std::error::Error for Boom {}

    #[test]
    fn test_equals() {
        // Java's ExecutionTest; its one-time and recurring tasks' instances are plain instances.
        let one_time = |id: &str| instance("OneTime", id);
        let recurring = |id: &str| instance("Recurring", id);
        let later = now() + TimeDelta::minutes(1);
        assert_eq!(
            Execution::new(now(), one_time("id1")),
            Execution::new(now(), one_time("id1"))
        );
        assert_ne!(
            Execution::new(now(), one_time("id1")),
            Execution::new(later, one_time("id1"))
        );
        assert_ne!(
            Execution::new(now(), one_time("id1")),
            Execution::new(now(), one_time("id2"))
        );
        assert_eq!(
            Execution::new(now(), recurring("id1")),
            Execution::new(now(), recurring("id1"))
        );
        assert_ne!(
            Execution::new(now(), recurring("id1")),
            Execution::new(later, recurring("id1"))
        );
        assert_ne!(
            Execution::new(now(), recurring("id1")),
            Execution::new(now(), recurring("id2"))
        );
        assert_ne!(
            Execution::new(now(), one_time("id1")),
            Execution::new(now(), recurring("id1"))
        );
    }

    #[test]
    fn the_other_columns_do_not_count_for_equality() {
        let execution = Execution::new(now(), instance("t", "i"));
        let picked = execution.update_to_picked("me", now());
        assert_eq!(execution, picked);
        let set: HashSet<_> = [execution, picked].into();
        assert_eq!(set.len(), 1);
    }

    #[test]
    fn a_new_execution_is_unpicked_at_version_1() {
        let execution = Execution::new(now(), instance("t", "i"));
        assert!(!execution.is_picked());
        assert_eq!(execution.picked_by, None);
        assert_eq!(execution.version, 1);
        assert_eq!(execution.consecutive_failures, 0);
        assert_eq!(
            (
                execution.last_heartbeat,
                execution.last_success,
                execution.last_failure
            ),
            (None, None, None)
        );
        assert_eq!((execution.task_name(), execution.id()), ("t", "i"));
        assert_eq!(execution.execution_time(), now());
    }

    #[test]
    fn picking_moves_the_version_on_and_keeps_the_rest() {
        let mut execution = Execution::new(now(), instance("t", "i"));
        execution.consecutive_failures = 2;
        execution.last_failure = Some(now() - TimeDelta::hours(1));
        execution.version = 7;
        let heartbeat = now() + TimeDelta::seconds(5);
        let picked = execution.update_to_picked("scheduler-1", heartbeat);
        assert!(picked.is_picked());
        assert_eq!(picked.picked_by.as_deref(), Some("scheduler-1"));
        assert_eq!(picked.last_heartbeat, Some(heartbeat));
        assert_eq!(picked.version, 8);
        assert_eq!(picked.consecutive_failures, 2);
        assert_eq!(picked.last_failure, execution.last_failure);
        assert_eq!(picked.execution_time, now());
    }

    #[test]
    fn it_reads_as_java_writes_it() {
        let execution = Execution::new(now(), instance("t", "i"));
        assert_eq!(
            execution.to_string(),
            "Execution: task=t, id=i, executionTime=2026-01-01T12:00:00Z, picked=false, \
             pickedBy=null, lastHeartbeat=null, version=1"
        );
        let picked = execution.update_to_picked("me", now() + TimeDelta::milliseconds(300));
        assert_eq!(
            picked.to_string(),
            "Execution: task=t, id=i, executionTime=2026-01-01T12:00:00Z, picked=true, \
             pickedBy=me, lastHeartbeat=2026-01-01T12:00:00.300Z, version=2"
        );
    }

    #[test]
    fn a_success_and_a_failure() {
        let execution = Execution::new(now(), instance("t", "i"));
        let done = now() + TimeDelta::seconds(3);
        let ok = ExecutionComplete::success(execution.clone(), now(), done);
        assert_eq!(ok.result(), ExecutionResult::Ok);
        assert!(ok.cause().is_none());
        assert_eq!(ok.duration(), Duration::from_secs(3));
        assert_eq!((ok.time_started(), ok.time_done()), (now(), done));
        assert_eq!(ok.execution(), &execution);

        let failed =
            ExecutionComplete::failure(execution.clone(), now(), done, Some(Arc::new(Boom)));
        assert_eq!(failed.result(), ExecutionResult::Failed);
        assert_eq!(failed.cause().unwrap().to_string(), "boom");
        let dead = ExecutionComplete::failure(execution, done, done, None);
        assert_eq!(dead.result(), ExecutionResult::Failed);
        assert!(dead.cause().is_none());
        let failed = failed;
        assert_eq!(failed.result(), ExecutionResult::Failed);
        assert_eq!(failed.cause().unwrap().to_string(), "boom");
    }

    #[test]
    fn the_duration_is_zero_when_the_clock_went_backwards() {
        let execution = Execution::new(now(), instance("t", "i"));
        let backwards = ExecutionComplete::success(execution, now(), now() - TimeDelta::seconds(1));
        assert_eq!(backwards.duration(), Duration::ZERO);
    }

    #[test]
    fn a_simulated_success_is_java_s() {
        let simulated = ExecutionComplete::simulated_success(now());
        let execution = simulated.execution();
        assert_eq!(
            (execution.task_name(), execution.id()),
            ("non-existing-task", "non-existing-id")
        );
        assert_eq!(execution.execution_time, now());
        assert!(!execution.picked);
        assert_eq!(execution.picked_by.as_deref(), Some("simulated-picked-by"));
        assert_eq!(execution.last_success, Some(now()));
        assert_eq!(
            (execution.last_failure, execution.last_heartbeat),
            (None, None)
        );
        assert_eq!((execution.consecutive_failures, execution.version), (0, 1));
        assert_eq!(simulated.time_started(), now() - TimeDelta::seconds(1));
        assert_eq!(simulated.time_done(), now());
        assert_eq!(simulated.result(), ExecutionResult::Ok);
        assert!(simulated.cause().is_none());
    }

    #[test]
    fn a_failed_run_holds_its_failure() {
        // ekbatan-py's TestExecutionFailed
        let execution = Execution::new(now(), instance("t", "i"));
        let failed = ExecutionFailed::new(execution.clone(), now(), Some(Arc::new(Boom)));
        assert_eq!(failed.execution(), &execution);
        assert_eq!(failed.time_done(), now());
        assert_eq!(failed.cause().unwrap().to_string(), "boom");
        assert!(
            ExecutionFailed::new(execution, now(), None)
                .cause()
                .is_none()
        );
    }
}
