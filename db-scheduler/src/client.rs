//! Scheduling work without running it: Java's `SchedulerClient` (with its `ScheduleOptions`,
//! `Builder`, `StandardSchedulerClient` and `SchedulerClientName`), `ScheduledExecution` and
//! `ClientEvent`.
//!
//! A process that only creates work (a web server handing one-time tasks to the instances that
//! run a scheduler) builds a client with [`SchedulerClient::builder`]: it needs the database and
//! the tasks whose rows it reads, nothing else. The scheduler holds one too, for the tasks
//! scheduling on startup.
//!
//! Nothing here changes an execution that is running: rescheduling or cancelling a picked one is
//! refused ([`Error::TaskInstanceCurrentlyExecuting`]), since the instance running it writes its
//! own outcome when it finishes.
//!
//! Data goes in as the task's type, serialized with the client's serializer, and comes out as the
//! stored bytes: [`ScheduledExecution::data`] reads them into a type when asked.

use std::borrow::Borrow;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::clock::{Clock, SystemClock};
use crate::event::{SchedulerListener, SchedulerListeners};
use crate::jdbc::{DataSource, JdbcCustomization, JdbcTaskRepository};
use crate::repository::{
    ExecutionTimeAndId, ScheduledExecutionsFilter, TaskRepository, TaskSummary,
};
use crate::resolver::TaskResolver;
use crate::serializer::{JsonSerializer, Serializer};
use crate::task::{
    AnyTask, Execution, HasTaskName, RescheduleUpdate, SchedulableInstance, ScheduledTaskInstance,
    StandardTaskInstanceId, TaskData, TaskInstance, TaskInstanceId,
};
use crate::{Error, Instant};

#[cfg(test)]
pub(crate) mod tests;

/// How many instances [`SchedulerClient::schedule_batch_in_chunks`] writes at a time: Java's
/// `SchedulerClient.DEFAULT_BATCH_SIZE`.
pub const DEFAULT_BATCH_SIZE: usize = 100;

/// What [`SchedulerClient::schedule`] does when the instance is already there: Java's
/// `ScheduleOptions.WhenExists`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WhenExists {
    /// Move it to the new time (with the new data, if the instance has data).
    Reschedule,
    /// Leave it as it is.
    DoNothing,
}

/// The policy for an instance that is already there: Java's `ScheduleOptions`. Java's
/// `defaultOptions()`, which has no policy (and fails when the instance is there), is not
/// ported: an option here always has one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ScheduleOptions {
    when_exists: WhenExists,
}

impl ScheduleOptions {
    pub const WHEN_EXISTS_DO_NOTHING: ScheduleOptions = ScheduleOptions {
        when_exists: WhenExists::DoNothing,
    };

    pub const WHEN_EXISTS_RESCHEDULE: ScheduleOptions = ScheduleOptions {
        when_exists: WhenExists::Reschedule,
    };

    pub fn when_exists(&self) -> WhenExists {
        self.when_exists
    }
}

/// Schedules, reschedules, cancels and lists executions; runs none: Java's `SchedulerClient`
/// with its one implementation, `StandardSchedulerClient`. Cheap to clone (everything is shared).
///
/// ```no_run
/// # use std::sync::Arc;
/// # use db_scheduler::client::SchedulerClient;
/// # use db_scheduler::jdbc::PooledDataSource;
/// # use db_scheduler::task::{AnyTask, helper::Tasks};
/// # async fn example() -> Result<(), db_scheduler::Error> {
/// let send_receipt = Tasks::one_time_with_data::<String>("send-receipt")
///     .execute(|_instance, _context| async { Ok(()) });
/// let instance = send_receipt.instance_with_data("order-17", "someone@example.com".to_owned());
/// let data_source = Arc::new(PooledDataSource::connect("postgres://localhost/app", 4).await?);
/// let client = SchedulerClient::builder(data_source, vec![AnyTask::of(send_receipt)])
///     .build()
///     .await?;
/// client
///     .schedule_if_not_exists(&instance, chrono::Utc::now())
///     .await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct SchedulerClient {
    task_repository: Arc<dyn TaskRepository>,
    serializer: Arc<dyn Serializer>,
    scheduler_listeners: SchedulerListeners,
    clock: Arc<dyn Clock>,
}

