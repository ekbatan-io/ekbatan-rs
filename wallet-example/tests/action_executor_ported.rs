//! Java's `ActionExecutorTest` and `ActionExecutorNamespaceValidationTest`, ported. Each case keeps
//! Java's name.
//!
//! Java's `ActionExecutorTest` mocks the transaction manager and records what the repository and
//! the event persister are given. Here the cases run on PostgreSQL, MySQL, MariaDB and SQLite: the
//! real transactions, the real wallet repository (the stored rows are what Java's recording
//! repository holds), and an event persister that records what it is given, as Java's does, and
//! then writes it. Java's `Item` model is the example's `Wallet`, and an item's name its currency
//! (a three-letter column). The builder's checks and the namespace rule need no database: the
//! executor is built on a registry whose pool points at a host that doesn't resolve (a pool opens
//! no connection until it is first used), as Java's namespace test builds it.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use diesel::prelude::*;
use ekbatan::action::{
    ActionPlan, ActionRegistry, EmittedEvent, EventPersister, ExecutionConfiguration, RetryConfig,
    RetryOn, SingleTableJsonEventPersister,
};
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository, AsyncTransaction,
    AsyncTransactionManager,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, ConnectionProvider, DataSourceConfig, DbUuid, Dialect, Error, Instant, Model,
    Persistable, ShardIdentifier, action, action_params,
};
use ekbatan_test_support::VirtualClock;
use futures_util::future::BoxFuture;
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;
use wallet_example::schema::wallets;

use common::{GLOBAL, start};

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

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let say = |case: &str| println!("[{dialect:?}] {case}");

    action_executor_test::execute_calls_action_perform_and_returns_result(&registry).await;
    say("execute_calls_action_perform_and_returns_result");
    action_executor_test::execute_persists_additions_via_repository(&registry).await;
    say("execute_persists_additions_via_repository");
    action_executor_test::execute_persists_events_via_event_persister(&registry).await;
    say("execute_persists_events_via_event_persister");
    action_executor_test::execute_wraps_persistence_in_transaction(&registry).await;
    say("execute_wraps_persistence_in_transaction");
    action_executor_test::execute_uses_virtual_clock_for_created_date(&registry).await;
    say("execute_uses_virtual_clock_for_created_date");
    action_executor_test::execute_retries_on_stale_record_exception(&registry).await;
    say("execute_retries_on_stale_record_exception");
    action_executor_test::execute_throws_after_retry_exhausted(&registry).await;
    say("execute_throws_after_retry_exhausted");
    action_executor_test::execute_with_custom_execution_configuration(&registry).await;
    say("execute_with_custom_execution_configuration");
    action_executor_test::execute_with_no_retry_configuration(&registry).await;
    say("execute_with_no_retry_configuration");
    action_executor_test::execute_names_the_type_when_no_repository_is_registered(&registry).await;
    say("execute_names_the_type_when_no_repository_is_registered");
}

// -- Java's test actions, on the example's wallet -------------------------------------------------

/// Java's `CreateItemAction.Params`: the item's name, a wallet's currency here.
#[action_params]
struct CreateParams {
    name: String,
}

fn create(name: &str) -> CreateParams {
    CreateParams {
        name: name.to_owned(),
    }
}

/// Java's `CreateItemAction`: adds a new wallet, which carries its `WalletCreatedEvent`.
struct CreateItemAction {
    clock: Arc<VirtualClock>,
}

#[action]
impl CreateItemAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &CreateParams) -> Result<Wallet, Error> {
        let wallet = Wallet::create_wallet(
            GLOBAL,
            Uuid::new_v4(),
            &params.name,
            Decimal::ONE,
            self.clock.instant(),
        )
        .build()?;
        plan.add(wallet)
    }
}

/// Java's `FailingItemAction.Params`.
#[action_params]
struct FailingParams {
    fail_until_attempt: u32,
}

/// Java's `FailingItemAction`: stale until the attempt given, then adds a wallet named "REC"
/// (Java's "recovered").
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
        let wallet = Wallet::create_wallet(
            GLOBAL,
            Uuid::new_v4(),
            "REC",
            Decimal::ONE,
            self.clock.instant(),
        )
        .build()?;
        plan.add(wallet)
    }
}

