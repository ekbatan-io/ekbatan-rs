//! The wait between two polls: Java's `Waiter`.

use std::fmt;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use chrono::{DateTime, TimeDelta, Utc};
use tokio::sync::Notify;

use crate::clock::Clock;
use crate::java_fmt;

/// A wait of a fixed length, measured on the scheduler's clock, that [`wake`](Self::wake) cuts
/// short. A wake-up that comes while nobody waits is not lost:
/// [`wake_or_skip_next_wait`](Self::wake_or_skip_next_wait) then makes the next wait return at
/// once, so work scheduled between two polls does not sit out a whole interval.
///
/// One task waits on it at a time (the scheduler's polling loop).
pub struct Waiter {
    duration: Duration,
    clock: Arc<dyn Clock>,
    state: Mutex<State>,
    notify: Notify,
}

#[derive(Debug, Default)]
struct State {
    woken: bool,
    is_waiting: bool,
    skip_next_wait: bool,
}

impl Waiter {
    pub fn new(duration: Duration, clock: Arc<dyn Clock>) -> Self {
        Waiter {
            duration,
            clock,
            state: Mutex::default(),
            notify: Notify::new(),
        }
    }

    /// Waits until the duration has passed on the clock, unless woken first, or told to skip
    /// this wait. A duration under a millisecond does not wait, as in Java. On a clock that does
    /// not move (a test's), only a wake-up ends the wait, as in Java.
    pub async fn do_wait(&self) {
        if self.duration.as_millis() == 0 {
            return;
        }
        let wait_until = self
            .clock
            .now()
            .checked_add_signed(TimeDelta::from_std(self.duration).unwrap_or(TimeDelta::MAX))
            .unwrap_or(DateTime::<Utc>::MAX_UTC);
        loop {
            // What is left, worked out each round: a round that ends without a wake-up waits
            // only the rest. Java waits the whole duration again (ekbatan-py found it).
            let Ok(remaining) = (wait_until - self.clock.now()).to_std() else {
                return;
            };
            if remaining.is_zero() {
                return;
            }
            let mut notified = std::pin::pin!(self.notify.notified());
            // Registered before `is_waiting` is set, so a wake-up that sees the flag reaches
            // this wait.
            notified.as_mut().enable();
            {
                let mut state = self.lock();
                if state.skip_next_wait {
                    tracing::debug!(
                        "Waiter has been notified to skip next wait-period. Skipping wait."
                    );
                    state.skip_next_wait = false;
                    return;
                }
                state.woken = false;
                tracing::debug!("Waiter start wait.");
                state.is_waiting = true;
            }
            let mut waiting = Waiting {
                waiter: self,
                armed: true,
            };
            let _ = tokio::time::timeout(remaining, notified).await;
            waiting.armed = false;
            let woken = {
                let mut state = self.lock();
                state.is_waiting = false;
                state.woken
            };
            if woken {
                tracing::debug!(
                    "Waiter woken, it had {}ms left to wait.",
                    (wait_until - self.clock.now()).num_milliseconds()
                );
                return;
            }
        }
    }

    /// Cuts the current wait short. False if nobody was waiting.
    pub fn wake(&self) -> bool {
        wake(&mut self.lock(), &self.notify)
    }

    /// Cuts the current wait short or, if nobody is waiting, makes the next wait return at once.
    pub fn wake_or_skip_next_wait(&self) {
        let mut state = self.lock();
        if !wake(&mut state, &self.notify) {
            tracing::debug!("Waiter not waiting, instructing to skip next wait.");
            state.skip_next_wait = true;
        }
    }

    pub fn wait_duration(&self) -> Duration {
        self.duration
    }

    pub fn is_waiting(&self) -> bool {
        self.lock().is_waiting
    }

    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn wake(state: &mut State, notify: &Notify) -> bool {
    if !state.is_waiting {
        return false;
    }
    state.woken = true;
    notify.notify_one();
    true
}

/// Says the waiter is no longer waiting if its wait is dropped part-way (the waiting task was
/// cancelled), so a later wake-up is not told someone heard it.
struct Waiting<'a> {
    waiter: &'a Waiter,
    armed: bool,
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        if self.armed {
            self.waiter.lock().is_waiting = false;
        }
    }
}

impl fmt::Debug for Waiter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "Waiter(duration={}, waiting={})",
            java_fmt::duration(self.duration),
            self.is_waiting()
        )
    }
}

#[cfg(test)]
mod tests {
    //! Java's `WaiterTest`, ekbatan-py's waiter tests (`test_executor.py`), then the port's own.
    //! The waits are real; the bounds are loose where a slow machine could break a tight one.

    use super::*;
    use crate::clock::{SettableClock, SystemClock};

    /// Long enough that a wait cut short is told apart from one that ran out, however slow the
    /// machine.
    const LONG: u64 = 30_000;
    const PATIENCE: Duration = Duration::from_secs(5);

    fn waiter(millis: u64) -> Arc<Waiter> {
        Arc::new(Waiter::new(
            Duration::from_millis(millis),
            Arc::new(SystemClock),
        ))
    }

    /// A wait on `waiter`, run as a task of its own; it gives how long it took.
    fn wait_on(waiter: &Arc<Waiter>) -> tokio::task::JoinHandle<Duration> {
        let waiter = waiter.clone();
        tokio::spawn(async move {
            let started = std::time::Instant::now();
            waiter.do_wait().await;
            started.elapsed()
        })
    }

