//! The action executor on real databases: each action's rows and its event log rows commit
//! together, per shard; cross-shard, retry and failure behave as Java's.

mod common;

use std::marker::PhantomData;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ekbatan::action::{
    ActionPlan, ActionRegistry, EventEntity, EventEntityRepository, ExecutionConfiguration,
    RetryConfig, RetryOn,
};
use ekbatan::aio::{AsyncAction, AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, Dialect, Error, Model, Persistable, ShardIdentifier, SystemClock, action, action_params,
};

use rust_decimal::Decimal;
use serde::Serialize;
use uuid::Uuid;
use wallet_example::action::{
    CreateNotificationAction, WalletCloseAction, WalletCreateAction, WalletDepositMoneyAction,
    create_notification_action, wallet_close_action, wallet_create_action,
    wallet_deposit_money_action,
};
use wallet_example::model::{Wallet, WalletState};
use wallet_example::repository::{NotificationRepository, WalletRepository};

use common::{GLOBAL, MEXICO, start};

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

struct App {
    registry: AsyncDatabaseRegistry,
    wallets: Arc<WalletRepository>,
    executor: AsyncActionExecutor,
    flaky_calls: Arc<AtomicU32>,
    handed: Arc<Mutex<Option<Wallet>>>,
}

fn app(registry: AsyncDatabaseRegistry) -> App {
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let notifications = Arc::new(NotificationRepository::new(registry.clone()));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let flaky_calls = Arc::new(AtomicU32::new(0));
    let handed = Arc::new(Mutex::new(None));
    let actions = ActionRegistry::builder()
        .with_action(WalletCreateAction {
            clock: clock.clone(),
        })
        .with_action(WalletDepositMoneyAction {
            wallet_repository: wallets.clone(),
        })
        .with_action(WalletCloseAction {
            wallet_repository: wallets.clone(),
        })
        .with_action(CreateNotificationAction)
        .with_action(OpenOnBothShards)
        .with_action(StaleOnce {
            wallets: wallets.clone(),
        })
        .with_action(FailsTwice {
            calls: flaky_calls.clone(),
        })
        .with_action(DoesNothing)
        .with_action(Echo::<Wallet>(PhantomData))
        .with_action(StagesTwice)
        .with_action(WritesItsOwnModelId)
        .with_action(DepositsHanded {
            handed: handed.clone(),
        })
        .build();
    let repositories = RepositoryRegistry::builder()
        .with_repository(wallets.clone())
        .with_repository(notifications)
        .build();
    let executor = AsyncActionExecutor::builder()
        .namespace("io.example.wallet")
        .database_registry(registry.clone())
        .action_registry(actions)
        .repository_registry(repositories)
        .clock(clock)
        .build()
        .expect("an executor");
    App {
        registry,
        wallets,
        executor,
        flaky_calls,
        handed,
    }
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let app = app(cluster.registry().await);
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let owner = Uuid::new_v4();

    // Create: the wallet and its event commit together, on the wallet's shard.
    let wallet = app
        .executor
        .execute::<WalletCreateAction>(
            Some("alice"),
            wallet_create_action::Params {
                country_code: Some("MX".to_owned()),
                owner_id: owner,
                currency: "MXN".to_owned(),
                initial_balance: Decimal::new(1000, 2),
            },
        )
        .await
        .unwrap();
    assert_eq!(wallet.id().shard(), MEXICO);
    assert_eq!(app.wallets.get_by_id(wallet.id()).await.unwrap(), wallet);
    let rows = events_where(&app.registry, MEXICO, |e| {
        e.model_id.as_deref() == Some(&*wallet.id().to_string())
    })
    .await;
    assert_eq!(rows.len(), 1);
    let created = &rows[0];
    assert_eq!(created.namespace, "io.example.wallet");
    assert_eq!(created.action_name, "WalletCreateAction");
    assert_eq!(created.model_type.as_deref(), Some("Wallet"));
    assert_eq!(created.event_type.as_deref(), Some("WalletCreatedEvent"));
    assert!(!created.delivered);
    assert!(created.started_date <= created.completion_date);
    assert_eq!(created.event_date, created.completion_date);
    let payload: serde_json::Value =
        serde_json::from_str(created.payload.as_deref().unwrap()).unwrap();
    assert_eq!(payload["modelId"], wallet.id().to_string());
    assert_eq!(payload["modelName"], "Wallet");
    assert_eq!(payload["ownerId"], owner.to_string());
    assert_eq!(payload["currency"], "MXN");
    let params: serde_json::Value = serde_json::from_str(&created.action_params).unwrap();
    assert_eq!(params["countryCode"], "MX");
    assert_eq!(params["ownerId"], owner.to_string());
    assert!(
        params.get("owner_id").is_none(),
        "Java's camelCase keys only: {params}"
    );
    // `#[action_params]` reads the params back by the same rule it wrote them.
    let read_back: wallet_create_action::Params =
        serde_json::from_str(&created.action_params).unwrap();
    assert_eq!(read_back.owner_id, owner);
    assert_eq!(read_back.country_code.as_deref(), Some("MX"));
    assert_eq!(read_back.initial_balance, Decimal::new(1000, 2));
    say("params: written with Java's camelCase keys (ownerId), and read back into the struct");
    // Every database keeps the digits: PostgreSQL's jsonb, SQLite's text, and MySQL's and
    // MariaDB's text with a JSON check (MySQL's own JSON type would give back 10.0).
    assert_eq!(params["initialBalance"].to_string(), "10.00");
    if matches!(dialect, Dialect::MySql | Dialect::MariaDb) {
        // MySQL's and MariaDB's columns keep the JSON as the text it was given: Java's bytes.
        let expected = format!(
            r#"{{"modelId":"{id}","modelName":"Wallet","ownerId":"{owner}","currency":"MXN","initialBalance":10.00}}"#,
            id = wallet.id()
        );
        assert_eq!(created.payload.as_deref(), Some(&*expected));
    }
    say("create: wallet and WalletCreatedEvent row commit together on the wallet's shard");

    // Deposit: an update, version 1 -> 2, and its event.
    let richer = app
        .executor
        .execute::<WalletDepositMoneyAction>(
            None,
            wallet_deposit_money_action::Params {
                wallet_id: *wallet.id(),
                amount: Decimal::new(550, 2),
                recipient: None,
            },
        )
        .await
        .unwrap();
    assert_eq!(richer.version(), 2);
    let stored = app.wallets.get_by_id(wallet.id()).await.unwrap();
    assert_eq!(stored.version(), 2);
    assert_eq!(*stored.balance(), Decimal::new(1550, 2));
    let deposited = events_where(&app.registry, MEXICO, |e| {
        e.event_type.as_deref() == Some("WalletMoneyDepositedEvent")
    })
    .await;
    assert_eq!(deposited.len(), 1);
    let payload: serde_json::Value =
        serde_json::from_str(deposited[0].payload.as_deref().unwrap()).unwrap();
    assert_eq!(payload["amount"].to_string(), "5.50");
    assert!(payload["newBalance"].is_number());
    let params: serde_json::Value = serde_json::from_str(&deposited[0].action_params).unwrap();
    let id = wallet.id().to_string();
    assert_eq!(
        params["walletId"],
        serde_json::json!({"id": id, "value": id})
    );
    say("deposit: version 2, WalletMoneyDepositedEvent with Java's JSON (numbers, id objects)");

    // Close, twice: the second closes nothing new, so it emits nothing, but the action's row
    // is still written (Java writes one row with no event).
    let close = || {
        app.executor.execute::<WalletCloseAction>(
            None,
            wallet_close_action::Params {
                wallet_id: *wallet.id(),
            },
        )
    };
    assert_eq!(close().await.unwrap().state(), WalletState::Closed);
    let closed_again = close().await.unwrap();
    assert_eq!(closed_again.version(), 4);
    let close_rows = events_where(&app.registry, MEXICO, |e| {
        e.action_name == "WalletCloseAction"
    })
    .await;
    assert_eq!(close_rows.len(), 2);
    assert_eq!(
        close_rows
            .iter()
            .filter(|e| e.event_type.as_deref() == Some("WalletClosedEvent"))
            .count(),
        1
    );
    assert_eq!(
        close_rows.iter().filter(|e| e.event_type.is_none()).count(),
        1
    );
    say("close twice: one WalletClosedEvent, and one action row with no event");

    // An entity: written, with one action row and no event.
    let notification = app
        .executor
        .execute::<CreateNotificationAction>(
            None,
            create_notification_action::Params {
                wallet_id: wallet.id().uuid(),
                kind: "DEPOSIT".to_owned(),
                recipient: "alice@example.com".to_owned(),
                message: "hello".to_owned(),
            },
        )
        .await
        .unwrap();
    let rows = events_where(&app.registry, GLOBAL, |e| {
        e.action_name == "CreateNotificationAction"
    })
    .await;
    assert_eq!(rows.len(), 1);
    assert!(rows[0].model_id.is_none() && rows[0].payload.is_none());
    assert_eq!(notification.version(), 1);
    say("notification (entity): written, one action row, no event");

    // Cross-shard: refused by default, nothing written; allowed, each shard commits with the
    // same action id.
    let refused = app
        .executor
        .execute::<OpenOnBothShards>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(
        matches!(refused, Err(Error::CrossShard { .. })),
        "{refused:?}"
    );
    let allow = ExecutionConfiguration::builder().allow_cross_shard(true);
    let opened = app
        .executor
        .execute_with::<OpenOnBothShards>(None, OwnerParams { owner_id: owner }, &allow)
        .await
        .unwrap();
    let global = events_where(&app.registry, GLOBAL, |e| {
        e.action_name == "OpenOnBothShards"
    })
    .await;
    let mexico = events_where(&app.registry, MEXICO, |e| {
        e.action_name == "OpenOnBothShards"
    })
    .await;
    assert_eq!(app.wallets.find_all_by_ids(&opened).await.unwrap().len(), 2);
    assert_eq!((global.len(), mexico.len()), (1, 1));
    assert_eq!(global[0].action_id, mexico[0].action_id);
    say("cross-shard: refused by default; allowed, both shards commit under one action id");

    // A stale record is retried once by default, from a new plan; with no retry it fails.
    let target = app.wallets.add(None, &open(GLOBAL, owner)).await.unwrap();
    let after = app
        .executor
        .execute::<StaleOnce>(
            None,
            WalletParams {
                wallet_id: target.id().uuid(),
            },
        )
        .await
        .unwrap();
    assert_eq!(*after.balance(), Decimal::new(2, 0));
    let no_retry = ExecutionConfiguration::builder().no_retry();
    let failed = app
        .executor
        .execute_with::<StaleOnce>(
            None,
            WalletParams {
                wallet_id: target.id().uuid(),
            },
            &no_retry,
        )
        .await;
    assert!(
        matches!(failed, Err(Error::StaleRecord { .. })),
        "{failed:?}"
    );
    say("stale record: retried from a new plan by default; fails with no_retry");

    // An app error, retried by type: up to max_retries, then it fails.
    let retry_flaky = ExecutionConfiguration::builder().with_retry(
        RetryOn::error::<Flaky>(),
        RetryConfig::new(2, Duration::from_millis(1)),
    );
    app.executor
        .execute_with::<FailsTwice>(None, OwnerParams { owner_id: owner }, &retry_flaky)
        .await
        .unwrap();
    assert_eq!(app.flaky_calls.load(Ordering::SeqCst), 3);
    app.flaky_calls.store(0, Ordering::SeqCst);
    let once = ExecutionConfiguration::builder().with_retry(
        RetryOn::error::<Flaky>(),
        RetryConfig::new(1, Duration::from_millis(1)),
    );
    let gave_up = app
        .executor
        .execute_with::<FailsTwice>(None, OwnerParams { owner_id: owner }, &once)
        .await
        .unwrap_err();
    assert!(gave_up.action_error::<Flaky>().is_some(), "{gave_up:?}");
    assert_eq!(app.flaky_calls.load(Ordering::SeqCst), 2);
    say("app error: retried by type up to max_retries, then returned");

    // Nothing staged: one action row on the default shard.
    app.executor
        .execute::<DoesNothing>(None, OwnerParams { owner_id: owner })
        .await
        .unwrap();
    let rows = events_where(&app.registry, GLOBAL, |e| e.action_name == "DoesNothing").await;
    assert_eq!(rows.len(), 1);
    say("no changes: one action row on the default shard");

    // A wallet an action returned, handed as it is to the next action, still carries its
    // creation event, as Java's plan hands models back with their events: the next action writes
    // it again. An action given an id reads a fresh copy, which carries none.
    let fresh = app
        .executor
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: owner,
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await
        .unwrap();
    assert_eq!(fresh.events().len(), 1);
    *app.handed.lock().unwrap() = Some(fresh.clone());
    let deposited = app
        .executor
        .execute::<DepositsHanded>(None, OwnerParams { owner_id: owner })
        .await
        .unwrap();
    assert_eq!(deposited.events().len(), 2);
    let mut written: Vec<String> = events_where(&app.registry, GLOBAL, |e| {
        e.model_id.as_deref() == Some(&*fresh.id().to_string())
    })
    .await
    .into_iter()
    .filter_map(|e| e.event_type)
    .collect();
    written.sort();
    assert_eq!(
        written,
        [
            "WalletCreatedEvent",
            "WalletCreatedEvent",
            "WalletMoneyDepositedEvent"
        ]
    );
    say(
        "a wallet an action returned, used as it is by the next one: its events go along, as Java's",
    );

    // A generic action is named without its generic arguments, as Java's `getSimpleName()`.
    app.executor
        .execute::<Echo<Wallet>>(None, OwnerParams { owner_id: owner })
        .await
        .unwrap();
    let rows = events_where(&app.registry, GLOBAL, |e| e.action_name == "Echo").await;
    assert_eq!(rows.len(), 1);
    say("a generic action: its rows are named Echo, not Wallet>");

    // The same row staged twice is refused, and nothing is written.
    let twice = app
        .executor
        .execute::<StagesTwice>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(
        matches!(&twice, Err(Error::Unexpected(m)) if m.contains("already registered for addition")),
        "{twice:?}"
    );
    assert!(
        events_where(&app.registry, GLOBAL, |e| e.action_name == "StagesTwice")
            .await
            .is_empty()
    );
    say("one row staged twice: refused, nothing written");

    // An event whose flattened field writes `modelId`: the macro can't see it, the event log
    // refuses it, and the shard's transaction rolls back.
    let other = Uuid::new_v4();
    let relabelled = app
        .executor
        .execute::<WritesItsOwnModelId>(None, OwnerParams { owner_id: other })
        .await;
    assert!(
        matches!(&relabelled, Err(Error::Invalid(m)) if m.contains("WalletRelabelledEvent writes its own `modelId`")),
        "{relabelled:?}"
    );
    assert!(
        app.wallets
            .find_all_by_owner_id(other)
            .await
            .unwrap()
            .is_empty()
    );
    let rows = events_where(&app.registry, GLOBAL, |e| {
        e.action_name == "WritesItsOwnModelId"
    })
    .await;
    assert!(rows.is_empty(), "{rows:?}");
    say("an event writing its own modelId: refused, nothing written");

    // Not registered: refused before anything runs.
    let bare = AsyncActionExecutor::builder()
        .namespace("x")
        .database_registry(app.registry.clone())
        .action_registry(ActionRegistry::builder().build())
        .repository_registry(RepositoryRegistry::builder().build())
        .build()
        .unwrap();
    let missing = bare
        .execute::<DoesNothing>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(matches!(missing, Err(Error::Invalid(_))), "{missing:?}");
    let hyphen = AsyncActionExecutor::builder()
        .namespace("my-service")
        .database_registry(app.registry.clone())
        .action_registry(ActionRegistry::builder().build())
        .repository_registry(RepositoryRegistry::builder().build())
        .build();
    assert!(hyphen.is_err());
    say("unregistered action and hyphenated namespace: refused");

    // A staged type with no repository: refused before any transaction opens, nothing written.
    let no_repository = AsyncActionExecutor::builder()
        .namespace("x")
        .database_registry(app.registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .build(),
        )
        .repository_registry(RepositoryRegistry::builder().build())
        .build()
        .unwrap();
    let unwritten = Uuid::new_v4();
    let refused = no_repository
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: unwritten,
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await;
    assert!(
        matches!(&refused, Err(Error::Unexpected(m)) if m.starts_with("No repository found for entity type: Wallet. ")),
        "{refused:?}"
    );
    assert!(
        app.wallets
            .find_all_by_owner_id(unwritten)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        events_where(&app.registry, GLOBAL, |e| e
            .action_params
            .contains(&unwritten.to_string()))
        .await
        .is_empty()
    );
    say("a staged type with no repository: refused, nothing written");

    // The event log write fails: the wallet written before it in the same transaction is
    // rolled back with it.
    let failing = AsyncActionExecutor::builder()
        .namespace("io.example.wallet")
        .database_registry(app.registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(app.wallets.clone())
                .build(),
        )
        .event_persister(Arc::new(FailingEventPersister))
        .build()
        .unwrap();
    let lonely_owner = Uuid::new_v4();
    let failed = failing
        .execute::<WalletCreateAction>(
            None,
            wallet_create_action::Params {
                country_code: None,
                owner_id: lonely_owner,
                currency: "EUR".to_owned(),
                initial_balance: Decimal::ONE,
            },
        )
        .await;
    assert!(matches!(failed, Err(Error::Unexpected(_))), "{failed:?}");
    assert!(
        app.wallets
            .find_all_by_owner_id(lonely_owner)
            .await
            .unwrap()
            .is_empty()
    );
    say("event log write fails: the wallet is rolled back with it");
}

