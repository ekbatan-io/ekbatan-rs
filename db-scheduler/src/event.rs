//! What the scheduler tells listeners: Java's `event` package. So far the hint that an execution
//! was scheduled, and the scheduler's events (the resolver raises one for a task name it does not
//! know); the rest of Java's `SchedulerListener` comes with the scheduler (layer 11).

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use crate::Instant;
use crate::task::TaskInstanceId;

/// Told what the scheduler does: Java's `SchedulerListener`. Every method does nothing unless
/// overridden (Java's `AbstractSchedulerListener`).
pub trait SchedulerListener: Send + Sync {
    /// An execution was scheduled, or moved, to `execution_time`.
    fn on_execution_scheduled(
        &self,
        _task_instance_id: &dyn TaskInstanceId,
        _execution_time: Instant,
    ) {
    }

    /// Something happened in the scheduler: Java's `onSchedulerEvent`.
    fn on_scheduler_event(&self, _event_type: SchedulerEventType) {}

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

impl std::fmt::Display for SchedulerEventType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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

    fn on_scheduler_event(&self, event_type: SchedulerEventType) {
        for listener in &self.listeners {
            fire_and_log_errors(&**listener, "onSchedulerEvent", || {
                listener.on_scheduler_event(event_type)
            });
        }
    }
}

impl std::fmt::Debug for SchedulerListeners {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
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

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::Mutex;

    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::task::StandardTaskInstanceId;

    /// Records each `on_execution_scheduled` as `(task, id, time)`, and each scheduler event.
    #[derive(Default)]
    pub(crate) struct RecordingListener {
        pub(crate) scheduled: Mutex<Vec<(String, String, Instant)>>,
        pub(crate) events: Mutex<Vec<SchedulerEventType>>,
    }

    impl RecordingListener {
        /// How many times `event_type` was raised: Java's `TestableListener.getCount`.
        pub(crate) fn count(&self, event_type: SchedulerEventType) -> usize {
            let events = self.events.lock().unwrap();
            events.iter().filter(|event| **event == event_type).count()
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

        fn on_scheduler_event(&self, event_type: SchedulerEventType) {
            self.events.lock().unwrap().push(event_type);
        }
    }

    struct Panicking;

    impl SchedulerListener for Panicking {
        fn on_execution_scheduled(&self, _: &dyn TaskInstanceId, _: Instant) {
            panic!("a listener that fails");
        }

        fn on_scheduler_event(&self, _: SchedulerEventType) {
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
}