    async fn until_waiting(waiter: &Waiter) {
        let deadline = std::time::Instant::now() + PATIENCE;
        while !waiter.is_waiting() {
            assert!(
                std::time::Instant::now() < deadline,
                "the waiter never began to wait"
            );
            tokio::time::sleep(Duration::from_millis(1)).await;
        }
    }

    #[tokio::test]
    async fn should_wait_at_least_duration() {
        let took = wait_on(&waiter(100)).await.unwrap();
        assert!(took >= Duration::from_millis(100), "{took:?}");
    }

    #[tokio::test]
    async fn should_wait_until_woken() {
        // and again: a waiter is reused for every poll
        let waiter = waiter(LONG);
        for _ in 0..2 {
            let wait = wait_on(&waiter);
            until_waiting(&waiter).await;
            assert!(waiter.wake());
            let took = wait.await.unwrap();
            assert!(took < PATIENCE, "{took:?}");
            assert!(!waiter.is_waiting());
        }
    }

    #[tokio::test]
    async fn should_wait_for_duration_even_if_prematurely_notified() {
        let waiter = waiter(200);
        let wait = wait_on(&waiter);
        until_waiting(&waiter).await;
        // not a wake-up: the woken flag stays unset
        waiter.notify.notify_one();
        let took = wait.await.unwrap();
        assert!(took >= Duration::from_millis(200), "{took:?}");
    }

    #[tokio::test]
    async fn should_not_wait_if_instructed_to_skip_next() {
        // ekbatan-py's test_a_wake_up_that_arrives_early_is_not_lost too
        let waiter = waiter(LONG);
        waiter.wake_or_skip_next_wait();
        let took = wait_on(&waiter).await.unwrap();
        assert!(took < PATIENCE, "{took:?}");
    }

    #[tokio::test]
    async fn a_zero_duration_does_not_wait() {
        // nor one under a millisecond, which Java's whole milliseconds make zero
        for duration in [Duration::ZERO, Duration::from_micros(900)] {
            let waiter = Waiter::new(duration, Arc::new(SettableClock::new()));
            tokio::time::timeout(PATIENCE, waiter.do_wait())
                .await
                .expect("no wait");
        }
    }

    #[test]
    fn waking_when_nobody_is_waiting_says_so() {
        let waiter = waiter(LONG);
        assert!(!waiter.wake());
        // and leaves nothing behind for the next wait
        assert!(!waiter.lock().skip_next_wait);
    }

    #[tokio::test]
    async fn and_is_only_honoured_once() {
        let waiter = waiter(200);
        waiter.wake_or_skip_next_wait();
        waiter.do_wait().await;
        let took = wait_on(&waiter).await.unwrap();
        assert!(took >= Duration::from_millis(200), "{took:?}");
    }

    #[tokio::test]
    async fn a_spurious_wakeup_does_not_restart_the_interval() {
        let waiter = waiter(1000);
        let wait = wait_on(&waiter);
        until_waiting(&waiter).await;
        tokio::time::sleep(Duration::from_millis(200)).await;
        waiter.notify.notify_one();
        let took = wait.await.unwrap();
        assert!(took >= Duration::from_millis(1000), "{took:?}");
        assert!(took < Duration::from_millis(1600), "{took:?}");
    }

    #[tokio::test]
    async fn wake_or_skip_prefers_waking_when_it_can() {
        let waiter = waiter(LONG);
        let wait = wait_on(&waiter);
        until_waiting(&waiter).await;
        waiter.wake_or_skip_next_wait();
        let took = wait.await.unwrap();
        assert!(took < PATIENCE, "{took:?}");
        assert!(
            !waiter.lock().skip_next_wait,
            "no skip should be left behind"
        );
    }

    #[tokio::test]
    async fn a_wait_whose_task_is_cancelled_is_no_longer_waiting() {
        let waiter = waiter(LONG);
        let wait = wait_on(&waiter);
        until_waiting(&waiter).await;
        wait.abort();
        assert!(wait.await.unwrap_err().is_cancelled());
        assert!(!waiter.is_waiting());
        assert!(!waiter.wake());
    }

    #[tokio::test]
    async fn on_a_clock_that_does_not_move_only_a_wake_up_ends_the_wait() {
        let waiter = Arc::new(Waiter::new(
            Duration::from_millis(20),
            Arc::new(SettableClock::new()),
        ));
        let wait = wait_on(&waiter);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert!(!wait.is_finished());
        until_waiting(&waiter).await;
        assert!(waiter.wake());
        tokio::time::timeout(PATIENCE, wait)
            .await
            .expect("woken")
            .unwrap();
    }

    #[tokio::test]
    async fn the_wait_ends_once_the_clock_has_passed_its_end() {
        // the clock moves on while a round of the wait runs: the next round finds no time left
        let clock = Arc::new(SettableClock::new());
        let waiter = Arc::new(Waiter::new(Duration::from_millis(50), clock.clone()));
        let wait = wait_on(&waiter);
        until_waiting(&waiter).await;
        clock.tick(Duration::from_millis(50));
        tokio::time::timeout(PATIENCE, wait)
            .await
            .expect("the clock passed the end")
            .unwrap();
    }

    #[test]
    fn it_says_what_it_is() {
        let waiter = Waiter::new(Duration::from_secs(10), Arc::new(SystemClock));
        assert_eq!(waiter.wait_duration(), Duration::from_secs(10));
        assert_eq!(
            format!("{waiter:?}"),
            "Waiter(duration=PT10S, waiting=false)"
        );
    }
}
