//! The scheduler's tests: those that need no database here, its database cases (run by
//! [`crate::db_tests`] on each database) in `cases`.
//!
//! Here: Java's RunUntilShutdownTest; ekbatan-py's test_scheduler_loop.py and the builder checks
//! of its test_scheduler.py; then the port's own, for the housekeeping loop, stopping a loop,
//! `ImmediateCheckForDueExecutions`, the builder and the start tasks.

mod cases;

use std::sync::atomic::AtomicUsize;

use chrono::{TimeZone, Utc};
use tokio::sync::Semaphore;

pub(crate) use self::cases::cases;
use super::*;
use crate::SettableClock;
use crate::event::tests::RecordingListener;
use crate::jdbc::{JdbcCustomization, JdbcTaskRepository, LentConnection};
use crate::scheduler_name::Fixed;
use crate::serializer::JsonSerializer;
use crate::stats::{ExecutionStatsEvent, SchedulerStatsEvent, StatsRegistry};
use crate::task::helper::Tasks;
use crate::task::schedule::FixedDelay;
use crate::task::{StandardTaskInstanceId, TaskInstance, TaskResult};
use crate::test_support::Logs;

/// Real tasks on a real runtime need a real bound: long enough not to flake on a loaded machine,
/// short enough that a hang fails the run instead of stalling it (ekbatan-py's `PATIENCE`).
const PATIENCE: Duration = Duration::from_secs(10);

/// Counts what happened, and lets a test wait for it.
#[derive(Clone)]
struct Signal(Arc<Semaphore>);

impl Signal {
    fn new() -> Self {
        Signal(Arc::new(Semaphore::new(0)))
    }

    fn give(&self) {
        self.0.add_permits(1);
    }

    /// Waits for `count` more, up to [`PATIENCE`].
    async fn wait_for(&self, count: u32) -> bool {
        match tokio::time::timeout(PATIENCE, self.0.acquire_many(count)).await {
            Ok(permits) => {
                permits.unwrap().forget();
                true
            }
            Err(_) => false,
        }
    }

    /// Whether one more comes within `within`.
    async fn within(&self, within: Duration) -> bool {
        match tokio::time::timeout(within, self.0.acquire()).await {
            Ok(permit) => {
                permit.unwrap().forget();
                true
            }
            Err(_) => false,
        }
    }
}

/// Checks `condition` every 10 ms until it holds; fails after [`PATIENCE`].
async fn until(what: &str, condition: impl Fn() -> bool) {
    let deadline = std::time::Instant::now() + PATIENCE;
    while !condition() {
        assert!(
            std::time::Instant::now() < deadline,
            "{what} never happened within {PATIENCE:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

fn noon() -> Instant {
    Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
}

// ------------------------------------------------------------------------------- the loops

#[derive(Clone, Copy)]
enum Outcome {
    Ok,
    Fails,
    Panics,
}

/// A loop's body: counts its runs, may take a while, may fail or panic, and may set the
/// scheduler stopping on a given run (Java's `TimeLimitedRunnable`).
struct Body {
    runs: AtomicUsize,
    running: Signal,
    takes: Duration,
    outcome: Outcome,
    stop_on_run: Option<(usize, Arc<SettableSchedulerState>)>,
}

impl Body {
    fn new() -> Self {
        Body {
            runs: AtomicUsize::new(0),
            running: Signal::new(),
            takes: Duration::ZERO,
            outcome: Outcome::Ok,
            stop_on_run: None,
        }
    }

    fn taking(mut self, takes: Duration) -> Self {
        self.takes = takes;
        self
    }

    fn ending(mut self, outcome: Outcome) -> Self {
        self.outcome = outcome;
        self
    }

    fn runs(&self) -> usize {
        self.runs.load(Ordering::SeqCst)
    }
}

impl PollStrategy for Body {
    fn run(&self) -> BoxFuture<'_, Result<(), Error>> {
        Box::pin(async move {
            let run = self.runs.fetch_add(1, Ordering::SeqCst) + 1;
            if let Some((stop_on_run, state)) = &self.stop_on_run
                && run >= *stop_on_run
            {
                state.set_is_shutting_down();
            }
            self.running.give();
            if !self.takes.is_zero() {
                tokio::time::sleep(self.takes).await;
            }
            match self.outcome {
                Outcome::Ok => Ok(()),
                Outcome::Fails => Err(Error::illegal_argument("boom")),
                Outcome::Panics => panic!("boom"),
            }
        })
    }
}

/// Counts its waits, and waits not at all (Java's `CountingWaiter`).
#[derive(Default)]
struct CountingWaiter(AtomicUsize);

impl WaitBetweenRuns for CountingWaiter {
    fn wait_between_runs(&self) -> BoxFuture<'_, ()> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Box::pin(async {})
    }
}

/// What a loop test asks of a waiter: the scheduler's, or one that hears nothing.
trait TestWaiter: WaitBetweenRuns {
    fn is_waiting(&self) -> bool;
    fn wake_or_skip_next_wait(&self);
}

impl TestWaiter for Waiter {
    fn is_waiting(&self) -> bool {
        Waiter::is_waiting(self)
    }

    fn wake_or_skip_next_wait(&self) {
        Waiter::wake_or_skip_next_wait(self);
    }
}

/// A waiter whose wake-ups all go missing: it sleeps its whole interval (ekbatan-py's
/// `DeafWaiter`), standing in for a lost signal.
struct Deaf {
    duration: Duration,
    waiting: AtomicBool,
}

impl Deaf {
    fn new(duration: Duration) -> Self {
        Deaf {
            duration,
            waiting: AtomicBool::new(false),
        }
    }
}

impl WaitBetweenRuns for Deaf {
    fn wait_between_runs(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            self.waiting.store(true, Ordering::SeqCst);
            tokio::time::sleep(self.duration).await;
            self.waiting.store(false, Ordering::SeqCst);
        })
    }
}

