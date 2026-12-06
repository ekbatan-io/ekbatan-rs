//! Running what a poll picked: Java's `Executor`, `ExecutorUtils`, `CurrentlyExecuting`,
//! `ExecutePicked` and `ExceptionUtils`.
//!
//! Java runs executions on a fixed pool of threads. Here each execution is a tokio task, and a
//! semaphore with one permit per thread lets at most that many run at once; the others wait
//! their turn, as work queued in Java's pool does. Stopping follows Java's two steps: the
//! executor takes no more work and waits for what it has; if that takes too long, it cancels
//! what is left (Java interrupts its threads; a cancelled task stops at its next `.await`) and
//! waits once more.
//!
//! The manual scheduler's executor runs no tasks: it holds the work, and the poll that handed it
//! over runs it, one piece after another, before the poll ends (Java's `DirectExecutorService`
//! runs each piece as it is handed over).

#[cfg(test)]
mod tests;

use std::any::Any;
use std::collections::{HashMap, VecDeque};
use std::error::Error as StdError;
use std::fmt;
use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use futures_util::FutureExt;
use futures_util::future::BoxFuture;
use tokio::sync::{Notify, Semaphore};
use tokio::task::AbortHandle;

use crate::client::SchedulerClient;
use crate::event::{
    CandidateEventType, ExecutionChain, ExecutionInterceptor, SchedulerEventType,
    SchedulerListener, SchedulerListeners,
};
use crate::heartbeat::{HeartbeatConfig, HeartbeatState};
use crate::logging::ConfigurableLogger;
use crate::repository::TaskRepository;
use crate::resolver::TaskResolver;
use crate::serializer::Serializer;
use crate::state::SchedulerState;
use crate::task::{
    AnyCompletionHandler, AnyTask, Execution, ExecutionComplete, ExecutionContext,
    ExecutionOperations, FailureCause, HasTaskName, TaskData, TaskInstance,
};
use crate::{Clock, Error, Instant, java_fmt};

/// An execution being run, as listeners and the heartbeat see it: Java's `CurrentlyExecuting`.
pub struct CurrentlyExecuting {
    execution: Execution,
    clock: Arc<dyn Clock>,
    start_time: Instant,
    heartbeat_state: Mutex<HeartbeatState>,
}

impl CurrentlyExecuting {
    /// An execution starting now.
    pub fn new(
        execution: Execution,
        clock: Arc<dyn Clock>,
        heartbeat_config: HeartbeatConfig,
    ) -> Self {
        let start_time = clock.now();
        let heartbeat_state = HeartbeatState::new(clock.clone(), start_time, heartbeat_config);
        CurrentlyExecuting {
            execution,
            clock,
            start_time,
            heartbeat_state: Mutex::new(heartbeat_state),
        }
    }

    /// How long it has been running (zero if the clock went backwards).
    pub fn duration(&self) -> Duration {
        (self.clock.now() - self.start_time)
            .to_std()
            .unwrap_or_default()
    }

    pub fn task_instance(&self) -> &TaskInstance<TaskData> {
        &self.execution.task_instance
    }

    pub fn execution(&self) -> &Execution {
        &self.execution
    }

    /// How its heartbeats have gone, as of now.
    pub fn heartbeat_state(&self) -> HeartbeatState {
        lock(&self.heartbeat_state).clone()
    }

    /// Records a heartbeat tried at `now`.
    pub fn heartbeat(&self, successful: bool, now: Instant) {
        lock(&self.heartbeat_state).heartbeat(successful, now);
    }
}

impl fmt::Debug for CurrentlyExecuting {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "CurrentlyExecuting{{execution={}}}", self.execution)
    }
}

/// Runs executions, at most `threads` at a time, and knows which are running: Java's
/// `Executor`. What is running is what the heartbeat updates, and what a stop that times out
/// names.
pub(crate) struct Executor {
    currently_processing: Mutex<HashMap<u64, Arc<CurrentlyExecuting>>>,
    next_execution_id: AtomicU64,
    currently_in_queue_or_processing: AtomicUsize,
    threads: Arc<Semaphore>,
    queue: Mutex<Queue>,
    idle: Notify,
    clock: Arc<dyn Clock>,
    /// The work handed over, when the executor runs it where it is asked to rather than as tokio
    /// tasks: held in the order it came, for [`run_held_work`](Self::run_held_work).
    held: Option<Mutex<VecDeque<Held>>>,
}

/// A piece of work held for [`Executor::run_held_work`].
struct Held {
    id: u64,
    work: BoxFuture<'static, ()>,
    after_done: Box<dyn FnOnce() + Send>,
}

