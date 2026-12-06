//! Counting what the scheduler does: Java's `stats` package.
//!
//! A [`StatsRegistry`] given to
//! [`SchedulerBuilder::stats_registry`](crate::scheduler::SchedulerBuilder::stats_registry) hears
//! the scheduler's events, what became of each execution it fetched and each finished run,
//! through a [`StatsRegistryAdapter`] that the builder adds to its listeners.
//! [`OpenTelemetryStatsRegistry`] reports the finished runs as OpenTelemetry metrics, as Java's
//! `MicrometerStatsRegistry` reports them to Micrometer.

mod adapter;
mod open_telemetry;

pub use adapter::StatsRegistryAdapter;
pub use open_telemetry::OpenTelemetryStatsRegistry;

use std::fmt;

use crate::task::ExecutionComplete;

/// Counts what a scheduler does: Java's `StatsRegistry`. Every method does nothing unless
/// overridden (Java's `DefaultStatsRegistry`, which implementations extend). Java's three
/// `register` methods are one per kind of event here.
pub trait StatsRegistry: Send + Sync {
    /// Something happened in the scheduler: Java's `register(SchedulerStatsEvent)`.
    fn register_scheduler_event(&self, _event: SchedulerStatsEvent) {}

    /// What became of an execution fetched for running: Java's `register(CandidateStatsEvent)`.
    fn register_candidate_event(&self, _event: CandidateStatsEvent) {}

    /// A run ended, well or not: Java's `register(ExecutionStatsEvent)`.
    fn register_execution_event(&self, _event: ExecutionStatsEvent) {}

    /// A run ended, with all there is to know about it: Java's
    /// `registerSingleCompletedExecution`. Called after
    /// [`register_execution_event`](Self::register_execution_event).
    fn register_single_completed_execution(&self, _complete_event: &ExecutionComplete) {}
}

/// Counts nothing: Java's `StatsRegistry.DefaultStatsRegistry`, and its `StatsRegistry.NOOP`,
/// the builder's registry unless another is given.
#[derive(Clone, Copy, Debug, Default)]
pub struct DefaultStatsRegistry;

impl StatsRegistry for DefaultStatsRegistry {}

/// Something that happened in the scheduler, as counted: Java's
/// `StatsRegistry.SchedulerStatsEvent`, one for each
/// [`SchedulerEventType`](crate::event::SchedulerEventType). Shown as Java's constant
/// (`UNRESOLVED_TASK`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SchedulerStatsEvent {
    UnexpectedError,
    FailedHeartbeat,
    CompletionHandlerError,
    FailureHandlerError,
    DeadExecution,
    RanUpdateHeartbeats,
    RanDetectDead,
    RanExecuteDue,
    FailedMultipleHeartbeats,
    UnresolvedTask,
}

impl fmt::Display for SchedulerStatsEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            SchedulerStatsEvent::UnexpectedError => "UNEXPECTED_ERROR",
            SchedulerStatsEvent::FailedHeartbeat => "FAILED_HEARTBEAT",
            SchedulerStatsEvent::CompletionHandlerError => "COMPLETIONHANDLER_ERROR",
            SchedulerStatsEvent::FailureHandlerError => "FAILUREHANDLER_ERROR",
            SchedulerStatsEvent::DeadExecution => "DEAD_EXECUTION",
            SchedulerStatsEvent::RanUpdateHeartbeats => "RAN_UPDATE_HEARTBEATS",
            SchedulerStatsEvent::RanDetectDead => "RAN_DETECT_DEAD",
            SchedulerStatsEvent::RanExecuteDue => "RAN_EXECUTE_DUE",
            SchedulerStatsEvent::FailedMultipleHeartbeats => "FAILED_MULTIPLE_HEARTBEATS",
            SchedulerStatsEvent::UnresolvedTask => "UNRESOLVED_TASK",
        })
    }
}

/// What became of an execution fetched for running, as counted: Java's
/// `StatsRegistry.CandidateStatsEvent`, one for each
/// [`CandidateEventType`](crate::event::CandidateEventType). Shown as Java's constant
/// (`ALREADY_PICKED`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum CandidateStatsEvent {
    Stale,
    AlreadyPicked,
    Executed,
}

impl fmt::Display for CandidateStatsEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            CandidateStatsEvent::Stale => "STALE",
            CandidateStatsEvent::AlreadyPicked => "ALREADY_PICKED",
            CandidateStatsEvent::Executed => "EXECUTED",
        })
    }
}

