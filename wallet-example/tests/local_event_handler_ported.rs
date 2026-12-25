//! Java's `BaseLocalEventHandlerIntegrationTest`, ported: an action's events through the fan-out
//! and handling jobs to the handlers, on PostgreSQL, MySQL, MariaDB and SQLite, two shards each.
//! Each scenario keeps Java's test name.
//!
//! Java's widgets are wallets here: a widget's `name` and `color` are a wallet's currency and
//! initial balance. Java's chain (a widget's handler creates a note, the note's handler writes an
//! audit entry) is a wallet's handler depositing into it, and the deposit's handler writing a
//! notification. A notification is unsharded, so Java's check that the audit entry sits on the
//! note's shard has no twin; the deposit's event sitting on the wallet's shard does.
//!
//! After Java's ten, two of Rust's own: blocking handlers of one batch run side by side, and a
//! blocking handler works on a current-thread runtime.

mod common;

use std::collections::HashSet;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::TimeDelta;
use ekbatan::action::{ActionRegistry, EventEntityRepository};
use ekbatan::aio::{
    AsyncActionExecutor, AsyncDatabaseRegistry, AsyncEventHandler, AsyncRepository,
};
use ekbatan::blocking::EventHandler;
use ekbatan::local_event_handler::{
    EventEnvelope, EventFanoutJob, EventHandlerRegistry, EventHandlingJob,
    EventNotificationRepository, EventNotificationState,
};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, Dialect, Error, Instant, Persistable, ShardIdentifier, ShardedId, SystemClock,
};
use ekbatan_test_support::VirtualClock;
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{
    WalletCreateAction, WalletDepositMoneyAction, wallet_create_action, wallet_deposit_money_action,
};
use wallet_example::model::{Notification, Wallet, WalletCreatedEvent, WalletMoneyDepositedEvent};
use wallet_example::repository::{NotificationRepository, WalletRepository};

use common::{Cluster, GLOBAL, MEXICO, eventlog_table, start};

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

/// Java's `shards`, in order.
const SHARDS: [ShardIdentifier; 2] = [GLOBAL, MEXICO];

/// Java's `shardFor`: the shards by index, round and round.
fn shard_for(index: usize) -> ShardIdentifier {
    SHARDS[index % SHARDS.len()]
}

/// What a widget's name and color are here.
const NAMES: [&str; 3] = ["EUR", "USD", "GBP"];

// ------------------------------------------------------------------------------ the handlers

/// What a recording handler was given: the model id and the event.
type Received<E> = Arc<Mutex<Vec<(Option<String>, E)>>>;

/// Java's `WidgetCreatedEmailHandler`, `WidgetCreatedIndexerHandler` and
/// `NoteCreatedAuditHandler`: records each event it is given.
struct Recorder<E> {
    name: &'static str,
    received: Received<E>,
}

impl<E> Recorder<E> {
    fn new(name: &'static str) -> Self {
        Recorder {
            name,
            received: Arc::new(Mutex::new(Vec::new())),
        }
    }

    fn call_count(received: &Received<E>) -> usize {
        received.lock().unwrap().len()
    }
}

impl<E: ekbatan::AnyModelEvent + serde::de::DeserializeOwned + Send + Clone> AsyncEventHandler
    for Recorder<E>
{
    type Event = E;

    fn name(&self) -> String {
        self.name.to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<E>) -> Result<(), Error> {
        self.received
            .lock()
            .unwrap()
            .push((envelope.model_id, envelope.event));
        Ok(())
    }
}

/// Java's `FlakyWidgetCreatedHandler`: fails its first `failures` calls.
struct Flaky {
    failures: u32,
    calls: Arc<Mutex<u32>>,
}

impl AsyncEventHandler for Flaky {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "flaky-handler".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        let mut calls = self.calls.lock().unwrap();
        *calls += 1;
        if *calls <= self.failures {
            return Err(Error::Unexpected(format!("flaky failure {calls}")));
        }
        Ok(())
    }
}

