//! The executor's tests: ekbatan-py's test_executor.py (the executor, running a picked execution,
//! the failure logger's use) and Java's ExceptionUtilsTest; then what Rust adds. Executions run
//! for real, against a recording repository.

use std::sync::atomic::AtomicBool;

use chrono::{TimeDelta, TimeZone, Utc};
use futures_util::future::BoxFuture;

use super::*;
use crate::clock::SettableClock;
use crate::event::tests::RecordingListener;
use crate::logging::LogLevel;
use crate::repository::recording::{Call, RecordingRepository};
use crate::serializer::JsonSerializer;
use crate::state::SettableSchedulerState;
use crate::task::handler::{CompletionHandler, HandlerFuture, OnCompleteRemove, handler_fn};
use crate::task::helper::Tasks;
use crate::task::{ExecutionResult, TaskResult};
use crate::test_support::Logs;

fn now() -> Instant {
    Utc.with_ymd_and_hms(2026, 1, 1, 12, 0, 0).unwrap()
}

fn heartbeat_config() -> HeartbeatConfig {
    HeartbeatConfig::new(Duration::from_secs(60), 4, Duration::from_secs(240))
}

/// The pieces a run is made of, recorded.
struct Fixture {
    dependencies: Arc<ExecutionDependencies>,
    repository: Arc<RecordingRepository>,
    listener: Arc<RecordingListener>,
}

impl Fixture {
    fn new(tasks: Vec<AnyTask>) -> Self {
        Self::with(tasks, Vec::new(), RecordingRepository::default())
    }

    fn with(
        tasks: Vec<AnyTask>,
        interceptors: Vec<Arc<dyn ExecutionInterceptor>>,
        repository: RecordingRepository,
    ) -> Self {
        Self::logging_failures(tasks, interceptors, repository, LogLevel::Warn, true)
    }

    fn logging_failures(
        tasks: Vec<AnyTask>,
        interceptors: Vec<Arc<dyn ExecutionInterceptor>>,
        repository: RecordingRepository,
        log_level: LogLevel,
        log_stack_trace: bool,
    ) -> Self {
        let repository = Arc::new(repository);
        let listener = Arc::new(RecordingListener::default());
        let clock = Arc::new(SettableClock::at(now()));
        let listeners = Arc::new(SchedulerListeners::new(vec![listener.clone()]));
        let resolver = TaskResolver::new((*listeners).clone(), clock.clone(), tasks).unwrap();
        let client = SchedulerClient::new(
            repository.clone(),
            Arc::new(JsonSerializer),
            (*listeners).clone(),
            clock.clone(),
        );
        let dependencies = Arc::new(ExecutionDependencies {
            executor: Executor::new(2, clock.clone()).unwrap(),
            task_repository: repository.clone(),
            scheduler_client: client,
            scheduler_listeners: listeners,
            execution_interceptors: interceptors,
            task_resolver: Arc::new(resolver),
            scheduler_state: Arc::new(SettableSchedulerState::new()),
            failure_logger: ConfigurableLogger::create(log_level, log_stack_trace),
            clock,
            heartbeat_config: heartbeat_config(),
            serializer: Arc::new(JsonSerializer),
        });
        Fixture {
            dependencies,
            repository,
            listener,
        }
    }

    /// Runs the picked execution of `task`'s instance `an-id`, its data stored as `data`.
    async fn run(&self, task: &str, data: TaskData) -> Execution {
        let picked = picked(task, data);
        ExecutePicked::new(self.dependencies.clone(), picked.clone())
            .run()
            .await;
        picked
    }

    fn calls(&self) -> Vec<Call> {
        self.repository.calls()
    }

    fn rescheduled_to(&self) -> Instant {
        match self.calls().as_slice() {
            [Call::Reschedule(_, update)] => update.execution_time,
            calls => panic!("expected one reschedule, got {calls:?}"),
        }
    }
}

/// A picked execution of `task`'s instance `an-id`.
fn picked(task: &str, data: TaskData) -> Execution {
    Execution::new(now(), TaskInstance::new(task, "an-id", data))
        .update_to_picked("scheduler1", now())
}

fn bytes(json: &str) -> TaskData {
    Some(json.as_bytes().to_vec())
}

fn one_time(name: &str) -> AnyTask {
    AnyTask::of(Tasks::one_time(name).execute(|_, _| async { TaskResult::Ok(()) }))
}

fn failing(name: &str) -> AnyTask {
    AnyTask::of(Tasks::one_time(name).execute(|_, _| async { TaskResult::Err("boom".into()) }))
}

fn panicking(name: &str) -> AnyTask {
    AnyTask::of(Tasks::one_time(name).execute(|_, _| async {
        panic!("boom");
        #[allow(unreachable_code)]
        TaskResult::Ok(())
    }))
}