/// What the event persister was given on one call; with `probe`, whether each event's wallet
/// was seen inside the call's transaction and from another connection.
#[derive(Clone, Debug)]
struct Recorded {
    action_name: String,
    event_types: Vec<&'static str>,
    seen_inside_and_outside: Vec<(i64, i64)>,
}

/// Java's `RecordingEventPersister`: records each call, then writes the rows as the default
/// persister does.
#[derive(Default)]
struct RecordingEventPersister {
    calls: Mutex<Vec<Recorded>>,
    rows: SingleTableJsonEventPersister,
    /// Where to look for each event's wallet from outside the transaction.
    probe: Option<AsyncDatabaseRegistry>,
}

impl RecordingEventPersister {
    fn calls(&self) -> Vec<Recorded> {
        self.calls.lock().unwrap().clone()
    }
}

impl EventPersister for RecordingEventPersister {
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
        Box::pin(async move {
            let mut seen_inside_and_outside = Vec::new();
            if let Some(registry) = &self.probe {
                for emitted in model_events {
                    let id = DbUuid(Uuid::parse_str(emitted.model_id).unwrap());
                    let inside: i64 = tx
                        .db()
                        .get_result(wallets::table.filter(wallets::id.eq(id)).count())
                        .await?;
                    let outside: i64 = registry
                        .primary(GLOBAL)?
                        .get_result(wallets::table.filter(wallets::id.eq(id)).count())
                        .await?;
                    seen_inside_and_outside.push((inside, outside));
                }
            }
            self.calls.lock().unwrap().push(Recorded {
                action_name: action_name.to_owned(),
                event_types: model_events.iter().map(|e| e.event.event_type()).collect(),
                seen_inside_and_outside,
            });
            self.rows
                .persist_action_events(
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
                .await
        })
    }
}

/// Java's `buildExecutor`: namespace `test.namespace`, the wallet repository, the recording event
/// persister, the virtual clock.
struct App {
    executor: AsyncActionExecutor,
    events: Arc<RecordingEventPersister>,
    wallets: Arc<WalletRepository>,
    clock: Arc<VirtualClock>,
    attempts: Arc<AtomicU32>,
}

fn app(registry: &AsyncDatabaseRegistry) -> App {
    build_app(registry, RecordingEventPersister::default(), true)
}

fn build_app(
    registry: &AsyncDatabaseRegistry,
    events: RecordingEventPersister,
    with_repository: bool,
) -> App {
    let events = Arc::new(events);
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let clock = Arc::new(VirtualClock::new());
    let attempts = Arc::new(AtomicU32::new(0));
    let mut repositories = RepositoryRegistry::builder();
    if with_repository {
        repositories = repositories.with_repository(wallets.clone());
    }
    let executor = AsyncActionExecutor::builder()
        .namespace("test.namespace")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(CreateItemAction {
                    clock: clock.clone(),
                })
                .with_action(FailingItemAction {
                    clock: clock.clone(),
                    attempts: attempts.clone(),
                })
                .build(),
        )
        .repository_registry(repositories.build())
        .event_persister(events.clone())
        .clock(clock.clone())
        .build()
        .unwrap();
    App {
        executor,
        events,
        wallets,
        clock,
        attempts,
    }
}

fn is_stale(outcome: &Result<Wallet, Error>) -> bool {
    matches!(outcome, Err(Error::StaleRecord { .. }))
}

/// Java's `ActionExecutorTest`.
mod action_executor_test {
    use super::*;

    pub async fn execute_calls_action_perform_and_returns_result(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);

        let result = app
            .executor
            .execute::<CreateItemAction>(Some("user"), create("CHF"))
            .await
            .unwrap();