impl SchedulerClient {
    /// The name a client's repository holds: Java's `SchedulerClientName`. A client picks
    /// nothing, so a row picked under this name is a bug.
    pub const NAME: &'static str = "SchedulerClient";

    /// Java's `SchedulerClient.Builder.create(dataSource, knownTasks)`: a client over the table,
    /// reading back the rows of `known_tasks` (a listing leaves out rows of other tasks unless its
    /// filter asks for them).
    pub fn builder(
        data_source: Arc<dyn DataSource>,
        known_tasks: Vec<AnyTask>,
    ) -> SchedulerClientBuilder {
        SchedulerClientBuilder {
            data_source,
            known_tasks,
            serializer: Arc::new(JsonSerializer),
            table_name: JdbcTaskRepository::DEFAULT_TABLE_NAME.to_owned(),
            jdbc_customization: None,
            priority: false,
        }
    }

    /// A client over any repository: Java's `StandardSchedulerClient` constructor. Data is
    /// written with `serializer`; `scheduler_listeners` hear of each execution scheduled;
    /// `clock` gives "now" for an instance that works out its own time.
    pub fn new(
        task_repository: Arc<dyn TaskRepository>,
        serializer: Arc<dyn Serializer>,
        scheduler_listeners: SchedulerListeners,
        clock: Arc<dyn Clock>,
    ) -> Self {
        SchedulerClient {
            task_repository,
            serializer,
            scheduler_listeners,
            clock,
        }
    }

    pub fn task_repository(&self) -> &Arc<dyn TaskRepository> {
        &self.task_repository
    }

    pub fn serializer(&self) -> &Arc<dyn Serializer> {
        &self.serializer
    }

    pub fn clock(&self) -> &Arc<dyn Clock> {
        &self.clock
    }

    // ------------------------------------------------------------------ scheduling

    /// Adds an execution of `task_instance` at `execution_time`, unless the instance is already
    /// there; returns whether it was added.
    pub async fn schedule_if_not_exists<T: Serialize>(
        &self,
        task_instance: &TaskInstance<T>,
        execution_time: Instant,
    ) -> Result<bool, Error> {
        let scheduled = self.serialized(task_instance, execution_time)?;
        let success = self.task_repository.create_if_not_exists(scheduled).await?;
        if success {
            self.scheduler_listeners
                .on_execution_scheduled(task_instance, execution_time);
        }
        Ok(success)
    }

    /// As [`schedule_if_not_exists`](Self::schedule_if_not_exists), at the time the instance
    /// gives for now.
    pub async fn schedule_if_not_exists_schedulable<T: Serialize>(
        &self,
        schedulable_instance: &(impl SchedulableInstance<T> + ?Sized),
    ) -> Result<bool, Error> {
        let execution_time = schedulable_instance.next_execution_time(self.clock.now())?;
        self.schedule_if_not_exists(schedulable_instance.task_instance(), execution_time)
            .await
    }

    /// Adds an execution of `task_instance` at `execution_time`; if the instance is already
    /// there, `schedule_options` says what happens. Returns whether an execution was added or
    /// moved.
    ///
    /// An execution that is running is not moved: [`Error::TaskInstanceCurrentlyExecuting`].
    /// Java's two deprecated `schedule` forms without options are not ported:
    /// `schedule_if_not_exists` does what they do, and returns what they dropped.
    pub async fn schedule<T: Serialize>(
        &self,
        task_instance: &TaskInstance<T>,
        execution_time: Instant,
        schedule_options: ScheduleOptions,
    ) -> Result<bool, Error> {
        if self
            .schedule_if_not_exists(task_instance, execution_time)
            .await?
        {
            return Ok(true);
        }
        match schedule_options.when_exists() {
            WhenExists::DoNothing => {
                tracing::debug!(
                    "Task instance already exists. Keeping existing. task-instance={task_instance}"
                );
                Ok(false)
            }
            WhenExists::Reschedule => {
                if self.get_scheduled_execution(task_instance).await?.is_none() {
                    // Between the refused insert and this read, it ran and was deleted.
                    tracing::warn!(
                        "Task-instance should already exist, but failed to find it. It must have \
                         been processed and deleted. task-instance={task_instance}"
                    );
                    return Ok(false);
                }
                tracing::debug!(
                    "Task instance already exists. Rescheduling. task-instance={task_instance}"
                );
                self.reschedule_with_data(task_instance, execution_time, task_instance.data())
                    .await
            }
        }
    }

