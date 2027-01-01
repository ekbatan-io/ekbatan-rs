//! Java's `ActionExecutorTracingTest`, ported. Each case keeps Java's name.
//!
//! Java mocks the transaction managers and installs an in-memory OpenTelemetry SDK. Here the
//! actions run on PostgreSQL, MySQL, MariaDB and SQLite with an in-memory SDK installed for the
//! whole process; a lock lets one database's run record spans at a time. Java's `Item` is the
//! example's `Wallet` (its name a three-letter currency), Java's shard A is GLOBAL and shard B is
//! MEXICO. Java's shard B fails its transaction; here the event persister fails inside MEXICO's
//! transaction, with an error or, for Java's `Error`, a panic. The panics the cases raise on
//! purpose are printed as they happen.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use ekbatan::action::{
    ActionPlan, ActionRegistry, EmittedEvent, EventPersister, ExecutionConfiguration, RetryConfig,
    RetryOn, SingleTableJsonEventPersister,
};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncTransaction};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Clock, Dialect, Error, Instant, ShardIdentifier, action, action_params};
use ekbatan_test_support::VirtualClock;
use futures_util::future::BoxFuture;
use opentelemetry::trace::Status;
use opentelemetry::{Value, global};
use opentelemetry_sdk::trace::{InMemorySpanExporter, SdkTracerProvider, SpanData};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{GLOBAL, MEXICO, start};

/// Java's shard A, which commits.
const SHARD_A: ShardIdentifier = GLOBAL;
/// Java's shard B, which fails.
const SHARD_B: ShardIdentifier = MEXICO;

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    run(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    run(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    run(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    run(Dialect::Sqlite).await;
}

/// The process's SDK, installed once: Java's `OpenTelemetryExtension`.
fn spans() -> &'static InMemorySpanExporter {
    static SPANS: OnceLock<InMemorySpanExporter> = OnceLock::new();
    SPANS.get_or_init(|| {
        let spans = InMemorySpanExporter::default();
        global::set_tracer_provider(
            SdkTracerProvider::builder()
                .with_simple_exporter(spans.clone())
                .build(),
        );
        spans
    })
}

/// One database's run at a time records spans.
static RECORDING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

async fn run(dialect: Dialect) {
    let spans = spans();
    let _alone = RECORDING.lock().await;
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let t = Test {
        registry: &registry,
        spans,
    };
    let say = |case: &str| println!("[{dialect:?}] {case}");

    t.successful_action_creates_execute_span_with_attributes()
        .await;
    say("successful_action_creates_execute_span_with_attributes");
    t.failed_action_records_error_on_execute_span().await;
    say("failed_action_records_error_on_execute_span");
    t.perform_span_is_child_of_execute_span().await;
    say("perform_span_is_child_of_execute_span");
    t.persist_span_is_child_of_execute_span().await;
    say("persist_span_is_child_of_execute_span");
    t.all_spans_share_same_trace_id().await;
    say("all_spans_share_same_trace_id");
    t.retry_records_events_and_count_on_action_span().await;
    say("retry_records_events_and_count_on_action_span");
    t.no_retry_records_zero_count().await;
    say("no_retry_records_zero_count");
    t.exhausted_retries_still_record_count_and_events().await;
    say("exhausted_retries_still_record_count_and_events");
    t.no_otel_sdk_does_not_affect_execution().await;
    say("no_otel_sdk_does_not_affect_execution");
    t.partial_cross_shard_failure_is_recorded_on_persist_span()
        .await;
    say("partial_cross_shard_failure_is_recorded_on_persist_span");
    t.partial_cross_shard_failure_is_recorded_even_when_the_shard_fails_with_an_error()
        .await;
    say("partial_cross_shard_failure_is_recorded_even_when_the_shard_fails_with_an_error");
    t.an_error_from_perform_is_recorded_on_the_perform_span()
        .await;
    say("an_error_from_perform_is_recorded_on_the_perform_span");
    t.failure_before_any_shard_commits_is_not_flagged_as_partial()
        .await;
    say("failure_before_any_shard_commits_is_not_flagged_as_partial");
}

// -- Java's test actions, on the example's wallet -------------------------------------------------

fn wallet(shard: ShardIdentifier, name: &str, clock: &VirtualClock) -> Result<Wallet, Error> {
    Wallet::create_wallet(shard, Uuid::new_v4(), name, Decimal::ONE, clock.instant()).build()
}

#[action_params]
struct CreateParams {
    name: String,
}

fn create(name: &str) -> CreateParams {
    CreateParams {
        name: name.to_owned(),
    }
}

/// Java's `CreateItemAction`.
struct CreateItemAction {
    clock: Arc<VirtualClock>,
}

#[action]
impl CreateItemAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &CreateParams) -> Result<Wallet, Error> {
        plan.add(wallet(SHARD_A, &params.name, &self.clock)?)
    }
}

