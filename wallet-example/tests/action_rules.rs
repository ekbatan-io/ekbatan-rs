//! What an action may do and what the executor does around it, as the learn pages say
//! (docs/learn/actions.md, the-dual-write-trap.md, wiring-a-service.md), on real databases:
//!
//! - a repository's `add` called from inside `perform` writes at once, outside the action: it
//!   stays when the action fails, and it writes no event;
//! - an action run by the executor from inside another `perform` commits on its own, and stays
//!   committed when the outer one fails;
//! - a stale record is run once more by default, about 100 ms later; a policy of 0 retries turns
//!   that off, and `with_retry` for stale records replaces the default one;
//! - a panic in `perform` reaches the caller and writes nothing;
//! - a stale record on a later shard of a cross-shard call runs the whole action again, and the
//!   shard that had committed commits the new try's row too;
//! - an action that was never registered, and a staged type with no repository, are refused
//!   with the errors the pages show.
//!
//! The ledger of these claims is docs/DOCS-CLAIMS-LEDGER-learn.md.

mod common;

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant as StdInstant};

use ekbatan::action::{
    ActionPlan, ActionRegistry, EventEntity, EventEntityRepository, ExecutionConfiguration,
    RetryConfig, RetryOn,
};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, Dialect, Error, Model, Persistable, ShardIdentifier, ShardedId, SystemClock, action,
    action_params,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{WalletCreateAction, wallet_create_action};
use wallet_example::model::{Notification, Wallet};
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

#[action_params]
struct OwnerParams {
    owner_id: Uuid,
}

#[action_params]
struct WalletParams {
    wallet_id: Uuid,
}

#[action_params]
struct StaleTarget {
    owner_id: Uuid,
    wallet_id: Uuid,
}

fn open(shard: ShardIdentifier, owner: Uuid) -> Wallet {
    Wallet::create_wallet(shard, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

/// Writes a wallet with the repository from inside `perform`, stages nothing, then fails.
struct DirectWriteThenFail {
    wallets: Arc<WalletRepository>,
}

#[action]
impl DirectWriteThenFail {
    async fn perform(&self, _plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        self.wallets
            .add(None, &open(GLOBAL, params.owner_id))
            .await?;
        Err(Error::Invalid("failing after the direct write".to_owned()))
    }
}

/// Writes a wallet with the repository from inside `perform`, stages nothing, succeeds.
struct DirectWrite {
    wallets: Arc<WalletRepository>,
}

#[action]
impl DirectWrite {
    async fn perform(&self, _plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        self.wallets
            .add(None, &open(GLOBAL, params.owner_id))
            .await?;
        Ok(())
    }
}

/// Runs another action through the executor, then fails.
struct Outer {
    executor: Arc<OnceLock<Arc<AsyncActionExecutor>>>,
}

#[action]
impl Outer {
    async fn perform(&self, _plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        let executor = self.executor.get().expect("the executor");
        executor
            .execute::<WalletCreateAction>(
                None,
                wallet_create_action::Params {
                    country_code: None,
                    owner_id: params.owner_id,
                    currency: "EUR".to_owned(),
                    initial_balance: Decimal::ONE,
                },
            )
            .await?;
        Err(Error::Invalid("the outer action fails".to_owned()))
    }
}

/// Always stale: it saves the wallet itself between its read and the commit. Notes each try.
struct AlwaysStale {
    wallets: Arc<WalletRepository>,
    tries: Arc<Mutex<Vec<StdInstant>>>,
}

#[action]
impl AlwaysStale {
    async fn perform(&self, plan: &mut ActionPlan, params: &WalletParams) -> Result<Wallet, Error> {
        self.tries.lock().unwrap().push(StdInstant::now());
        let id = ShardedId::from_uuid(params.wallet_id);
        let wallet = self.wallets.get_by_id(&id).await?;
        self.wallets
            .update_no_result(None, &wallet.copy().build()?)
            .await?;
        plan.update(wallet)
    }
}

/// Fails with a stale record every time, and counts its tries.
struct Counting {
    calls: Arc<AtomicU32>,
}

#[action]
impl Counting {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &OwnerParams) -> Result<(), Error> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(Error::StaleRecord {
            table: "wallets".to_owned(),
            id: "x".to_owned(),
            version: 1,
        })
    }
}

struct Panics;

#[action]
impl Panics {
    async fn perform(&self, plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        plan.add(open(GLOBAL, params.owner_id))?;
        panic!("perform panicked");
    }
}

/// Adds a wallet on GLOBAL, and updates a MEXICO wallet it saves itself first: GLOBAL commits,
/// then MEXICO's update matches no row.
struct CommitsGlobalThenStaleOnMexico {
    wallets: Arc<WalletRepository>,
    tries: Arc<AtomicU32>,
}