/// Java's `AlwaysFailingWidgetCreatedHandler`.
struct AlwaysFailing {
    calls: Arc<Mutex<u32>>,
}

impl AsyncEventHandler for AlwaysFailing {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "always-failing-handler".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        *self.calls.lock().unwrap() += 1;
        Err(Error::Unexpected("always fails".to_owned()))
    }
}

/// Java's `ErrorThrowingWidgetCreatedHandler` (a `NoClassDefFoundError`): Rust's twin of an
/// `Error` is a panic.
struct Panics {
    calls: Arc<Mutex<u32>>,
}

impl AsyncEventHandler for Panics {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "error-throwing-handler".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        *self.calls.lock().unwrap() += 1;
        panic!("simulated class loading failure");
    }
}

/// Java's `SlowAlwaysFailingHandler`: moves the clock on by 100 ms while it works, then fails.
struct SlowAlwaysFailing {
    clock: Arc<VirtualClock>,
    calls: Arc<Mutex<u32>>,
}

impl AsyncEventHandler for SlowAlwaysFailing {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "slow-always-failing-handler".to_owned()
    }

    async fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        *self.calls.lock().unwrap() += 1;
        self.clock.advance(TimeDelta::milliseconds(100)).unwrap();
        Err(Error::Unexpected("slow, then fails".to_owned()))
    }
}

/// Java's `WidgetCreatedAutoNoteHandler`: a wallet's creation runs a deposit into it.
struct AutoDeposit {
    executor: Arc<AsyncActionExecutor>,
    calls: Arc<Mutex<u32>>,
}

impl AsyncEventHandler for AutoDeposit {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        "auto-deposit-handler".to_owned()
    }

    async fn handle(&self, envelope: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        *self.calls.lock().unwrap() += 1;
        let wallet_id = Uuid::parse_str(envelope.model_id.as_deref().unwrap()).unwrap();
        self.executor
            .execute::<WalletDepositMoneyAction>(
                Some("tester"),
                wallet_deposit_money_action::Params {
                    wallet_id: ShardedId::from_uuid(wallet_id),
                    amount: Decimal::ONE,
                    recipient: Some(format!(
                        "auto-deposit for wallet {}",
                        envelope.event.currency
                    )),
                },
            )
            .await?;
        Ok(())
    }
}

/// Java's `NoteCreatedAuditEntryHandler`: a deposit writes a notification, through the
/// repository, not an action.
struct DepositAuditEntry {
    notifications: Arc<NotificationRepository>,
}

impl AsyncEventHandler for DepositAuditEntry {
    type Event = WalletMoneyDepositedEvent;

    fn name(&self) -> String {
        "deposit-audit-entry-handler".to_owned()
    }

    async fn handle(
        &self,
        envelope: EventEnvelope<WalletMoneyDepositedEvent>,
    ) -> Result<(), Error> {
        let wallet_id = Uuid::parse_str(envelope.model_id.as_deref().unwrap()).unwrap();
        let entry = Notification::create_notification(
            wallet_id,
            "audit",
            "auditor",
            &format!("deposit of {}", envelope.event.amount),
        )
        .build()?;
        self.notifications.add_no_result(None, &entry).await
    }
}

/// How many of the handlers that share it run now, and the most that ran at once.
#[derive(Default)]
struct AtOnce {
    running: AtomicI32,
    most: AtomicI32,
}

/// A blocking handler that takes 300 ms, counting how many run at once.
struct SlowBlocking {
    name: &'static str,
    at_once: Arc<AtOnce>,
}

impl EventHandler for SlowBlocking {
    type Event = WalletCreatedEvent;

    fn name(&self) -> String {
        self.name.to_owned()
    }