/// Records `before`, proceeds, records `after`.
struct Around(Arc<Mutex<Vec<&'static str>>>);

impl ExecutionInterceptor for Around {
    fn execute<'a>(
        &'a self,
        task_instance: TaskInstance<TaskData>,
        execution_context: ExecutionContext,
        chain: ExecutionChain<'a>,
    ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>> {
        Box::pin(async move {
            self.0.lock().unwrap().push("before");
            let result = chain.proceed(task_instance, execution_context).await;
            self.0.lock().unwrap().push("after");
            result
        })
    }
}

/// Answers for the task without running it.
struct Instead(fn() -> TaskResult<AnyCompletionHandler>);

impl ExecutionInterceptor for Instead {
    fn execute<'a>(
        &'a self,
        _: TaskInstance<TaskData>,
        _: ExecutionContext,
        _: ExecutionChain<'a>,
    ) -> BoxFuture<'a, TaskResult<AnyCompletionHandler>> {
        let answer = self.0;
        Box::pin(async move { answer() })
    }
}

/// A completion handler that panics.
struct PanickingCompletion;

impl CompletionHandler<()> for PanickingCompletion {
    fn complete<'a>(
        &'a self,
        _: &'a ExecutionComplete,
        _: &'a ExecutionOperations<()>,
    ) -> HandlerFuture<'a> {
        Box::pin(async { panic!("the handler broke") })
    }
}

// ------------------------------------------------------------------- running a picked execution

#[tokio::test]
async fn a_one_time_task_runs_and_its_row_is_removed() {
    let ran = Arc::new(AtomicBool::new(false));
    let seen = ran.clone();
    let task = Tasks::one_time("a-task").execute(move |_, _| {
        seen.store(true, Ordering::SeqCst);
        async { TaskResult::Ok(()) }
    });
    let fixture = Fixture::new(vec![AnyTask::of(task)]);
    let picked = fixture.run("a-task", None).await;
    assert!(ran.load(Ordering::SeqCst));
    assert_eq!(fixture.calls(), [Call::Remove(picked)]);
}

#[tokio::test]
async fn the_completion_event_says_it_succeeded() {
    let fixture = Fixture::new(vec![one_time("a-task")]);
    fixture.run("a-task", None).await;
    let listener = &fixture.listener;
    assert_eq!(listener.candidate_count(CandidateEventType::Executed), 1);
    assert_eq!(*listener.started.lock().unwrap(), ["a-task_an-id"]);
    assert_eq!(
        listener.completed(),
        [("a-task_an-id".to_owned(), ExecutionResult::Ok)]
    );
    assert_eq!(listener.count(SchedulerEventType::UnexpectedError), 0);
}

#[tokio::test]
async fn a_body_that_fails_becomes_a_failure_not_a_crash() {
    let (logs, _guard) = Logs::capture();
    let fixture = Fixture::new(vec![failing("a-task")]);
    fixture.run("a-task", None).await;
    // the one-time task's failure handler retries in five minutes
    assert_eq!(fixture.rescheduled_to(), now() + TimeDelta::minutes(5));
    assert_eq!(
        fixture.listener.completed(),
        [("a-task_an-id".to_owned(), ExecutionResult::Failed)]
    );
    let text = logs.text();
    assert!(
        text.contains(
            " WARN db_scheduler::scheduler: Unhandled exception 'boom' during execution of task \
             with name 'a-task'. Treating as failure.\nboom"
        ),
        "{text}"
    );
}

#[tokio::test]
async fn a_body_that_panics_is_a_failure_too() {
    let (logs, _guard) = Logs::capture();
    let fixture = Fixture::new(vec![panicking("a-task")]);
    fixture.run("a-task", None).await;
    assert_eq!(fixture.rescheduled_to(), now() + TimeDelta::minutes(5));
    assert_eq!(
        fixture.listener.completed(),
        [("a-task_an-id".to_owned(), ExecutionResult::Failed)]
    );
    assert!(
        logs.text().contains(
            "Error panic: 'boom' during execution of task with name 'a-task'. Treating as failure."
        ),
        "{}",
        logs.text()
    );
}

#[tokio::test]
async fn the_failure_handler_sees_why_the_run_failed() {
    let causes = Arc::new(Mutex::new(Vec::new()));
    let seen = causes.clone();
    let task = Tasks::one_time("a-task")
        .on_failure(handler_fn(move |complete, _| {
            let cause = complete.cause().map(ToString::to_string);
            seen.lock().unwrap().push(cause);
            Box::pin(async { Ok(()) })
        }))
        .execute(|_, _| async {
            panic!("boom");
            #[allow(unreachable_code)]
            TaskResult::Ok(())
        });
    let fixture = Fixture::new(vec![AnyTask::of(task)]);
    fixture.run("a-task", None).await;
    assert_eq!(*causes.lock().unwrap(), [Some("panicked: boom".to_owned())]);
}