    /// As [`schedule`](Self::schedule), at the time the instance gives for now.
    pub async fn schedule_schedulable<T: Serialize>(
        &self,
        schedulable_instance: &(impl SchedulableInstance<T> + ?Sized),
        schedule_options: ScheduleOptions,
    ) -> Result<bool, Error> {
        let execution_time = schedulable_instance.next_execution_time(self.clock.now())?;
        self.schedule(
            schedulable_instance.task_instance(),
            execution_time,
            schedule_options,
        )
        .await
    }

    /// Adds an execution of each instance at `execution_time`: all of them, or none if one is
    /// already there (an [`Error::FailedToScheduleBatch`]). Java's
    /// `scheduleBatch(List<TaskInstance<?>>, Instant)`.
    ///
    /// The instances share one data type; for tasks of different data types, give each instance
    /// its data as a `serde_json::Value` (`instance.with_data(serde_json::to_value(data)?)`).
    pub async fn schedule_batch<T, I>(
        &self,
        task_instances: I,
        execution_time: Instant,
    ) -> Result<(), Error>
    where
        T: Serialize,
        I: IntoIterator,
        I::Item: Borrow<TaskInstance<T>>,
    {
        let batch = task_instances
            .into_iter()
            .map(|task_instance| self.serialized(task_instance.borrow(), execution_time))
            .collect::<Result<Vec<_>, _>>()?;
        self.create_batch(batch).await
    }

    /// As [`schedule_batch`](Self::schedule_batch), each at the time it gives for now: Java's
    /// `scheduleBatch(List<SchedulableInstance<?>>)`.
    pub async fn schedule_batch_schedulable<T, S, I>(
        &self,
        schedulable_instances: I,
    ) -> Result<(), Error>
    where
        T: Serialize,
        S: SchedulableInstance<T>,
        I: IntoIterator<Item = S>,
    {
        let batch = schedulable_instances
            .into_iter()
            .map(|schedulable| self.serialized_schedulable(&schedulable))
            .collect::<Result<Vec<_>, _>>()?;
        self.create_batch(batch).await
    }

    /// As [`schedule_batch`](Self::schedule_batch), [`DEFAULT_BATCH_SIZE`] instances at a time,
    /// for more than should be held at once: Java's `scheduleBatch(Stream<TaskInstance<?>>,
    /// Instant)`. Each chunk is written whole or not at all; a failed chunk stops the rest, and
    /// the chunks before it stay.
    pub async fn schedule_batch_in_chunks<T, I>(
        &self,
        task_instances: I,
        execution_time: Instant,
    ) -> Result<(), Error>
    where
        T: Serialize,
        I: IntoIterator,
        I::Item: Borrow<TaskInstance<T>>,
    {
        let mut chunk = Vec::with_capacity(DEFAULT_BATCH_SIZE);
        for task_instance in task_instances {
            chunk.push(self.serialized(task_instance.borrow(), execution_time)?);
            if chunk.len() == DEFAULT_BATCH_SIZE {
                self.create_batch(std::mem::take(&mut chunk)).await?;
            }
        }
        if !chunk.is_empty() {
            self.create_batch(chunk).await?;
        }
        Ok(())
    }

