//! Java's `ShardedWalletIntegrationTest` (postgres-sharded) and `SimpleWalletIntegrationTest`
//! (postgres-simple), ported case by case. Java runs them on PostgreSQL only; here each runs on
//! PostgreSQL, MySQL, MariaDB and SQLite, two shards each (the common helpers' GLOBAL 0/0 and
//! MEXICO 1/0). Each case is a function named after Java's, and prints its name as it passes.
//!
//! Java's sharded `WalletCreateAction` (DE on the global shard, MX on Mexico's, AU on 2/0, a shard
//! with no database), `WalletCreateMultiShardAction` and `WalletCreateThenFailMultiShardAction` are
//! written here, as Java's test module writes them; the simple suite runs the example's own
//! create, deposit and close actions. As in Java, the cases share one database per shard, so each
//! counts rows before and after.

mod common;

use std::sync::Arc;

use ekbatan::action::{ActionRegistry, ExecutionConfiguration};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Clock, Dialect, Error, Model, Persistable, ShardIdentifier, ShardedId, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::action::{
    WalletCloseAction, WalletCreateAction, WalletDepositMoneyAction, wallet_close_action,
    wallet_create_action, wallet_deposit_money_action,
};
use wallet_example::model::{Wallet, WalletState};
use wallet_example::repository::WalletRepository;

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

/// A shard with no database: Java's `AUSTRALIA_SHARD`.
const AUSTRALIA: ShardIdentifier = ShardIdentifier::new(2, 0);

/// Java's postgres-sharded actions, under Java's names.
mod sharded {
    use std::sync::Arc;

    use ekbatan::action::ActionPlan;
    use ekbatan::aio::AsyncRepository;
    use ekbatan::{Clock, Error, Model, ShardedId, action, action_params};
    use rust_decimal::Decimal;
    use uuid::Uuid;
    use wallet_example::model::Wallet;
    use wallet_example::repository::WalletRepository;

    use super::{AUSTRALIA, GLOBAL, MEXICO};

    /// Java's `WalletCreateAction.Params`.
    #[action_params]
    pub struct CreateParams {
        pub country_code: String,
    }

    /// Java's sharded `WalletCreateAction`: MX on Mexico's shard, AU on 2/0, anything else on the
    /// global shard; an EUR wallet of 10.
    pub struct WalletCreateAction {
        pub clock: Arc<dyn Clock>,
    }

    #[action]
    impl WalletCreateAction {
        async fn perform(
            &self,
            plan: &mut ActionPlan,
            params: &CreateParams,
        ) -> Result<Wallet, Error> {
            let shard = match params.country_code.as_str() {
                "MX" => MEXICO,
                "AU" => AUSTRALIA,
                _ => GLOBAL,
            };
            let wallet = Wallet::create_wallet(
                shard,
                Uuid::new_v4(),
                "EUR",
                Decimal::TEN,
                self.clock.instant(),
            )
            .build()?;
            plan.add(wallet)
        }
    }

    /// Java's `WalletCreateMultiShardAction.Params`: none.
    #[action_params]
    pub struct NoParams {}

    /// Java's `WalletCreateMultiShardAction`: an EUR wallet of 10 on the global shard and an MXN
    /// wallet of 100 on Mexico's.
    pub struct WalletCreateMultiShardAction {
        pub clock: Arc<dyn Clock>,
    }

    #[action]
    impl WalletCreateMultiShardAction {
        async fn perform(
            &self,
            plan: &mut ActionPlan,
            _params: &NoParams,
        ) -> Result<Wallet, Error> {
            let global = Wallet::create_wallet(
                GLOBAL,
                Uuid::new_v4(),
                "EUR",
                Decimal::TEN,
                self.clock.instant(),
            )
            .build()?;
            let global = plan.add(global)?;
            let mexico = Wallet::create_wallet(
                MEXICO,
                Uuid::new_v4(),
                "MXN",
                Decimal::new(100, 0),
                self.clock.instant(),
            )
            .build()?;
            plan.add(mexico)?;
            Ok(global)
        }
    }

    /// Java's `WalletCreateThenFailMultiShardAction.Params`.
    #[action_params]
    pub struct ThenFailParams {
        pub mexico_wallet_id: ShardedId<Wallet>,
    }