/// The work handed to the executor and not finished yet.
#[derive(Default)]
struct Queue {
    next_id: u64,
    unfinished: HashMap<u64, AbortHandle>,
    shut_down: bool,
}

impl Executor {
    /// An executor running at most `threads` executions at once.
    pub(crate) fn new(threads: usize, clock: Arc<dyn Clock>) -> Result<Arc<Self>, Error> {
        Self::make(threads, clock, None)
    }

    /// An executor that runs nothing by itself: it holds the work handed over until
    /// [`run_held_work`](Self::run_held_work) runs it, there and in order (the manual
    /// scheduler's, Java's `DirectExecutorService`). `threads` is still what the polls fetch by.
    pub(crate) fn direct(threads: usize, clock: Arc<dyn Clock>) -> Result<Arc<Self>, Error> {
        Self::make(threads, clock, Some(Mutex::default()))
    }

    fn make(
        threads: usize,
        clock: Arc<dyn Clock>,
        held: Option<Mutex<VecDeque<Held>>>,
    ) -> Result<Arc<Self>, Error> {
        if threads == 0 {
            return Err(Error::illegal_argument(
                "The executor needs at least one thread",
            ));
        }
        Ok(Arc::new(Executor {
            currently_processing: Mutex::default(),
            next_execution_id: AtomicU64::new(1),
            currently_in_queue_or_processing: AtomicUsize::new(0),
            threads: Arc::new(Semaphore::new(threads)),
            queue: Mutex::default(),
            idle: Notify::new(),
            clock,
            held,
        }))
    }

    /// Queues `work`; `after_done` runs once it has finished, or was cancelled, after the count
    /// of work in hand has gone down (Java's order: the callback asks that count). Refused once
    /// the executor is stopping, as Java's pool refuses work after its shutdown.
    pub(crate) fn add_to_queue<W, A>(self: &Arc<Self>, work: W, after_done: A) -> Result<(), Error>
    where
        W: Future<Output = ()> + Send + 'static,
        A: FnOnce() + Send + 'static,
    {
        let mut queue = lock(&self.queue);
        // The manual scheduler's takes work after a stop too, as Java's does: a fetched execution
        // is then skipped when its turn comes, as the scheduler is shutting down.
        if queue.shut_down && self.held.is_none() {
            return Err(Error::illegal_state(
                "The executor is stopping and takes no more work",
            ));
        }
        self.currently_in_queue_or_processing
            .fetch_add(1, Ordering::SeqCst);
        let id = queue.next_id;
        queue.next_id += 1;
        if let Some(held) = &self.held {
            lock(held).push_back(Held {
                id,
                work: Box::pin(work),
                after_done: Box::new(after_done),
            });
            return Ok(());
        }
        // Moved into the task, so it is dropped (and counts the work done) however the task
        // ends: finished, panicked, or cancelled before it ever ran.
        let done = Done {
            executor: self.clone(),
            id,
            after_done: Some(Box::new(after_done)),
        };
        let threads = self.threads.clone();
        let handle = tokio::spawn(async move {
            let _done = done;
            // The semaphore is never closed, so this waits for a permit and gets it.
            let _thread = threads.acquire_owned().await;
            work.await;
        });
        queue.unfinished.insert(id, handle.abort_handle());
        Ok(())
    }

    /// Runs the held work here, one piece after another in the order it was handed over, until
    /// none is left: what Java's `DirectExecutorService` does with each piece as it comes. Each
    /// piece is counted done, and its callback run, as a task's is. A piece that panics is
    /// logged and the next one runs (a task that panics ends the same way). Nothing to do for an
    /// executor that runs tokio tasks.
    pub(crate) async fn run_held_work(self: &Arc<Self>) {
        let Some(held) = &self.held else {
            return;
        };
        loop {
            let next = lock(held).pop_front();
            let Some(Held {
                id,
                work,
                after_done,
            }) = next
            else {
                return;
            };
            let _done = Done {
                executor: self.clone(),
                id,
                after_done: Some(after_done),
            };
            if let Err(panic) = AssertUnwindSafe(work).catch_unwind().await {
                tracing::error!(
                    "Unhandled exception in an execution. Will keep running. ({})",
                    Panicked::from_payload(panic)
                );
            }
        }
    }

    /// Whether it holds its work for the caller rather than running tasks.
    pub(crate) fn is_direct(&self) -> bool {
        self.held.is_some()
    }

    pub(crate) fn currently_executing(&self) -> Vec<Arc<CurrentlyExecuting>> {
        lock(&self.currently_processing).values().cloned().collect()
    }

