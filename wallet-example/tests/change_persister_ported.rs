//! Java's `PersistableChangesTest`, `EventEntityDeliveredDefaultTest` and `ChangePersisterTest`,
//! ported. Each case keeps Java's name.
//!
//! - `PersistableChangesTest` needs no database. Rust's `PersistableChanges` is filled through the
//!   plan (its `add` and `update` are `ActionPlan`'s), so each case stages on an `ActionPlan` and
//!   checks the `PersistableChanges` it holds. Java's `Item` entity is the example's
//!   `Notification`.
//! - `EventEntityDeliveredDefaultTest` runs on PostgreSQL, MySQL, MariaDB and SQLite: Rust has no
//!   `EventEntity` builder, so the rows the executor writes are read back.
//! - `ChangePersisterTest` too. Rust has no `ChangePersister` class: its work is the executor's,
//!   inside each shard's transaction. So each case runs an action through the executor, with the
//!   real wallet repository (Java's recording repository) and an event persister that records what
//!   it is given, as Java's does, and then writes it. Java's `Item` model is the example's
//!   `Wallet`.

mod common;

use std::sync::{Arc, Mutex};

use chrono::TimeDelta;
use diesel::prelude::*;
use ekbatan::action::{
    ActionPlan, ActionRegistry, AnyChanges, EmittedEvent, EventEntity, EventEntityRepository,
    EventPersister, PersistableChanges, SingleTableJsonEventPersister,
};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository, AsyncTransaction};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, DbUuid, Dialect, Error, Instant, Model, Persistable, ShardIdentifier, action,
    action_params,
};
use ekbatan_test_support::VirtualClock;
use futures_util::future::BoxFuture;
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::{Notification, Wallet, WalletState};
use wallet_example::repository::WalletRepository;
use wallet_example::schema::{WalletsRecord, wallets};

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

    event_entity_delivered_default_test::a_newly_persisted_event_row_is_not_marked_delivered(
        &registry,
    )
    .await;
    say("a_newly_persisted_event_row_is_not_marked_delivered");
    event_entity_delivered_default_test::the_flag_is_still_settable_for_the_fanout_that_owns_it(
        &registry,
    )
    .await;
    say("the_flag_is_still_settable_for_the_fanout_that_owns_it");

    change_persister_test::persist_addition_calls_repository_add_all(&registry).await;
    say("persist_addition_calls_repository_add_all");
    change_persister_test::persist_update_calls_repository_update_all(&registry).await;
    say("persist_update_calls_repository_update_all");
    change_persister_test::persist_extracts_model_events_from_additions(&registry).await;
    say("persist_extracts_model_events_from_additions");
    change_persister_test::persist_passes_action_name_to_event_persister(&registry).await;
    say("persist_passes_action_name_to_event_persister");
    change_persister_test::persist_passes_start_and_completion_dates(&registry).await;
    say("persist_passes_start_and_completion_dates");
    change_persister_test::persist_no_changes_still_calls_event_persister(&registry).await;
    say("persist_no_changes_still_calls_event_persister");
    change_persister_test::persist_throws_when_no_repository_for_type(&registry).await;
    say("persist_throws_when_no_repository_for_type");
    change_persister_test::persist_passes_params_to_event_persister(&registry).await;
    say("persist_passes_params_to_event_persister");
}

// -- Java's test actions, on the example's wallet -------------------------------------------------

#[action_params]
struct NoParams {}

/// `CreateItemAction`'s params: Java's are empty; a name here shows which params arrived.
#[action_params]
struct ItemParams {
    name: String,
}

fn item(name: &str) -> ItemParams {
    ItemParams {
        name: name.to_owned(),
    }
}

/// Java's `CreateItemAction`: adds a new wallet, which carries its `WalletCreatedEvent`. It takes
/// `takes` of the (frozen) clock's time, for the case that checks the dates.
struct CreateItemAction {
    clock: Arc<VirtualClock>,
    takes: TimeDelta,
}