/// Writes the action's changes, then fails where the event rows would be written.
struct FailingEventPersister;

impl ekbatan::action::EventPersister for FailingEventPersister {
    fn persist_action_events<'a>(
        &'a self,
        _tx: &'a mut ekbatan::aio::AsyncTransaction,
        _namespace: &'a str,
        _action_name: &'a str,
        _started_date: ekbatan::Instant,
        _completion_date: ekbatan::Instant,
        _action_params: &'a str,
        _model_events: &'a [ekbatan::action::EmittedEvent<'a>],
        _shard: ShardIdentifier,
        _action_event_id: Uuid,
    ) -> futures_util::future::BoxFuture<'a, Result<(), Error>> {
        Box::pin(async { Err(Error::Unexpected("event log unavailable".to_owned())) })
    }
}

fn open(shard: ShardIdentifier, owner: Uuid) -> Wallet {
    Wallet::create_wallet(shard, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

/// The event rows on `shard` that `keep` accepts.
async fn events_where(
    registry: &AsyncDatabaseRegistry,
    shard: ShardIdentifier,
    keep: impl Fn(&EventEntity) -> bool,
) -> Vec<EventEntity> {
    let mut db = registry.primary(shard).unwrap();
    EventEntityRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| keep(e))
        .collect()
}

#[action_params]
struct OwnerParams {
    owner_id: Uuid,
}

#[action_params]
struct WalletParams {
    wallet_id: Uuid,
}

/// Deposits into the wallet it was handed, as it is, not read again.
struct DepositsHanded {
    handed: Arc<Mutex<Option<Wallet>>>,
}

#[action]
impl DepositsHanded {
    async fn perform(&self, plan: &mut ActionPlan, _params: &OwnerParams) -> Result<Wallet, Error> {
        let wallet = self.handed.lock().unwrap().clone().expect("a wallet");
        plan.update(wallet.deposit(Decimal::ONE)?)
    }
}

/// Opens one wallet on each shard.
struct OpenOnBothShards;

#[action]
impl OpenOnBothShards {
    async fn perform(
        &self,
        plan: &mut ActionPlan,
        params: &OwnerParams,
    ) -> Result<Vec<ekbatan::ShardedId<Wallet>>, Error> {
        let both = plan.add_all(vec![
            open(GLOBAL, params.owner_id),
            open(MEXICO, params.owner_id),
        ])?;
        Ok(both.iter().map(|w| *w.id()).collect())
    }
}

/// Reads a wallet, and on its first try someone else saves it in between: the update is stale.
struct StaleOnce {
    wallets: Arc<WalletRepository>,
}

#[action]
impl StaleOnce {
    async fn perform(&self, plan: &mut ActionPlan, params: &WalletParams) -> Result<Wallet, Error> {
        let id = ekbatan::ShardedId::from_uuid(params.wallet_id);
        let wallet = self.wallets.get_by_id(&id).await?;
        if *wallet.balance() == Decimal::ONE {
            // Someone else saves it first: our copy goes stale.
            let theirs = wallet.copy().balance(Decimal::new(2, 0)).build()?;
            self.wallets.update_no_result(None, &theirs).await?;
            return plan.update(wallet.copy().balance(Decimal::new(99, 0)).build()?);
        }
        if *wallet.balance() == Decimal::new(2, 0) && wallet.version() == 2 {
            return plan.update(wallet.copy().build()?);
        }
        // Third call (no_retry run): stale again.
        let theirs = wallet.copy().build()?;
        self.wallets.update_no_result(None, &theirs).await?;
        plan.update(wallet)
    }
}

#[derive(Debug)]
struct Flaky;

impl std::fmt::Display for Flaky {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("flaky")
    }
}