    /// The work queued or running.
    pub(crate) fn number_in_queue_or_processing(&self) -> usize {
        self.currently_in_queue_or_processing.load(Ordering::SeqCst)
    }

    /// Records an execution as running; returns the id to release it with. (Java's id is a
    /// random UUID; one counted up is as unique within the executor.)
    pub(crate) fn add_currently_processing(
        &self,
        currently_executing: Arc<CurrentlyExecuting>,
    ) -> u64 {
        let execution_id = self.next_execution_id.fetch_add(1, Ordering::SeqCst);
        lock(&self.currently_processing).insert(execution_id, currently_executing);
        execution_id
    }

    pub(crate) fn remove_currently_processing(&self, execution_id: u64) {
        if lock(&self.currently_processing)
            .remove(&execution_id)
            .is_none()
        {
            tracing::warn!(
                "Released execution was not found in collection of executions currently being \
                 processed. Should never happen. Execution-id: {execution_id}"
            );
        }
    }

    /// Stops taking work and lets what it has finish, waiting up to `shutdown_max_wait`; then
    /// cancels what is left and waits as long again. Logs what was still running if that was
    /// not enough.
    pub(crate) async fn stop(&self, shutdown_max_wait: Duration) {
        tracing::info!(
            "Letting running executions finish. Will wait up to 2x{}.",
            java_fmt::duration(shutdown_max_wait)
        );
        let start_shutdown = self.clock.now();
        if self
            .shutdown_and_await_termination(shutdown_max_wait, shutdown_max_wait)
            .await
        {
            tracing::info!("Scheduler stopped.");
        } else {
            let running: Vec<String> = self
                .currently_executing()
                .iter()
                .map(|running| running.execution().to_string())
                .collect();
            tracing::warn!(
                "Scheduler stopped, but some tasks did not complete. Was currently running the \
                 following executions:\n{}",
                running.join("\n")
            );
        }
        let shutdown_time = (self.clock.now() - start_shutdown)
            .to_std()
            .unwrap_or_default();
        if shutdown_max_wait.as_millis() > Duration::from_secs(60).as_millis()
            && shutdown_time.as_millis() >= shutdown_max_wait.as_millis()
        {
            tracing::info!(
                "Shutdown of the scheduler executor service took {}. Consider regularly checking \
                 for 'execution_context.scheduler_state().is_shutting_down()' in task \
                 execution-handler and abort when scheduler is shutting down.",
                java_fmt::duration(shutdown_time)
            );
        }
    }

    /// Java's `ExecutorUtils.shutdownAndAwaitTermination`: true if everything finished.
    async fn shutdown_and_await_termination(
        &self,
        wait_before_interrupt: Duration,
        wait_after_interrupt: Duration,
    ) -> bool {
        lock(&self.queue).shut_down = true;
        if self.await_termination(wait_before_interrupt).await {
            return true;
        }
        tracing::info!("Interrupting executor service threads for shutdown.");
        for handle in lock(&self.queue).unfinished.values() {
            handle.abort();
        }
        self.await_termination(wait_after_interrupt).await
    }

    /// Waits up to `timeout` for all work handed over to finish: Java's
    /// `ExecutorUtils.awaitTermination`. True if it did.
    pub(crate) async fn await_termination(&self, timeout: Duration) -> bool {
        let finished = async {
            loop {
                let mut notified = std::pin::pin!(self.idle.notified());
                notified.as_mut().enable();
                if lock(&self.queue).unfinished.is_empty() {
                    return;
                }
                notified.await;
            }
        };
        tokio::time::timeout(timeout, finished).await.is_ok()
    }
}

/// Counts a piece of work done when dropped: Java's `finally` around each run.
struct Done {
    executor: Arc<Executor>,
    id: u64,
    after_done: Option<Box<dyn FnOnce() + Send>>,
}

impl Drop for Done {
    fn drop(&mut self) {
        self.executor
            .currently_in_queue_or_processing
            .fetch_sub(1, Ordering::SeqCst);
        if let Some(after_done) = self.after_done.take() {
            // Not let out: a panic here, while a panicking run unwinds, would abort the process.
            if let Err(panic) = catch_unwind(AssertUnwindSafe(after_done)) {
                tracing::error!(
                    "Unhandled exception after an execution. Will keep running. ({})",
                    Panicked::from_payload(panic)
                );
            }
        }
        let mut queue = lock(&self.executor.queue);
        queue.unfinished.remove(&self.id);
        if queue.unfinished.is_empty() {
            self.executor.idle.notify_waiters();
        }
    }
}

