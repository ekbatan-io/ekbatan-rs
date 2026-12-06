//! What the scheduler tells listeners, and what wraps a run: Java's `event` package.
//!
//! A [`SchedulerListener`] is told what happens: an execution scheduled, started, completed,
//! found dead, a heartbeat that failed, and the scheduler's own events. An
//! [`ExecutionInterceptor`] is in the call instead: it wraps each run, through an
//! [`ExecutionChain`], and may decide not to run the task at all. A [`crate::stats`] registry
//! counts what the listeners hear.

use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use futures_util::future::BoxFuture;

use crate::Instant;
use crate::executor::CurrentlyExecuting;
use crate::stats::{CandidateStatsEvent, SchedulerStatsEvent};
use crate::task::{
    AnyCompletionHandler, AnyExecutionHandler, Execution, ExecutionComplete, ExecutionContext,
    TaskData, TaskInstance, TaskInstanceId, TaskResult,
};

/// Told what the scheduler does: Java's `SchedulerListener`. Every method does nothing unless
/// overridden (Java's `AbstractSchedulerListener`).
pub trait SchedulerListener: Send + Sync {
    /// An execution was scheduled, or moved, to `execution_time`, by the client or by a handler.
    fn on_execution_scheduled(
        &self,
        _task_instance_id: &dyn TaskInstanceId,
        _execution_time: Instant,
    ) {
    }

    /// An execution was picked and its task is about to run.
    fn on_execution_start(&self, _currently_executing: &CurrentlyExecuting) {}

    /// A run finished, well or not, and its handler was called.
    fn on_execution_complete(&self, _execution_complete: &ExecutionComplete) {}

    /// An execution was found dead; its task's dead-execution handler is about to be called.
    fn on_execution_dead(&self, _execution: &Execution) {}

    /// The heartbeat of an execution this scheduler is running could not be written. Enough
    /// failures in a row and the execution counts as dead.
    fn on_execution_failed_heartbeat(&self, _currently_executing: &CurrentlyExecuting) {}

    /// Something happened in the scheduler: Java's `onSchedulerEvent`, meant mainly for tests.
    fn on_scheduler_event(&self, _event_type: SchedulerEventType) {}

    /// What became of a due execution fetched for running: Java's `onCandidateEvent`, meant
    /// mainly for tests.
    fn on_candidate_event(&self, _event_type: CandidateEventType) {}

    /// The listener's name, for the warning when it panics (Java logs the class name).
    fn name(&self) -> &'static str {
        std::any::type_name::<Self>()
    }
}

/// What happened, for [`SchedulerListener::on_scheduler_event`]: Java's
/// `SchedulerListener.SchedulerEventType`. Shown as Java's constant (`UNRESOLVED_TASK`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SchedulerEventType {
    UnexpectedError,
    FailedHeartbeat,
    CompletionHandlerError,
    FailureHandlerError,
    DeadExecution,
    RanUpdateHeartbeats,
    RanDetectDead,
    RanExecuteDue,
    FailedMultipleHeartbeats,
    /// An execution of a task name the scheduler has no task for.
    UnresolvedTask,
}

impl fmt::Display for SchedulerEventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SchedulerEventType::UnexpectedError => "UNEXPECTED_ERROR",
            SchedulerEventType::FailedHeartbeat => "FAILED_HEARTBEAT",
            SchedulerEventType::CompletionHandlerError => "COMPLETIONHANDLER_ERROR",
            SchedulerEventType::FailureHandlerError => "FAILUREHANDLER_ERROR",
            SchedulerEventType::DeadExecution => "DEAD_EXECUTION",
            SchedulerEventType::RanUpdateHeartbeats => "RAN_UPDATE_HEARTBEATS",
            SchedulerEventType::RanDetectDead => "RAN_DETECT_DEAD",
            SchedulerEventType::RanExecuteDue => "RAN_EXECUTE_DUE",
            SchedulerEventType::FailedMultipleHeartbeats => "FAILED_MULTIPLE_HEARTBEATS",
            SchedulerEventType::UnresolvedTask => "UNRESOLVED_TASK",
        })
    }
}