        assert_eq!(result.currency(), "CHF");
    }

    /// Java's recording repository holds the added item; here it is in the table.
    pub async fn execute_persists_additions_via_repository(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);

        let result = app
            .executor
            .execute::<CreateItemAction>(Some("user"), create("CHF"))
            .await
            .unwrap();

        let stored = app.wallets.get_by_id(result.id()).await.unwrap();
        assert_eq!(stored.currency(), "CHF");
        assert_eq!(stored.version(), 1);
    }

    pub async fn execute_persists_events_via_event_persister(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);

        app.executor
            .execute::<CreateItemAction>(Some("user"), create("CHF"))
            .await
            .unwrap();

        let calls = app.events.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].action_name, "CreateItemAction");
        assert_eq!(calls[0].event_types, ["WalletCreatedEvent"]);
    }

    /// Java verifies `inTransactionChecked` ran once. Here: the event persister runs once, and
    /// inside it the wallet the repository wrote is seen through the transaction but not from
    /// another connection (not committed yet); once the call returns, it is committed.
    pub async fn execute_wraps_persistence_in_transaction(registry: &AsyncDatabaseRegistry) {
        let app = build_app(
            registry,
            RecordingEventPersister {
                probe: Some(registry.clone()),
                ..RecordingEventPersister::default()
            },
            true,
        );

        let result = app
            .executor
            .execute::<CreateItemAction>(Some("user"), create("CHF"))
            .await
            .unwrap();

        let calls = app.events.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].seen_inside_and_outside, [(1, 0)]);
        assert!(app.wallets.exists_by_id(result.id()).await.unwrap());
    }

    pub async fn execute_uses_virtual_clock_for_created_date(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);
        app.clock.pause_at(at("2025-06-01T12:00:00Z"));

        let result = app
            .executor
            .execute::<CreateItemAction>(Some("user"), create("CHF"))
            .await
            .unwrap();

        assert_eq!(result.created_date(), at("2025-06-01T12:00:00Z"));
        let stored = app.wallets.get_by_id(result.id()).await.unwrap();
        assert_eq!(stored.created_date(), at("2025-06-01T12:00:00Z"));
    }

    pub async fn execute_retries_on_stale_record_exception(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);

        let result = app
            .executor
            .execute::<FailingItemAction>(
                Some("user"),
                FailingParams {
                    fail_until_attempt: 1,
                },
            )
            .await
            .unwrap();

        assert_eq!(result.currency(), "REC");
        // 1 failure + 1 success.
        assert_eq!(app.attempts.load(Ordering::SeqCst), 2);
    }

    /// The default configuration retries a stale record once: failing five times exhausts it.
    pub async fn execute_throws_after_retry_exhausted(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);

        let outcome = app
            .executor
            .execute::<FailingItemAction>(
                Some("user"),
                FailingParams {
                    fail_until_attempt: 5,
                },
            )
            .await;

        assert!(is_stale(&outcome), "{outcome:?}");
        assert_eq!(app.attempts.load(Ordering::SeqCst), 2);
    }

    pub async fn execute_with_custom_execution_configuration(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);
        let config = ExecutionConfiguration::builder()
            .with_retry(RetryOn::stale_record(), RetryConfig::new(3, Duration::ZERO))
            .build();

        let result = app
            .executor
            .execute_with::<FailingItemAction>(
                Some("user"),
                FailingParams {
                    fail_until_attempt: 3,
                },
                &config,
            )
            .await
            .unwrap();

        assert_eq!(result.currency(), "REC");
        // 3 failures + 1 success.
        assert_eq!(app.attempts.load(Ordering::SeqCst), 4);
    }

    pub async fn execute_with_no_retry_configuration(registry: &AsyncDatabaseRegistry) {
        let app = app(registry);
        let config = ExecutionConfiguration::builder().no_retry().build();

        let outcome = app
            .executor
            .execute_with::<FailingItemAction>(
                Some("user"),
                FailingParams {
                    fail_until_attempt: 1,
                },
                &config,
            )
            .await;

        assert!(is_stale(&outcome), "{outcome:?}");
        assert_eq!(app.attempts.load(Ordering::SeqCst), 1);
    }

    /// The message names the type and how to register its repository (Rust's
    /// `with_repository`, Java's `withModelRepository`).
    pub async fn execute_names_the_type_when_no_repository_is_registered(
        registry: &AsyncDatabaseRegistry,
    ) {
        let app = build_app(registry, RecordingEventPersister::default(), false);

        let outcome = app
            .executor
            .execute::<CreateItemAction>(Some("user"), create("CHF"))
            .await;

        let message = match &outcome {
            Err(Error::Unexpected(message)) => message.clone(),
            other => panic!("expected Unexpected, got {other:?}"),
        };
        assert!(
            message.contains("No repository found for entity type"),
            "{message}"
        );
        assert!(message.contains("Wallet"), "{message}");
        assert!(
            message.contains("RepositoryRegistry::builder().with_repository(...)"),
            "{message}"
        );
    }

    #[test]
    fn build_rejects_null_database_registry() {
        let refused = AsyncActionExecutor::builder()
            .namespace("test.namespace")
            .repository_registry(RepositoryRegistry::builder().build())
            .action_registry(ActionRegistry::builder().build())
            .build()
            .err()
            .expect("refused");

        assert!(
            matches!(&refused, Error::Invalid(m) if m.contains("databaseRegistry is required")),
            "{refused:?}"
        );
    }
}