#[tokio::test]
async fn an_unresolvable_task_is_reported_rather_than_run() {
    let (logs, _guard) = Logs::capture();
    let fixture = Fixture::new(vec![one_time("a-task")]);
    fixture.run("unknown", None).await;
    assert!(fixture.calls().is_empty());
    let listener = &fixture.listener;
    assert_eq!(listener.count(SchedulerEventType::UnexpectedError), 1);
    // it was counted as run, and started, before its task was looked for, as in Java
    assert_eq!(listener.candidate_count(CandidateEventType::Executed), 1);
    assert_eq!(listener.started.lock().unwrap().len(), 1);
    assert!(listener.completed().is_empty());
    assert!(logs.text().contains(
        "ERROR db_scheduler::executor: Failed to find implementation for task with name \
         'unknown'. Should have been excluded in JdbcRepository."
    ));
}

#[tokio::test]
async fn a_completion_handler_that_fails_leaves_the_row_picked() {
    let (logs, _guard) = Logs::capture();
    let fixture = Fixture::with(
        vec![one_time("a-task")],
        Vec::new(),
        RecordingRepository::failing("the database is down"),
    );
    let picked = fixture.run("a-task", None).await;
    let listener = &fixture.listener;
    assert_eq!(
        listener.count(SchedulerEventType::CompletionHandlerError),
        1
    );
    assert_eq!(listener.count(SchedulerEventType::UnexpectedError), 1);
    // still told that it completed, and how
    assert_eq!(
        listener.completed(),
        [("a-task_an-id".to_owned(), ExecutionResult::Ok)]
    );
    assert!(logs.text().contains(&format!(
        "Failed while completing execution {picked}, because 'the database is down'. Execution \
         will likely remain scheduled and locked/picked. The execution should be detected as \
         dead after a while, and handled according to the tasks DeadExecutionHandler."
    )));
}

#[tokio::test]
async fn a_failure_handler_that_fails_is_reported_too() {
    let (logs, _guard) = Logs::capture();
    let fixture = Fixture::with(
        vec![failing("a-task")],
        Vec::new(),
        RecordingRepository::failing("the database is down"),
    );
    fixture.run("a-task", None).await;
    let listener = &fixture.listener;
    assert_eq!(listener.count(SchedulerEventType::FailureHandlerError), 1);
    assert_eq!(listener.count(SchedulerEventType::UnexpectedError), 1);
    assert_eq!(
        listener.count(SchedulerEventType::CompletionHandlerError),
        0
    );
    assert_eq!(
        listener.completed(),
        [("a-task_an-id".to_owned(), ExecutionResult::Failed)]
    );
    let text = logs.text();
    // Java's message names the run's failure; the handler's own follows
    assert!(
        text.contains(", because 'boom'. Execution will likely remain"),
        "{text}"
    );
    assert!(
        text.contains("(The failure handler failed with 'the database is down'.)"),
        "{text}"
    );
}

#[tokio::test]
async fn a_completion_handler_that_panics_is_reported() {
    let (logs, _guard) = Logs::capture();
    let task = Tasks::custom::<()>("a-task").execute(|_, _| async {
        TaskResult::Ok(Box::new(PanickingCompletion) as Box<dyn CompletionHandler<()>>)
    });
    let fixture = Fixture::new(vec![AnyTask::of(task)]);
    fixture.run("a-task", None).await;
    let listener = &fixture.listener;
    assert_eq!(
        listener.count(SchedulerEventType::CompletionHandlerError),
        1
    );
    assert!(logs.text().contains("because panic: 'the handler broke'"));
}

#[tokio::test]
async fn interceptors_wrap_the_body() {
    let order = Arc::new(Mutex::new(Vec::new()));
    let body_order = order.clone();
    let task = Tasks::one_time("a-task").execute(move |_, _| {
        body_order.lock().unwrap().push("body");
        async { TaskResult::Ok(()) }
    });
    let fixture = Fixture::with(
        vec![AnyTask::of(task)],
        vec![Arc::new(Around(order.clone()))],
        RecordingRepository::default(),
    );
    fixture.run("a-task", None).await;
    assert_eq!(*order.lock().unwrap(), ["before", "body", "after"]);
}

#[tokio::test]
async fn an_interceptor_that_does_not_proceed_decides_what_happens() {
    let task = Tasks::one_time("a-task").execute(|_, _| async {
        panic!("should not run");
        #[allow(unreachable_code)]
        TaskResult::Ok(())
    });
    let fixture = Fixture::with(
        vec![AnyTask::of(task)],
        vec![Arc::new(Instead(|| Ok(AnyCompletionHandler::remove())))],
        RecordingRepository::default(),
    );
    let picked = fixture.run("a-task", None).await;
    assert_eq!(fixture.calls(), [Call::Remove(picked)]);
}

#[tokio::test]
async fn an_interceptor_can_fail_the_run() {
    let fixture = Fixture::with(
        vec![one_time("a-task")],
        vec![Arc::new(Instead(|| Err("not today".into())))],
        RecordingRepository::default(),
    );
    fixture.run("a-task", None).await;
    assert_eq!(fixture.rescheduled_to(), now() + TimeDelta::minutes(5));
}