#[action]
impl CommitsGlobalThenStaleOnMexico {
    async fn perform(&self, plan: &mut ActionPlan, params: &StaleTarget) -> Result<(), Error> {
        self.tries.fetch_add(1, Ordering::SeqCst);
        plan.add(open(GLOBAL, params.owner_id))?;
        let id = ShardedId::from_uuid(params.wallet_id);
        let wallet = self.wallets.get_by_id(&id).await?;
        self.wallets
            .update_no_result(None, &wallet.copy().build()?)
            .await?;
        plan.update(wallet)?;
        Ok(())
    }
}

/// Never registered with the executor.
struct Unregistered;

#[action]
impl Unregistered {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &OwnerParams) -> Result<(), Error> {
        Ok(())
    }
}

/// Stages a notification, for an executor with no repository for it.
struct StagesANotification;

#[action]
impl StagesANotification {
    async fn perform(&self, plan: &mut ActionPlan, _params: &OwnerParams) -> Result<(), Error> {
        plan.add(
            Notification::create_notification(Uuid::new_v4(), "DEPOSIT", "alice", "hi").build()?,
        )?;
        Ok(())
    }
}

async fn events(registry: &AsyncDatabaseRegistry, shard: ShardIdentifier) -> Vec<EventEntity> {
    let mut db = registry.primary(shard).unwrap();
    EventEntityRepository::find_all(&mut db).await.unwrap()
}