/// How a run ended, as counted: Java's `StatsRegistry.ExecutionStatsEvent`. Shown as Java's
/// constant (`COMPLETED`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ExecutionStatsEvent {
    Completed,
    Failed,
}

impl fmt::Display for ExecutionStatsEvent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ExecutionStatsEvent::Completed => "COMPLETED",
            ExecutionStatsEvent::Failed => "FAILED",
        })
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::sync::Arc;

    use super::*;
    use crate::event::{CandidateEventType, SchedulerEventType};
    use crate::task::{Execution, TaskInstance};

    /// Every scheduler event. A new one fails to compile in the match until it is listed.
    fn every_scheduler_event() -> Vec<SchedulerEventType> {
        use SchedulerEventType::*;
        let every = vec![
            UnexpectedError,
            FailedHeartbeat,
            CompletionHandlerError,
            FailureHandlerError,
            DeadExecution,
            RanUpdateHeartbeats,
            RanDetectDead,
            RanExecuteDue,
            FailedMultipleHeartbeats,
            UnresolvedTask,
        ];
        match UnexpectedError {
            UnexpectedError
            | FailedHeartbeat
            | CompletionHandlerError
            | FailureHandlerError
            | DeadExecution
            | RanUpdateHeartbeats
            | RanDetectDead
            | RanExecuteDue
            | FailedMultipleHeartbeats
            | UnresolvedTask => {}
        }
        every
    }

    /// Every candidate event, held complete the same way.
    fn every_candidate_event() -> Vec<CandidateEventType> {
        use CandidateEventType::*;
        match Stale {
            Stale | AlreadyPicked | Executed => {}
        }
        vec![Stale, AlreadyPicked, Executed]
    }

    #[test]
    fn every_scheduler_event_maps_to_a_stats_event_of_its_own() {
        let stats: HashSet<SchedulerStatsEvent> = every_scheduler_event()
            .into_iter()
            .map(SchedulerEventType::to_stats_registry_event)
            .collect();
        assert_eq!(stats.len(), 10, "two events count as one: {stats:?}");
    }

    #[test]
    fn every_candidate_event_maps_to_a_stats_event_of_its_own() {
        let stats: HashSet<CandidateStatsEvent> = every_candidate_event()
            .into_iter()
            .map(CandidateEventType::to_stats_registry_event)
            .collect();
        assert_eq!(stats.len(), 3, "two events count as one: {stats:?}");
    }

    #[test]
    fn the_names_line_up() {
        // Java maps each constant to the stats constant of the same name
        for event in every_scheduler_event() {
            assert_eq!(
                event.to_stats_registry_event().to_string(),
                event.to_string()
            );
        }
        for event in every_candidate_event() {
            assert_eq!(
                event.to_stats_registry_event().to_string(),
                event.to_string()
            );
        }
    }

    #[test]
    fn they_are_shown_as_java_s_constants() {
        assert_eq!(
            SchedulerStatsEvent::CompletionHandlerError.to_string(),
            "COMPLETIONHANDLER_ERROR"
        );
        assert_eq!(
            SchedulerStatsEvent::FailedMultipleHeartbeats.to_string(),
            "FAILED_MULTIPLE_HEARTBEATS"
        );
        assert_eq!(
            CandidateStatsEvent::AlreadyPicked.to_string(),
            "ALREADY_PICKED"
        );
        assert_eq!(ExecutionStatsEvent::Completed.to_string(), "COMPLETED");
        assert_eq!(ExecutionStatsEvent::Failed.to_string(), "FAILED");
    }

    #[test]
    fn the_default_registry_counts_nothing() {
        let registry: Arc<dyn StatsRegistry> = Arc::new(DefaultStatsRegistry);
        let now = chrono::Utc::now();
        let execution = Execution::new(now, TaskInstance::new("t", "i", None));

        registry.register_scheduler_event(SchedulerStatsEvent::UnexpectedError);
        registry.register_candidate_event(CandidateStatsEvent::Executed);
        registry.register_execution_event(ExecutionStatsEvent::Completed);
        registry
            .register_single_completed_execution(&ExecutionComplete::success(execution, now, now));
    }

    #[test]
    fn a_registry_need_override_none_of_the_methods() {
        struct Nothing;
        impl StatsRegistry for Nothing {}

        Nothing.register_scheduler_event(SchedulerStatsEvent::DeadExecution);
        Nothing.register_execution_event(ExecutionStatsEvent::Failed);
    }
}