/// What running a picked execution needs: the fields Java's `ExecutePicked`, `FetchCandidates`
/// and `LockAndFetchCandidates` each list, kept once.
pub(crate) struct ExecutionDependencies {
    pub(crate) executor: Arc<Executor>,
    pub(crate) task_repository: Arc<dyn TaskRepository>,
    pub(crate) scheduler_client: SchedulerClient,
    pub(crate) scheduler_listeners: Arc<SchedulerListeners>,
    pub(crate) execution_interceptors: Vec<Arc<dyn ExecutionInterceptor>>,
    pub(crate) task_resolver: Arc<TaskResolver>,
    pub(crate) scheduler_state: Arc<dyn SchedulerState>,
    pub(crate) failure_logger: ConfigurableLogger,
    pub(crate) clock: Arc<dyn Clock>,
    pub(crate) heartbeat_config: HeartbeatConfig,
    /// Reads the stored data as the task's type (Java's repository does it with its serializer).
    pub(crate) serializer: Arc<dyn Serializer>,
}

/// Runs one picked execution and hands what happened to its handler: Java's `ExecutePicked`.
///
/// Nothing escapes it. A run that fails, or panics, goes to the task's failure handler; a
/// handler that fails, or panics, is logged and reported, and the row stays picked until it is
/// found dead.
pub(crate) struct ExecutePicked {
    dependencies: Arc<ExecutionDependencies>,
    picked_execution: Execution,
}

impl ExecutePicked {
    pub(crate) fn new(
        dependencies: Arc<ExecutionDependencies>,
        picked_execution: Execution,
    ) -> Self {
        ExecutePicked {
            dependencies,
            picked_execution,
        }
    }

    pub(crate) async fn run(self) {
        let dependencies = &*self.dependencies;
        let currently_executing = Arc::new(CurrentlyExecuting::new(
            self.picked_execution.clone(),
            dependencies.clock.clone(),
            dependencies.heartbeat_config,
        ));
        let execution_id = dependencies
            .executor
            .add_currently_processing(currently_executing.clone());
        let _release = Release {
            executor: &dependencies.executor,
            execution_id,
        };
        let listeners = &dependencies.scheduler_listeners;
        listeners.on_candidate_event(CandidateEventType::Executed);
        listeners.on_execution_start(&currently_executing);
        self.execute_picked_execution(&currently_executing).await;
    }

    async fn execute_picked_execution(&self, currently_executing: &Arc<CurrentlyExecuting>) {
        let dependencies = &*self.dependencies;
        let execution = &self.picked_execution;
        let Some(task) = dependencies.task_resolver.resolve(execution) else {
            tracing::error!(
                "Failed to find implementation for task with name '{}'. Should have been \
                 excluded in JdbcRepository.",
                execution.task_instance.task_name()
            );
            dependencies
                .scheduler_listeners
                .on_scheduler_event(SchedulerEventType::UnexpectedError);
            return;
        };

        let execution_started = dependencies.clock.now();
        tracing::debug!("Executing: {execution}");
        let execution_context = ExecutionContext::new(
            dependencies.scheduler_state.clone(),
            execution.clone(),
            dependencies.scheduler_client.clone(),
            currently_executing.clone(),
        );
        let handler = task.execution_handler(&*dependencies.serializer);
        let chain = ExecutionChain::new(&dependencies.execution_interceptors, &*handler);
        let ran =
            AssertUnwindSafe(chain.proceed(execution.task_instance.clone(), execution_context))
                .catch_unwind()
                .await;
        match ran {
            Ok(Ok(completion)) => {
                tracing::debug!("Execution done: {execution}");
                self.complete(&task, completion, execution_started).await;
            }
            Ok(Err(cause)) => {
                let cause: FailureCause = Arc::from(cause);
                self.failure(&task, cause, execution_started, "Unhandled exception")
                    .await;
            }
            Err(panic) => {
                let cause: FailureCause = Arc::new(Panicked::from_payload(panic));
                self.failure(&task, cause, execution_started, "Error").await;
            }
        }
    }