    /// Java's `WalletCreateThenFailMultiShardAction`: a new wallet on the global shard, and an
    /// update of an existing Mexico wallet at a version no row has (999), so Mexico's transaction
    /// fails its version check after the global one committed.
    pub struct WalletCreateThenFailMultiShardAction {
        pub clock: Arc<dyn Clock>,
        pub wallet_repository: Arc<WalletRepository>,
    }

    #[action]
    impl WalletCreateThenFailMultiShardAction {
        async fn perform(
            &self,
            plan: &mut ActionPlan,
            params: &ThenFailParams,
        ) -> Result<Wallet, Error> {
            let global = Wallet::create_wallet(
                GLOBAL,
                Uuid::new_v4(),
                "EUR",
                Decimal::TEN,
                self.clock.instant(),
            )
            .build()?;
            let global = plan.add(global)?;
            let mexico = self
                .wallet_repository
                .get_by_id(&params.mexico_wallet_id)
                .await?;
            plan.update(mexico.copy().version(999).build()?)?;
            Ok(global)
        }
    }
}

/// What the sharded cases share: Java's static fields.
struct Sharded<'a> {
    cluster: &'a Cluster,
    database_registry: AsyncDatabaseRegistry,
    wallet_repo: Arc<WalletRepository>,
    executor: AsyncActionExecutor,
}

impl Sharded<'_> {
    async fn create(&self, country_code: &str) -> Wallet {
        self.executor
            .execute::<sharded::WalletCreateAction>(
                Some("test-user"),
                sharded::CreateParams {
                    country_code: country_code.to_owned(),
                },
            )
            .await
            .unwrap()
    }

    /// Java's `singleShardRegistry(shard)`: a wallet repository that knows only that shard.
    fn single_shard_repo(&self, shard: ShardIdentifier) -> WalletRepository {
        let manager = self.database_registry.transaction_manager(shard).unwrap();
        WalletRepository::new(AsyncDatabaseRegistry::new(shard, [manager]).unwrap())
    }

    async fn number(&self, shard: ShardIdentifier, sql: &str) -> i64 {
        let s = self.cluster.shard(shard);
        s.server.numbers(&s.database, sql).await[0]
    }

    /// Java's `countWallets(shard)`.
    async fn count_wallets(&self, shard: ShardIdentifier) -> i64 {
        self.number(shard, "SELECT COUNT(*) FROM wallets").await
    }

    /// Java's `countActionEvents(shard)`: the actions with a row in the shard's event log.
    async fn count_action_events(&self, shard: ShardIdentifier) -> i64 {
        let events = eventlog_table(self.cluster.dialect, "events");
        self.number(
            shard,
            &format!("SELECT COUNT(DISTINCT action_id) FROM {events}"),
        )
        .await
    }

    /// Java's `fetchActionEventIds(shard)`.
    async fn fetch_action_event_ids(&self, shard: ShardIdentifier) -> Vec<String> {
        let events = eventlog_table(self.cluster.dialect, "events");
        let s = self.cluster.shard(shard);
        s.server
            .texts(
                &s.database,
                &format!("SELECT DISTINCT action_id FROM {events}"),
            )
            .await
            .into_iter()
            .map(|id| id.to_lowercase())
            .collect()
    }
}