/// Java's `ActionExecutorNamespaceValidationTest`: the namespace names Kafka topics and schema
/// packages downstream, so it must be spellable as a Java package.
mod action_executor_namespace_validation_test {
    use super::*;

    /// One shard, on a host that doesn't resolve: building it opens no connection.
    fn registry() -> AsyncDatabaseRegistry {
        let config = DataSourceConfig {
            username: Some("u".to_owned()),
            password: Some("p".to_owned()),
            ..DataSourceConfig::new(Dialect::Postgres, "postgres://nowhere-9e3f:5432/db", 1)
        };
        let provider = ConnectionProvider::from_config(&config).unwrap();
        AsyncDatabaseRegistry::new(
            ShardIdentifier::new(0, 0),
            [AsyncTransactionManager::new(
                ShardIdentifier::new(0, 0),
                provider,
                None,
            )],
        )
        .unwrap()
    }

    fn build(namespace: &str) -> Result<AsyncActionExecutor, Error> {
        AsyncActionExecutor::builder()
            .namespace(namespace)
            .database_registry(registry())
            .repository_registry(RepositoryRegistry::builder().build())
            .action_registry(ActionRegistry::builder().build())
            .build()
    }

    fn refusal(namespace: &str) -> String {
        match build(namespace) {
            Err(Error::Invalid(message)) => message,
            Err(other) => panic!("{namespace}: expected Invalid, got {other:?}"),
            Ok(_) => panic!("{namespace}: accepted"),
        }
    }

    #[test]
    fn a_namespace_shaped_like_a_java_package_is_accepted() {
        for namespace in [
            "wallet",
            "example.wallet",
            "example.wallet.worker",
            "test.local_event_handler",
            "_leading.underscore",
            "with9digits.after1letter",
        ] {
            assert!(build(namespace).is_ok(), "{namespace}");
        }
    }

    /// The case the whole rule exists for: protoc rejects a hyphen outright.
    #[test]
    fn a_hyphenated_namespace_is_rejected() {
        for namespace in [
            "my-service",
            "example.wallet.quarkus-wallet-rest-gradle-pg",
            "test.local-event-handler",
        ] {
            let message = refusal(namespace);
            assert!(message.contains(namespace), "{message}");
            assert!(message.contains("my_service"), "{message}");
        }
    }

    #[test]
    fn anything_else_that_is_not_an_identifier_is_rejected() {
        for namespace in [
            "9leading.digit",
            "trailing.",
            ".leading",
            "double..dot",
            "has space",
            "has/slash",
            "has:colon",
        ] {
            refusal(namespace);
        }
    }

    #[test]
    fn a_blank_namespace_still_says_it_is_required() {
        assert!(refusal("  ").contains("namespace is required"));
    }

    /// The rule holds for the whole namespace, not just a leading part of it.
    #[test]
    fn a_valid_prefix_does_not_smuggle_in_an_invalid_remainder() {
        refusal("valid.prefix-then-rubbish");
    }
}

fn at(text: &str) -> Instant {
    text.parse().unwrap()
}