    async fn complete(
        &self,
        task: &AnyTask,
        completion: AnyCompletionHandler,
        execution_started: Instant,
    ) {
        let dependencies = &*self.dependencies;
        let execution = &self.picked_execution;
        let complete_event = ExecutionComplete::success(
            execution.clone(),
            execution_started,
            dependencies.clock.now(),
        );
        let completed =
            AssertUnwindSafe(task.complete(completion, &complete_event, self.operations()))
                .catch_unwind()
                .await;
        if let Some(error) = handler_error(completed) {
            let listeners = &dependencies.scheduler_listeners;
            listeners.on_scheduler_event(SchedulerEventType::CompletionHandlerError);
            listeners.on_scheduler_event(SchedulerEventType::UnexpectedError);
            tracing::error!(
                "Failed while completing execution {}, because {}. Execution will likely remain \
                 scheduled and locked/picked. The execution should be detected as dead after a \
                 while, and handled according to the tasks DeadExecutionHandler.",
                execution,
                describe(&*error)
            );
        }
        dependencies
            .scheduler_listeners
            .on_execution_complete(&complete_event);
    }

    async fn failure(
        &self,
        task: &AnyTask,
        cause: FailureCause,
        execution_started: Instant,
        error_message_prefix: &str,
    ) {
        let dependencies = &*self.dependencies;
        let execution = &self.picked_execution;
        dependencies.failure_logger.log(
            format_args!(
                "{} {} during execution of task with name '{}'. Treating as failure.",
                error_message_prefix,
                describe(&*cause),
                task.name()
            ),
            &*cause,
        );
        let complete_event = ExecutionComplete::failure(
            execution.clone(),
            execution_started,
            dependencies.clock.now(),
            Some(cause.clone()),
        );
        let handled = AssertUnwindSafe(task.on_failure(&complete_event, self.operations()))
            .catch_unwind()
            .await;
        if let Some(error) = handler_error(handled) {
            let listeners = &dependencies.scheduler_listeners;
            listeners.on_scheduler_event(SchedulerEventType::FailureHandlerError);
            listeners.on_scheduler_event(SchedulerEventType::UnexpectedError);
            // Java's message names the run's failure; the handler's own is its stack trace.
            tracing::error!(
                "Failed while completing execution {}, because {}. Execution will likely remain \
                 scheduled and locked/picked. The execution should be detected as dead after a \
                 while, and handled according to the tasks DeadExecutionHandler. (The failure \
                 handler failed with {}.)",
                execution,
                describe(&*cause),
                describe(&*error)
            );
        }
        dependencies
            .scheduler_listeners
            .on_execution_complete(&complete_event);
    }

    fn operations(&self) -> ExecutionOperations<TaskData> {
        let dependencies = &*self.dependencies;
        let listeners: Arc<dyn SchedulerListener> = dependencies.scheduler_listeners.clone();
        ExecutionOperations::new(
            dependencies.task_repository.clone(),
            listeners,
            self.picked_execution.clone(),
            dependencies.clock.clone(),
            dependencies.serializer.clone(),
        )
    }
}

/// Releases an execution from the executor's record when dropped: Java's `finally`.
struct Release<'a> {
    executor: &'a Executor,
    execution_id: u64,
}

impl Drop for Release<'_> {
    fn drop(&mut self) {
        self.executor.remove_currently_processing(self.execution_id);
    }
}

/// What failed in a handler: its error, or its panic.
fn handler_error(outcome: Result<Result<(), Error>, Box<dyn Any + Send>>) -> Option<FailureCause> {
    match outcome {
        Ok(Ok(())) => None,
        Ok(Err(error)) => Some(Arc::new(error)),
        Err(panic) => Some(Arc::new(Panicked::from_payload(panic))),
    }
}

/// A panic, as the cause of a failed run or handler.
#[derive(Debug)]
pub(crate) struct Panicked(String);

impl Panicked {
    pub(crate) fn from_payload(payload: Box<dyn Any + Send>) -> Self {
        let message = match payload.downcast::<&'static str>() {
            Ok(text) => (*text).to_owned(),
            Err(payload) => match payload.downcast::<String>() {
                Ok(text) => *text,
                Err(_) => "Box<dyn Any>".to_owned(),
            },
        };
        Panicked(message)
    }
}

impl fmt::Display for Panicked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "panicked: {}", self.0)
    }
}

impl StdError for Panicked {}

/// A failure, short, for a log line: Java's `ExceptionUtils.describe`, which writes the
/// exception's class and message (`IOException: 'timed out'`). A Rust error cannot name its
/// type, so this is the message in quotes; a panic is `panic: '<its message>'`.
pub(crate) fn describe(error: &(dyn StdError + 'static)) -> String {
    match error.downcast_ref::<Panicked>() {
        Some(panicked) => format!("panic: '{}'", panicked.0),
        None => format!("'{error}'"),
    }
}

/// Locks, even after a panic elsewhere left the lock poisoned (what it guards stays usable).
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