#[tokio::test]
async fn a_completion_handler_for_another_data_type_is_a_completion_error() {
    let (logs, _guard) = Logs::capture();
    let fixture = Fixture::with(
        vec![one_time("a-task")],
        vec![Arc::new(Instead(|| {
            Ok(AnyCompletionHandler::of::<i32>(Box::new(OnCompleteRemove)))
        }))],
        RecordingRepository::default(),
    );
    fixture.run("a-task", None).await;
    assert!(fixture.calls().is_empty());
    let listener = &fixture.listener;
    assert_eq!(
        listener.count(SchedulerEventType::CompletionHandlerError),
        1
    );
    assert!(logs.text().contains(
        "because 'The completion handler returned for task 'a-task' is for data of type i32, \
         but the task's data is of type ()'"
    ));
}

#[tokio::test]
async fn the_data_reaches_the_body() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let saw = seen.clone();
    let task = Tasks::one_time_with_data::<String>("texts").execute(move |instance, _| {
        saw.lock().unwrap().push(instance.data().clone());
        async { TaskResult::Ok(()) }
    });
    let fixture = Fixture::new(vec![AnyTask::of(task)]);
    fixture.run("texts", bytes("\"hello\"")).await;
    assert_eq!(*seen.lock().unwrap(), ["hello"]);
}

#[tokio::test]
async fn data_that_cannot_be_read_as_the_task_s_type_fails_the_run() {
    let (logs, _guard) = Logs::capture();
    let task =
        Tasks::one_time_with_data::<String>("texts").execute(|_, _| async { TaskResult::Ok(()) });
    let fixture = Fixture::new(vec![AnyTask::of(task)]);
    fixture.run("texts", bytes("5")).await;
    assert_eq!(fixture.rescheduled_to(), now() + TimeDelta::minutes(5));
    assert!(
        logs.text().contains(
            "Unhandled exception 'Failed to deserialize task data into alloc::string::String"
        ),
        "{}",
        logs.text()
    );
}

#[tokio::test]
async fn the_context_carries_the_scheduler_state_and_the_running_execution() {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let saw = seen.clone();
    let task = Tasks::one_time("a-task").execute(move |_, context: ExecutionContext| {
        saw.lock().unwrap().push((
            context.scheduler_state().is_shutting_down(),
            context.execution().clone(),
            context.currently_executing().execution().clone(),
            context.scheduler_client().clock().now(),
        ));
        async { TaskResult::Ok(()) }
    });
    let fixture = Fixture::new(vec![AnyTask::of(task)]);
    let picked = fixture.run("a-task", None).await;
    assert_eq!(
        *seen.lock().unwrap(),
        [(false, picked.clone(), picked, now())]
    );
}

#[tokio::test]
async fn it_is_tracked_while_it_runs() {
    let during = Arc::new(Mutex::new(Vec::new()));
    let shared: Arc<Mutex<Option<Arc<Executor>>>> = Arc::new(Mutex::new(None));
    let (executor_seen, saw) = (shared.clone(), during.clone());
    let task = Tasks::one_time("a-task").execute(move |_, _| {
        let executor = executor_seen.lock().unwrap().clone().unwrap();
        let running: Vec<String> = executor
            .currently_executing()
            .iter()
            .map(|running| running.task_instance().task_and_instance())
            .collect();
        saw.lock().unwrap().push(running);
        async { TaskResult::Ok(()) }
    });
    let fixture = Fixture::new(vec![AnyTask::of(task)]);
    *shared.lock().unwrap() = Some(fixture.dependencies.executor.clone());
    fixture.run("a-task", None).await;
    assert_eq!(*during.lock().unwrap(), [["a-task_an-id"]]);
    assert!(
        fixture
            .dependencies
            .executor
            .currently_executing()
            .is_empty()
    );
}

#[tokio::test]
async fn the_failure_logger_logs_at_its_level_or_not_at_all() {
    // ekbatan-py's test_it_logs_at_the_level_it_was_given, test_off_says_nothing and
    // test_the_stack_trace_is_optional, through a run
    for (level, stack_trace, shown) in [
        (LogLevel::Error, false, Some("ERROR")),
        (LogLevel::Info, true, Some(" INFO")),
        (LogLevel::Off, true, None),
    ] {
        let fixture = Fixture::logging_failures(
            vec![failing("a-task")],
            Vec::new(),
            RecordingRepository::default(),
            level,
            stack_trace,
        );
        let (logs, _guard) = Logs::capture();
        fixture.run("a-task", None).await;
        let text = logs.text();
        let line = "db_scheduler::scheduler: Unhandled exception 'boom'";
        match shown {
            Some(shown) => assert!(
                text.contains(&format!("{shown} {line}")),
                "{level:?}: {text}"
            ),
            None => assert!(!text.contains(line), "{text}"),
        }
        assert_eq!(
            text.contains("Treating as failure.\nboom"),
            shown.is_some() && stack_trace,
            "{level:?}: {text}"
        );
    }
}