impl SchedulerEventType {
    /// The stats event it is counted as, the one of the same name: Java's
    /// `toStatsRegistryEvent`.
    pub fn to_stats_registry_event(self) -> SchedulerStatsEvent {
        match self {
            SchedulerEventType::UnexpectedError => SchedulerStatsEvent::UnexpectedError,
            SchedulerEventType::FailedHeartbeat => SchedulerStatsEvent::FailedHeartbeat,
            SchedulerEventType::CompletionHandlerError => {
                SchedulerStatsEvent::CompletionHandlerError
            }
            SchedulerEventType::FailureHandlerError => SchedulerStatsEvent::FailureHandlerError,
            SchedulerEventType::DeadExecution => SchedulerStatsEvent::DeadExecution,
            SchedulerEventType::RanUpdateHeartbeats => SchedulerStatsEvent::RanUpdateHeartbeats,
            SchedulerEventType::RanDetectDead => SchedulerStatsEvent::RanDetectDead,
            SchedulerEventType::RanExecuteDue => SchedulerStatsEvent::RanExecuteDue,
            SchedulerEventType::FailedMultipleHeartbeats => {
                SchedulerStatsEvent::FailedMultipleHeartbeats
            }
            SchedulerEventType::UnresolvedTask => SchedulerStatsEvent::UnresolvedTask,
        }
    }
}

/// What became of a due execution fetched for running, for
/// [`SchedulerListener::on_candidate_event`]: Java's `SchedulerListener.CandidateEventType`. Shown
/// as Java's constant (`ALREADY_PICKED`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CandidateEventType {
    /// Left behind: a newer fetch had started before it got a turn.
    Stale,
    /// Another scheduler picked it first.
    AlreadyPicked,
    /// Picked, and run.
    Executed,
}

impl fmt::Display for CandidateEventType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CandidateEventType::Stale => "STALE",
            CandidateEventType::AlreadyPicked => "ALREADY_PICKED",
            CandidateEventType::Executed => "EXECUTED",
        })
    }
}

impl CandidateEventType {
    /// The stats event it is counted as, the one of the same name: Java's
    /// `toStatsRegistryEvent`.
    pub fn to_stats_registry_event(self) -> CandidateStatsEvent {
        match self {
            CandidateEventType::Stale => CandidateStatsEvent::Stale,
            CandidateEventType::AlreadyPicked => CandidateStatsEvent::AlreadyPicked,
            CandidateEventType::Executed => CandidateStatsEvent::Executed,
        }
    }
}

/// Several listeners as one: Java's `SchedulerListeners`. Each is told in turn; one that panics
/// is logged, and the rest are still told (Java catches what a listener throws).
#[derive(Clone, Default)]
pub struct SchedulerListeners {
    listeners: Vec<Arc<dyn SchedulerListener>>,
}

impl SchedulerListeners {
    pub fn new(listeners: Vec<Arc<dyn SchedulerListener>>) -> Self {
        SchedulerListeners { listeners }
    }

    /// No listeners: Java's `SchedulerListeners.NOOP`.
    pub fn noop() -> Self {
        Self::default()
    }

    pub fn add(&mut self, listener: Arc<dyn SchedulerListener>) {
        self.listeners.push(listener);
    }

    pub fn len(&self) -> usize {
        self.listeners.len()
    }

    pub fn is_empty(&self) -> bool {
        self.listeners.is_empty()
    }
}

