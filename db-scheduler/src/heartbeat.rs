//! A running execution's heartbeats: Java's `HeartbeatConfig` and `HeartbeatState`.
//!
//! While an execution runs, the scheduler writes the time into its row every heartbeat interval.
//! A row whose heartbeat is older than the limit belongs to a scheduler that died, and another
//! scheduler hands it to the task's dead-execution handler.

use std::fmt;
use std::sync::Arc;
use std::time::Duration;

use crate::{Clock, Instant, java_fmt};

/// How often heartbeats are written, how many may be missed, and when a row counts as dead:
/// Java's `HeartbeatConfig`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HeartbeatConfig {
    pub heartbeat_interval: Duration,
    pub missed_heartbeats_limit: u32,
    pub max_age_before_considered_dead: Duration,
}

impl HeartbeatConfig {
    pub fn new(
        heartbeat_interval: Duration,
        missed_heartbeats_limit: u32,
        max_age_before_considered_dead: Duration,
    ) -> Self {
        HeartbeatConfig {
            heartbeat_interval,
            missed_heartbeats_limit,
            max_age_before_considered_dead,
        }
    }
}

/// How the heartbeats of one running execution have gone: Java's `HeartbeatState`.
#[derive(Clone)]
pub struct HeartbeatState {
    clock: Arc<dyn Clock>,
    heartbeat_config: HeartbeatConfig,
    heartbeat_successes_since_last_failure: u32,
    heartbeat_failures_since_last_success: u32,
    heartbeat_last_success: Instant,
    heartbeat_last_failure: Option<Instant>,
}

impl HeartbeatState {
    /// The state of an execution that started at `start_time`, which counts as its last success.
    pub fn new(
        clock: Arc<dyn Clock>,
        start_time: Instant,
        heartbeat_config: HeartbeatConfig,
    ) -> Self {
        HeartbeatState {
            clock,
            heartbeat_config,
            heartbeat_successes_since_last_failure: 0,
            heartbeat_failures_since_last_success: 0,
            heartbeat_last_success: start_time,
            heartbeat_last_failure: None,
        }
    }

    /// Whether the last heartbeat failed, or none succeeded for longer than the interval plus a
    /// quarter of it (at most ten seconds more).
    pub fn has_stale_heartbeat(&self) -> bool {
        let since_last_success = self.millis_since_last_success();
        let heartbeat_millis = millis(self.heartbeat_config.heartbeat_interval);
        // Java: Math.min(10_000, (int) (heartbeatMillis * 0.25))
        let tolerance = ((heartbeat_millis as f64 * 0.25) as i32).min(10_000);
        let millis_until_considered_stale = heartbeat_millis.saturating_add(i64::from(tolerance));
        self.heartbeat_failures_since_last_success > 0
            || since_last_success > millis_until_considered_stale
    }

    /// How far the execution is from counting as dead: the time since the last successful
    /// heartbeat over the age at which a row counts as dead (1.0 is dead).
    pub fn fraction_dead(&self) -> f64 {
        self.millis_since_last_success() as f64
            / millis(self.heartbeat_config.max_age_before_considered_dead) as f64
    }

    /// The heartbeats that failed since the last one that succeeded.
    pub fn failed_heartbeats(&self) -> u32 {
        self.heartbeat_failures_since_last_success
    }

    /// Records a heartbeat tried at `last_heartbeat_attempt`.
    pub fn heartbeat(&mut self, successful: bool, last_heartbeat_attempt: Instant) {
        if successful {
            self.heartbeat_last_success = last_heartbeat_attempt;
            self.heartbeat_successes_since_last_failure += 1;
            self.heartbeat_failures_since_last_success = 0;
        } else {
            self.heartbeat_last_failure = Some(last_heartbeat_attempt);
            self.heartbeat_successes_since_last_failure = 0;
            self.heartbeat_failures_since_last_success += 1;
        }
    }

    /// Java's `describe()`.
    pub fn describe(&self) -> String {
        format!(
            "HeartbeatState{{successesSinceLastFailure={}, failuresSinceLastSuccess={}, \
             lastSuccess={}, lastFailure={}, missedHeartbeatsLimit={}}}",
            self.heartbeat_successes_since_last_failure,
            self.heartbeat_failures_since_last_success,
            java_fmt::instant(self.heartbeat_last_success),
            self.heartbeat_last_failure
                .map_or_else(|| "null".to_owned(), java_fmt::instant),
            self.heartbeat_config.missed_heartbeats_limit
        )
    }

    fn millis_since_last_success(&self) -> i64 {
        (self.clock.now() - self.heartbeat_last_success).num_milliseconds()
    }
}

impl fmt::Debug for HeartbeatState {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.describe())
    }
}

/// Java's `Duration.toMillis()`.
fn millis(duration: Duration) -> i64 {
    i64::try_from(duration.as_millis()).unwrap_or(i64::MAX)
}

#[cfg(test)]
mod tests {
    use chrono::{TimeZone, Utc};

    use super::*;
    use crate::clock::SettableClock;

    fn start() -> Instant {
        Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
    }

    fn config() -> HeartbeatConfig {
        HeartbeatConfig::new(Duration::from_secs(60), 4, Duration::from_secs(240))
    }

    fn state(clock: &Arc<SettableClock>) -> HeartbeatState {
        HeartbeatState::new(clock.clone(), clock.now(), config())
    }

    fn assert_failing(state: &HeartbeatState, times_failed: u32, fraction_dead: f64) {
        assert!(state.has_stale_heartbeat());
        assert_eq!(state.failed_heartbeats(), times_failed);
        assert!((state.fraction_dead() - fraction_dead).abs() < 0.01);
    }