// ------------------------------------------------------------------------------ the executor

#[tokio::test]
async fn it_runs_what_it_is_given_and_then_the_callback() {
    let executor = Executor::new(2, Arc::new(SettableClock::at(now()))).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let (work_order, done_order) = (order.clone(), order.clone());
    executor
        .add_to_queue(
            async move { work_order.lock().unwrap().push("work") },
            move || done_order.lock().unwrap().push("after"),
        )
        .unwrap();
    assert!(executor.await_termination(Duration::from_secs(5)).await);
    assert_eq!(*order.lock().unwrap(), ["work", "after"]);
}

#[tokio::test]
async fn the_callback_runs_even_when_the_work_panics() {
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    let called = Arc::new(AtomicBool::new(false));
    let seen = called.clone();
    executor
        .add_to_queue(async { panic!("the work broke") }, move || {
            seen.store(true, Ordering::SeqCst)
        })
        .unwrap();
    assert!(executor.await_termination(Duration::from_secs(5)).await);
    assert!(called.load(Ordering::SeqCst));
    assert_eq!(executor.number_in_queue_or_processing(), 0);
}

#[tokio::test]
async fn a_callback_that_panics_is_logged_and_the_executor_goes_on() {
    let (logs, _guard) = Logs::capture();
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    executor
        .add_to_queue(async {}, || panic!("the callback broke"))
        .unwrap();
    assert!(executor.await_termination(Duration::from_secs(5)).await);
    let ran = Arc::new(AtomicBool::new(false));
    let seen = ran.clone();
    executor
        .add_to_queue(async move { seen.store(true, Ordering::SeqCst) }, || {})
        .unwrap();
    assert!(executor.await_termination(Duration::from_secs(5)).await);
    assert!(ran.load(Ordering::SeqCst));
    assert!(logs.text().contains(
        "Unhandled exception after an execution. Will keep running. (panicked: the callback \
         broke)"
    ));
}

#[tokio::test]
async fn the_in_flight_count_is_decremented_before_the_callback() {
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    let seen = Arc::new(Mutex::new(None));
    let (counted, record) = (executor.clone(), seen.clone());
    executor
        .add_to_queue(async {}, move || {
            *record.lock().unwrap() = Some(counted.number_in_queue_or_processing())
        })
        .unwrap();
    assert!(executor.await_termination(Duration::from_secs(5)).await);
    assert_eq!(*seen.lock().unwrap(), Some(0));
}

#[tokio::test]
async fn at_most_threads_run_at_once_and_the_rest_wait_their_turn() {
    let executor = Executor::new(2, Arc::new(SettableClock::at(now()))).unwrap();
    let running = Arc::new(AtomicUsize::new(0));
    let most = Arc::new(AtomicUsize::new(0));
    let gate = Arc::new(tokio::sync::Semaphore::new(0));
    for _ in 0..5 {
        let (running, most, gate) = (running.clone(), most.clone(), gate.clone());
        executor
            .add_to_queue(
                async move {
                    let now_running = running.fetch_add(1, Ordering::SeqCst) + 1;
                    most.fetch_max(now_running, Ordering::SeqCst);
                    gate.acquire().await.unwrap().forget();
                    running.fetch_sub(1, Ordering::SeqCst);
                },
                || {},
            )
            .unwrap();
    }
    assert_eq!(executor.number_in_queue_or_processing(), 5);
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert_eq!(running.load(Ordering::SeqCst), 2);
    gate.add_permits(5);
    assert!(executor.await_termination(Duration::from_secs(5)).await);
    assert_eq!(most.load(Ordering::SeqCst), 2);
    assert_eq!(executor.number_in_queue_or_processing(), 0);
}

#[test]
fn it_tracks_what_is_currently_executing() {
    let clock = Arc::new(SettableClock::at(now()));
    let executor = Executor::new(1, clock.clone()).unwrap();
    let running = Arc::new(CurrentlyExecuting::new(
        picked("a-task", None),
        clock,
        heartbeat_config(),
    ));
    let first = executor.add_currently_processing(running.clone());
    let second = executor.add_currently_processing(running);
    assert_ne!(first, second);
    assert_eq!(executor.currently_executing().len(), 2);
    executor.remove_currently_processing(first);
    executor.remove_currently_processing(second);
    assert!(executor.currently_executing().is_empty());
}

#[test]
fn removing_something_untracked_is_logged_not_raised() {
    let (logs, _guard) = Logs::capture();
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    executor.remove_currently_processing(42);
    assert!(logs.text().contains(
        "Released execution was not found in collection of executions currently being \
         processed. Should never happen. Execution-id: 42"
    ));
}