    /// As [`schedule_batch_schedulable`](Self::schedule_batch_schedulable),
    /// [`DEFAULT_BATCH_SIZE`] instances at a time: Java's
    /// `scheduleBatch(Stream<SchedulableInstance<?>>)`.
    pub async fn schedule_batch_schedulable_in_chunks<T, S, I>(
        &self,
        schedulable_instances: I,
    ) -> Result<(), Error>
    where
        T: Serialize,
        S: SchedulableInstance<T>,
        I: IntoIterator<Item = S>,
    {
        let mut chunk = Vec::with_capacity(DEFAULT_BATCH_SIZE);
        for schedulable in schedulable_instances {
            chunk.push(self.serialized_schedulable(&schedulable)?);
            if chunk.len() == DEFAULT_BATCH_SIZE {
                self.create_batch(std::mem::take(&mut chunk)).await?;
            }
        }
        if !chunk.is_empty() {
            self.create_batch(chunk).await?;
        }
        Ok(())
    }

    // ------------------------------------------------------------------ changing

    /// Moves an execution to `new_execution_time`, clearing its failures (as a new start); its
    /// data stays. [`Error::TaskInstanceNotFound`] if it is not there,
    /// [`Error::TaskInstanceCurrentlyExecuting`] if it is running. Returns whether it moved
    /// (not, if it changed in the meantime).
    pub async fn reschedule(
        &self,
        task_instance_id: &(impl TaskInstanceId + ?Sized),
        new_execution_time: Instant,
    ) -> Result<bool, Error> {
        self.reschedule_update(task_instance_id, new_execution_time, None)
            .await
    }

    /// As [`reschedule`](Self::reschedule), with new data. Data that serializes to null (`()`,
    /// `None`) leaves the data as it is, as Java's null does.
    pub async fn reschedule_with_data<T: Serialize + ?Sized>(
        &self,
        task_instance_id: &(impl TaskInstanceId + ?Sized),
        new_execution_time: Instant,
        new_data: &T,
    ) -> Result<bool, Error> {
        let new_data = self.serializer.serialize_data(new_data)?;
        self.reschedule_update(task_instance_id, new_execution_time, new_data)
            .await
    }

    /// As [`reschedule_with_data`](Self::reschedule_with_data), with the instance's data, at the
    /// time it gives for now.
    pub async fn reschedule_schedulable<T: Serialize>(
        &self,
        schedulable_instance: &(impl SchedulableInstance<T> + ?Sized),
    ) -> Result<bool, Error> {
        let new_execution_time = schedulable_instance.next_execution_time(self.clock.now())?;
        self.reschedule_with_data(
            schedulable_instance,
            new_execution_time,
            schedulable_instance.task_instance().data(),
        )
        .await
    }

    /// Deletes an execution. [`Error::TaskInstanceNotFound`] if it is not there,
    /// [`Error::TaskInstanceCurrentlyExecuting`] if it is running.
    pub async fn cancel(
        &self,
        task_instance_id: &(impl TaskInstanceId + ?Sized),
    ) -> Result<(), Error> {
        let execution = self.not_executing(task_instance_id).await?;
        self.task_repository.remove(&execution).await
    }

    // ------------------------------------------------------------------ reading

    /// The execution of an instance, running or not.
    pub async fn get_scheduled_execution(
        &self,
        task_instance_id: &(impl TaskInstanceId + ?Sized),
    ) -> Result<Option<ScheduledExecution>, Error> {
        let execution = self
            .task_repository
            .get_execution(task_instance_id.task_name(), task_instance_id.id())
            .await?;
        Ok(execution.map(|execution| self.scheduled_execution(execution)))
    }

    /// The executions not running, those of unknown tasks included, by time.
    pub async fn get_scheduled_executions(&self) -> Result<Vec<ScheduledExecution>, Error> {
        self.get_scheduled_executions_with_filter(&Self::not_picked())
            .await
    }

    /// The executions `filter` lets through.
    pub async fn get_scheduled_executions_with_filter(
        &self,
        filter: &ScheduledExecutionsFilter,
    ) -> Result<Vec<ScheduledExecution>, Error> {
        let executions = self
            .task_repository
            .get_scheduled_executions(filter)
            .await?;
        Ok(self.scheduled_executions(executions))
    }