    fn assert_ok(state: &HeartbeatState) {
        assert!(!state.has_stale_heartbeat());
        assert_eq!(state.failed_heartbeats(), 0);
        assert!(state.fraction_dead() < 0.01);
    }

    #[test]
    fn happy() {
        // Java's HeartbeatStateTest.happy
        let clock = Arc::new(SettableClock::at(start()));
        let mut state = state(&clock);
        assert_ok(&state);

        clock.tick(Duration::from_secs(30));
        state.heartbeat(true, clock.now());
        assert_ok(&state);

        clock.tick(Duration::from_secs(60));
        state.heartbeat(false, clock.now());
        assert_failing(&state, 1, 0.25);
    }

    #[test]
    fn success_resets_failing() {
        // Java's HeartbeatStateTest.success_resets_failing
        let clock = Arc::new(SettableClock::at(start()));
        let mut state = state(&clock);
        assert_ok(&state);

        clock.tick(Duration::from_secs(30));
        state.heartbeat(false, clock.now());
        assert_failing(&state, 1, 0.125);

        clock.tick(Duration::from_secs(60));
        state.heartbeat(false, clock.now());
        assert_failing(&state, 2, 0.375);

        clock.tick(Duration::from_secs(60));
        state.heartbeat(true, clock.now());
        assert_ok(&state);
    }

    #[test]
    fn not_stale_until_tolerance_passed() {
        // Java's HeartbeatStateTest.not_stale_until_tolerance_passed: the tolerance is a quarter
        // of the interval, at most 10 s (so 10 s of a minute)
        let clock = Arc::new(SettableClock::at(start()));
        let mut state = state(&clock);
        assert_ok(&state);

        clock.tick(Duration::from_secs(60));
        assert!(!state.has_stale_heartbeat());
        clock.tick(Duration::from_secs(5));
        assert!(!state.has_stale_heartbeat());
        clock.tick(Duration::from_secs(25));
        assert!(state.has_stale_heartbeat());

        state.heartbeat(true, clock.now());
        assert!(!state.has_stale_heartbeat());
        assert_ok(&state);
    }

    #[test]
    fn stale_one_millisecond_past_the_tolerance() {
        // a minute's interval: 10 s more (a quarter would be 15, past the cap)
        let clock = Arc::new(SettableClock::at(start()));
        let state = state(&clock);
        clock.tick(Duration::from_millis(70_000));
        assert!(!state.has_stale_heartbeat());
        clock.tick(Duration::from_millis(1));
        assert!(state.has_stale_heartbeat());

        // a 20 s interval: a quarter, 5 s more
        let clock = Arc::new(SettableClock::at(start()));
        let short = HeartbeatConfig::new(Duration::from_secs(20), 4, Duration::from_secs(80));
        let state = HeartbeatState::new(clock.clone(), clock.now(), short);
        clock.tick(Duration::from_millis(25_000));
        assert!(!state.has_stale_heartbeat());
        clock.tick(Duration::from_millis(1));
        assert!(state.has_stale_heartbeat());
    }

    #[test]
    fn the_tolerance_is_at_most_ten_seconds() {
        let clock = Arc::new(SettableClock::at(start()));
        let long = HeartbeatConfig::new(Duration::from_secs(600), 4, Duration::from_secs(2400));
        let state = HeartbeatState::new(clock.clone(), clock.now(), long);
        clock.tick(Duration::from_millis(610_000));
        assert!(!state.has_stale_heartbeat());
        clock.tick(Duration::from_millis(1));
        assert!(state.has_stale_heartbeat());
    }

    #[test]
    fn fraction_dead_reaches_one_at_the_dead_threshold() {
        // ekbatan-py's test_fraction_dead_reaches_one_at_the_dead_threshold: what a long run reads
        // to decide to give up; past one, as in Java, it keeps growing
        let clock = Arc::new(SettableClock::at(start()));
        let state = state(&clock);
        assert_eq!(state.fraction_dead(), 0.0);
        clock.tick(Duration::from_secs(120));
        assert_eq!(state.fraction_dead(), 0.5);
        clock.tick(Duration::from_secs(120));
        assert_eq!(state.fraction_dead(), 1.0);
        clock.tick(Duration::from_secs(240));
        assert_eq!(state.fraction_dead(), 2.0);
    }

    #[test]
    fn a_failure_after_successes_counts_from_one() {
        let clock = Arc::new(SettableClock::at(start()));
        let mut state = state(&clock);
        state.heartbeat(true, clock.now());
        state.heartbeat(true, clock.now());
        state.heartbeat(false, clock.now());
        state.heartbeat(false, clock.now());
        assert_eq!(state.failed_heartbeats(), 2);
        assert!(state.describe().contains("successesSinceLastFailure=0"));
    }

    #[test]
    fn it_describes_itself_as_java_s_does() {
        let clock = Arc::new(SettableClock::at(start()));
        let mut state = state(&clock);
        assert_eq!(
            state.describe(),
            "HeartbeatState{successesSinceLastFailure=0, failuresSinceLastSuccess=0, \
             lastSuccess=2026-01-01T12:00:00Z, lastFailure=null, missedHeartbeatsLimit=4}"
        );
        clock.tick(Duration::from_secs(1));
        state.heartbeat(true, clock.now());
        clock.tick(Duration::from_millis(500));
        state.heartbeat(false, clock.now());
        assert_eq!(
            format!("{state:?}"),
            "HeartbeatState{successesSinceLastFailure=0, failuresSinceLastSuccess=1, \
             lastSuccess=2026-01-01T12:00:01Z, lastFailure=2026-01-01T12:00:01.500Z, \
             missedHeartbeatsLimit=4}"
        );
    }
}