    fn handle(&self, _: EventEnvelope<WalletCreatedEvent>) -> Result<(), Error> {
        let now = self.at_once.running.fetch_add(1, Ordering::SeqCst) + 1;
        self.at_once.most.fetch_max(now, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(300));
        self.at_once.running.fetch_sub(1, Ordering::SeqCst);
        Ok(())
    }
}

// ------------------------------------------------------------------------------ the fixture

struct Fixture {
    cluster: Cluster,
    registry: AsyncDatabaseRegistry,
    wallets: Arc<WalletRepository>,
    notifications: Arc<NotificationRepository>,
    executor: Arc<AsyncActionExecutor>,
}

impl Fixture {
    fn executor(
        registry: &AsyncDatabaseRegistry,
        wallets: &Arc<WalletRepository>,
        clock: Arc<dyn Clock>,
    ) -> AsyncActionExecutor {
        AsyncActionExecutor::builder()
            .namespace("test.local_event_handler")
            .database_registry(registry.clone())
            .clock(clock.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(WalletCreateAction { clock })
                    .with_action(WalletDepositMoneyAction {
                        wallet_repository: wallets.clone(),
                    })
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets.clone())
                    .build(),
            )
            .build()
            .unwrap()
    }

    async fn start(dialect: Dialect) -> Fixture {
        let cluster = start(dialect).await;
        let registry = cluster.registry().await;
        let wallets = Arc::new(WalletRepository::new(registry.clone()));
        let notifications = Arc::new(NotificationRepository::new(registry.clone()));
        let executor = Arc::new(Fixture::executor(
            &registry,
            &wallets,
            Arc::new(SystemClock),
        ));
        Fixture {
            cluster,
            registry,
            wallets,
            notifications,
            executor,
        }
    }

    /// Java's `truncateAllTables`.
    async fn clean(&self) {
        let dialect = self.cluster.dialect;
        for shard in SHARDS {
            for table in [
                eventlog_table(dialect, "event_notifications"),
                eventlog_table(dialect, "events"),
                "wallets".to_owned(),
                "notifications".to_owned(),
            ] {
                self.cluster
                    .run_sql(shard, &format!("DELETE FROM {table}"))
                    .await;
            }
        }
    }

    /// Java's `WidgetCreateAction` on `shard`.
    async fn create_on(
        &self,
        executor: &AsyncActionExecutor,
        shard: ShardIdentifier,
        index: usize,
    ) -> Wallet {
        executor
            .execute::<WalletCreateAction>(
                Some("tester"),
                wallet_create_action::Params {
                    country_code: (shard == MEXICO).then(|| "MX".to_owned()),
                    owner_id: Uuid::new_v4(),
                    currency: NAMES[index % NAMES.len()].to_owned(),
                    initial_balance: Decimal::from(index as u32 + 1),
                },
            )
            .await
            .unwrap()
    }

    async fn create(&self, shard: ShardIdentifier, index: usize) -> Wallet {
        self.create_on(&self.executor, shard, index).await
    }

    /// Java's `countNotificationsOnShard`.
    async fn notifications_on(
        &self,
        state: EventNotificationState,
        shard: ShardIdentifier,
    ) -> usize {
        let mut db = self.registry.primary(shard).unwrap();
        EventNotificationRepository::find_all(&mut db)
            .await
            .unwrap()
            .into_iter()
            .filter(|n| n.state == state)
            .count()
    }

    /// Java's `countNotifications`: every shard.
    async fn notifications(&self, state: EventNotificationState) -> usize {
        let mut total = 0;
        for shard in SHARDS {
            total += self.notifications_on(state, shard).await;
        }
        total
    }

    /// Java's `countEventsDeliveredOnShard`.
    async fn events_on(&self, delivered: bool, shard: ShardIdentifier) -> usize {
        let mut db = self.registry.primary(shard).unwrap();
        EventEntityRepository::find_all(&mut db)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.delivered == delivered && e.event_type.is_some())
            .count()
    }

    /// Java's `countEventsDelivered`: every shard.
    async fn events(&self, delivered: bool) -> usize {
        let mut total = 0;
        for shard in SHARDS {
            total += self.events_on(delivered, shard).await;
        }
        total
    }

    fn fanout(&self, handlers: &EventHandlerRegistry) -> EventFanoutJob {
        EventFanoutJob::new(self.registry.clone(), handlers.clone()).clock(Arc::new(SystemClock))
    }

    fn handling(&self, handlers: &EventHandlerRegistry) -> EventHandlingJob {
        EventHandlingJob::new(self.registry.clone(), handlers.clone()).clock(Arc::new(SystemClock))
    }

    /// The handling job with its clock at a fixed time: Java's `Clock.fixed(...)`.
    fn handling_at(&self, handlers: &EventHandlerRegistry, at: Instant) -> EventHandlingJob {
        let clock = Arc::new(VirtualClock::new());
        clock.pause_at(at);
        EventHandlingJob::new(self.registry.clone(), handlers.clone()).clock(clock)
    }
}