#[action]
impl CreateItemAction {
    async fn perform(&self, plan: &mut ActionPlan, _params: &ItemParams) -> Result<Wallet, Error> {
        let wallet = Wallet::create_wallet(
            GLOBAL,
            Uuid::new_v4(),
            "EUR",
            Decimal::ONE,
            self.clock.instant(),
        )
        .build()?;
        if !self.takes.is_zero() {
            self.clock.advance(self.takes)?;
        }
        plan.add(wallet)
    }
}

/// Java's `UpdateItemAction`: updates the wallet it was given, to DELETED.
struct UpdateItemAction {
    existing: Option<Wallet>,
}

#[action]
impl UpdateItemAction {
    async fn perform(&self, plan: &mut ActionPlan, _params: &NoParams) -> Result<Wallet, Error> {
        let existing = self.existing.clone().expect("a wallet to update");
        plan.update(existing.copy().state(WalletState::Deleted).build()?)
    }
}

/// Java's `NoOpAction`: stages nothing.
struct NoOpAction;

#[action]
impl NoOpAction {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        Ok(())
    }
}

/// What the event persister was given on one call.
#[derive(Clone, Debug)]
struct Recorded {
    namespace: String,
    action_name: String,
    started_date: Instant,
    completion_date: Instant,
    action_params: String,
    event_types: Vec<&'static str>,
    action_event_id: Uuid,
}

/// Java's `RecordingEventPersister`: records each call, then writes the rows as the default
/// persister does.
#[derive(Default)]
struct RecordingEventPersister {
    calls: Mutex<Vec<Recorded>>,
    rows: SingleTableJsonEventPersister,
}

impl RecordingEventPersister {
    fn calls(&self) -> Vec<Recorded> {
        self.calls.lock().unwrap().clone()
    }

    fn last(&self) -> Recorded {
        self.calls().last().cloned().expect("a call")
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
        self.calls.lock().unwrap().push(Recorded {
            namespace: namespace.to_owned(),
            action_name: action_name.to_owned(),
            started_date,
            completion_date,
            action_params: action_params.to_owned(),
            event_types: model_events.iter().map(|e| e.event.event_type()).collect(),
            action_event_id,
        });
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

/// What an executor of the test actions is built with.
struct Setup {
    clock: Arc<VirtualClock>,
    /// How long `CreateItemAction` takes on the frozen clock.
    takes: TimeDelta,
    /// Whether the wallet repository is registered.
    with_repository: bool,
    /// The wallet `UpdateItemAction` updates.
    existing: Option<Wallet>,
}

impl Setup {
    fn new() -> Self {
        Setup {
            clock: Arc::new(VirtualClock::new()),
            takes: TimeDelta::zero(),
            with_repository: true,
            existing: None,
        }
    }
}

/// An executor with the test actions and the recording event persister.
struct App {
    executor: AsyncActionExecutor,
    events: Arc<RecordingEventPersister>,
}

fn app(registry: &AsyncDatabaseRegistry, setup: Setup) -> App {
    let events = Arc::new(RecordingEventPersister::default());
    let mut repositories = RepositoryRegistry::builder();
    if setup.with_repository {
        repositories =
            repositories.with_repository(Arc::new(WalletRepository::new(registry.clone())));
    }
    let executor = AsyncActionExecutor::builder()
        .namespace("test.namespace")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(CreateItemAction {
                    clock: setup.clock.clone(),
                    takes: setup.takes,
                })
                .with_action(UpdateItemAction {
                    existing: setup.existing,
                })
                .with_action(NoOpAction)
                .build(),
        )
        .repository_registry(repositories.build())
        .event_persister(events.clone())
        .clock(setup.clock)
        .build()
        .unwrap();
    App { executor, events }
}

/// The wallet's row as stored, whatever its state.
async fn stored_row(registry: &AsyncDatabaseRegistry, id: Uuid) -> WalletsRecord {
    let mut db = registry.primary(GLOBAL).unwrap();
    db.get_result(
        wallets::table
            .filter(wallets::id.eq(DbUuid(id)))
            .select(WalletsRecord::as_select()),
    )
    .await
    .unwrap()
}

/// How many wallet rows the default shard has, whatever their state.
async fn wallet_rows(registry: &AsyncDatabaseRegistry) -> i64 {
    let mut db = registry.primary(GLOBAL).unwrap();
    db.get_result(wallets::table.count()).await.unwrap()
}

/// The event rows one action execution wrote.
async fn rows_of(registry: &AsyncDatabaseRegistry, action_event_id: Uuid) -> Vec<EventEntity> {
    let mut db = registry.primary(GLOBAL).unwrap();
    EventEntityRepository::find_by_action_id(&mut db, action_event_id)
        .await
        .unwrap()
}

/// Java's `EventEntityDeliveredDefaultTest`: a freshly written event row is never already
/// delivered (the Debezium transforms publish only rows with `delivered = false`).
mod event_entity_delivered_default_test {
    use super::*;

