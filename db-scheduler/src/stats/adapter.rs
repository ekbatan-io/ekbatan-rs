//! Java's `StatsRegistryAdapter`.

use std::sync::Arc;

use super::{ExecutionStatsEvent, StatsRegistry};
use crate::event::{CandidateEventType, SchedulerEventType, SchedulerListener};
use crate::task::{ExecutionComplete, ExecutionResult};

/// Passes what a scheduler's listeners hear on to a [`StatsRegistry`]: Java's
/// `StatsRegistryAdapter`. [`SchedulerBuilder::build`](crate::scheduler::SchedulerBuilder::build)
/// adds one for its registry, after the listeners it was given.
///
/// A finished run is counted as completed or failed, then passed on whole; a scheduler or
/// candidate event is passed on as its stats event. The other callbacks are not counted.
pub struct StatsRegistryAdapter {
    stats_registry: Arc<dyn StatsRegistry>,
}

impl StatsRegistryAdapter {
    /// Java takes a null registry too and then counts nothing; here a registry that counts
    /// nothing is [`DefaultStatsRegistry`](super::DefaultStatsRegistry).
    pub fn new(stats_registry: Arc<dyn StatsRegistry>) -> Self {
        StatsRegistryAdapter { stats_registry }
    }
}

impl SchedulerListener for StatsRegistryAdapter {
    fn on_execution_complete(&self, execution_complete: &ExecutionComplete) {
        self.stats_registry
            .register_execution_event(match execution_complete.result() {
                ExecutionResult::Ok => ExecutionStatsEvent::Completed,
                ExecutionResult::Failed => ExecutionStatsEvent::Failed,
            });
        self.stats_registry
            .register_single_completed_execution(execution_complete);
    }

    fn on_scheduler_event(&self, event_type: SchedulerEventType) {
        self.stats_registry
            .register_scheduler_event(event_type.to_stats_registry_event());
    }

    fn on_candidate_event(&self, event_type: CandidateEventType) {
        self.stats_registry
            .register_candidate_event(event_type.to_stats_registry_event());
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::time::Duration;

    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::event::SchedulerListeners;
    use crate::executor::CurrentlyExecuting;
    use crate::heartbeat::HeartbeatConfig;
    use crate::stats::{CandidateStatsEvent, SchedulerStatsEvent};
    use crate::task::{Execution, TaskInstance, TaskInstanceId};
    use crate::{Instant, SettableClock};

    /// Writes down everything it is told, in order (ekbatan-py's `CountingRegistry`).
    #[derive(Default)]
    struct CountingRegistry {
        events: Mutex<Vec<String>>,
        completions: Mutex<Vec<ExecutionComplete>>,
    }

    impl CountingRegistry {
        fn events(&self) -> Vec<String> {
            self.events.lock().unwrap().clone()
        }
    }

    impl StatsRegistry for CountingRegistry {
        fn register_scheduler_event(&self, event: SchedulerStatsEvent) {
            self.events
                .lock()
                .unwrap()
                .push(format!("scheduler {event}"));
        }

        fn register_candidate_event(&self, event: CandidateStatsEvent) {
            self.events
                .lock()
                .unwrap()
                .push(format!("candidate {event}"));
        }

        fn register_execution_event(&self, event: ExecutionStatsEvent) {
            self.events
                .lock()
                .unwrap()
                .push(format!("execution {event}"));
        }

        fn register_single_completed_execution(&self, complete_event: &ExecutionComplete) {
            let instance = complete_event.execution().task_instance.task_and_instance();
            self.events
                .lock()
                .unwrap()
                .push(format!("single completed {instance}"));
            self.completions
                .lock()
                .unwrap()
                .push(complete_event.clone());
        }
    }

    fn now() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn an_execution() -> Execution {
        Execution::new(now(), TaskInstance::new("t", "i", None))
    }

    fn counted() -> (Arc<CountingRegistry>, StatsRegistryAdapter) {
        let registry = Arc::new(CountingRegistry::default());
        let adapter = StatsRegistryAdapter::new(registry.clone());
        (registry, adapter)
    }

    #[test]
    fn a_success_counts_as_completed_then_is_passed_on_whole() {
        let (registry, adapter) = counted();
        let success = ExecutionComplete::success(an_execution(), now(), now());

        adapter.on_execution_complete(&success);

        assert_eq!(
            registry.events(),
            ["execution COMPLETED", "single completed t_i"]
        );
        let completions = registry.completions.lock().unwrap();
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].result(), ExecutionResult::Ok);
        assert_eq!(completions[0].execution(), success.execution());
    }

    #[test]
    fn a_failure_counts_as_failed() {
        let (registry, adapter) = counted();
        let failed = ExecutionComplete::failure(an_execution(), now(), now(), None);

        adapter.on_execution_complete(&failed);

        assert_eq!(
            registry.events(),
            ["execution FAILED", "single completed t_i"]
        );
        let completions = registry.completions.lock().unwrap();
        assert_eq!(completions[0].result(), ExecutionResult::Failed);
    }

    #[test]
    fn scheduler_and_candidate_events_are_translated() {
        let (registry, adapter) = counted();

        adapter.on_scheduler_event(SchedulerEventType::DeadExecution);
        adapter.on_candidate_event(CandidateEventType::AlreadyPicked);
        adapter.on_scheduler_event(SchedulerEventType::UnresolvedTask);
        adapter.on_candidate_event(CandidateEventType::Executed);

        assert_eq!(
            registry.events(),
            [
                "scheduler DEAD_EXECUTION",
                "candidate ALREADY_PICKED",
                "scheduler UNRESOLVED_TASK",
                "candidate EXECUTED",
            ]
        );
    }

    #[test]
    fn the_other_callbacks_are_not_counted() {
        let (registry, adapter) = counted();
        let execution = an_execution();
        let clock = Arc::new(SettableClock::at(now()));
        let config = HeartbeatConfig::new(Duration::from_secs(60), 4, Duration::from_secs(240));
        let currently_executing = CurrentlyExecuting::new(execution.clone(), clock, config);

        adapter.on_execution_scheduled(&execution.task_instance as &dyn TaskInstanceId, now());
        adapter.on_execution_start(&currently_executing);
        adapter.on_execution_dead(&execution);
        adapter.on_execution_failed_heartbeat(&currently_executing);

        assert!(registry.events().is_empty(), "{:?}", registry.events());
    }

    #[test]
    fn it_is_heard_among_the_other_listeners() {
        let (registry, adapter) = counted();
        let listeners = SchedulerListeners::new(vec![Arc::new(adapter)]);

        listeners.on_scheduler_event(SchedulerEventType::RanExecuteDue);
        listeners.on_execution_complete(&ExecutionComplete::success(an_execution(), now(), now()));

        assert_eq!(
            registry.events(),
            [
                "scheduler RAN_EXECUTE_DUE",
                "execution COMPLETED",
                "single completed t_i"
            ]
        );
    }
}