/// Java's `await().atMost(5 s).pollInterval(20 ms).untilAsserted(..)`: `round` until `done`.
async fn within_five_seconds<F, D>(mut round: F, mut done: D)
where
    F: AsyncFnMut(),
    D: AsyncFnMut() -> bool,
{
    let deadline = std::time::Instant::now() + Duration::from_secs(5);
    loop {
        round().await;
        if done().await {
            return;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "not done within 5 seconds"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
}

fn shard_of(wallet: &Wallet) -> ShardIdentifier {
    wallet.id().shard()
}

async fn run(dialect: Dialect) {
    let f = Fixture::start(dialect).await;
    let say = |case: &str| println!("[{dialect:?}] {case}");

    f.clean().await;
    happy_path_action_to_dispatch_invokes_every_subscribed_handler(&f).await;
    say("happy_path_action_to_dispatch_invokes_every_subscribed_handler");
    f.clean().await;
    zero_subscribers_for_event_type_leaves_events_available_for_later_fanout(&f).await;
    say("zero_subscribers_for_event_type_leaves_events_available_for_later_fanout");
    f.clean().await;
    flaky_handler_is_retried_until_it_succeeds(&f).await;
    say("flaky_handler_is_retried_until_it_succeeds");
    f.clean().await;
    event_past_retention_is_expired_without_invoking_handler(&f).await;
    say("event_past_retention_is_expired_without_invoking_handler");
    f.clean().await;
    always_failing_handler_eventually_expires_and_stops_retrying(&f).await;
    say("always_failing_handler_eventually_expires_and_stops_retrying");
    f.clean().await;
    an_error_from_one_handler_does_not_discard_the_rest_of_its_batch(&f).await;
    say("an_error_from_one_handler_does_not_discard_the_rest_of_its_batch");
    f.clean().await;
    preflight_expiration_handles_multiple_events_in_one_batch(&f).await;
    say("preflight_expiration_handles_multiple_events_in_one_batch");
    f.clean().await;
    post_failure_expiration_handles_multiple_events_in_one_batch(&f).await;
    say("post_failure_expiration_handles_multiple_events_in_one_batch");
    f.clean().await;
    slow_failing_handler_expires_using_post_invocation_time(&f).await;
    say("slow_failing_handler_expires_using_post_invocation_time");
    f.clean().await;
    widget_handler_chains_into_note_action_and_note_handler_writes_audit_entry(&f).await;
    say("widget_handler_chains_into_note_action_and_note_handler_writes_audit_entry");
    f.clean().await;
    blocking_handlers_of_one_batch_run_side_by_side(&f).await;
    say("blocking_handlers_of_one_batch_run_side_by_side");
}

use EventNotificationState::{Expired, Failed, Pending, Succeeded};

async fn happy_path_action_to_dispatch_invokes_every_subscribed_handler(f: &Fixture) {
    let email = Recorder::<WalletCreatedEvent>::new("email-handler");
    let indexer = Recorder::<WalletCreatedEvent>::new("indexer-handler");
    let (email_received, indexer_received) = (email.received.clone(), indexer.received.clone());
    let handlers = EventHandlerRegistry::builder()
        .with_handler(email)
        .with_handler(indexer)
        .build()
        .unwrap();
    let (fanout, handling) = (f.fanout(&handlers), f.handling(&handlers));

    // Three wallets, one per (cycled) shard.
    let w1 = f.create(shard_for(0), 0).await;
    let w2 = f.create(shard_for(1), 1).await;
    let w3 = f.create(shard_for(2), 2).await;

    assert_eq!(shard_of(&w1), shard_for(0));
    assert_eq!(shard_of(&w2), shard_for(1));
    assert_eq!(shard_of(&w3), shard_for(2));
    for w in [&w1, &w2, &w3] {
        assert!(f.wallets.find_by_id(w.id()).await.unwrap().is_some());
    }
    assert_eq!(f.events(false).await, 3);
    assert_eq!(f.events(true).await, 0);
    assert_eq!(f.notifications(Pending).await, 0);
    assert!(f.events_on(false, shard_for(0)).await > 0);
    assert!(f.events_on(false, shard_for(1)).await > 0);

    fanout.drain_one_round().await.unwrap();

    assert_eq!(f.events(false).await, 0);
    assert_eq!(f.events(true).await, 3);
    assert_eq!(f.notifications(Pending).await, 6);
    for i in 0..3 {
        assert!(f.notifications_on(Pending, shard_for(i)).await > 0);
    }

    handling.drain_one_round().await.unwrap();

    assert_eq!(f.notifications(Succeeded).await, 6);
    assert_eq!(f.notifications(Pending).await, 0);
    assert_eq!(Recorder::call_count(&email_received), 3);
    assert_eq!(Recorder::call_count(&indexer_received), 3);

    let received = email_received.lock().unwrap();
    let ids: HashSet<String> = received.iter().map(|(id, _)| id.clone().unwrap()).collect();
    let expected: HashSet<String> = [&w1, &w2, &w3].iter().map(|w| w.id().to_string()).collect();
    assert_eq!(ids, expected);
    let mut names: Vec<&str> = received.iter().map(|(_, e)| &*e.currency).collect();
    names.sort();
    assert_eq!(names, ["EUR", "GBP", "USD"]);
    let mut balances: Vec<Decimal> = received.iter().map(|(_, e)| e.initial_balance).collect();
    balances.sort();
    assert_eq!(balances, [Decimal::ONE, Decimal::TWO, Decimal::from(3)]);
}

async fn zero_subscribers_for_event_type_leaves_events_available_for_later_fanout(f: &Fixture) {
    let nobody = EventHandlerRegistry::builder().build().unwrap();
    let fanout = f.fanout(&nobody);

    for i in 0..SHARDS.len() {
        f.create(shard_for(i), i).await;
    }
    fanout.drain_one_round().await.unwrap();

    assert_eq!(f.events(false).await, SHARDS.len());
    assert_eq!(f.events(true).await, 0);
    assert_eq!(f.notifications(Pending).await, 0);

    // A handler for that event type, registered later.
    let later = EventHandlerRegistry::builder()
        .with_handler(Recorder::<WalletCreatedEvent>::new("email-handler"))
        .build()
        .unwrap();
    f.fanout(&later).drain_one_round().await.unwrap();

    assert_eq!(f.events(false).await, 0);
    assert_eq!(f.events(true).await, SHARDS.len());
    assert_eq!(f.notifications(Pending).await, SHARDS.len());
}

async fn flaky_handler_is_retried_until_it_succeeds(f: &Fixture) {
    let calls = Arc::new(Mutex::new(0));
    let handlers = EventHandlerRegistry::builder()
        .with_handler(Flaky {
            failures: 2,
            calls: calls.clone(),
        })
        .build()
        .unwrap();
    let fanout = f.fanout(&handlers);
    let handling = f
        .handling(&handlers)
        .max_backoff_cap(Duration::from_millis(10));

    f.create(shard_for(0), 0).await;
    fanout.drain_one_round().await.unwrap();
    assert_eq!(f.notifications(Pending).await, 1);

    within_five_seconds(
        async || {
            handling.drain_one_round().await.unwrap();
        },
        async || f.notifications(Succeeded).await == 1,
    )
    .await;

    assert_eq!(*calls.lock().unwrap(), 3);
    assert_eq!(f.notifications(Failed).await, 0);
}

async fn event_past_retention_is_expired_without_invoking_handler(f: &Fixture) {
    let email = Recorder::<WalletCreatedEvent>::new("email-handler");
    let received = email.received.clone();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(email)
        .build()
        .unwrap();
    let fanout = f.fanout(&handlers);
    let handling = f
        .handling_at(&handlers, SystemClock.instant() + TimeDelta::seconds(60))
        .retention_window(Duration::from_secs(7));

    f.create(shard_for(0), 0).await;
    fanout.drain_one_round().await.unwrap();
    assert_eq!(f.notifications(Pending).await, 1);

    handling.drain_one_round().await.unwrap();

    assert_eq!(f.notifications(Expired).await, 1);
    assert_eq!(f.notifications(Succeeded).await, 0);
    assert_eq!(Recorder::call_count(&received), 0);
}

async fn always_failing_handler_eventually_expires_and_stops_retrying(f: &Fixture) {
    let calls = Arc::new(Mutex::new(0));
    let handlers = EventHandlerRegistry::builder()
        .with_handler(AlwaysFailing {
            calls: calls.clone(),
        })
        .build()
        .unwrap();
    let fanout = f.fanout(&handlers);
    let handling = f
        .handling(&handlers)
        .max_backoff_cap(Duration::from_millis(5))
        .retention_window(Duration::from_millis(200));

    f.create(shard_for(0), 0).await;
    fanout.drain_one_round().await.unwrap();

    within_five_seconds(
        async || {
            handling.drain_one_round().await.unwrap();
        },
        async || f.notifications(Expired).await == 1,
    )
    .await;

    assert_eq!(f.notifications(Failed).await, 0);
    assert_eq!(f.notifications(Succeeded).await, 0);

    let calls_before = *calls.lock().unwrap();
    handling.drain_one_round().await.unwrap();
    assert_eq!(*calls.lock().unwrap(), calls_before);
}

async fn an_error_from_one_handler_does_not_discard_the_rest_of_its_batch(f: &Fixture) {
    let error_calls = Arc::new(Mutex::new(0));
    let email = Recorder::<WalletCreatedEvent>::new("email-handler");
    let received = email.received.clone();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(Panics {
            calls: error_calls.clone(),
        })
        .with_handler(email)
        .build()
        .unwrap();
    let (fanout, handling) = (f.fanout(&handlers), f.handling(&handlers));

    f.create(shard_for(0), 0).await;
    fanout.drain_one_round().await.unwrap();
    handling.drain_one_round().await.unwrap();

    assert_eq!(*error_calls.lock().unwrap(), 1);
    assert_eq!(Recorder::call_count(&received), 1);
    assert_eq!(f.notifications(Succeeded).await, 1);
    assert_eq!(f.notifications(Failed).await, 1);

    // The next poll makes progress: the succeeded one is not handed out again.
    handling.drain_one_round().await.unwrap();
    assert_eq!(Recorder::call_count(&received), 1);
    assert_eq!(f.notifications(Succeeded).await, 1);
}

async fn preflight_expiration_handles_multiple_events_in_one_batch(f: &Fixture) {
    let email = Recorder::<WalletCreatedEvent>::new("email-handler");
    let received = email.received.clone();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(email)
        .build()
        .unwrap();
    let fanout = f.fanout(&handlers);
    let handling = f
        .handling_at(&handlers, SystemClock.instant() + TimeDelta::seconds(60))
        .retention_window(Duration::from_secs(7));

    for i in 0..3 {
        f.create(shard_for(i), i).await;
    }
    fanout.drain_one_round().await.unwrap();
    assert_eq!(f.notifications(Pending).await, 3);

    handling.drain_one_round().await.unwrap();

    assert_eq!(f.notifications(Expired).await, 3);
    assert_eq!(f.notifications(Pending).await, 0);
    assert_eq!(f.notifications(Succeeded).await, 0);
    assert_eq!(f.notifications(Failed).await, 0);
    assert_eq!(Recorder::call_count(&received), 0);
}

async fn post_failure_expiration_handles_multiple_events_in_one_batch(f: &Fixture) {
    let handlers = EventHandlerRegistry::builder()
        .with_handler(AlwaysFailing {
            calls: Arc::new(Mutex::new(0)),
        })
        .build()
        .unwrap();
    let fanout = f.fanout(&handlers);
    let handling = f
        .handling(&handlers)
        .max_backoff_cap(Duration::from_millis(5))
        .retention_window(Duration::from_millis(200));

    for i in 0..3 {
        f.create(shard_for(i), i).await;
    }
    fanout.drain_one_round().await.unwrap();
    assert_eq!(f.notifications(Pending).await, 3);

    within_five_seconds(
        async || {
            handling.drain_one_round().await.unwrap();
        },
        async || f.notifications(Expired).await == 3,
    )
    .await;

    assert_eq!(f.notifications(Failed).await, 0);
    assert_eq!(f.notifications(Succeeded).await, 0);
    assert_eq!(f.notifications(Pending).await, 0);
}

async fn slow_failing_handler_expires_using_post_invocation_time(f: &Fixture) {
    let clock = Arc::new(VirtualClock::new());
    clock.pause_at("2026-01-01T00:00:00Z".parse().unwrap());
    let deterministic = Fixture::executor(&f.registry, &f.wallets, clock.clone());
    let calls = Arc::new(Mutex::new(0));
    let handlers = EventHandlerRegistry::builder()
        .with_handler(SlowAlwaysFailing {
            clock: clock.clone(),
            calls: calls.clone(),
        })
        .build()
        .unwrap();
    let fanout = EventFanoutJob::new(f.registry.clone(), handlers.clone()).clock(clock.clone());
    let handling = EventHandlingJob::new(f.registry.clone(), handlers)
        .max_backoff_cap(Duration::from_millis(5))
        .retention_window(Duration::from_millis(50))
        .clock(clock.clone());

    f.create_on(&deterministic, shard_for(0), 0).await;
    fanout.drain_one_round().await.unwrap();
    handling.drain_one_round().await.unwrap();

    within_five_seconds(
        async || {},
        async || {
            *calls.lock().unwrap() == 1
                && f.notifications(Expired).await == 1
                && f.notifications(Failed).await == 0
                && f.notifications(Succeeded).await == 0
                && f.notifications(Pending).await == 0
        },
    )
    .await;
}

async fn widget_handler_chains_into_note_action_and_note_handler_writes_audit_entry(f: &Fixture) {
    let auto_calls = Arc::new(Mutex::new(0));
    let deposit_audit = Recorder::<WalletMoneyDepositedEvent>::new("deposit-audit-handler");
    let audited = deposit_audit.received.clone();
    let handlers = EventHandlerRegistry::builder()
        .with_handler(AutoDeposit {
            executor: f.executor.clone(),
            calls: auto_calls.clone(),
        })
        .with_handler(deposit_audit)
        .with_handler(DepositAuditEntry {
            notifications: f.notifications.clone(),
        })
        .build()
        .unwrap();
    let (fanout, handling) = (f.fanout(&handlers), f.handling(&handlers));

    // The wallet on the LAST shard, so routing away from the default shard is exercised.
    let wallet_shard = shard_for(SHARDS.len() - 1);
    let wallet = f.create(wallet_shard, 0).await;

    fanout.drain_one_round().await.unwrap();
    handling.drain_one_round().await.unwrap();

    // Round 1: the wallet's handler deposited into it; the deposit's event follows the wallet's
    // shard.
    assert_eq!(*auto_calls.lock().unwrap(), 1);
    assert_eq!(shard_of(&wallet), wallet_shard);
    let deposited = f.wallets.get_by_id(wallet.id()).await.unwrap();
    assert_eq!(*deposited.balance(), Decimal::TWO);
    let deposit_events = {
        let mut db = f.registry.primary(wallet_shard).unwrap();
        EventEntityRepository::find_all(&mut db)
            .await
            .unwrap()
            .into_iter()
            .filter(|e| e.event_type.as_deref() == Some("WalletMoneyDepositedEvent"))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        deposit_events.len(),
        1,
        "the deposit's event, on the wallet's shard"
    );
    assert_eq!(
        deposit_events[0].model_id.as_deref(),
        Some(&*wallet.id().to_string())
    );
    assert!(f.notifications.find_all().await.unwrap().is_empty());

    fanout.drain_one_round().await.unwrap();
    handling.drain_one_round().await.unwrap();

    // Round 2: the deposit's event reached its recorder, and its other handler wrote the entry.
    assert_eq!(Recorder::call_count(&audited), 1);
    let (model_id, event) = audited.lock().unwrap()[0].clone();
    assert_eq!(model_id.as_deref(), Some(&*wallet.id().to_string()));
    assert_eq!(event.amount, Decimal::ONE);
    assert_eq!(event.new_balance, Decimal::TWO);
    let entries = f.notifications.find_all().await.unwrap();
    assert_eq!(entries.len(), 1);
    assert_eq!(*entries[0].wallet_id(), wallet.id().uuid());
    assert_eq!(entries[0].message(), "deposit of 1");
}

/// Rust's own: the blocking handlers of one batch run side by side, as Java's do on their
/// virtual threads.
async fn blocking_handlers_of_one_batch_run_side_by_side(f: &Fixture) {
    let at_once = Arc::new(AtOnce::default());
    let slow = |name| SlowBlocking {
        name,
        at_once: at_once.clone(),
    };
    let handlers = EventHandlerRegistry::builder()
        .with_handler(slow("slow-a"))
        .with_handler(slow("slow-b"))
        .with_handler(slow("slow-c"))
        .build()
        .unwrap();

    f.create(shard_for(0), 0).await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    f.handling(&handlers).drain_one_round().await.unwrap();

    assert_eq!(f.notifications(Succeeded).await, 3);
    assert_eq!(at_once.most.load(Ordering::SeqCst), 3);
}

/// Rust's own: a blocking handler on a current-thread runtime, which has no worker to spare for
/// `block_in_place`, runs on a thread of its own (`spawn_blocking`).
#[tokio::test(flavor = "current_thread")]
async fn a_blocking_handler_works_on_a_current_thread_runtime() {
    let f = Fixture::start(Dialect::Sqlite).await;
    let handlers = EventHandlerRegistry::builder()
        .with_handler(SlowBlocking {
            name: "slow-a",
            at_once: Arc::default(),
        })
        .build()
        .unwrap();

    f.create(shard_for(0), 0).await;
    f.fanout(&handlers).drain_one_round().await.unwrap();
    f.handling(&handlers).drain_one_round().await.unwrap();

    assert_eq!(f.notifications(Succeeded).await, 1);
    assert_eq!(f.notifications(Failed).await, 0);
}