    /// Java builds an `EventEntity` and reads its default; Rust has no builder, so the rows the
    /// executor wrote are read back: an event's row, and the row of an action that emitted none.
    pub async fn a_newly_persisted_event_row_is_not_marked_delivered(
        registry: &AsyncDatabaseRegistry,
    ) {
        let app = app(registry, Setup::new());

        app.executor
            .execute::<CreateItemAction>(None, item("wallet"))
            .await
            .unwrap();
        let with_event = rows_of(registry, app.events.last().action_event_id).await;
        app.executor
            .execute::<NoOpAction>(None, NoParams {})
            .await
            .unwrap();
        let without_event = rows_of(registry, app.events.last().action_event_id).await;

        assert_eq!(with_event.len(), 1);
        assert_eq!(
            with_event[0].event_type.as_deref(),
            Some("WalletCreatedEvent")
        );
        assert_eq!(without_event.len(), 1);
        assert_eq!(without_event[0].event_type, None);
        for row in with_event.iter().chain(&without_event) {
            assert!(
                !row.delivered,
                "the Debezium transforms treat delivered = false as the signal that a row is a new \
                 event: {row:?}"
            );
        }
    }

    /// The one writer of `true`, the fan-out, can still set it: `mark_delivered`.
    pub async fn the_flag_is_still_settable_for_the_fanout_that_owns_it(
        registry: &AsyncDatabaseRegistry,
    ) {
        let app = app(registry, Setup::new());
        app.executor
            .execute::<CreateItemAction>(None, item("wallet"))
            .await
            .unwrap();
        let action_event_id = app.events.last().action_event_id;
        let row = rows_of(registry, action_event_id).await.remove(0);

        let mut db = registry.primary(GLOBAL).unwrap();
        let marked = EventEntityRepository::mark_delivered(&mut db, &[row.id])
            .await
            .unwrap();

        assert_eq!(marked, 1);
        assert!(rows_of(registry, action_event_id).await[0].delivered);
    }
}

/// Java's `PersistableChangesTest`.
mod persistable_changes_test {
    use super::*;

    /// Java's `createItem()`: a new entity.
    fn create_item() -> Notification {
        Notification::create_notification(Uuid::new_v4(), "DEPOSIT", "alice@example.com", "hello")
            .build()
            .unwrap()
    }

    /// The `PersistableChanges` of `E` the plan holds.
    fn changes_of<E: Persistable>(plan: &ActionPlan) -> &PersistableChanges<E> {
        plan.changes()
            .find_map(|changes| changes.as_any().downcast_ref::<PersistableChanges<E>>())
            .expect("changes of the type")
    }

    fn refused(staged: Result<Notification, Error>) -> String {
        match staged {
            Err(Error::Unexpected(message)) => message,
            other => panic!("expected Unexpected, got {other:?}"),
        }
    }

    fn assert_names_the_rule(message: &str, existing: &str) {
        assert!(
            message.contains(&format!("already registered for {existing}")),
            "{message}"
        );
        assert!(message.contains("Notification"), "{message}");
        assert!(
            message.contains("composed before they are staged"),
            "{message}"
        );
    }