fn sharded_fixture(cluster: &Cluster, database_registry: AsyncDatabaseRegistry) -> Sharded<'_> {
    let wallet_repo = Arc::new(WalletRepository::new(database_registry.clone()));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let actions = ActionRegistry::builder()
        .with_action(sharded::WalletCreateAction {
            clock: clock.clone(),
        })
        .with_action(sharded::WalletCreateMultiShardAction {
            clock: clock.clone(),
        })
        .with_action(sharded::WalletCreateThenFailMultiShardAction {
            clock: clock.clone(),
            wallet_repository: wallet_repo.clone(),
        })
        .build();
    let executor = AsyncActionExecutor::builder()
        .namespace("test.sharded")
        .database_registry(database_registry.clone())
        .action_registry(actions)
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallet_repo.clone())
                .build(),
        )
        .clock(clock)
        .build()
        .unwrap();
    Sharded {
        cluster,
        database_registry,
        wallet_repo,
        executor,
    }
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let say = |case: &str| println!("[{dialect:?}] {case}");

    // Java's ShardedWalletIntegrationTest
    let t = sharded_fixture(&cluster, registry.clone());
    single_shard_action_persists_wallet_to_correct_shard(&t).await;
    say("single_shard_action_persists_wallet_to_correct_shard");
    wallets_are_isolated_between_shards(&t).await;
    say("wallets_are_isolated_between_shards");
    single_shard_action_events_on_correct_shard(&t).await;
    say("single_shard_action_events_on_correct_shard");
    cross_shard_action_throws_by_default(&t).await;
    say("cross_shard_action_throws_by_default");
    cross_shard_action_throws_with_explicit_disallow(&t).await;
    say("cross_shard_action_throws_with_explicit_disallow");
    cross_shard_action_no_data_persisted_when_rejected(&t).await;
    say("cross_shard_action_no_data_persisted_when_rejected");
    cross_shard_action_allowed_persists_data_and_events_correctly(&t).await;
    say("cross_shard_action_allowed_persists_data_and_events_correctly");
    cross_shard_partial_commit_keeps_committed_shard_and_rolls_back_the_failing_one(&t).await;
    say("cross_shard_partial_commit_keeps_committed_shard_and_rolls_back_the_failing_one");
    unregistered_shard_wallet_persisted_to_default_shard(&t).await;
    say("unregistered_shard_wallet_persisted_to_default_shard");
    unregistered_shard_wallet_findable_alongside_registered_shards(&t).await;
    say("unregistered_shard_wallet_findable_alongside_registered_shards");
    unregistered_shard_wallet_action_events_on_default_shard(&t).await;
    say("unregistered_shard_wallet_action_events_on_default_shard");
    unregistered_shard_wallets_coexist_with_default_shard_wallets(&t).await;
    say("unregistered_shard_wallets_coexist_with_default_shard_wallets");

    // Java's SimpleWalletIntegrationTest: one database (the global shard alone).
    let single =
        AsyncDatabaseRegistry::new(GLOBAL, [registry.transaction_manager(GLOBAL).unwrap()])
            .unwrap();
    let s = simple_fixture(&cluster, single);
    create_action_persists_wallet_and_emits_created_event(&s).await;
    say("create_action_persists_wallet_and_emits_created_event");
    deposit_action_updates_balance_and_emits_deposited_event(&s).await;
    say("deposit_action_updates_balance_and_emits_deposited_event");
    close_action_transitions_state_and_emits_closed_event(&s).await;
    say("close_action_transitions_state_and_emits_closed_event");
    each_action_writes_one_row_per_event(&s).await;
    say("each_action_writes_one_row_per_event");
}

// ------------------------------------------------------------------ single-shard tests

async fn single_shard_action_persists_wallet_to_correct_shard(t: &Sharded<'_>) {
    // WHEN
    let wallet = t.create("DE").await;

    // THEN - wallet on global shard
    let global_only_repo = t.single_shard_repo(GLOBAL);
    assert!(
        global_only_repo
            .find_by_id(wallet.id())
            .await
            .unwrap()
            .is_some()
    );
    // AND - not on mexico shard
    let mexico_only_repo = t.single_shard_repo(MEXICO);
    assert!(
        mexico_only_repo
            .find_by_id(wallet.id())
            .await
            .unwrap()
            .is_none()
    );
}

async fn wallets_are_isolated_between_shards(t: &Sharded<'_>) {
    // WHEN
    let global_wallet = t.create("DE").await;
    let mexico_wallet = t.create("MX").await;

    // THEN - sharded repo finds both
    assert!(
        t.wallet_repo
            .find_by_id(global_wallet.id())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        t.wallet_repo
            .find_by_id(mexico_wallet.id())
            .await
            .unwrap()
            .is_some()
    );
    // AND - per-shard isolation
    let global_only_repo = t.single_shard_repo(GLOBAL);
    let mexico_only_repo = t.single_shard_repo(MEXICO);
    assert!(
        global_only_repo
            .find_by_id(global_wallet.id())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        global_only_repo
            .find_by_id(mexico_wallet.id())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        mexico_only_repo
            .find_by_id(mexico_wallet.id())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        mexico_only_repo
            .find_by_id(global_wallet.id())
            .await
            .unwrap()
            .is_none()
    );
}

async fn single_shard_action_events_on_correct_shard(t: &Sharded<'_>) {
    // GIVEN
    let before_global = t.count_action_events(GLOBAL).await;
    let before_mexico = t.count_action_events(MEXICO).await;

    // WHEN
    t.create("MX").await;

    // THEN - one new action's events on mexico shard
    assert_eq!(t.count_action_events(MEXICO).await, before_mexico + 1);
    // AND - none on global shard
    assert_eq!(t.count_action_events(GLOBAL).await, before_global);
}