#[action_params]
struct FailingParams {
    fail_until_attempt: u32,
}

/// Java's `FailingItemAction`: stale until the attempt given, then adds "REC" (Java's
/// "recovered").
struct FailingItemAction {
    clock: Arc<VirtualClock>,
    attempts: Arc<AtomicU32>,
}

#[action]
impl FailingItemAction {
    async fn perform(
        &self,
        plan: &mut ActionPlan,
        params: &FailingParams,
    ) -> Result<Wallet, Error> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        if attempt <= params.fail_until_attempt {
            return Err(Error::StaleRecord {
                table: "wallets".to_owned(),
                id: "stale".to_owned(),
                version: 1,
            });
        }
        plan.add(wallet(SHARD_A, "REC", &self.clock)?)
    }
}

#[action_params]
struct NoParams {}

/// Java's `AlwaysFailingAction`: Java's `IllegalArgumentException` is `Error::Invalid`.
struct AlwaysFailingAction;

#[action]
impl AlwaysFailingAction {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        Err(Error::Invalid("always fails".to_owned()))
    }
}

/// Java's `CreateOnBothShardsAction`: shard A's wallet staged first, so A commits before B.
struct CreateOnBothShardsAction {
    clock: Arc<VirtualClock>,
}

#[action]
impl CreateOnBothShardsAction {
    async fn perform(&self, plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        plan.add(wallet(SHARD_A, "AAA", &self.clock)?)?;
        plan.add(wallet(SHARD_B, "BBB", &self.clock)?)?;
        Ok(())
    }
}

/// Java's `ErrorThrowingAction`: dies inside `perform`, Java's `Error` being a panic.
struct ErrorThrowingAction;

#[action]
impl ErrorThrowingAction {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        panic!("perform exploded")
    }
}

/// Java's `CreateOnShardBAction`.
struct CreateOnShardBAction {
    clock: Arc<VirtualClock>,
}

#[action]
impl CreateOnShardBAction {
    async fn perform(&self, plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        plan.add(wallet(SHARD_B, "BBB", &self.clock)?)?;
        Ok(())
    }
}

/// How shard B fails: Java's two-shard executor.
#[derive(Clone, Copy, PartialEq)]
enum ShardB {
    Commits,
    /// Java's `IllegalStateException("shard B unavailable")`: not retried by default.
    FailsWithAnException,
    /// Java's `NoClassDefFoundError`.
    FailsWithAnError,
}

/// The event log, failing inside shard B's transaction as told.
struct EventLog {
    shard_b: ShardB,
    rows: SingleTableJsonEventPersister,
}

impl EventPersister for EventLog {
    fn persist_action_events<'a>(
        &'a self,
        tx: &'a mut AsyncTransaction,
        namespace: &'a str,
        action_name: &'a str,
        started_date: Instant,
        completion_date: Instant,
        action_params: &'a str,
        model_events: &'a [EmittedEvent<'a>],
        shard: ShardIdentifier,
        action_event_id: Uuid,
    ) -> BoxFuture<'a, Result<(), Error>> {
        if shard == SHARD_B {
            match self.shard_b {
                ShardB::Commits => {}
                ShardB::FailsWithAnException => {
                    return Box::pin(async {
                        Err(Error::Unexpected("shard B unavailable".to_owned()))
                    });
                }
                ShardB::FailsWithAnError => panic!("com/example/OptionalDep"),
            }
        }
        self.rows.persist_action_events(
            tx,
            namespace,
            action_name,
            started_date,
            completion_date,
            action_params,
            model_events,
            shard,
            action_event_id,
        )
    }
}