impl TestWaiter for Deaf {
    fn is_waiting(&self) -> bool {
        self.waiting.load(Ordering::SeqCst)
    }

    fn wake_or_skip_next_wait(&self) {}
}

/// Far longer than any test takes, so a loop that sleeps it out is plainly stuck.
const A_LONG_NAP: Duration = Duration::from_secs(20);

fn waiter(duration: Duration) -> Arc<dyn TestWaiter> {
    Arc::new(Waiter::new(duration, Arc::new(crate::clock::SystemClock)))
}

/// A `RunUntilShutdown` on a task of its own, with what a test reaches in for (ekbatan-py's
/// `Loop`).
struct Loop {
    state: Arc<SettableSchedulerState>,
    body: Arc<Body>,
    listener: Arc<RecordingListener>,
    waiter: Arc<dyn TestWaiter>,
    task: Option<JoinHandle<()>>,
}

impl Loop {
    fn new(body: Body, waiter: Arc<dyn TestWaiter>) -> Self {
        Loop {
            state: Arc::new(SettableSchedulerState::new()),
            body: Arc::new(body),
            listener: Arc::new(RecordingListener::default()),
            waiter,
            task: None,
        }
    }

    fn run_until_shutdown(&self) -> RunUntilShutdown {
        RunUntilShutdown {
            to_run: self.body.clone(),
            wait_between_runs: self.waiter.clone(),
            scheduler_state: self.state.clone(),
            scheduler_listeners: Arc::new(SchedulerListeners::new(vec![self.listener.clone()])),
        }
    }

    fn start(mut self) -> Self {
        let looping = self.run_until_shutdown();
        self.task = Some(tokio::spawn(async move { looping.run().await }));
        self
    }

    /// Sets the scheduler stopping and wakes the waiter, as the scheduler's stop does; how long
    /// the loop took to end.
    async fn stop_and_time(&mut self) -> Duration {
        let began = std::time::Instant::now();
        self.state.set_is_shutting_down();
        self.waiter.wake_or_skip_next_wait();
        let task = self.task.take().expect("started");
        tokio::time::timeout(PATIENCE + Duration::from_secs(10), task)
            .await
            .expect("the loop never ended")
            .unwrap();
        began.elapsed()
    }

    fn is_running(&self) -> bool {
        self.task.as_ref().is_some_and(|task| !task.is_finished())
    }

    fn events(&self) -> Vec<SchedulerEventType> {
        self.listener.events.lock().unwrap().clone()
    }
}

/// Java's two cases: two runs, the second of which sets the scheduler stopping.
fn java_s_loop(outcome: Outcome) -> (RunUntilShutdown, Arc<CountingWaiter>) {
    let state = Arc::new(SettableSchedulerState::new());
    let mut body = Body::new().ending(outcome);
    body.stop_on_run = Some((2, state.clone()));
    let waiter = Arc::new(CountingWaiter::default());
    let looping = RunUntilShutdown {
        to_run: Arc::new(body),
        wait_between_runs: waiter.clone(),
        scheduler_state: state,
        scheduler_listeners: Arc::new(SchedulerListeners::noop()),
    };
    (looping, waiter)
}