// ------------------------------------------------------------------ cross-shard enforcement

async fn cross_shard_action_throws_by_default(t: &Sharded<'_>) {
    // WHEN / THEN - default config disallows cross-shard
    let refused = t
        .executor
        .execute::<sharded::WalletCreateMultiShardAction>(Some("test-user"), sharded::NoParams {})
        .await;
    assert!(
        matches!(refused, Err(Error::CrossShard { .. })),
        "{refused:?}"
    );
}

async fn cross_shard_action_throws_with_explicit_disallow(t: &Sharded<'_>) {
    // GIVEN
    let config = ExecutionConfiguration::builder().allow_cross_shard(false);

    // WHEN / THEN
    let refused = t
        .executor
        .execute_with::<sharded::WalletCreateMultiShardAction>(
            Some("test-user"),
            sharded::NoParams {},
            &config,
        )
        .await;
    assert!(
        matches!(refused, Err(Error::CrossShard { .. })),
        "{refused:?}"
    );
}

async fn cross_shard_action_no_data_persisted_when_rejected(t: &Sharded<'_>) {
    // GIVEN
    let before_global = t.count_wallets(GLOBAL).await;
    let before_mexico = t.count_wallets(MEXICO).await;

    // WHEN
    let _ = t
        .executor
        .execute::<sharded::WalletCreateMultiShardAction>(Some("test-user"), sharded::NoParams {})
        .await;

    // THEN - no new wallets on either shard
    assert_eq!(t.count_wallets(GLOBAL).await, before_global);
    assert_eq!(t.count_wallets(MEXICO).await, before_mexico);
}

// ------------------------------------------------------------------ cross-shard allowed

async fn cross_shard_action_allowed_persists_data_and_events_correctly(t: &Sharded<'_>) {
    // GIVEN
    let config = ExecutionConfiguration::builder().allow_cross_shard(true);
    let before_global_wallets = t.count_wallets(GLOBAL).await;
    let before_mexico_wallets = t.count_wallets(MEXICO).await;
    let before_global_events = t.count_action_events(GLOBAL).await;
    let before_mexico_events = t.count_action_events(MEXICO).await;

    // WHEN
    t.executor
        .execute_with::<sharded::WalletCreateMultiShardAction>(
            Some("test-user"),
            sharded::NoParams {},
            &config,
        )
        .await
        .unwrap();

    // THEN - one new wallet on each shard
    assert_eq!(t.count_wallets(GLOBAL).await, before_global_wallets + 1);
    assert_eq!(t.count_wallets(MEXICO).await, before_mexico_wallets + 1);
    // AND - EUR wallet on global, MXN wallet on mexico
    let global_wallets = t.single_shard_repo(GLOBAL).find_all().await.unwrap();
    let mexico_wallets = t.single_shard_repo(MEXICO).find_all().await.unwrap();
    assert!(global_wallets.iter().any(|w| w.currency() == "EUR"));
    assert!(mexico_wallets.iter().any(|w| w.currency() == "MXN"));
    // AND - the action's events written to both shards
    assert_eq!(
        t.count_action_events(GLOBAL).await,
        before_global_events + 1
    );
    assert_eq!(
        t.count_action_events(MEXICO).await,
        before_mexico_events + 1
    );
    // AND - the two shards' rows share the same action id
    let global_ids = t.fetch_action_event_ids(GLOBAL).await;
    let mexico_ids = t.fetch_action_event_ids(MEXICO).await;
    assert!(
        global_ids.iter().any(|id| mexico_ids.contains(id)),
        "{global_ids:?} {mexico_ids:?}"
    );
}