    /// One task's executions not running, by time. (Java's form with a data class is not
    /// needed: [`ScheduledExecution::data`] takes the type.)
    pub async fn get_scheduled_executions_for_task(
        &self,
        task_name: &str,
    ) -> Result<Vec<ScheduledExecution>, Error> {
        self.get_scheduled_executions_for_task_with_filter(task_name, &Self::not_picked())
            .await
    }

    /// One task's executions that `filter` lets through.
    pub async fn get_scheduled_executions_for_task_with_filter(
        &self,
        task_name: &str,
        filter: &ScheduledExecutionsFilter,
    ) -> Result<Vec<ScheduledExecution>, Error> {
        let executions = self
            .task_repository
            .get_scheduled_executions_for_task(filter, task_name)
            .await?;
        Ok(self.scheduled_executions(executions))
    }

    /// One summary per task name, running executions included, by name.
    pub async fn get_scheduled_executions_summary_by_task(
        &self,
    ) -> Result<Vec<TaskSummary>, Error> {
        self.task_repository
            .get_scheduled_executions_summary_by_task()
            .await
    }

    // ------------------------------------------------------------------ the parts

    /// Java's default listing: every execution not running.
    fn not_picked() -> ScheduledExecutionsFilter {
        ScheduledExecutionsFilter::all().with_picked(false)
    }

    fn serialized<T: Serialize>(
        &self,
        task_instance: &TaskInstance<T>,
        execution_time: Instant,
    ) -> Result<ScheduledTaskInstance<TaskData>, Error> {
        let data = self.serializer.serialize_data(task_instance.data())?;
        Ok(ScheduledTaskInstance::new(
            task_instance.with_data(data),
            execution_time,
        ))
    }

    fn serialized_schedulable<T: Serialize>(
        &self,
        schedulable_instance: &(impl SchedulableInstance<T> + ?Sized),
    ) -> Result<ScheduledTaskInstance<TaskData>, Error> {
        let execution_time = schedulable_instance.next_execution_time(self.clock.now())?;
        self.serialized(schedulable_instance.task_instance(), execution_time)
    }

    async fn create_batch(&self, batch: Vec<ScheduledTaskInstance<TaskData>>) -> Result<(), Error> {
        let scheduled: Vec<(StandardTaskInstanceId, Instant)> = batch
            .iter()
            .map(|instance| {
                (
                    StandardTaskInstanceId::of(instance.task_name(), instance.id()),
                    instance.execution_time(),
                )
            })
            .collect();
        self.task_repository.create_batch(batch).await?;
        for (task_instance_id, execution_time) in &scheduled {
            self.scheduler_listeners
                .on_execution_scheduled(task_instance_id, *execution_time);
        }
        Ok(())
    }

    async fn reschedule_update(
        &self,
        task_instance_id: &(impl TaskInstanceId + ?Sized),
        new_execution_time: Instant,
        new_data: TaskData,
    ) -> Result<bool, Error> {
        let execution = self.not_executing(task_instance_id).await?;
        let mut update = RescheduleUpdate::to_execution_time(new_execution_time)
            .last_success(None)
            .last_failure(None)
            .consecutive_failures(0);
        if let Some(new_data) = new_data {
            update = update.data(new_data);
        }
        let success = self
            .task_repository
            .reschedule(&execution, update.build())
            .await?;
        if success {
            let task_instance_id =
                StandardTaskInstanceId::of(task_instance_id.task_name(), task_instance_id.id());
            self.scheduler_listeners
                .on_execution_scheduled(&task_instance_id, new_execution_time);
        } else {
            tracing::warn!(
                "Failed to reschedule task instance: task={}, id={}",
                task_instance_id.task_name(),
                task_instance_id.id()
            );
        }
        Ok(success)
    }