struct App {
    executor: Arc<AsyncActionExecutor>,
    attempts: Arc<AtomicU32>,
}

struct Test<'a> {
    registry: &'a AsyncDatabaseRegistry,
    spans: &'static InMemorySpanExporter,
}

fn attribute<'a>(span: &'a SpanData, key: &str) -> Option<&'a Value> {
    span.attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| &kv.value)
}

fn text(span: &SpanData, key: &str) -> Option<String> {
    attribute(span, key).map(|v| v.as_str().into_owned())
}

fn retry_events(span: &SpanData) -> Vec<&opentelemetry::trace::Event> {
    span.events.iter().filter(|e| e.name == "retry").collect()
}

fn event_attribute(event: &opentelemetry::trace::Event, key: &str) -> Option<Value> {
    event
        .attributes
        .iter()
        .find(|kv| kv.key.as_str() == key)
        .map(|kv| kv.value.clone())
}

fn is_error(span: &SpanData) -> bool {
    matches!(span.status, Status::Error { .. })
}

impl Test<'_> {
    /// Java's `buildExecutor` and `buildTwoShardExecutor`: the wallet repository over both
    /// shards, shard B failing as told. Spans recorded so far are dropped.
    fn app(&self, shard_b: ShardB) -> App {
        let clock = Arc::new(VirtualClock::new());
        let attempts = Arc::new(AtomicU32::new(0));
        let executor = AsyncActionExecutor::builder()
            .namespace("test.namespace")
            .database_registry(self.registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(CreateItemAction {
                        clock: clock.clone(),
                    })
                    .with_action(FailingItemAction {
                        clock: clock.clone(),
                        attempts: attempts.clone(),
                    })
                    .with_action(AlwaysFailingAction)
                    .with_action(CreateOnBothShardsAction {
                        clock: clock.clone(),
                    })
                    .with_action(ErrorThrowingAction)
                    .with_action(CreateOnShardBAction {
                        clock: clock.clone(),
                    })
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(Arc::new(WalletRepository::new(self.registry.clone())))
                    .build(),
            )
            .event_persister(Arc::new(EventLog {
                shard_b,
                rows: SingleTableJsonEventPersister::default(),
            }))
            .clock(clock)
            .build()
            .unwrap();
        self.spans.reset();
        App {
            executor: Arc::new(executor),
            attempts,
        }
    }

    fn finished(&self) -> Vec<SpanData> {
        self.spans.get_finished_spans().unwrap()
    }

    /// Java's `findSpan`: the first span of that name.
    fn find(&self, name: &str) -> SpanData {
        self.finished()
            .into_iter()
            .find(|s| s.name == name)
            .unwrap_or_else(|| panic!("No span found with name: {name}"))
    }

    async fn successful_action_creates_execute_span_with_attributes(&self) {
        let app = self.app(ShardB::Commits);

        app.executor
            .execute::<CreateItemAction>(Some("test-user"), create("EUR"))
            .await
            .unwrap();

        let action_span = self.find("ekbatan.action.execute");
        assert_eq!(
            text(&action_span, "ekbatan.action.name").as_deref(),
            Some("CreateItemAction")
        );
        assert_eq!(
            text(&action_span, "ekbatan.action.principal").as_deref(),
            Some("test-user")
        );
        assert_eq!(
            text(&action_span, "ekbatan.action.outcome").as_deref(),
            Some("success")
        );
        assert_eq!(action_span.status, Status::Unset);
    }

    async fn failed_action_records_error_on_execute_span(&self) {
        let app = self.app(ShardB::Commits);

        let outcome = app
            .executor
            .execute::<AlwaysFailingAction>(Some("user"), NoParams {})
            .await;
        assert!(outcome.is_err());

        let action_span = self.find("ekbatan.action.execute");
        assert_eq!(
            text(&action_span, "ekbatan.action.outcome").as_deref(),
            Some("error")
        );
        assert!(is_error(&action_span), "{:?}", action_span.status);
        assert!(action_span.events.iter().any(|e| e.name == "exception"));
    }

    async fn perform_span_is_child_of_execute_span(&self) {
        let app = self.app(ShardB::Commits);

        app.executor
            .execute::<CreateItemAction>(Some("user"), create("EUR"))
            .await
            .unwrap();

        let action_span = self.find("ekbatan.action.execute");
        let perform_span = self.find("ekbatan.action.perform");
        assert_eq!(
            perform_span.parent_span_id,
            action_span.span_context.span_id()
        );
    }

    async fn persist_span_is_child_of_execute_span(&self) {
        let app = self.app(ShardB::Commits);

        app.executor
            .execute::<CreateItemAction>(Some("user"), create("EUR"))
            .await
            .unwrap();

        let action_span = self.find("ekbatan.action.execute");
        let persist_span = self.find("ekbatan.action.persist");
        assert_eq!(
            persist_span.parent_span_id,
            action_span.span_context.span_id()
        );
    }

    async fn all_spans_share_same_trace_id(&self) {
        let app = self.app(ShardB::Commits);

        app.executor
            .execute::<CreateItemAction>(Some("user"), create("EUR"))
            .await
            .unwrap();

        let trace_id = self.find("ekbatan.action.execute").span_context.trace_id();
        assert_eq!(
            self.find("ekbatan.action.perform").span_context.trace_id(),
            trace_id
        );
        assert_eq!(
            self.find("ekbatan.action.persist").span_context.trace_id(),
            trace_id
        );
    }

    /// Java's retry event names the exception class, `StaleRecordException`; Rust's names the
    /// retry rule, `StaleRecord`.
    async fn retry_records_events_and_count_on_action_span(&self) {
        let app = self.app(ShardB::Commits);

        app.executor
            .execute::<FailingItemAction>(
                Some("user"),
                FailingParams {
                    fail_until_attempt: 1,
                },
            )
            .await
            .unwrap();

        let action_span = self.find("ekbatan.action.execute");
        let retries = retry_events(&action_span);
        assert_eq!(retries.len(), 1);
        assert_eq!(
            event_attribute(retries[0], "retry.count"),
            Some(Value::I64(1))
        );
        assert_eq!(
            event_attribute(retries[0], "retry.exception"),
            Some(Value::from("StaleRecord"))
        );
        assert_eq!(
            attribute(&action_span, "ekbatan.action.retry.count"),
            Some(&Value::I64(1))
        );
    }

    async fn no_retry_records_zero_count(&self) {
        let app = self.app(ShardB::Commits);

        app.executor
            .execute::<CreateItemAction>(Some("user"), create("EUR"))
            .await
            .unwrap();

        let action_span = self.find("ekbatan.action.execute");
        assert_eq!(
            attribute(&action_span, "ekbatan.action.retry.count"),
            Some(&Value::I64(0))
        );
        assert!(retry_events(&action_span).is_empty());
    }

    async fn exhausted_retries_still_record_count_and_events(&self) {
        let app = self.app(ShardB::Commits);
        let config = ExecutionConfiguration::builder()
            .with_retry(RetryOn::stale_record(), RetryConfig::new(2, Duration::ZERO))
            .build();

        let outcome = app
            .executor
            .execute_with::<FailingItemAction>(
                Some("user"),
                FailingParams {
                    fail_until_attempt: 10,
                },
                &config,
            )
            .await;
        assert!(
            matches!(outcome, Err(Error::StaleRecord { .. })),
            "{outcome:?}"
        );

        let action_span = self.find("ekbatan.action.execute");
        assert_eq!(
            attribute(&action_span, "ekbatan.action.retry.count"),
            Some(&Value::I64(2))
        );
        assert_eq!(retry_events(&action_span).len(), 2);
        assert_eq!(app.attempts.load(Ordering::SeqCst), 3);
    }

    /// As Java's, with the SDK installed: tracing leaves the action's result as it is.
    async fn no_otel_sdk_does_not_affect_execution(&self) {
        let app = self.app(ShardB::Commits);

        let result = app
            .executor
            .execute::<CreateItemAction>(Some("user"), create("EUR"))
            .await
            .unwrap();

        assert_eq!(result.currency(), "EUR");
    }

    async fn partial_cross_shard_failure_is_recorded_on_persist_span(&self) {
        let app = self.app(ShardB::FailsWithAnException);
        let config = ExecutionConfiguration::builder()
            .allow_cross_shard(true)
            .build();

        let outcome = app
            .executor
            .execute_with::<CreateOnBothShardsAction>(Some("user"), NoParams {}, &config)
            .await;
        assert!(
            matches!(&outcome, Err(Error::Unexpected(m)) if m == "shard B unavailable"),
            "{outcome:?}"
        );

        let persist_span = self.find("ekbatan.action.persist");
        assert_eq!(
            attribute(&persist_span, "ekbatan.shard.partial_commit_failure"),
            Some(&Value::Bool(true))
        );
        let committed = text(&persist_span, "ekbatan.shard.committed_shards").unwrap();
        assert!(committed.contains(&SHARD_A.to_string()), "{committed}");
        assert!(!committed.contains(&SHARD_B.to_string()), "{committed}");
        assert_eq!(
            text(&persist_span, "ekbatan.shard.failed_shard"),
            Some(SHARD_B.to_string())
        );
        assert_eq!(
            attribute(&persist_span, "ekbatan.shard.cross_shard"),
            Some(&Value::Bool(true))
        );
        assert!(is_error(&persist_span), "{:?}", persist_span.status);
    }

    /// Java marks the persist and execute spans ERROR and the outcome "error". A panic in Rust
    /// still raises the partial-commit alarm (the attributes), but no span's status is set and
    /// the outcome is left out: what this pins.
    async fn partial_cross_shard_failure_is_recorded_even_when_the_shard_fails_with_an_error(
        &self,
    ) {
        let app = self.app(ShardB::FailsWithAnError);
        let config = ExecutionConfiguration::builder()
            .allow_cross_shard(true)
            .build();

        let executor = app.executor.clone();
        let outcome = tokio::spawn(async move {
            executor
                .execute_with::<CreateOnBothShardsAction>(Some("user"), NoParams {}, &config)
                .await
        })
        .await;
        assert!(outcome.unwrap_err().is_panic());

        let persist_span = self.find("ekbatan.action.persist");
        assert_eq!(
            attribute(&persist_span, "ekbatan.shard.partial_commit_failure"),
            Some(&Value::Bool(true))
        );
        let committed = text(&persist_span, "ekbatan.shard.committed_shards").unwrap();
        assert!(committed.contains(&SHARD_A.to_string()), "{committed}");
        assert!(!committed.contains(&SHARD_B.to_string()), "{committed}");
        assert_eq!(
            text(&persist_span, "ekbatan.shard.failed_shard"),
            Some(SHARD_B.to_string())
        );
        // Java: ERROR on persist and execute, outcome "error". Rust: ERROR on both, no outcome
        // (a panic ends `execute` before it sets one).
        let execute_span = self.find("ekbatan.action.execute");
        assert_eq!(persist_span.status, Status::error("panicked"));
        assert_eq!(execute_span.status, Status::error("panicked"));
        assert_eq!(text(&execute_span, "ekbatan.action.outcome"), None);
    }

    /// Java marks the perform and execute spans ERROR, and so does Rust when `perform` panics.
    async fn an_error_from_perform_is_recorded_on_the_perform_span(&self) {
        let app = self.app(ShardB::FailsWithAnException);

        let executor = app.executor.clone();
        let outcome = tokio::spawn(async move {
            executor
                .execute::<ErrorThrowingAction>(Some("user"), NoParams {})
                .await
        })
        .await;
        assert!(outcome.unwrap_err().is_panic());

        // Java: ERROR on both.
        assert_eq!(
            self.find("ekbatan.action.perform").status,
            Status::error("panicked")
        );
        assert_eq!(
            self.find("ekbatan.action.execute").status,
            Status::error("panicked")
        );
    }

    async fn failure_before_any_shard_commits_is_not_flagged_as_partial(&self) {
        let app = self.app(ShardB::FailsWithAnException);

        let outcome = app
            .executor
            .execute::<CreateOnShardBAction>(Some("user"), NoParams {})
            .await;
        assert!(
            matches!(&outcome, Err(Error::Unexpected(m)) if m == "shard B unavailable"),
            "{outcome:?}"
        );

        let persist_span = self.find("ekbatan.action.persist");
        assert_eq!(
            attribute(&persist_span, "ekbatan.shard.partial_commit_failure"),
            None
        );
        assert_eq!(attribute(&persist_span, "ekbatan.shard.failed_shard"), None);
        assert!(is_error(&persist_span), "{:?}", persist_span.status);
    }
}