impl SchedulerListener for SchedulerListeners {
    fn on_execution_scheduled(
        &self,
        task_instance_id: &dyn TaskInstanceId,
        execution_time: Instant,
    ) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onExecutionScheduled", || {
                listener.on_execution_scheduled(task_instance_id, execution_time)
            });
        }
    }

    fn on_execution_start(&self, currently_executing: &CurrentlyExecuting) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onExecutionStart", || {
                listener.on_execution_start(currently_executing)
            });
        }
    }

    fn on_execution_complete(&self, execution_complete: &ExecutionComplete) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onExecutionComplete", || {
                listener.on_execution_complete(execution_complete)
            });
        }
    }

    fn on_execution_dead(&self, execution: &Execution) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onExecutionDead", || {
                listener.on_execution_dead(execution)
            });
        }
    }

    fn on_execution_failed_heartbeat(&self, currently_executing: &CurrentlyExecuting) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onExecutionFailedHeartbeat", || {
                listener.on_execution_failed_heartbeat(currently_executing)
            });
        }
    }

    fn on_scheduler_event(&self, event_type: SchedulerEventType) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onSchedulerEvent", || {
                listener.on_scheduler_event(event_type)
            });
        }
    }

    fn on_candidate_event(&self, event_type: CandidateEventType) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onCandidateEvent", || {
                listener.on_candidate_event(event_type)
            });
        }
    }
}

impl fmt::Debug for SchedulerListeners {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list()
            .entries(self.listeners.iter().map(|listener| listener.name()))
            .finish()
    }
}

/// Java's `fireAndLogErrors`.
fn fire_and_log_errors(listener: &dyn SchedulerListener, method: &str, call: impl FnOnce()) {
    if catch_unwind(AssertUnwindSafe(call)).is_err() {
        tracing::warn!(
            "Listener '{}' method '{}' threw an unexpected Exception",
            listener.name(),
            method
        );
    }
}

/// Wraps every run: Java's `ExecutionInterceptor`. Unlike a listener it is in the call: it can put
/// something around the run (a span, a timer), and it decides whether the run happens at all, by
/// calling [`ExecutionChain::proceed`] or not.
///
/// The instance carries its data as stored, since one interceptor wraps the runs of every task
/// whatever its data type; the result is the completion handler the task returned, whose data
/// type is hidden the same way. An interceptor that does not proceed returns its own, such as
/// [`AnyCompletionHandler::remove`], or fails the run with an `Err`.
pub trait ExecutionInterceptor: Send + Sync {
    fn execute<'a>(
        &'a self,
        task_instance: TaskInstance<TaskData>,
        execution_context: ExecutionContext,
        chain: ExecutionChain<'a>,
    ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>>;
}

/// The interceptors still to run, and the task at the end of them: Java's `ExecutionChain`.
#[derive(Clone, Copy)]
pub struct ExecutionChain<'a> {
    interceptors: &'a [Arc<dyn ExecutionInterceptor>],
    execution_handler: &'a dyn AnyExecutionHandler,
}

impl<'a> ExecutionChain<'a> {
    pub fn new(
        interceptors: &'a [Arc<dyn ExecutionInterceptor>],
        execution_handler: &'a dyn AnyExecutionHandler,
    ) -> Self {
        ExecutionChain {
            interceptors,
            execution_handler,
        }
    }