    /// The execution, if it is there and not running.
    async fn not_executing(
        &self,
        task_instance_id: &(impl TaskInstanceId + ?Sized),
    ) -> Result<Execution, Error> {
        let (task_name, instance_id) = (task_instance_id.task_name(), task_instance_id.id());
        let execution = self
            .task_repository
            .get_execution(task_name, instance_id)
            .await?
            .ok_or_else(|| Error::TaskInstanceNotFound {
                task_name: task_name.to_owned(),
                instance_id: instance_id.to_owned(),
            })?;
        if execution.is_picked() {
            return Err(Error::TaskInstanceCurrentlyExecuting {
                task_name: task_name.to_owned(),
                instance_id: instance_id.to_owned(),
            });
        }
        Ok(execution)
    }

    fn scheduled_execution(&self, execution: Execution) -> ScheduledExecution {
        ScheduledExecution::new(execution, self.serializer.clone())
    }

    fn scheduled_executions(&self, executions: Vec<Execution>) -> Vec<ScheduledExecution> {
        executions
            .into_iter()
            .map(|execution| self.scheduled_execution(execution))
            .collect()
    }
}

impl fmt::Debug for SchedulerClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchedulerClient")
            .field("serializer", &self.serializer)
            .field("scheduler_listeners", &self.scheduler_listeners)
            .field("clock", &self.clock)
            .finish_non_exhaustive()
    }
}

/// Java's `SchedulerClient.Builder`.
pub struct SchedulerClientBuilder {
    data_source: Arc<dyn DataSource>,
    known_tasks: Vec<AnyTask>,
    serializer: Arc<dyn Serializer>,
    table_name: String,
    jdbc_customization: Option<JdbcCustomization>,
    priority: bool,
}

impl SchedulerClientBuilder {
    /// How data is written and read (JSON unless set).
    pub fn serializer(mut self, serializer: impl Serializer + 'static) -> Self {
        self.serializer = Arc::new(serializer);
        self
    }

    /// The table (`scheduled_tasks` unless set); an identifier, perhaps with a schema.
    pub fn table_name(mut self, table_name: impl Into<String>) -> Self {
        self.table_name = table_name.into();
        self
    }

    /// Due executions are fetched in priority order, highest first, then by time. Listings stay
    /// in time order, as Java's (whose comment here says they follow the priority; its code
    /// orders them by time).
    pub fn enable_priority(mut self) -> Self {
        self.priority = true;
        self
    }

    /// The database's way with the table (asked of the database unless set).
    pub fn jdbc_customization(mut self, jdbc_customization: JdbcCustomization) -> Self {
        self.jdbc_customization = Some(jdbc_customization);
        self
    }

    /// The client. Asks the database what it is unless told; refuses two known tasks with one
    /// name, and a table name that is not an identifier.
    pub async fn build(self) -> Result<SchedulerClient, Error> {
        let clock: Arc<dyn Clock> = Arc::new(SystemClock);
        let task_resolver = Arc::new(TaskResolver::new(
            SchedulerListeners::noop(),
            clock.clone(),
            self.known_tasks,
        )?);
        let mut repository =
            JdbcTaskRepository::builder(self.data_source, task_resolver, SchedulerClient::NAME)
                .table_name(self.table_name)
                .order_by_priority(self.priority)
                .clock(clock.clone());
        if let Some(jdbc_customization) = self.jdbc_customization {
            repository = repository.customization(jdbc_customization);
        }
        let repository = repository.build().await?;
        Ok(SchedulerClient::new(
            Arc::new(repository),
            self.serializer,
            SchedulerListeners::noop(),
            clock,
        ))
    }
}

impl fmt::Debug for SchedulerClientBuilder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SchedulerClientBuilder")
            .field("known_tasks", &self.known_tasks)
            .field("serializer", &self.serializer)
            .field("table_name", &self.table_name)
            .field("jdbc_customization", &self.jdbc_customization)
            .field("priority", &self.priority)
            .finish_non_exhaustive()
    }
}

/// An execution as the client sees it: Java's `ScheduledExecution`. Equal when the executions are
/// (the time and the instance).
///
/// It carries the stored data; [`data`](Self::data) reads it into a type, with the client's
/// serializer, and [`raw_data`](Self::raw_data) gives the bytes. Java decides between the two
/// when fetching (typed data if the client knows the task, bytes if not) and refuses the other
/// (`DataClassMismatchException`, `MissingRawDataException`); here both always answer.
#[derive(Clone)]
pub struct ScheduledExecution {
    execution: Execution,
    serializer: Arc<dyn Serializer>,
}