#[test]
fn the_executor_needs_a_thread() {
    let refused = Executor::new(0, Arc::new(SettableClock::at(now())));
    assert!(matches!(refused, Err(Error::IllegalArgument(_))));
}

#[tokio::test]
async fn stopping_lets_running_work_finish() {
    let (logs, _guard) = Logs::capture();
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    let finished = Arc::new(AtomicBool::new(false));
    let seen = finished.clone();
    executor
        .add_to_queue(
            async move {
                tokio::time::sleep(Duration::from_millis(50)).await;
                seen.store(true, Ordering::SeqCst);
            },
            || {},
        )
        .unwrap();
    executor.stop(Duration::from_secs(5)).await;
    assert!(finished.load(Ordering::SeqCst));
    let text = logs.text();
    assert!(text.contains("Letting running executions finish. Will wait up to 2xPT5S."));
    assert!(text.contains("Scheduler stopped."));
    assert!(!text.contains("Interrupting"));
}

#[tokio::test]
async fn work_handed_over_once_stopping_is_refused() {
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    executor.stop(Duration::from_millis(10)).await;
    let refused = executor.add_to_queue(async {}, || {});
    assert!(matches!(refused, Err(Error::IllegalState(_))));
    assert_eq!(executor.number_in_queue_or_processing(), 0);
}