    /// Runs the next interceptor, or, when none is left, the task. It may be called more than
    /// once (an interceptor that retries); the task then runs again.
    pub fn proceed(
        &self,
        task_instance: TaskInstance<TaskData>,
        execution_context: ExecutionContext,
    ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>> {
        match self.interceptors.split_first() {
            None => self
                .execution_handler
                .execute(task_instance, execution_context),
            Some((next, rest)) => next.execute(
                task_instance,
                execution_context,
                ExecutionChain::new(rest, self.execution_handler),
            ),
        }
    }
}

impl fmt::Debug for ExecutionChain<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "ExecutionChain({} interceptors)",
            self.interceptors.len()
        )
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::Duration;

    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::clock::SettableClock;
    use crate::heartbeat::HeartbeatConfig;
    use crate::task::{ExecutionResult, StandardTaskInstanceId};

    /// Records each callback: `on_execution_scheduled` as `(task, id, time)`, a start, a dead
    /// execution and a failed heartbeat as the instance's `task_and_instance`, a completion as
    /// that and its result, and each scheduler and candidate event.
    #[derive(Default)]
    pub(crate) struct RecordingListener {
        pub(crate) scheduled: Mutex<Vec<(String, String, Instant)>>,
        pub(crate) events: Mutex<Vec<SchedulerEventType>>,
        pub(crate) candidates: Mutex<Vec<CandidateEventType>>,
        pub(crate) started: Mutex<Vec<String>>,
        pub(crate) completed: Mutex<Vec<(String, ExecutionResult)>>,
        pub(crate) dead: Mutex<Vec<String>>,
        pub(crate) failed_heartbeats: Mutex<Vec<String>>,
    }

    impl RecordingListener {
        /// How many times `event_type` was raised: Java's `TestableListener.getCount`.
        pub(crate) fn count(&self, event_type: SchedulerEventType) -> usize {
            let events = self.events.lock().unwrap();
            events.iter().filter(|event| **event == event_type).count()
        }

        /// How many times `event_type` was raised.
        pub(crate) fn candidate_count(&self, event_type: CandidateEventType) -> usize {
            let events = self.candidates.lock().unwrap();
            events.iter().filter(|event| **event == event_type).count()
        }

        pub(crate) fn completed(&self) -> Vec<(String, ExecutionResult)> {
            self.completed.lock().unwrap().clone()
        }
    }

    impl SchedulerListener for RecordingListener {
        fn on_execution_scheduled(&self, id: &dyn TaskInstanceId, execution_time: Instant) {
            self.scheduled.lock().unwrap().push((
                id.task_name().to_owned(),
                id.id().to_owned(),
                execution_time,
            ));
        }

        fn on_execution_start(&self, currently_executing: &CurrentlyExecuting) {
            let instance = currently_executing.task_instance().task_and_instance();
            self.started.lock().unwrap().push(instance);
        }

        fn on_execution_complete(&self, execution_complete: &ExecutionComplete) {
            let instance = execution_complete
                .execution()
                .task_instance
                .task_and_instance();
            let result = execution_complete.result();
            self.completed.lock().unwrap().push((instance, result));
        }

        fn on_execution_dead(&self, execution: &Execution) {
            let instance = execution.task_instance.task_and_instance();
            self.dead.lock().unwrap().push(instance);
        }

        fn on_execution_failed_heartbeat(&self, currently_executing: &CurrentlyExecuting) {
            let instance = currently_executing.task_instance().task_and_instance();
            self.failed_heartbeats.lock().unwrap().push(instance);
        }

        fn on_scheduler_event(&self, event_type: SchedulerEventType) {
            self.events.lock().unwrap().push(event_type);
        }

        fn on_candidate_event(&self, event_type: CandidateEventType) {
            self.candidates.lock().unwrap().push(event_type);
        }
    }

    struct Panicking;

    impl SchedulerListener for Panicking {
        fn on_execution_scheduled(&self, _: &dyn TaskInstanceId, _: Instant) {
            panic!("a listener that fails");
        }

        fn on_execution_start(&self, _: &CurrentlyExecuting) {
            panic!("a listener that fails");
        }

        fn on_execution_complete(&self, _: &ExecutionComplete) {
            panic!("a listener that fails");
        }

        fn on_execution_dead(&self, _: &Execution) {
            panic!("a listener that fails");
        }

        fn on_execution_failed_heartbeat(&self, _: &CurrentlyExecuting) {
            panic!("a listener that fails");
        }

        fn on_scheduler_event(&self, _: SchedulerEventType) {
            panic!("a listener that fails");
        }

        fn on_candidate_event(&self, _: CandidateEventType) {
            panic!("a listener that fails");
        }
    }

    struct Silent;

    impl SchedulerListener for Silent {}

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    #[test]
    fn each_listener_is_told_in_turn() {
        let first = Arc::new(RecordingListener::default());
        let second = Arc::new(RecordingListener::default());
        let mut listeners = SchedulerListeners::new(vec![first.clone()]);
        listeners.add(second.clone());
        assert_eq!(listeners.len(), 2);
        listeners.on_execution_scheduled(&StandardTaskInstanceId::of("t", "i"), now());
        let expected = vec![("t".to_owned(), "i".to_owned(), now())];
        assert_eq!(*first.scheduled.lock().unwrap(), expected);
        assert_eq!(*second.scheduled.lock().unwrap(), expected);
    }

    #[test]
    fn a_listener_that_panics_does_not_stop_the_rest() {
        let after = Arc::new(RecordingListener::default());
        let listeners = SchedulerListeners::new(vec![Arc::new(Panicking), after.clone()]);
        listeners.on_execution_scheduled(&StandardTaskInstanceId::of("t", "i"), now());
        assert_eq!(after.scheduled.lock().unwrap().len(), 1);
    }

    #[test]
    fn scheduler_events_reach_each_listener_even_past_one_that_panics() {
        let (logs, _guard) = crate::test_support::Logs::capture();
        let after = Arc::new(RecordingListener::default());
        let listeners = SchedulerListeners::new(vec![Arc::new(Panicking), after.clone()]);
        listeners.on_scheduler_event(SchedulerEventType::UnresolvedTask);
        listeners.on_scheduler_event(SchedulerEventType::DeadExecution);
        assert_eq!(after.count(SchedulerEventType::UnresolvedTask), 1);
        assert_eq!(after.count(SchedulerEventType::DeadExecution), 1);
        assert_eq!(after.count(SchedulerEventType::FailedHeartbeat), 0);
        assert!(logs.text().contains(
            "Listener 'db_scheduler::event::tests::Panicking' method 'onSchedulerEvent' threw an \
             unexpected Exception"
        ));
    }

    #[test]
    fn the_event_types_show_as_java_s_constants() {
        let all = [
            (SchedulerEventType::UnexpectedError, "UNEXPECTED_ERROR"),
            (SchedulerEventType::FailedHeartbeat, "FAILED_HEARTBEAT"),
            (
                SchedulerEventType::CompletionHandlerError,
                "COMPLETIONHANDLER_ERROR",
            ),
            (
                SchedulerEventType::FailureHandlerError,
                "FAILUREHANDLER_ERROR",
            ),
            (SchedulerEventType::DeadExecution, "DEAD_EXECUTION"),
            (
                SchedulerEventType::RanUpdateHeartbeats,
                "RAN_UPDATE_HEARTBEATS",
            ),
            (SchedulerEventType::RanDetectDead, "RAN_DETECT_DEAD"),
            (SchedulerEventType::RanExecuteDue, "RAN_EXECUTE_DUE"),
            (
                SchedulerEventType::FailedMultipleHeartbeats,
                "FAILED_MULTIPLE_HEARTBEATS",
            ),
            (SchedulerEventType::UnresolvedTask, "UNRESOLVED_TASK"),
        ];
        for (event_type, java) in all {
            assert_eq!(event_type.to_string(), java);
        }
    }

    #[test]
    fn a_listener_need_not_override_anything() {
        let listeners = SchedulerListeners::new(vec![Arc::new(Silent)]);
        listeners.on_execution_scheduled(&StandardTaskInstanceId::of("t", "i"), now());
        listeners.on_scheduler_event(SchedulerEventType::RanExecuteDue);
        assert!(SchedulerListeners::noop().is_empty());
        assert_eq!(
            format!("{listeners:?}"),
            "[\"db_scheduler::event::tests::Silent\"]"
        );
    }

    fn execution() -> Execution {
        Execution::new(now(), TaskInstance::new("t", "i", None))
    }

    fn currently_executing() -> CurrentlyExecuting {
        let clock = Arc::new(SettableClock::at(now()));
        let config = HeartbeatConfig::new(Duration::from_secs(60), 4, Duration::from_secs(240));
        CurrentlyExecuting::new(execution(), clock, config)
    }

    /// Calls every callback of `listeners` once.
    fn call_every_callback(listeners: &SchedulerListeners) {
        let running = currently_executing();
        let complete = ExecutionComplete::success(execution(), now(), now());
        listeners.on_execution_scheduled(&StandardTaskInstanceId::of("t", "i"), now());
        listeners.on_execution_start(&running);
        listeners.on_execution_complete(&complete);
        listeners.on_execution_dead(&execution());
        listeners.on_execution_failed_heartbeat(&running);
        listeners.on_scheduler_event(SchedulerEventType::RanExecuteDue);
        listeners.on_candidate_event(CandidateEventType::Executed);
    }

    fn assert_told_once_of_each(listener: &RecordingListener) {
        assert_eq!(listener.scheduled.lock().unwrap().len(), 1);
        assert_eq!(*listener.started.lock().unwrap(), ["t_i"]);
        assert_eq!(
            listener.completed(),
            [("t_i".to_owned(), ExecutionResult::Ok)]
        );
        assert_eq!(*listener.dead.lock().unwrap(), ["t_i"]);
        assert_eq!(*listener.failed_heartbeats.lock().unwrap(), ["t_i"]);
        assert_eq!(listener.count(SchedulerEventType::RanExecuteDue), 1);
        assert_eq!(listener.candidate_count(CandidateEventType::Executed), 1);
    }

    #[test]
    fn every_callback_reaches_every_listener() {
        let first = Arc::new(RecordingListener::default());
        let second = Arc::new(RecordingListener::default());
        call_every_callback(&SchedulerListeners::new(vec![
            first.clone(),
            second.clone(),
        ]));
        assert_told_once_of_each(&first);
        assert_told_once_of_each(&second);
    }

    #[test]
    fn a_listener_that_panics_in_any_callback_does_not_stop_the_rest() {
        let (logs, _guard) = crate::test_support::Logs::capture();
        let after = Arc::new(RecordingListener::default());
        call_every_callback(&SchedulerListeners::new(vec![
            Arc::new(Panicking),
            after.clone(),
        ]));
        assert_told_once_of_each(&after);
        let text = logs.text();
        for method in [
            "onExecutionScheduled",
            "onExecutionStart",
            "onExecutionComplete",
            "onExecutionDead",
            "onExecutionFailedHeartbeat",
            "onSchedulerEvent",
            "onCandidateEvent",
        ] {
            assert!(
                text.contains(&format!(
                    "Listener 'db_scheduler::event::tests::Panicking' method '{method}' threw an \
                     unexpected Exception"
                )),
                "{method}"
            );
        }
    }

    #[test]
    fn a_listener_added_afterwards_and_a_nested_group_hear_every_callback() {
        // ekbatan-py's test_listeners_can_be_added_afterwards and test_it_is_itself_a_listener
        let late = Arc::new(RecordingListener::default());
        let nested = Arc::new(RecordingListener::default());
        let mut listeners = SchedulerListeners::new(Vec::new());
        listeners.add(late.clone());
        listeners.add(Arc::new(SchedulerListeners::new(vec![nested.clone()])));
        call_every_callback(&listeners);
        assert_told_once_of_each(&late);
        assert_told_once_of_each(&nested);
    }

    #[test]
    fn a_listener_need_override_none_of_the_callbacks() {
        call_every_callback(&SchedulerListeners::new(vec![Arc::new(Silent)]));
    }

    #[test]
    fn the_candidate_event_types_show_as_java_s_constants() {
        let all = [
            (CandidateEventType::Stale, "STALE"),
            (CandidateEventType::AlreadyPicked, "ALREADY_PICKED"),
            (CandidateEventType::Executed, "EXECUTED"),
        ];
        for (event_type, java) in all {
            assert_eq!(event_type.to_string(), java);
        }
    }

    // ------------------------------------------------------------------- the execution chain

    /// Counts its runs, and proceeds.
    struct CountingInterceptor(Arc<AtomicUsize>);

    impl ExecutionInterceptor for CountingInterceptor {
        fn execute<'a>(
            &'a self,
            task_instance: TaskInstance<TaskData>,
            execution_context: ExecutionContext,
            chain: ExecutionChain<'a>,
        ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>> {
            self.0.fetch_add(1, Ordering::SeqCst);
            chain.proceed(task_instance, execution_context)
        }
    }

    /// Writes `before:<name>`, proceeds, then writes `after:<name>`.
    struct Named(&'static str, Arc<Mutex<Vec<String>>>);

    impl ExecutionInterceptor for Named {
        fn execute<'a>(
            &'a self,
            task_instance: TaskInstance<TaskData>,
            execution_context: ExecutionContext,
            chain: ExecutionChain<'a>,
        ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>> {
            Box::pin(async move {
                self.1.lock().unwrap().push(format!("before:{}", self.0));
                let result = chain.proceed(task_instance, execution_context).await;
                self.1.lock().unwrap().push(format!("after:{}", self.0));
                result
            })
        }
    }

    /// Does not proceed.
    struct Short;

    impl ExecutionInterceptor for Short {
        fn execute<'a>(
            &'a self,
            _: TaskInstance<TaskData>,
            _: ExecutionContext,
            _: ExecutionChain<'a>,
        ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>> {
            Box::pin(async { Ok(AnyCompletionHandler::remove()) })
        }
    }

    fn instance() -> TaskInstance<TaskData> {
        TaskInstance::new("task1", "id1", None)
    }

    fn context() -> ExecutionContext {
        crate::test_support::execution_context(&execution())
    }

    #[tokio::test]
    async fn happy() {
        // Java's ExecutionChainTest.happy: two interceptors and the handler each count once
        let counter = Arc::new(AtomicUsize::new(0));
        let counted = counter.clone();
        let handler = move |_: TaskInstance<TaskData>, _: ExecutionContext| {
            counted.fetch_add(1, Ordering::SeqCst);
            async { Ok(AnyCompletionHandler::remove()) }
        };
        let interceptors: Vec<Arc<dyn ExecutionInterceptor>> = vec![
            Arc::new(CountingInterceptor(counter.clone())),
            Arc::new(CountingInterceptor(counter.clone())),
        ];
        let chain = ExecutionChain::new(&interceptors, &handler);
        chain.proceed(instance(), context()).await.unwrap();
        assert_eq!(counter.load(Ordering::SeqCst), 3);
        assert_eq!(format!("{chain:?}"), "ExecutionChain(2 interceptors)");
    }

    #[tokio::test]
    async fn with_no_interceptors_it_just_runs_the_body() {
        let ran = Arc::new(AtomicUsize::new(0));
        let counted = ran.clone();
        let handler = move |instance: TaskInstance<TaskData>, _: ExecutionContext| {
            assert_eq!(instance.task_and_instance(), "task1_id1");
            counted.fetch_add(1, Ordering::SeqCst);
            async { Ok(AnyCompletionHandler::remove()) }
        };
        let completion = ExecutionChain::new(&[], &handler)
            .proceed(instance(), context())
            .await
            .unwrap();
        assert!(completion.is_remove());
        assert_eq!(ran.load(Ordering::SeqCst), 1);
    }

    #[tokio::test]
    async fn interceptors_run_outermost_first() {
        let order = Arc::new(Mutex::new(Vec::new()));
        let body_order = order.clone();
        let handler = move |_: TaskInstance<TaskData>, _: ExecutionContext| {
            body_order.lock().unwrap().push("body".to_owned());
            async { Ok(AnyCompletionHandler::remove()) }
        };
        let interceptors: Vec<Arc<dyn ExecutionInterceptor>> = vec![
            Arc::new(Named("one", order.clone())),
            Arc::new(Named("two", order.clone())),
        ];
        ExecutionChain::new(&interceptors, &handler)
            .proceed(instance(), context())
            .await
            .unwrap();
        assert_eq!(
            *order.lock().unwrap(),
            ["before:one", "before:two", "body", "after:two", "after:one"]
        );
    }

    #[tokio::test]
    async fn an_interceptor_can_decide_not_to_proceed() {
        let handler = |_: TaskInstance<TaskData>, _: ExecutionContext| async {
            panic!("should not run");
            #[allow(unreachable_code)]
            Ok(AnyCompletionHandler::remove())
        };
        let interceptors: Vec<Arc<dyn ExecutionInterceptor>> = vec![Arc::new(Short)];
        let completion = ExecutionChain::new(&interceptors, &handler)
            .proceed(instance(), context())
            .await
            .unwrap();
        assert!(completion.is_remove());
    }
}