impl ScheduledExecution {
    pub fn new(execution: Execution, serializer: Arc<dyn Serializer>) -> Self {
        ScheduledExecution {
            execution,
            serializer,
        }
    }

    /// The task name and instance id (and the priority and stored data).
    pub fn task_instance(&self) -> &TaskInstance<TaskData> {
        &self.execution.task_instance
    }

    pub fn execution_time(&self) -> Instant {
        self.execution.execution_time
    }

    /// The data as a `T`. NULL reads as null, which `()` and `Option` accept. A `T` the data
    /// does not read into is an [`Error::Serialization`].
    pub fn data<T: DeserializeOwned>(&self) -> Result<T, Error> {
        self.serializer
            .deserialize_data(self.execution.task_instance.data().as_deref())
    }

    /// The stored bytes (`None` for NULL).
    pub fn raw_data(&self) -> Option<&[u8]> {
        self.execution.task_instance.data().as_deref()
    }

    pub fn last_success(&self) -> Option<Instant> {
        self.execution.last_success
    }

    pub fn last_failure(&self) -> Option<Instant> {
        self.execution.last_failure
    }

    pub fn consecutive_failures(&self) -> i32 {
        self.execution.consecutive_failures
    }

    pub fn is_picked(&self) -> bool {
        self.execution.picked
    }

    pub fn picked_by(&self) -> Option<&str> {
        self.execution.picked_by.as_deref()
    }

    /// The row itself.
    pub fn execution(&self) -> &Execution {
        &self.execution
    }
}

/// Java's `ExecutionTimeAndId.from(scheduledExecution)`: its position in a listing.
impl From<&ScheduledExecution> for ExecutionTimeAndId {
    fn from(scheduled_execution: &ScheduledExecution) -> Self {
        ExecutionTimeAndId::of(&scheduled_execution.execution)
    }
}

impl PartialEq for ScheduledExecution {
    fn eq(&self, other: &Self) -> bool {
        self.execution == other.execution
    }
}

impl Eq for ScheduledExecution {}

impl Hash for ScheduledExecution {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.execution.hash(state);
    }
}

impl fmt::Display for ScheduledExecution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ScheduledExecution{{execution={}}}", self.execution)
    }
}

impl fmt::Debug for ScheduledExecution {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}

/// What a client did: Java's `ClientEvent`. Java defines it and raises it nowhere (listeners
/// hear [`SchedulerListener::on_execution_scheduled`]); it is here as Java's public API, as data.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientEvent {
    context: ClientEventContext,
}

impl ClientEvent {
    pub fn new(context: ClientEventContext) -> Self {
        ClientEvent { context }
    }

    pub fn context(&self) -> &ClientEventContext {
        &self.context
    }
}

/// Java's `ClientEvent.EventType`. Shown as Java's constant (`SCHEDULE`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ClientEventType {
    Schedule,
    Reschedule,
    Cancel,
}

impl fmt::Display for ClientEventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ClientEventType::Schedule => "SCHEDULE",
            ClientEventType::Reschedule => "RESCHEDULE",
            ClientEventType::Cancel => "CANCEL",
        })
    }
}

/// Java's `ClientEvent.ClientEventContext`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ClientEventContext {
    event_type: ClientEventType,
    task_instance_id: StandardTaskInstanceId,
    execution_time: Instant,
}

impl ClientEventContext {
    pub fn new(
        event_type: ClientEventType,
        task_instance_id: StandardTaskInstanceId,
        execution_time: Instant,
    ) -> Self {
        ClientEventContext {
            event_type,
            task_instance_id,
            execution_time,
        }
    }

    pub fn event_type(&self) -> ClientEventType {
        self.event_type
    }

    pub fn task_instance_id(&self) -> &StandardTaskInstanceId {
        &self.task_instance_id
    }

    pub fn execution_time(&self) -> Instant {
        self.execution_time
    }
}