#[tokio::test]
async fn stopping_cancels_what_takes_too_long() {
    let (logs, _guard) = Logs::capture();
    let clock = Arc::new(SettableClock::at(now()));
    let executor = Executor::new(1, clock.clone()).unwrap();
    let after = Arc::new(AtomicBool::new(false));
    let seen = after.clone();
    let tracked = executor.clone();
    let running = Arc::new(CurrentlyExecuting::new(
        picked("a-task", None),
        clock,
        heartbeat_config(),
    ));
    executor
        .add_to_queue(
            async move {
                let id = tracked.add_currently_processing(running);
                let _release = Release {
                    executor: &tracked,
                    execution_id: id,
                };
                std::future::pending::<()>().await;
            },
            move || seen.store(true, Ordering::SeqCst),
        )
        .unwrap();
    tokio::task::yield_now().await;
    executor.stop(Duration::from_millis(50)).await;
    // cancelled: its callback ran and it is no longer counted as running
    assert!(after.load(Ordering::SeqCst));
    assert!(executor.currently_executing().is_empty());
    let text = logs.text();
    assert!(text.contains("Interrupting executor service threads for shutdown."));
    assert!(text.contains("Scheduler stopped."));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn what_cannot_be_cancelled_is_named_when_the_stop_gives_up() {
    let (logs, _guard) = Logs::capture();
    let clock = Arc::new(SettableClock::at(now()));
    let executor = Executor::new(1, clock.clone()).unwrap();
    let tracked = executor.clone();
    let execution = picked("a-task", None);
    let running = Arc::new(CurrentlyExecuting::new(
        execution.clone(),
        clock,
        heartbeat_config(),
    ));
    let started = Arc::new(tokio::sync::Notify::new());
    let signal = started.clone();
    executor
        .add_to_queue(
            async move {
                let id = tracked.add_currently_processing(running);
                let _release = Release {
                    executor: &tracked,
                    execution_id: id,
                };
                signal.notify_one();
                // blocking, with no `.await` to be cancelled at
                std::thread::sleep(Duration::from_millis(400));
            },
            || {},
        )
        .unwrap();
    started.notified().await;
    executor.stop(Duration::from_millis(50)).await;
    let text = logs.text();
    assert!(
        text.contains(&format!(
            "Scheduler stopped, but some tasks did not complete. Was currently running the \
             following executions:\n{execution}"
        )),
        "{text}"
    );
    assert!(executor.await_termination(Duration::from_secs(5)).await);
}

#[tokio::test]
async fn a_stop_that_takes_longer_than_a_long_wait_suggests_checking_for_shutdown() {
    let (logs, _guard) = Logs::capture();
    let clock = Arc::new(SettableClock::at(now()));
    let executor = Executor::new(1, clock.clone()).unwrap();
    let ticking = clock.clone();
    executor
        .add_to_queue(
            async move {
                tokio::task::yield_now().await;
                // two minutes pass on the clock the executor reads
                ticking.tick(Duration::from_secs(120));
            },
            || {},
        )
        .unwrap();
    executor.stop(Duration::from_secs(90)).await;
    assert!(logs.text().contains(
        "Shutdown of the scheduler executor service took PT2M. Consider regularly checking for \
         'execution_context.scheduler_state().is_shutting_down()' in task execution-handler and \
         abort when scheduler is shutting down."
    ));
}

#[tokio::test]
async fn await_termination_says_whether_everything_finished() {
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    assert!(executor.await_termination(Duration::from_millis(1)).await);
    executor
        .add_to_queue(std::future::pending::<()>(), || {})
        .unwrap();
    assert!(!executor.await_termination(Duration::from_millis(20)).await);
    assert_eq!(executor.number_in_queue_or_processing(), 1);
    executor.stop(Duration::from_millis(10)).await;
    assert_eq!(executor.number_in_queue_or_processing(), 0);
}

#[tokio::test]
async fn queued_work_is_cancelled_with_the_rest_when_the_stop_gives_up() {
    // one thread, held by work that never ends: the work queued behind it never starts
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    let callbacks = Arc::new(AtomicUsize::new(0));
    let ran = Arc::new(AtomicBool::new(false));
    let counted = callbacks.clone();
    executor
        .add_to_queue(std::future::pending::<()>(), move || {
            counted.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();
    let (counted, seen) = (callbacks.clone(), ran.clone());
    executor
        .add_to_queue(
            async move { seen.store(true, Ordering::SeqCst) },
            move || {
                counted.fetch_add(1, Ordering::SeqCst);
            },
        )
        .unwrap();
    executor.stop(Duration::from_millis(20)).await;
    assert!(!ran.load(Ordering::SeqCst));
    // both counted done, and both callbacks ran (Java's dropped queue runs neither)
    assert_eq!(callbacks.load(Ordering::SeqCst), 2);
    assert_eq!(executor.number_in_queue_or_processing(), 0);
}

#[tokio::test]
async fn stopping_twice_is_harmless() {
    let (logs, _guard) = Logs::capture();
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    executor.add_to_queue(async {}, || {}).unwrap();
    executor.stop(Duration::from_secs(5)).await;
    executor.stop(Duration::from_secs(5)).await;
    let text = logs.text();
    assert_eq!(text.matches("Scheduler stopped.").count(), 2, "{text}");
    assert!(!text.contains("Interrupting"), "{text}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn two_stops_at_once_both_return() {
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    executor
        .add_to_queue(tokio::time::sleep(Duration::from_millis(30)), || {})
        .unwrap();
    let wait = Duration::from_secs(5);
    let both = async { tokio::join!(executor.stop(wait), executor.stop(wait)) };
    tokio::time::timeout(Duration::from_secs(5), both)
        .await
        .expect("both stops returned");
    assert_eq!(executor.number_in_queue_or_processing(), 0);
}

// ------------------------------------------------------------------------ currently executing

#[test]
fn a_running_execution_knows_how_long_it_has_run_and_its_heartbeats() {
    let clock = Arc::new(SettableClock::at(now()));
    let execution = picked("a-task", None);
    let running = CurrentlyExecuting::new(execution.clone(), clock.clone(), heartbeat_config());
    assert_eq!(running.execution(), &execution);
    assert_eq!(running.task_instance().task_and_instance(), "a-task_an-id");
    clock.tick(Duration::from_secs(90));
    assert_eq!(running.duration(), Duration::from_secs(90));
    assert!(running.heartbeat_state().has_stale_heartbeat());
    running.heartbeat(true, clock.now());
    assert!(!running.heartbeat_state().has_stale_heartbeat());
    running.heartbeat(false, clock.now());
    assert_eq!(running.heartbeat_state().failed_heartbeats(), 1);
    clock.set(now() - TimeDelta::seconds(5));
    assert_eq!(running.duration(), Duration::ZERO);
    assert_eq!(
        format!("{running:?}"),
        format!("CurrentlyExecuting{{execution={execution}}}")
    );
}

// ------------------------------------------------------- the manual scheduler's executor

/// Work that writes `name` when it runs, and a callback that writes `name done`.
fn note(
    executor: &Arc<Executor>,
    order: &Arc<Mutex<Vec<String>>>,
    name: &'static str,
) -> Result<(), Error> {
    let (work_order, done_order) = (order.clone(), order.clone());
    executor.add_to_queue(
        async move { work_order.lock().unwrap().push(name.to_owned()) },
        move || done_order.lock().unwrap().push(format!("{name} done")),
    )
}

#[tokio::test]
async fn a_direct_executor_holds_the_work_until_it_is_run_then_runs_it_in_order() {
    let executor = Executor::direct(2, Arc::new(SettableClock::at(now()))).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    for name in ["first", "second", "third"] {
        note(&executor, &order, name).unwrap();
    }
    for _ in 0..10 {
        tokio::task::yield_now().await;
    }
    assert!(order.lock().unwrap().is_empty(), "nothing runs by itself");
    assert_eq!(executor.number_in_queue_or_processing(), 3);
    executor.run_held_work().await;
    assert_eq!(
        *order.lock().unwrap(),
        [
            "first",
            "first done",
            "second",
            "second done",
            "third",
            "third done"
        ],
        "one after another, each callback before the next piece, as Java's runs them"
    );
    assert_eq!(executor.number_in_queue_or_processing(), 0);
    assert!(executor.is_direct());
}

#[tokio::test]
async fn held_work_runs_in_the_task_that_runs_it() {
    // in a task, as a test's own body is not one and has no id
    let (here, seen) = tokio::spawn(async {
        let executor = Executor::direct(1, Arc::new(SettableClock::at(now()))).unwrap();
        let seen = Arc::new(Mutex::new(None));
        let record = seen.clone();
        executor
            .add_to_queue(
                async move { *record.lock().unwrap() = tokio::task::try_id() },
                || {},
            )
            .unwrap();
        executor.run_held_work().await;
        let seen = *seen.lock().unwrap();
        (tokio::task::try_id(), seen)
    })
    .await
    .unwrap();
    assert!(here.is_some());
    assert_eq!(seen, here, "not in a task of its own");
}

#[tokio::test]
async fn a_held_piece_that_panics_is_logged_and_the_next_one_still_runs() {
    let (logs, _guard) = Logs::capture();
    let executor = Executor::direct(1, Arc::new(SettableClock::at(now()))).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let done_order = order.clone();
    executor
        .add_to_queue(async { panic!("the work broke") }, move || {
            done_order.lock().unwrap().push("broken done".to_owned())
        })
        .unwrap();
    note(&executor, &order, "next").unwrap();
    executor.run_held_work().await;
    assert_eq!(*order.lock().unwrap(), ["broken done", "next", "next done"]);
    assert_eq!(executor.number_in_queue_or_processing(), 0);
    assert!(logs.text().contains(
        "Unhandled exception in an execution. Will keep running. (panicked: the work broke)"
    ));
}

#[tokio::test]
async fn work_handed_over_while_held_work_runs_is_run_in_the_same_call() {
    let executor = Executor::direct(1, Arc::new(SettableClock::at(now()))).unwrap();
    let order = Arc::new(Mutex::new(Vec::new()));
    let (inner_executor, inner_order) = (executor.clone(), order.clone());
    executor
        .add_to_queue(
            async move {
                inner_order.lock().unwrap().push("outer".to_owned());
                note(&inner_executor, &inner_order, "inner").unwrap();
            },
            || {},
        )
        .unwrap();
    executor.run_held_work().await;
    assert_eq!(*order.lock().unwrap(), ["outer", "inner", "inner done"]);
}

#[tokio::test]
async fn a_direct_executor_takes_work_after_a_stop_as_java_s_does() {
    let (logs, _guard) = Logs::capture();
    let executor = Executor::direct(1, Arc::new(SettableClock::at(now()))).unwrap();
    executor.stop(Duration::ZERO).await;
    assert!(logs.text().contains("Scheduler stopped."));
    let order = Arc::new(Mutex::new(Vec::new()));
    note(&executor, &order, "after the stop").unwrap();
    executor.run_held_work().await;
    assert_eq!(
        *order.lock().unwrap(),
        ["after the stop", "after the stop done"]
    );
}

#[tokio::test]
async fn an_executor_that_runs_tasks_holds_nothing() {
    let executor = Executor::new(1, Arc::new(SettableClock::at(now()))).unwrap();
    assert!(!executor.is_direct());
    let order = Arc::new(Mutex::new(Vec::new()));
    note(&executor, &order, "spawned").unwrap();
    executor.run_held_work().await;
    assert!(executor.await_termination(Duration::from_secs(5)).await);
    assert_eq!(*order.lock().unwrap(), ["spawned", "spawned done"]);
    // and a stopped one still refuses work
    executor.stop(Duration::ZERO).await;
    assert!(matches!(
        note(&executor, &order, "refused"),
        Err(Error::IllegalState(_))
    ));
}

#[test]
fn a_direct_executor_needs_a_thread_too() {
    let refused = Executor::direct(0, Arc::new(SettableClock::at(now())));
    assert!(matches!(refused, Err(Error::IllegalArgument(_))));
}

// --------------------------------------------------------------------------------- describing

#[test]
fn an_error_is_described_by_its_message() {
    // Java's ExceptionUtilsTest.exceptionDescribedAsClassSimpleNameAndMessage: Rust cannot name
    // an error's type, so the message is what is left
    let error = std::io::Error::other("timed out");
    assert_eq!(describe(&error), "'timed out'");
}

#[test]
fn an_error_without_a_message_is_empty_quotes() {
    // Java's ExceptionUtilsTest.exceptionWithNoMessageDescribedAsItsClassSimpleName
    let error = Error::illegal_state("");
    assert_eq!(describe(&error), "''");
}

#[test]
fn a_panic_is_described_as_one_whatever_it_carried() {
    let text: Box<dyn Any + Send> = Box::new("boom");
    let owned: Box<dyn Any + Send> = Box::new(String::from("bang"));
    let other: Box<dyn Any + Send> = Box::new(42);
    assert_eq!(describe(&Panicked::from_payload(text)), "panic: 'boom'");
    assert_eq!(describe(&Panicked::from_payload(owned)), "panic: 'bang'");
    assert_eq!(
        Panicked::from_payload(other).to_string(),
        "panicked: Box<dyn Any>"
    );
}
