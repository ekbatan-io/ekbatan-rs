//! Whether the scheduler has started, is paused, or is stopping: Java's `SchedulerState`.

use std::sync::atomic::{AtomicBool, Ordering};

/// What a running task, and the scheduler's own loops, can ask about the scheduler: Java's
/// `SchedulerState`. A long run should check [`is_shutting_down`](Self::is_shutting_down) now and
/// then, and stop early when it says so.
pub trait SchedulerState: Send + Sync {
    fn is_shutting_down(&self) -> bool;

    fn is_started(&self) -> bool;

    fn is_paused(&self) -> bool;
}

/// The scheduler's own state, which it sets as it starts, pauses and stops: Java's
/// `SchedulerState.SettableSchedulerState`.
#[derive(Debug, Default)]
pub struct SettableSchedulerState {
    is_shutting_down: AtomicBool,
    is_started: AtomicBool,
    is_paused: AtomicBool,
}

impl SettableSchedulerState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_is_shutting_down(&self) {
        self.is_shutting_down.store(true, Ordering::SeqCst);
    }

    pub fn set_started(&self) {
        self.is_started.store(true, Ordering::SeqCst);
    }

    /// Pauses or resumes; a change is logged, setting what is already set is not.
    pub fn set_paused(&self, is_paused: bool) {
        let changed = self
            .is_paused
            .compare_exchange(!is_paused, is_paused, Ordering::SeqCst, Ordering::SeqCst)
            .is_ok();
        if changed {
            tracing::info!(
                "{}",
                if is_paused {
                    "Scheduler is paused."
                } else {
                    "Scheduler is resumed."
                }
            );
        }
    }
}

impl SchedulerState for SettableSchedulerState {
    fn is_shutting_down(&self) -> bool {
        self.is_shutting_down.load(Ordering::SeqCst)
    }

    fn is_started(&self) -> bool {
        self.is_started.load(Ordering::SeqCst)
    }

    fn is_paused(&self) -> bool {
        self.is_paused.load(Ordering::SeqCst)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::Logs;

    #[test]
    fn it_starts_neither_started_nor_paused_nor_stopping() {
        let state = SettableSchedulerState::new();
        assert!(!state.is_started());
        assert!(!state.is_paused());
        assert!(!state.is_shutting_down());
    }

    #[test]
    fn each_flag_is_set_on_its_own() {
        let state = SettableSchedulerState::new();
        state.set_started();
        assert!(state.is_started() && !state.is_shutting_down());
        state.set_is_shutting_down();
        assert!(state.is_started() && state.is_shutting_down());
        assert!(!state.is_paused());
    }

    #[test]
    fn pausing_and_resuming_is_logged_once_per_change() {
        let (logs, _guard) = Logs::capture();
        let state = SettableSchedulerState::new();
        state.set_paused(false);
        assert!(!logs.text().contains("Scheduler is"));
        state.set_paused(true);
        state.set_paused(true);
        assert!(state.is_paused());
        state.set_paused(false);
        assert!(!state.is_paused());
        let text = logs.text();
        assert_eq!(text.matches("Scheduler is paused.").count(), 1);
        assert_eq!(text.matches("Scheduler is resumed.").count(), 1);
    }
}