    #[test]
    fn empty_changes_has_no_additions_or_updates() {
        let changes = PersistableChanges::<Notification>::default();

        assert!(changes.additions().is_empty());
        assert!(changes.updates().is_empty());
        assert!(!changes.has_changes());
    }

    #[test]
    fn add_registers_addition() {
        let mut plan = ActionPlan::new();
        let item = create_item();

        plan.add(item.clone()).unwrap();

        let changes = changes_of::<Notification>(&plan);
        assert_eq!(changes.additions().len(), 1);
        assert_eq!(changes.additions()[0], item);
        assert!(changes.updates().is_empty());
        assert!(changes.has_changes());
    }

    #[test]
    fn update_registers_update() {
        let mut plan = ActionPlan::new();
        let item = create_item();

        plan.update(item.clone()).unwrap();

        let changes = changes_of::<Notification>(&plan);
        assert_eq!(changes.updates().len(), 1);
        // Kept as given; the plan hands back the next version.
        assert_eq!(changes.updates()[0], item);
        assert!(changes.additions().is_empty());
        assert!(changes.has_changes());
    }

    #[test]
    fn add_multiple_items() {
        let mut plan = ActionPlan::new();

        plan.add(create_item()).unwrap();
        plan.add(create_item()).unwrap();
        plan.add(create_item()).unwrap();

        assert_eq!(changes_of::<Notification>(&plan).additions().len(), 3);
    }

    #[test]
    fn add_rejects_duplicate_id_already_added() {
        let mut plan = ActionPlan::new();
        let item = create_item();
        plan.add(item.clone()).unwrap();

        let message = refused(plan.add(item));

        assert_names_the_rule(&message, "addition");
    }

    #[test]
    fn add_rejects_duplicate_id_already_updated() {
        let mut plan = ActionPlan::new();
        let item = create_item();
        plan.update(item.clone()).unwrap();

        let message = refused(plan.add(item));

        assert_names_the_rule(&message, "update");
    }

    #[test]
    fn update_rejects_duplicate_id_already_added() {
        let mut plan = ActionPlan::new();
        let item = create_item();
        plan.add(item.clone()).unwrap();

        let message = refused(plan.update(item));

        assert_names_the_rule(&message, "addition");
    }

    #[test]
    fn update_rejects_duplicate_id_already_updated() {
        let mut plan = ActionPlan::new();
        let item = create_item();
        plan.update(item.clone()).unwrap();

        let message = refused(plan.update(item));

        assert_names_the_rule(&message, "update");
    }
}

/// Java's `ChangePersisterTest`, through the executor (see the file's doc).
mod change_persister_test {
    use super::*;

    /// Java's recording repository counts `addAll`; here the wallet is in the table at the
    /// version it was added with (an update would have raised it).
    pub async fn persist_addition_calls_repository_add_all(registry: &AsyncDatabaseRegistry) {
        let wallets = WalletRepository::new(registry.clone());
        let app = app(registry, Setup::new());

        let wallet = app
            .executor
            .execute::<CreateItemAction>(None, item("wallet"))
            .await
            .unwrap();

        let stored = wallets.get_by_id(wallet.id()).await.unwrap();
        assert_eq!(stored, wallet);
        assert_eq!(stored.version(), 1);
    }

