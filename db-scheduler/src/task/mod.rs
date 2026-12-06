//! The task model: Java's `task` package. `TaskInstance` (a task's name, an instance id, its data
//! and priority), `Execution` (a row of `scheduled_tasks`), `ExecutionComplete` (how a run ended),
//! and `Priority`. The schedules are in `schedule`.

use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;
use std::time::Duration;

use crate::Instant;

pub mod schedule;

/// Java's `Priority`: the conventional values for a task instance's priority. Higher runs first
/// when priority ordering is on; any `i32` the column holds is allowed.
pub struct Priority;

impl Priority {
    pub const HIGH: i32 = 90;
    pub const MEDIUM: i32 = 50;
    pub const LOW: i32 = 10;
}

/// Something that names a task: Java's `HasTaskName`.
pub trait HasTaskName {
    fn task_name(&self) -> &str;
}

/// A task name and an instance id: Java's `TaskInstanceId`, the key of a `scheduled_tasks` row.
pub trait TaskInstanceId: HasTaskName {
    fn id(&self) -> &str;
}

/// Java's `TaskInstanceId.StandardTaskInstanceId` (made by `TaskInstanceId.of(name, id)`).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct StandardTaskInstanceId {
    task_name: String,
    id: String,
}

impl StandardTaskInstanceId {
    /// Java's `TaskInstanceId.of(taskName, id)`.
    pub fn of(task_name: impl Into<String>, id: impl Into<String>) -> Self {
        StandardTaskInstanceId {
            task_name: task_name.into(),
            id: id.into(),
        }
    }
}

impl HasTaskName for StandardTaskInstanceId {
    fn task_name(&self) -> &str {
        &self.task_name
    }
}

impl TaskInstanceId for StandardTaskInstanceId {
    fn id(&self) -> &str {
        &self.id
    }
}

/// A task's data as the table holds it: the serialized bytes, or none (`task_data` is NULL).
pub type TaskData = Option<Vec<u8>>;

/// One instance of a task: Java's `TaskInstance<T>`. Equal when the task name, the id and the
/// priority are; the data is not compared (as in Java).
#[derive(Clone)]
pub struct TaskInstance<T> {
    task_name: String,
    id: String,
    data: T,
    priority: i32,
}

impl<T> TaskInstance<T> {
    /// Java's `new TaskInstance(taskName, id, data)`: priority `Priority::MEDIUM`.
    pub fn new(task_name: impl Into<String>, id: impl Into<String>, data: T) -> Self {
        Self::with_priority(task_name, id, data, Priority::MEDIUM)
    }

    pub fn with_priority(
        task_name: impl Into<String>,
        id: impl Into<String>,
        data: T,
        priority: i32,
    ) -> Self {
        TaskInstance {
            task_name: task_name.into(),
            id: id.into(),
            data,
            priority,
        }
    }

    /// Java's `TaskInstance.Builder`.
    pub fn builder(task_name: impl Into<String>, id: impl Into<String>) -> TaskInstanceBuilder<T>
    where
        T: Default,
    {
        TaskInstanceBuilder {
            task_name: task_name.into(),
            id: id.into(),
            data: T::default(),
            priority: Priority::MEDIUM,
        }
    }

    /// `task_name + "_" + id`: Java's `getTaskAndInstance()`.
    pub fn task_and_instance(&self) -> String {
        format!("{}_{}", self.task_name, self.id)
    }

    pub fn data(&self) -> &T {
        &self.data
    }

    pub fn into_data(self) -> T {
        self.data
    }

    pub fn priority(&self) -> i32 {
        self.priority
    }

    /// The same instance with other data (the typed form of a stored instance, and back).
    pub fn with_data<U>(&self, data: U) -> TaskInstance<U> {
        TaskInstance {
            task_name: self.task_name.clone(),
            id: self.id.clone(),
            data,
            priority: self.priority,
        }
    }
}

impl TaskInstance<()> {
    /// Java's `new TaskInstance(taskName, id)`: no data.
    pub fn without_data(task_name: impl Into<String>, id: impl Into<String>) -> Self {
        Self::new(task_name, id, ())
    }
}

impl<T> HasTaskName for TaskInstance<T> {
    fn task_name(&self) -> &str {
        &self.task_name
    }
}

impl<T> TaskInstanceId for TaskInstance<T> {
    fn id(&self) -> &str {
        &self.id
    }
}

impl<T> PartialEq for TaskInstance<T> {
    fn eq(&self, other: &Self) -> bool {
        self.priority == other.priority && self.task_name == other.task_name && self.id == other.id
    }
}

impl<T> Eq for TaskInstance<T> {}

impl<T> Hash for TaskInstance<T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.task_name.hash(state);
        self.id.hash(state);
        self.priority.hash(state);
    }
}

impl<T> fmt::Display for TaskInstance<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "TaskInstance: task={}, id={}, priority={}",
            self.task_name, self.id, self.priority
        )
    }
}

impl<T> fmt::Debug for TaskInstance<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// Java's `TaskInstance.Builder`.
pub struct TaskInstanceBuilder<T> {
    task_name: String,
    id: String,
    data: T,
    priority: i32,
}

impl<T> TaskInstanceBuilder<T> {
    pub fn data(mut self, data: T) -> Self {
        self.data = data;
        self
    }

    pub fn priority(mut self, priority: i32) -> Self {
        self.priority = priority;
        self
    }

    pub fn build(self) -> TaskInstance<T> {
        TaskInstance::with_priority(self.task_name, self.id, self.data, self.priority)
    }
}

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
            self.execution_time
                .to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true),
            self.picked,
            self.picked_by.as_deref().unwrap_or("null"),
            self.last_heartbeat
                .map(|t| t.to_rfc3339_opts(chrono::SecondsFormat::AutoSi, true))
                .unwrap_or_else(|| "null".to_owned()),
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

/// A finished run: Java's `ExecutionComplete`.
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

    pub fn failure(
        execution: Execution,
        time_started: Instant,
        time_done: Instant,
        cause: FailureCause,
    ) -> Self {
        ExecutionComplete {
            execution,
            time_started,
            time_done,
            result: ExecutionResult::Failed,
            cause: Some(cause),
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