#[tokio::test]
async fn should_wait_on_ok_execution() {
    let (looping, waiter) = java_s_loop(Outcome::Ok);
    tokio::time::timeout(Duration::from_secs(1), looping.run())
        .await
        .unwrap();
    // Java's is 2: it waits once more after the run that set it stopping. This loop asks
    // whether it is stopping before waiting (ekbatan-py's), so it ends without that wait.
    assert_eq!(waiter.0.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn should_wait_on_runtime_exception() {
    let (logs, _guard) = Logs::capture();
    let (looping, waiter) = java_s_loop(Outcome::Fails);
    tokio::time::timeout(Duration::from_secs(1), looping.run())
        .await
        .unwrap();
    assert_eq!(waiter.0.load(Ordering::SeqCst), 1);
    assert_eq!(
        logs.text()
            .matches("Unhandled exception. Will keep running. ('boom')")
            .count(),
        2
    );
}

#[tokio::test]
async fn a_shutdown_while_it_is_napping_ends_it_at_once() {
    let mut looping = Loop::new(Body::new(), waiter(A_LONG_NAP)).start();
    until("the loop settling into its nap", || {
        looping.waiter.is_waiting()
    })
    .await;
    assert!(looping.stop_and_time().await < Duration::from_secs(2));
}

#[tokio::test]
async fn a_shutdown_mid_body_ends_it_at_once() {
    // The wake-up arrives while the loop is working, with nobody asleep to receive it.
    let body = Body::new().taking(Duration::from_millis(400));
    let mut looping = Loop::new(body, waiter(A_LONG_NAP)).start();
    assert!(looping.body.running.wait_for(1).await);
    assert!(
        looping.stop_and_time().await < Duration::from_secs(2),
        "it waited out the poll interval"
    );
}

#[tokio::test]
async fn it_does_not_run_the_body_again_after_being_stopped() {
    let body = Body::new().taking(Duration::from_millis(300));
    let mut looping = Loop::new(body, waiter(A_LONG_NAP)).start();
    assert!(looping.body.running.wait_for(1).await);
    looping.stop_and_time().await;
    assert_eq!(
        looping.body.runs(),
        1,
        "it started another round after being told to stop"
    );
}

#[tokio::test]
async fn a_shutdown_mid_body_needs_no_signal_at_all() {
    // With every wake-up lost, the loop still stops the moment it can.
    let body = Body::new().taking(Duration::from_millis(400));
    let mut looping = Loop::new(body, Arc::new(Deaf::new(A_LONG_NAP))).start();
    assert!(looping.body.running.wait_for(1).await);
    assert!(looping.stop_and_time().await < Duration::from_secs(2));
}

#[tokio::test]
async fn only_a_loop_already_asleep_depends_on_the_signal() {
    // Nothing but a wake-up ends a sleep, so a lost one costs the rest of the nap.
    let mut looping = Loop::new(Body::new(), Arc::new(Deaf::new(Duration::from_secs(1)))).start();
    until("the loop settling into its nap", || {
        looping.waiter.is_waiting()
    })
    .await;
    assert!(
        looping.stop_and_time().await < Duration::from_secs(3),
        "it should still end when the nap runs out"
    );
}

#[tokio::test]
async fn a_body_that_fails_does_not_end_the_loop() {
    // Otherwise one bad poll would stop the scheduling while the process looked healthy.
    let body = Body::new().ending(Outcome::Fails);
    let mut looping = Loop::new(body, waiter(Duration::from_millis(10))).start();
    until("the loop going on after failures", || {
        looping.body.runs() >= 3
    })
    .await;
    assert!(looping.is_running());
    looping.stop_and_time().await;
}

#[tokio::test]
async fn and_it_is_reported() {
    let (logs, _guard) = Logs::capture();
    let body = Body::new().ending(Outcome::Fails);
    let mut looping = Loop::new(body, waiter(Duration::from_millis(10))).start();
    until("the failure being reported", || {
        !looping.events().is_empty()
    })
    .await;
    looping.stop_and_time().await;
    assert!(
        looping
            .events()
            .iter()
            .all(|event| *event == SchedulerEventType::UnexpectedError)
    );
    assert!(
        logs.text()
            .contains("Unhandled exception. Will keep running. ('boom')")
    );
}

#[tokio::test]
async fn even_a_panic_does_not_end_it() {
    // ekbatan-py's test_even_a_base_exception_does_not_end_it
    let (logs, _guard) = Logs::capture();
    let body = Body::new().ending(Outcome::Panics);
    let mut looping = Loop::new(body, waiter(Duration::from_millis(10))).start();
    until("the loop going on", || looping.body.runs() >= 3).await;
    assert!(looping.is_running());
    looping.stop_and_time().await;
    assert!(
        logs.text()
            .contains("Unhandled exception. Will keep running. (panic: 'boom')"),
        "{}",
        logs.text()
    );
}

#[tokio::test]
async fn a_paused_loop_does_not_run_the_body() {
    let looping = Loop::new(Body::new(), waiter(Duration::from_millis(10)));
    looping.state.set_paused(true);
    let mut looping = looping.start();
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(looping.body.runs(), 0);
    looping.stop_and_time().await;
}

#[tokio::test]
async fn and_resumes() {
    let looping = Loop::new(Body::new(), waiter(Duration::from_millis(10)));
    looping.state.set_paused(true);
    let mut looping = looping.start();
    tokio::time::sleep(Duration::from_millis(200)).await;
    looping.state.set_paused(false);
    until("the loop resuming", || looping.body.runs() >= 1).await;
    looping.stop_and_time().await;
}

#[tokio::test]
async fn a_paused_loop_still_stops() {
    // Pausing must not make a scheduler one that cannot be stopped.
    let looping = Loop::new(Body::new(), waiter(A_LONG_NAP));
    looping.state.set_paused(true);
    let mut looping = looping.start();
    until("the loop settling into its nap", || {
        looping.waiter.is_waiting()
    })
    .await;
    assert!(looping.stop_and_time().await < Duration::from_secs(2));
}

#[tokio::test]
async fn run_and_log_errors_swallows_and_reports() {
    let (logs, _guard) = Logs::capture();
    let listener = Arc::new(RecordingListener::default());
    let listeners = SchedulerListeners::new(vec![listener.clone()]);
    run_and_log_errors(async { Err(Error::illegal_argument("boom")) }, &listeners).await;
    run_and_log_errors(async { panic!("bang") }, &listeners).await;
    assert_eq!(
        *listener.events.lock().unwrap(),
        [
            SchedulerEventType::UnexpectedError,
            SchedulerEventType::UnexpectedError
        ]
    );
    let text = logs.text();
    assert!(text.contains("Unhandled exception. Will keep running. ('boom')"));
    assert!(text.contains("Unhandled exception. Will keep running. (panic: 'bang')"));
}

#[tokio::test]
async fn a_clean_run_reports_nothing() {
    let listener = Arc::new(RecordingListener::default());
    let ran = AtomicUsize::new(0);
    run_and_log_errors(
        async {
            ran.fetch_add(1, Ordering::SeqCst);
            Ok(())
        },
        &SchedulerListeners::new(vec![listener.clone()]),
    )
    .await;
    assert_eq!(ran.load(Ordering::SeqCst), 1);
    assert!(listener.events.lock().unwrap().is_empty());
}

// --------------------------------------------------------------- the housekeeping loop

fn counting(runs: &Arc<AtomicUsize>) -> impl Fn() -> BoxFuture<'static, ()> + use<> {
    let runs = runs.clone();
    move || {
        runs.fetch_add(1, Ordering::SeqCst);
        async {}.boxed()
    }
}

#[tokio::test]
async fn a_housekeeping_loop_runs_at_once_then_after_each_interval_until_stopped() {
    let runs = Arc::new(AtomicUsize::new(0));
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(every_until_stopped(
        Duration::from_millis(20),
        stopped,
        counting(&runs),
    ));
    until("three runs", || runs.load(Ordering::SeqCst) >= 3).await;
    stop.send_replace(true);
    tokio::time::timeout(PATIENCE, task).await.unwrap().unwrap();
    let after = runs.load(Ordering::SeqCst);
    tokio::time::sleep(Duration::from_millis(60)).await;
    assert_eq!(runs.load(Ordering::SeqCst), after);
}

#[tokio::test]
async fn a_stop_ends_a_housekeeping_loop_s_wait_at_once() {
    let runs = Arc::new(AtomicUsize::new(0));
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(every_until_stopped(
        Duration::from_secs(3600),
        stopped,
        counting(&runs),
    ));
    until("the first run, at once", || {
        runs.load(Ordering::SeqCst) == 1
    })
    .await;
    let began = std::time::Instant::now();
    stop.send_replace(true);
    tokio::time::timeout(PATIENCE, task).await.unwrap().unwrap();
    assert!(began.elapsed() < Duration::from_secs(1));
}

#[tokio::test]
async fn a_housekeeping_loop_whose_scheduler_is_gone_ends() {
    let runs = Arc::new(AtomicUsize::new(0));
    let (stop, stopped) = watch::channel(false);
    let task = tokio::spawn(every_until_stopped(
        Duration::from_secs(3600),
        stopped,
        counting(&runs),
    ));
    until("the first run", || runs.load(Ordering::SeqCst) == 1).await;
    drop(stop);
    tokio::time::timeout(PATIENCE, task).await.unwrap().unwrap();
}

#[tokio::test]
async fn a_housekeeping_loop_stopped_before_it_began_never_runs() {
    let runs = Arc::new(AtomicUsize::new(0));
    let (stop, stopped) = watch::channel(false);
    stop.send_replace(true);
    every_until_stopped(Duration::from_millis(10), stopped, counting(&runs)).await;
    assert_eq!(runs.load(Ordering::SeqCst), 0);
}

// ------------------------------------------------------------------------ stopping a loop

#[tokio::test]
async fn a_loop_that_ends_in_time_is_not_cancelled() {
    let (logs, _guard) = Logs::capture();
    let task = tokio::spawn(tokio::time::sleep(Duration::from_millis(10)));
    assert!(stop_task(task, Duration::from_secs(1), Duration::from_secs(1)).await);
    assert!(!logs.text().contains("Interrupting"));
}

#[tokio::test]
async fn a_loop_that_does_not_end_in_time_is_cancelled() {
    let (logs, _guard) = Logs::capture();
    let task = tokio::spawn(std::future::pending::<()>());
    assert!(stop_task(task, Duration::from_millis(20), Duration::from_secs(1)).await);
    assert!(
        logs.text()
            .contains("Interrupting executor service threads for shutdown.")
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_loop_that_cannot_be_cancelled_is_reported() {
    // blocking, with no `.await` to be cancelled at
    let task = tokio::spawn(async { std::thread::sleep(Duration::from_millis(300)) });
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert!(!stop_task(task, Duration::from_millis(10), Duration::from_millis(10)).await);
}

// ------------------------------------------------------------ the immediate check for due

/// The listener, over a clock that does not move and a waiter of ten seconds.
fn immediate_check() -> (
    ImmediateCheckForDueExecutions,
    Arc<SettableSchedulerState>,
    Arc<Waiter>,
) {
    let clock = Arc::new(SettableClock::at(noon() + TimeDelta::microseconds(123_456)));
    let state = Arc::new(SettableSchedulerState::new());
    let waiter = Arc::new(Waiter::new(Duration::from_secs(10), clock.clone()));
    let check = ImmediateCheckForDueExecutions {
        scheduler_state: state.clone(),
        execute_due_waiter: waiter.clone(),
        clock,
    };
    (check, state, waiter)
}

/// Whether the waiter was told to wake: with nobody waiting, it then skips its next wait (on a
/// clock that does not move, only a wake-up ends a wait).
async fn was_triggered(waiter: &Waiter) -> bool {
    tokio::time::timeout(Duration::from_millis(100), waiter.do_wait())
        .await
        .is_ok()
}

fn scheduled_at(check: &ImmediateCheckForDueExecutions, time: Instant) {
    check.on_execution_scheduled(&StandardTaskInstanceId::of("a-task", "an-id"), time);
}

#[tokio::test]
async fn work_scheduled_for_now_wakes_the_polling_loop() {
    let (check, state, waiter) = immediate_check();
    state.set_started();
    scheduled_at(&check, check.clock.now());
    assert!(was_triggered(&waiter).await);
}

#[tokio::test]
async fn and_so_does_work_scheduled_earlier() {
    let (check, state, waiter) = immediate_check();
    state.set_started();
    scheduled_at(&check, check.clock.now() - TimeDelta::hours(1));
    assert!(was_triggered(&waiter).await);
}

#[tokio::test]
async fn a_time_later_in_the_same_millisecond_counts_as_now() {
    // Java compares whole milliseconds: 12:00:00.123856 is not after 12:00:00.123456
    let (check, state, waiter) = immediate_check();
    state.set_started();
    scheduled_at(&check, check.clock.now() + TimeDelta::microseconds(400));
    assert!(was_triggered(&waiter).await);
}

#[tokio::test]
async fn but_work_scheduled_for_later_does_not() {
    let (check, state, waiter) = immediate_check();
    state.set_started();
    scheduled_at(&check, check.clock.now() + TimeDelta::milliseconds(1));
    assert!(!was_triggered(&waiter).await);
}

#[tokio::test]
async fn nor_does_anything_before_the_scheduler_has_started() {
    let (logs, _guard) = Logs::capture();
    let (check, _state, waiter) = immediate_check();
    scheduled_at(&check, check.clock.now());
    assert!(!was_triggered(&waiter).await);
    assert!(logs.text().contains(
        "Will not act on scheduling event for execution (task: 'a-task', id: 'an-id') as \
         scheduler is starting or shutting down."
    ));
}

#[tokio::test]
async fn nor_once_it_is_stopping() {
    let (check, state, waiter) = immediate_check();
    state.set_started();
    state.set_is_shutting_down();
    scheduled_at(&check, check.clock.now());
    assert!(!was_triggered(&waiter).await);
}

// ------------------------------------------------------------------------------ the builder

/// A data source with no database behind it: a builder told which database it is needs none,
/// and nothing here starts a scheduler.
pub(crate) struct NoDatabase(pub(crate) Option<u32>);

impl DataSource for NoDatabase {
    fn connection(&self) -> BoxFuture<'_, Result<Box<dyn LentConnection + '_>, Error>> {
        Box::pin(async { Err(Error::illegal_argument("no database here")) })
    }

    fn max_connections(&self) -> Option<u32> {
        self.0
    }
}

fn offline(max_connections: Option<u32>) -> SchedulerBuilder {
    Scheduler::create(Arc::new(NoDatabase(max_connections)), Vec::new())
        .jdbc_customization(JdbcCustomization::POSTGRESQL)
        .scheduler_name(Fixed::new("offline"))
}

fn a_task(name: &str) -> AnyTask {
    AnyTask::of(Tasks::one_time(name).execute(|_, _| async { TaskResult::Ok(()) }))
}

async fn refused(builder: SchedulerBuilder) -> String {
    builder.build().await.unwrap_err().to_string()
}

#[tokio::test]
async fn the_heartbeat_limit_has_a_floor() {
    // Below four, one slow write can have a running execution declared dead, and then two
    // instances run the same work.
    assert_eq!(
        refused(offline(None).missed_heartbeats_limit(3)).await,
        "Heartbeat-limit must be at least 4"
    );
    assert!(
        offline(None)
            .missed_heartbeats_limit(4)
            .build()
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn a_poll_interval_of_zero_is_refused() {
    // At zero the wait returns at once and the loop polls without end (ekbatan-py measured
    // ~10,000 polls a second); Java does not check it.
    assert_eq!(
        refused(offline(None).polling_interval(Duration::ZERO)).await,
        "polling_interval must be greater than zero, was: PT0S"
    );
}

#[tokio::test]
async fn a_heartbeat_interval_of_zero_is_refused() {
    assert_eq!(
        refused(offline(None).heartbeat_interval(Duration::ZERO)).await,
        "heartbeat_interval must be greater than zero, was: PT0S"
    );
}

#[tokio::test]
async fn a_thread_count_of_zero_is_refused() {
    assert_eq!(
        refused(offline(None).threads(0)).await,
        "threads must be greater than zero, was: 0"
    );
}

#[tokio::test]
async fn but_a_zero_shutdown_wait_is_allowed() {
    // "do not wait for running executions" is a choice one may make
    assert!(
        offline(None)
            .shutdown_max_wait(Duration::ZERO)
            .build()
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn and_so_is_deleting_unresolved_rows_at_once() {
    assert!(
        offline(None)
            .delete_unresolved_after(Duration::ZERO)
            .build()
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn the_polling_strategy_defaults_to_fetch() {
    let (logs, _guard) = Logs::capture();
    assert_eq!(
        SchedulerBuilder::DEFAULT_POLLING_STRATEGY.polling_type(),
        PollingStrategyType::Fetch
    );
    offline(None).build().await.unwrap();
    assert!(logs.text().contains(&format!(
        "Using polling-strategy: {}",
        PollingStrategyConfig::DEFAULT_FETCH.describe()
    )));
}

#[tokio::test]
async fn a_polling_configuration_that_does_not_fit_is_refused() {
    let expected = PollingStrategyConfig::new(PollingStrategyType::Fetch, 3.0, 0.5)
        .unwrap_err()
        .to_string();
    assert_eq!(
        refused(offline(None).poll_using_fetch(3.0, 0.5)).await,
        expected
    );
}

#[tokio::test]
async fn lock_and_fetch_is_refused_on_a_database_without_it() {
    let builder = offline(None)
        .jdbc_customization(JdbcCustomization::MariaDb)
        .poll_using_lock_and_fetch(0.5, 1.0);
    let message = refused(builder).await.to_lowercase();
    assert!(message.contains("lock-and-fetch"), "{message}");
}

#[tokio::test]
async fn two_tasks_with_one_name_are_refused() {
    let builder = Scheduler::create(
        Arc::new(NoDatabase(None)),
        vec![a_task("twice"), a_task("twice")],
    )
    .jdbc_customization(JdbcCustomization::POSTGRESQL);
    assert!(refused(builder).await.contains("twice"));
}

#[tokio::test]
async fn a_table_name_that_is_not_one_is_refused() {
    let message = refused(offline(None).table_name("tasks; DROP TABLE x")).await;
    assert!(message.contains("is not a table name"), "{message}");
}

#[tokio::test]
async fn a_clock_can_be_substituted() {
    let scheduler = offline(None)
        .clock(Arc::new(SettableClock::at(noon())))
        .build()
        .await
        .unwrap();
    assert_eq!(scheduler.client().clock().now(), noon());
}

#[tokio::test]
async fn a_dead_execution_is_one_silent_for_the_heartbeat_times_the_limit() {
    let defaults = offline(None).build().await.unwrap();
    assert_eq!(
        defaults.max_age_before_considered_dead(),
        Duration::from_secs(30 * 60)
    );
    let quick = offline(None)
        .heartbeat_interval(Duration::from_millis(100))
        .missed_heartbeats_limit(4)
        .build()
        .await
        .unwrap();
    assert_eq!(
        quick.max_age_before_considered_dead(),
        Duration::from_millis(400)
    );
}

#[tokio::test]
async fn it_logs_its_configuration() {
    let (logs, _guard) = Logs::capture();
    offline(None).build().await.unwrap();
    assert!(logs.text().contains(
        "Creating scheduler with configuration: threads=10, pollInterval=10s, heartbeat=300s, \
         enable-immediate-execution=false, enable-priority=false, table-name=scheduled_tasks, \
         name=offline"
    ));
}

#[tokio::test]
async fn the_builder_and_the_scheduler_say_what_they_are() {
    let builder = offline(None).start_task(
        Tasks::recurring("nightly", FixedDelay::of_hours(24).unwrap())
            .execute(|_, _| async { TaskResult::Ok(()) }),
    );
    let shown = format!("{builder:?}");
    assert!(
        shown.starts_with("SchedulerBuilder { known_tasks: "),
        "{shown}"
    );
    assert!(shown.contains("nightly"), "{shown}");
    assert!(shown.contains("start_tasks: 1, threads: 10"), "{shown}");
    assert!(shown.contains("polling_interval: \"PT10S\""), "{shown}");
    assert!(
        shown.contains("jdbc_customization: Some(PostgreSql"),
        "{shown}"
    );
    assert!(shown.contains("shutdown_max_wait: \"PT30M\""), "{shown}");
    let scheduler = builder.build().await.unwrap();
    assert_eq!(
        format!("{scheduler:?}"),
        "Scheduler(threads=10, started=false, paused=false, shutting_down=false)"
    );
}

#[tokio::test]
async fn it_warns_when_the_pool_cannot_outnumber_the_threads() {
    // ekbatan-py measured it: three tasks each holding a connection, a pool of three lost every
    // execution to another instance, a pool of four none.
    let (logs, _guard) = Logs::capture();
    offline(Some(3)).threads(3).build().await.unwrap();
    let text = logs.text();
    assert!(text.contains("heartbeat cannot write"), "{text}");
    assert!(
        text.contains("at least 6 connections"),
        "the fix is spelled out with numbers: {text}"
    );
}

#[tokio::test]
async fn it_is_quiet_when_there_is_room() {
    let (logs, _guard) = Logs::capture();
    offline(Some(4)).threads(3).build().await.unwrap();
    assert!(!logs.text().contains("heartbeat cannot write"));
}

#[tokio::test]
async fn it_catches_the_default_threads_on_a_pool_of_ten() {
    // ekbatan-py's case is SQLAlchemy's default pool of 15 with threads(20); here there is no
    // default pool, and the default ten threads on a pool of ten is the one that looks fine
    let (logs, _guard) = Logs::capture();
    offline(Some(10)).build().await.unwrap();
    assert!(logs.text().contains("heartbeat cannot write"));
}

#[tokio::test]
async fn a_data_source_with_no_limit_is_not_second_guessed() {
    let (logs, _guard) = Logs::capture();
    offline(None).threads(50).build().await.unwrap();
    assert!(!logs.text().contains("heartbeat cannot write"));
}

// ----------------------------------------------------------------------- the stats registry

/// Writes what it hears and what it counts into a shared log, under its own name.
struct Logged {
    who: &'static str,
    log: Arc<std::sync::Mutex<Vec<String>>>,
}

impl Logged {
    fn new(who: &'static str, log: &Arc<std::sync::Mutex<Vec<String>>>) -> Arc<Self> {
        Arc::new(Logged {
            who,
            log: log.clone(),
        })
    }

    fn write(&self, what: String) {
        self.log
            .lock()
            .unwrap()
            .push(format!("{} {what}", self.who));
    }
}

impl SchedulerListener for Logged {
    fn on_scheduler_event(&self, event_type: SchedulerEventType) {
        self.write(format!("heard {event_type}"));
    }

    fn on_execution_complete(&self, execution_complete: &ExecutionComplete) {
        let instance = execution_complete
            .execution()
            .task_instance
            .task_and_instance();
        self.write(format!("heard {instance} complete"));
    }
}

impl StatsRegistry for Logged {
    fn register_scheduler_event(&self, event: SchedulerStatsEvent) {
        self.write(format!("counted {event}"));
    }

    fn register_execution_event(&self, event: ExecutionStatsEvent) {
        self.write(format!("counted {event}"));
    }

    fn register_single_completed_execution(&self, complete_event: &ExecutionComplete) {
        let instance = complete_event.execution().task_instance.task_and_instance();
        self.write(format!("counted {instance} complete"));
    }
}

/// An execution of a task the scheduler does not know, as a poll would find it.
fn an_execution_of_an_unknown_task() -> Execution {
    Execution::new(noon(), TaskInstance::new("unknown", "1", None))
}

#[tokio::test]
async fn the_registry_counts_after_the_given_listeners_and_before_those_registered_later() {
    // Java's one shared list: the builder's listeners, then the registry's adapter, then those
    // registered on the built scheduler
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let scheduler = offline(None)
        .add_scheduler_listener(Logged::new("given", &log))
        .stats_registry(Logged::new("registry", &log))
        .build()
        .await
        .unwrap();
    scheduler.register_scheduler_listener(Logged::new("registered", &log));

    let listeners = &scheduler.inner.scheduler_listeners;
    listeners.on_scheduler_event(SchedulerEventType::RanExecuteDue);
    let execution = Execution::new(noon(), TaskInstance::new("t", "1", None));
    listeners.on_execution_complete(&ExecutionComplete::success(execution, noon(), noon()));

    assert_eq!(
        *log.lock().unwrap(),
        [
            "given heard RAN_EXECUTE_DUE",
            "registry counted RAN_EXECUTE_DUE",
            "registered heard RAN_EXECUTE_DUE",
            "given heard t_1 complete",
            "registry counted COMPLETED",
            "registry counted t_1 complete",
            "registered heard t_1 complete",
        ]
    );
}

#[tokio::test]
async fn the_resolver_s_unknown_task_reaches_the_registry_and_every_listener() {
    // the resolver tells the same listeners as the scheduler, those registered after the build
    // too (in Java they share one list; the builder once gave the resolver a copy without them)
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let scheduler = offline(None)
        .add_scheduler_listener(Logged::new("given", &log))
        .stats_registry(Logged::new("registry", &log))
        .build()
        .await
        .unwrap();
    scheduler.register_scheduler_listener(Logged::new("registered", &log));

    let resolver = &scheduler.inner.task_resolver;
    assert!(
        resolver
            .resolve(&an_execution_of_an_unknown_task())
            .is_none()
    );

    assert_eq!(
        *log.lock().unwrap(),
        [
            "given heard UNRESOLVED_TASK",
            "registry counted UNRESOLVED_TASK",
            "registered heard UNRESOLVED_TASK",
        ]
    );
}

#[tokio::test]
async fn without_a_registry_nothing_is_counted_and_nothing_breaks() {
    // Java's `StatsRegistry.NOOP`: the adapter is there, passing every event to a registry that
    // counts nothing
    let log = Arc::new(std::sync::Mutex::new(Vec::new()));
    let scheduler = offline(None)
        .add_scheduler_listener(Logged::new("given", &log))
        .build()
        .await
        .unwrap();

    let resolver = &scheduler.inner.task_resolver;
    assert!(
        resolver
            .resolve(&an_execution_of_an_unknown_task())
            .is_none()
    );
    let listeners = &scheduler.inner.scheduler_listeners;
    listeners.on_candidate_event(CandidateEventType::Executed);

    assert_eq!(*log.lock().unwrap(), ["given heard UNRESOLVED_TASK"]);
    assert!(format!("{listeners:?}").contains("StatsRegistryAdapter"));
}

// ----------------------------------------------------------------------------- start tasks

/// A start task that fails, one that panics, and one that counts.
enum Start {
    Fails,
    Panics,
    Counts(Arc<AtomicUsize>),
}

impl OnStartup for Start {
    fn on_startup<'a>(
        &'a self,
        _: &'a SchedulerClient,
        _: &'a dyn Clock,
    ) -> BoxFuture<'a, Result<(), Error>> {
        Box::pin(async move {
            match self {
                Start::Fails => Err(Error::illegal_argument("no start for you")),
                Start::Panics => panic!("a start that panics"),
                Start::Counts(runs) => {
                    runs.fetch_add(1, Ordering::SeqCst);
                    Ok(())
                }
            }
        })
    }
}

/// A scheduler built from its parts, with start tasks no builder could take.
async fn offline_scheduler(
    on_startup: Vec<Arc<dyn OnStartup>>,
    listeners: Vec<Arc<dyn SchedulerListener>>,
) -> Scheduler {
    let clock: Arc<dyn Clock> = Arc::new(SettableClock::at(noon()));
    let registered = Arc::new(Registered::default());
    let mut resolver_listeners = listeners.clone();
    resolver_listeners.push(registered.clone());
    let task_resolver = Arc::new(
        TaskResolver::new(
            SchedulerListeners::new(resolver_listeners),
            clock.clone(),
            Vec::new(),
        )
        .unwrap(),
    );
    let repository =
        JdbcTaskRepository::builder(Arc::new(NoDatabase(None)), task_resolver.clone(), "offline")
            .customization(JdbcCustomization::POSTGRESQL)
            .build()
            .await
            .unwrap();
    Scheduler::new(Parts {
        clock,
        task_repository: Arc::new(repository),
        task_resolver,
        threadpool_size: 2,
        polling_interval: Duration::from_secs(10),
        heartbeat_interval: Duration::from_secs(300),
        missed_heartbeats_limit: 6,
        scheduler_listeners: listeners,
        registered,
        execution_interceptors: Vec::new(),
        polling_strategy_config: PollingStrategyConfig::DEFAULT_FETCH,
        delete_unresolved_after: Duration::from_secs(3600),
        shutdown_max_wait: Duration::from_secs(1),
        log_level: LogLevel::Warn,
        log_stack_trace: true,
        on_startup,
        serializer: Arc::new(JsonSerializer),
        enable_immediate_execution: false,
        direct_execution: false,
    })
    .unwrap()
}

#[tokio::test]
async fn start_tasks_run_each_on_their_own() {
    // Java's executeOnStartup: one that fails is logged and the others still run
    let (logs, _guard) = Logs::capture();
    let runs = Arc::new(AtomicUsize::new(0));
    let listener = Arc::new(RecordingListener::default());
    let scheduler = offline_scheduler(
        vec![
            Arc::new(Start::Fails),
            Arc::new(Start::Panics),
            Arc::new(Start::Counts(runs.clone())),
        ],
        vec![listener.clone()],
    )
    .await;
    scheduler.execute_on_startup().await;
    assert_eq!(runs.load(Ordering::SeqCst), 1);
    assert_eq!(listener.count(SchedulerEventType::UnexpectedError), 2);
    let text = logs.text();
    assert!(text.contains(
        "Unexpected error while executing OnStartup tasks. Continuing. ('no start for you')"
    ));
    assert!(text.contains(
        "Unexpected error while executing OnStartup tasks. Continuing. (panic: 'a start that \
         panics')"
    ));
}

#[tokio::test]
async fn a_scheduler_never_started_stops_at_once_and_will_not_start_after() {
    let (logs, _guard) = Logs::capture();
    let runs = Arc::new(AtomicUsize::new(0));
    let scheduler =
        offline_scheduler(vec![Arc::new(Start::Counts(runs.clone()))], Vec::new()).await;
    tokio::time::timeout(Duration::from_secs(2), scheduler.stop())
        .await
        .unwrap();
    assert!(scheduler.scheduler_state().is_shutting_down());
    scheduler.start().await;
    assert_eq!(
        runs.load(Ordering::SeqCst),
        0,
        "a start after the stop did something"
    );
    assert!(!scheduler.scheduler_state().is_started());
    assert!(
        logs.text()
            .contains("Multiple calls to 'start()', or one after 'stop()'. Ignored.")
    );
}

/// Writes down which listener heard an event, in order.
struct Named(&'static str, Arc<Mutex<Vec<&'static str>>>);

impl SchedulerListener for Named {
    fn on_scheduler_event(&self, _: SchedulerEventType) {
        self.1.lock().unwrap().push(self.0);
    }
}

/// Panics on every event.
struct Panicking;

impl SchedulerListener for Panicking {
    fn on_scheduler_event(&self, _: SchedulerEventType) {
        panic!("a listener that panics");
    }
}

#[tokio::test]
async fn listeners_registered_later_hear_after_the_builder_s_in_the_order_given() {
    let heard = Arc::new(Mutex::new(Vec::new()));
    let given: Arc<dyn SchedulerListener> = Arc::new(Named("given", heard.clone()));
    let scheduler = offline_scheduler(Vec::new(), vec![given]).await;
    scheduler.register_scheduler_listener(Arc::new(Named("first", heard.clone())));
    scheduler.register_scheduler_listener(Arc::new(Panicking));
    scheduler.register_scheduler_listener(Arc::new(Named("second", heard.clone())));
    // what the scheduler's parts share, as the executor and the client hold it
    let shared = scheduler.inner.scheduler_listeners.clone();
    shared.on_scheduler_event(SchedulerEventType::RanExecuteDue);
    assert_eq!(
        *heard.lock().unwrap(),
        ["given", "first", "second"],
        "one that panics does not stop the rest"
    );
}

#[tokio::test]
async fn the_trigger_ratio_is_java_s() {
    assert_eq!(TRIGGER_NEXT_BATCH_WHEN_AVAILABLE_THREADS_RATIO, 0.5);
}