impl std::error::Error for Flaky {}

/// Fails twice with `Flaky`, then succeeds.
struct FailsTwice {
    calls: Arc<AtomicU32>,
}

#[action]
impl FailsTwice {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &OwnerParams) -> Result<(), Error> {
        if self.calls.fetch_add(1, Ordering::SeqCst) < 2 {
            return Err(Error::action(Flaky));
        }
        Ok(())
    }
}

/// Generic, so its name must leave the generic arguments out.
struct Echo<T>(PhantomData<fn() -> T>);

#[action]
impl<T: 'static> Echo<T> {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &OwnerParams) -> Result<(), Error> {
        Ok(())
    }
}

/// Its `impl AsyncAction` written by hand: the trait stays public, and an impl without
/// `#[action]` works as before.
struct DoesNothing;

impl AsyncAction for DoesNothing {
    type Params = OwnerParams;
    type Result = ();

    async fn perform(
        &self,
        _plan: &mut ActionPlan,
        _principal: Option<&str>,
        _params: &OwnerParams,
    ) -> Result<(), Error> {
        Ok(())
    }
}

/// Its flattened field writes `modelId`, the key the event log writes from the wallet.
#[ekbatan::model_event(Wallet)]
pub struct WalletRelabelledEvent {
    #[serde(flatten)]
    pub source: Source,
}

#[derive(Clone, Debug, Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub model_id: String,
}

struct WritesItsOwnModelId;

#[action]
impl WritesItsOwnModelId {
    async fn perform(&self, plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        let wallet = Wallet::create_wallet(
            GLOBAL,
            params.owner_id,
            "EUR",
            Decimal::ONE,
            SystemClock.instant(),
        )
        .with_event(WalletRelabelledEvent {
            source: Source {
                model_id: "not-the-wallet".to_owned(),
            },
        })
        .build()?;
        plan.add(wallet)?;
        Ok(())
    }
}

struct StagesTwice;

#[action]
impl StagesTwice {
    async fn perform(&self, plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        let wallet = plan.add(open(GLOBAL, params.owner_id))?;
        plan.update(wallet)?;
        Ok(())
    }
}