async fn cross_shard_partial_commit_keeps_committed_shard_and_rolls_back_the_failing_one(
    t: &Sharded<'_>,
) {
    // GIVEN - an existing wallet on MEXICO for the action to stale-update
    let mexico_wallet = t.create("MX").await;
    let before_global_wallets = t.count_wallets(GLOBAL).await;
    let before_mexico_wallets = t.count_wallets(MEXICO).await;
    // AND - cross-shard allowed, retries off so the action runs exactly once
    let config = ExecutionConfiguration::builder()
        .allow_cross_shard(true)
        .no_retry();

    // WHEN - GLOBAL commits, then MEXICO fails its optimistic-lock check
    let failed = t
        .executor
        .execute_with::<sharded::WalletCreateThenFailMultiShardAction>(
            Some("test-user"),
            sharded::ThenFailParams {
                mexico_wallet_id: *mexico_wallet.id(),
            },
            &config,
        )
        .await;
    assert!(
        matches!(failed, Err(Error::StaleRecord { .. })),
        "{failed:?}"
    );

    // THEN - the already-committed shard stays committed; there is no cross-shard rollback
    assert_eq!(t.count_wallets(GLOBAL).await, before_global_wallets + 1);
    // AND - the failing shard rolled back
    assert_eq!(t.count_wallets(MEXICO).await, before_mexico_wallets);
}

// ------------------------------------------------------------------ unregistered shard -> default

async fn unregistered_shard_wallet_persisted_to_default_shard(t: &Sharded<'_>) {
    // GIVEN
    let before_global = t.count_wallets(GLOBAL).await;
    let before_mexico = t.count_wallets(MEXICO).await;

    // WHEN - AU maps to shard 2/0, which has no database: falls back to global
    let wallet = t.create("AU").await;
    assert_eq!(wallet.id().shard(), AUSTRALIA);

    // THEN - wallet on global shard
    assert_eq!(t.count_wallets(GLOBAL).await, before_global + 1);
    // AND - not on mexico shard
    assert_eq!(t.count_wallets(MEXICO).await, before_mexico);
    // AND - findable via the sharded repo
    assert!(
        t.wallet_repo
            .find_by_id(wallet.id())
            .await
            .unwrap()
            .is_some()
    );
}

async fn unregistered_shard_wallet_findable_alongside_registered_shards(t: &Sharded<'_>) {
    // GIVEN
    let global_wallet = t.create("DE").await;
    let mexico_wallet = t.create("MX").await;
    let australia_wallet = t.create("AU").await;

    // THEN - all three findable via the sharded repo
    for wallet in [&global_wallet, &mexico_wallet, &australia_wallet] {
        assert!(
            t.wallet_repo
                .find_by_id(wallet.id())
                .await
                .unwrap()
                .is_some()
        );
    }
}

async fn unregistered_shard_wallet_action_events_on_default_shard(t: &Sharded<'_>) {
    // GIVEN
    let before_global = t.count_action_events(GLOBAL).await;
    let before_mexico = t.count_action_events(MEXICO).await;

    // WHEN
    t.create("AU").await;

    // THEN - action event on the global (default) shard
    assert_eq!(t.count_action_events(GLOBAL).await, before_global + 1);
    // AND - none on mexico shard
    assert_eq!(t.count_action_events(MEXICO).await, before_mexico);
}

async fn unregistered_shard_wallets_coexist_with_default_shard_wallets(t: &Sharded<'_>) {
    // GIVEN - DE wallet (global shard) and AU wallet (unregistered -> global shard)
    let de_wallet = t.create("DE").await;
    let au_wallet = t.create("AU").await;

    // THEN - both physically on the global shard
    let global_only_repo = t.single_shard_repo(GLOBAL);
    assert!(
        global_only_repo
            .find_by_id(de_wallet.id())
            .await
            .unwrap()
            .is_some()
    );
    assert!(
        global_only_repo
            .find_by_id(au_wallet.id())
            .await
            .unwrap()
            .is_some()
    );
    // AND - neither on mexico shard
    let mexico_only_repo = t.single_shard_repo(MEXICO);
    assert!(
        mexico_only_repo
            .find_by_id(de_wallet.id())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        mexico_only_repo
            .find_by_id(au_wallet.id())
            .await
            .unwrap()
            .is_none()
    );
}

// ------------------------------------------------------------------ Java's SimpleWalletIntegrationTest

/// What the simple cases share: one database, the example's create, deposit and close actions.
struct Simple<'a> {
    cluster: &'a Cluster,
    wallet_repo: Arc<WalletRepository>,
    executor: AsyncActionExecutor,
}

fn simple_fixture(cluster: &Cluster, database_registry: AsyncDatabaseRegistry) -> Simple<'_> {
    let wallet_repo = Arc::new(WalletRepository::new(database_registry.clone()));
    let clock: Arc<dyn Clock> = Arc::new(SystemClock);
    let executor = AsyncActionExecutor::builder()
        .namespace("test.simple")
        .database_registry(database_registry)
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: clock.clone(),
                })
                .with_action(WalletDepositMoneyAction {
                    wallet_repository: wallet_repo.clone(),
                })
                .with_action(WalletCloseAction {
                    wallet_repository: wallet_repo.clone(),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallet_repo.clone())
                .build(),
        )
        .clock(clock)
        .build()
        .unwrap();
    Simple {
        cluster,
        wallet_repo,
        executor,
    }
}