fn about(rows: &[EventEntity], wallet: &Wallet) -> usize {
    let id = wallet.id().to_string();
    rows.iter()
        .filter(|e| e.model_id.as_deref() == Some(&*id))
        .count()
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let nested = Arc::new(OnceLock::new());
    let tries = Arc::new(Mutex::new(Vec::new()));
    let calls = Arc::new(AtomicU32::new(0));
    let two_shard_tries = Arc::new(AtomicU32::new(0));
    let executor = Arc::new(
        AsyncActionExecutor::builder()
            .namespace("example.wallet")
            .database_registry(registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(WalletCreateAction {
                        clock: Arc::new(SystemClock),
                    })
                    .with_action(DirectWriteThenFail {
                        wallets: wallets.clone(),
                    })
                    .with_action(DirectWrite {
                        wallets: wallets.clone(),
                    })
                    .with_action(Outer {
                        executor: nested.clone(),
                    })
                    .with_action(AlwaysStale {
                        wallets: wallets.clone(),
                        tries: tries.clone(),
                    })
                    .with_action(Counting {
                        calls: calls.clone(),
                    })
                    .with_action(Panics)
                    .with_action(CommitsGlobalThenStaleOnMexico {
                        wallets: wallets.clone(),
                        tries: two_shard_tries.clone(),
                    })
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets.clone())
                    .with_repository(Arc::new(NotificationRepository::new(registry.clone())))
                    .build(),
            )
            .build()
            .unwrap(),
    );
    nested.set(executor.clone()).ok().unwrap();

    // A repository write from inside `perform` is not the action's: it stays when the action
    // fails, and neither it nor the failed action leaves an event row.
    let owner = Uuid::new_v4();
    let failed = executor
        .execute::<DirectWriteThenFail>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(matches!(failed, Err(Error::Invalid(_))), "{failed:?}");
    let written = wallets.find_all_by_owner_id(owner).await.unwrap();
    assert_eq!(
        written.len(),
        1,
        "the direct write stayed after the action failed"
    );
    let rows = events(&registry, GLOBAL).await;
    assert_eq!(about(&rows, &written[0]), 0);
    assert!(!rows.iter().any(|e| e.action_name == "DirectWriteThenFail"));
    // And when the action succeeds, its only row is its own, with no event.
    let owner = Uuid::new_v4();
    executor
        .execute::<DirectWrite>(None, OwnerParams { owner_id: owner })
        .await
        .unwrap();
    let written = wallets.find_all_by_owner_id(owner).await.unwrap();
    assert_eq!(written.len(), 1);
    let rows = events(&registry, GLOBAL).await;
    assert_eq!(about(&rows, &written[0]), 0, "no WalletCreatedEvent");
    let own: Vec<_> = rows
        .iter()
        .filter(|e| e.action_name == "DirectWrite")
        .collect();
    assert_eq!(own.len(), 1);
    assert!(own[0].event_type.is_none());
    say("a repository add inside perform: written at once, kept on failure, no event row");

    // A nested action commits on its own, with its event, and stays when the outer one fails.
    let owner = Uuid::new_v4();
    let outer = executor
        .execute::<Outer>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(matches!(outer, Err(Error::Invalid(_))), "{outer:?}");
    let inner = wallets.find_all_by_owner_id(owner).await.unwrap();
    assert_eq!(inner.len(), 1, "the inner action's wallet stayed");
    let rows = events(&registry, GLOBAL).await;
    assert_eq!(about(&rows, &inner[0]), 1);
    assert!(!rows.iter().any(|e| e.action_name == "Outer"));
    say("an action run from inside perform: committed on its own, kept when the outer failed");

    // By default a stale record is run once more, 100 ms later, then returned.
    let target = wallets
        .add(None, &open(GLOBAL, Uuid::new_v4()))
        .await
        .unwrap();
    let stale = executor
        .execute::<AlwaysStale>(
            None,
            WalletParams {
                wallet_id: target.id().uuid(),
            },
        )
        .await;
    assert!(matches!(stale, Err(Error::StaleRecord { .. })), "{stale:?}");
    let times = tries.lock().unwrap().clone();
    assert_eq!(times.len(), 2, "one try and one retry");
    let gap = times[1] - times[0];
    assert!(
        gap >= Duration::from_millis(100) && gap < Duration::from_secs(1),
        "{gap:?}"
    );
    say(&format!(
        "a stale record, by default: run twice, {gap:?} apart"
    ));

    // 0 retries turns it off; `with_retry` for stale records replaces the default policy;
    // `no_retry` removes it.
    let tries_with = async |config: &ExecutionConfiguration| {
        calls.store(0, Ordering::SeqCst);
        let _ = executor
            .execute_with::<Counting>(None, OwnerParams { owner_id: owner }, config)
            .await;
        calls.load(Ordering::SeqCst)
    };
    let zero = ExecutionConfiguration::builder().with_retry(
        RetryOn::stale_record(),
        RetryConfig::new(0, Duration::from_millis(1)),
    );
    assert_eq!(tries_with(&zero).await, 1);
    let three = ExecutionConfiguration::builder().with_retry(
        RetryOn::stale_record(),
        RetryConfig::new(3, Duration::from_millis(1)),
    );
    assert_eq!(three.retry_config_list().len(), 1);
    assert_eq!(tries_with(&three).await, 4);
    assert_eq!(
        tries_with(&ExecutionConfiguration::builder().no_retry()).await,
        1
    );
    say("0 retries: 1 try; with_retry(stale, 3): 4 tries, the default replaced; no_retry: 1");

    // `default_execution_configuration` on the builder is every call's configuration.
    let calls_without_retry = Arc::new(AtomicU32::new(0));
    let no_retry_by_default = AsyncActionExecutor::builder()
        .namespace("example.wallet")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(Counting {
                    calls: calls_without_retry.clone(),
                })
                .build(),
        )
        .repository_registry(RepositoryRegistry::builder().build())
        .default_execution_configuration(ExecutionConfiguration::builder().no_retry())
        .build()
        .unwrap();
    let refused = no_retry_by_default
        .execute::<Counting>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(
        matches!(refused, Err(Error::StaleRecord { .. })),
        "{refused:?}"
    );
    assert_eq!(calls_without_retry.load(Ordering::SeqCst), 1);
    say("default_execution_configuration(no_retry): execute runs a stale action once");

    // A panic in `perform` reaches the caller, and nothing is written: no wallet, no row.
    let owner = Uuid::new_v4();
    let caller = executor.clone();
    let panicked = tokio::spawn(async move {
        caller
            .execute::<Panics>(None, OwnerParams { owner_id: owner })
            .await
    })
    .await;
    assert!(panicked.unwrap_err().is_panic());
    assert!(
        wallets
            .find_all_by_owner_id(owner)
            .await
            .unwrap()
            .is_empty()
    );
    assert!(
        !events(&registry, GLOBAL)
            .await
            .iter()
            .any(|e| e.action_name == "Panics")
    );
    say("a panic in perform: the caller sees it, nothing is written");

    // A stale record on MEXICO after GLOBAL committed: the whole action runs again, and GLOBAL
    // commits the second try's wallet as well.
    let owner = Uuid::new_v4();
    let target = wallets
        .add(None, &open(MEXICO, Uuid::new_v4()))
        .await
        .unwrap();
    let stale = executor
        .execute_with::<CommitsGlobalThenStaleOnMexico>(
            None,
            StaleTarget {
                owner_id: owner,
                wallet_id: target.id().uuid(),
            },
            &ExecutionConfiguration::builder().allow_cross_shard(true),
        )
        .await;
    assert!(matches!(stale, Err(Error::StaleRecord { .. })), "{stale:?}");
    assert_eq!(two_shard_tries.load(Ordering::SeqCst), 2);
    assert_eq!(wallets.find_all_by_owner_id(owner).await.unwrap().len(), 2);
    say("stale on the second shard: the action ran twice, the first shard committed twice");

    // An action that was never registered, and a staged type the executor has no repository for.
    let unregistered = executor
        .execute::<Unregistered>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(
        matches!(&unregistered, Err(Error::Invalid(m)) if m == "No action registered for class Unregistered"),
        "{unregistered:?}"
    );
    let no_repository = AsyncActionExecutor::builder()
        .namespace("example.wallet")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(StagesANotification)
                .build(),
        )
        .repository_registry(RepositoryRegistry::builder().build())
        .build()
        .unwrap();
    let staged = no_repository
        .execute::<StagesANotification>(None, OwnerParams { owner_id: owner })
        .await;
    assert!(
        matches!(&staged, Err(Error::Unexpected(m)) if m.starts_with("No repository found for entity type: Notification.")),
        "{staged:?}"
    );
    say("not registered: Invalid(No action registered for class ...); no repository: refused");

    registry.close().await;
}