    /// Java's recording repository counts `updateAll`; here the wallet's row is at version 2,
    /// DELETED, and no row was added.
    pub async fn persist_update_calls_repository_update_all(registry: &AsyncDatabaseRegistry) {
        let wallets = WalletRepository::new(registry.clone());
        let clock = VirtualClock::new();
        let created =
            Wallet::create_wallet(GLOBAL, Uuid::new_v4(), "EUR", Decimal::ONE, clock.instant())
                .build()
                .unwrap();
        wallets.add(None, &created).await.unwrap();
        // Read back: a fresh copy, with no events, as Java's `existing`.
        let existing = wallets.get_by_id(created.id()).await.unwrap();
        let before = wallet_rows(registry).await;
        let app = app(
            registry,
            Setup {
                existing: Some(existing),
                ..Setup::new()
            },
        );

        app.executor
            .execute::<UpdateItemAction>(None, NoParams {})
            .await
            .unwrap();

        // Read as stored: the repository's reads pass over a DELETED wallet.
        let stored = stored_row(registry, created.id().uuid()).await;
        assert_eq!(stored.version, 2);
        assert_eq!(stored.state, "DELETED");
        assert_eq!(wallet_rows(registry).await, before);
    }

    pub async fn persist_extracts_model_events_from_additions(registry: &AsyncDatabaseRegistry) {
        let app = app(registry, Setup::new());

        app.executor
            .execute::<CreateItemAction>(None, item("wallet"))
            .await
            .unwrap();

        assert_eq!(app.events.last().event_types, ["WalletCreatedEvent"]);
    }

    pub async fn persist_passes_action_name_to_event_persister(registry: &AsyncDatabaseRegistry) {
        let app = app(registry, Setup::new());

        app.executor
            .execute::<CreateItemAction>(None, item("wallet"))
            .await
            .unwrap();

        assert_eq!(app.events.last().action_name, "CreateItemAction");
        assert_eq!(app.events.last().namespace, "test.namespace");
    }

    /// Java passes the start date in and reads the completion date off the clock. The executor
    /// reads both off its clock: frozen at 11:59:59, and the action takes one second of it, so
    /// the dates are Java's.
    pub async fn persist_passes_start_and_completion_dates(registry: &AsyncDatabaseRegistry) {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(at("2025-06-01T11:59:59Z"));
        let app = app(
            registry,
            Setup {
                clock,
                takes: TimeDelta::seconds(1),
                ..Setup::new()
            },
        );

        app.executor
            .execute::<CreateItemAction>(None, item("wallet"))
            .await
            .unwrap();

        let recorded = app.events.last();
        assert_eq!(recorded.started_date, at("2025-06-01T11:59:59Z"));
        assert_eq!(recorded.completion_date, at("2025-06-01T12:00:00Z"));
    }

    pub async fn persist_no_changes_still_calls_event_persister(registry: &AsyncDatabaseRegistry) {
        let app = app(
            registry,
            Setup {
                with_repository: false,
                ..Setup::new()
            },
        );

        app.executor
            .execute::<NoOpAction>(None, NoParams {})
            .await
            .unwrap();

        let calls = app.events.calls();
        assert_eq!(calls.len(), 1);
        assert!(calls[0].event_types.is_empty());
        assert_eq!(calls[0].action_name, "NoOpAction");
    }

    pub async fn persist_throws_when_no_repository_for_type(registry: &AsyncDatabaseRegistry) {
        let app = app(
            registry,
            Setup {
                with_repository: false,
                ..Setup::new()
            },
        );

        let refused = app
            .executor
            .execute::<CreateItemAction>(None, item("wallet"))
            .await;

        assert!(
            matches!(&refused, Err(Error::Unexpected(m))
                if m.contains("No repository found for entity type")),
            "{refused:?}"
        );
        assert!(app.events.calls().is_empty());
    }

    /// Java passes the params object itself (`isSameAs`); Rust's event persister is given the
    /// params as their JSON text, written once for every row.
    pub async fn persist_passes_params_to_event_persister(registry: &AsyncDatabaseRegistry) {
        let app = app(registry, Setup::new());
        let params = item("params-of-this-call");
        let written = ekbatan::json::to_string(&params).unwrap();

        app.executor
            .execute::<CreateItemAction>(None, params)
            .await
            .unwrap();

        assert_eq!(app.events.last().action_params, written);
        assert_eq!(written, r#"{"name":"params-of-this-call"}"#);
    }
}

fn at(text: &str) -> Instant {
    text.parse().unwrap()
}