impl Simple<'_> {
    async fn create(&self, currency: &str, balance: Decimal) -> Wallet {
        self.executor
            .execute::<WalletCreateAction>(
                Some("test-user"),
                wallet_create_action::Params {
                    country_code: None,
                    owner_id: Uuid::new_v4(),
                    currency: currency.to_owned(),
                    initial_balance: balance,
                },
            )
            .await
            .unwrap()
    }

    async fn deposit(&self, wallet: &Wallet, amount: Decimal) -> Wallet {
        self.executor
            .execute::<WalletDepositMoneyAction>(
                Some("test-user"),
                wallet_deposit_money_action::Params {
                    wallet_id: *wallet.id(),
                    amount,
                    recipient: None,
                },
            )
            .await
            .unwrap()
    }

    /// Java's `eventTypes(walletId)`: the event rows of one wallet.
    async fn event_types(&self, wallet_id: &ShardedId<Wallet>) -> Vec<String> {
        let events = eventlog_table(self.cluster.dialect, "events");
        let s = self.cluster.shard(GLOBAL);
        let mut types = s
            .server
            .texts(
                &s.database,
                &format!("SELECT event_type FROM {events} WHERE model_id = '{wallet_id}'"),
            )
            .await;
        types.sort();
        types
    }

    /// Java's `countActionIds()`.
    async fn count_action_ids(&self) -> i64 {
        let events = eventlog_table(self.cluster.dialect, "events");
        let s = self.cluster.shard(GLOBAL);
        s.server
            .numbers(
                &s.database,
                &format!("SELECT COUNT(DISTINCT action_id) FROM {events}"),
            )
            .await[0]
    }
}

async fn create_action_persists_wallet_and_emits_created_event(s: &Simple<'_>) {
    // WHEN
    let wallet = s.create("EUR", Decimal::TEN).await;

    // THEN
    let persisted = s
        .wallet_repo
        .find_by_id(wallet.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(persisted.state(), WalletState::Opened);
    assert_eq!(*persisted.balance(), Decimal::TEN);
    // AND - one created event
    assert_eq!(s.event_types(wallet.id()).await, ["WalletCreatedEvent"]);
}

async fn deposit_action_updates_balance_and_emits_deposited_event(s: &Simple<'_>) {
    // GIVEN
    let wallet = s.create("USD", Decimal::new(10000, 2)).await;

    // WHEN
    s.deposit(&wallet, Decimal::new(2550, 2)).await;

    // THEN
    let persisted = s.wallet_repo.get_by_id(wallet.id()).await.unwrap();
    assert_eq!(*persisted.balance(), Decimal::new(12550, 2));
    assert_eq!(persisted.version(), wallet.version() + 1);
    // AND - both events recorded
    assert_eq!(
        s.event_types(wallet.id()).await,
        ["WalletCreatedEvent", "WalletMoneyDepositedEvent"]
    );
}

async fn close_action_transitions_state_and_emits_closed_event(s: &Simple<'_>) {
    // GIVEN
    let wallet = s.create("EUR", Decimal::ONE).await;

    // WHEN
    s.executor
        .execute::<WalletCloseAction>(
            Some("test-user"),
            wallet_close_action::Params {
                wallet_id: *wallet.id(),
            },
        )
        .await
        .unwrap();

    // THEN
    let persisted = s.wallet_repo.get_by_id(wallet.id()).await.unwrap();
    assert_eq!(persisted.state(), WalletState::Closed);
    // AND - create + close events
    assert_eq!(
        s.event_types(wallet.id()).await,
        ["WalletClosedEvent", "WalletCreatedEvent"]
    );
}

async fn each_action_writes_one_row_per_event(s: &Simple<'_>) {
    // GIVEN
    let before_count = s.count_action_ids().await;
    let wallet = s.create("EUR", Decimal::ONE).await;
    s.deposit(&wallet, Decimal::TEN).await;

    // THEN - two distinct action ids added
    assert_eq!(s.count_action_ids().await, before_count + 2);
}
