//! Java's `BaseShardedRepositoryTest`, with its `PgShardedRepositoryTest`,
//! `MysqlShardedRepositoryTest` and `MariadbShardedRepositoryTest`, ported: a sharded
//! repository's routing over two shards, on PostgreSQL, MySQL, MariaDB and SQLite. Each case is a
//! function named after Java's, in snake_case, and prints its name as it passes.
//!
//! Java's `ShardedDummyRepository` (EmbeddedBits) is the example's `WalletRepository`, and its
//! `Dummy` the wallet. Java's shard A, the default, is 0/0 (`GLOBAL`); shard B is 1/0 (`MEXICO`);
//! the unregistered shard is 2/0, which no database has. Java's
//! `transactionManager(shard).inTransaction(...)` is `in_transaction` on that shard's manager,
//! the repository joining it through `Some(tx)`; the exception Java throws inside is the block's
//! `Err`. Java's `createRepository(singleShardRegistry(shard))` is `single_shard_repository`: a
//! wallet repository over a registry holding that one shard's database, which is then its default.
//! Java's `countDummies(shard)` counts every row of that shard's table, DELETED ones too.

mod common;

use diesel::prelude::*;
use ekbatan::aio::{AsyncDatabaseRegistry, AsyncRepository, AsyncTransactionManager};
use ekbatan::{
    Clock, Dialect, Error, Instant, Persistable, ShardIdentifier, ShardedId, SystemClock,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;
use wallet_example::schema::wallets;

use common::{GLOBAL, MEXICO, start};

/// Java's `SHARD_A`, the default shard.
const SHARD_A: ShardIdentifier = GLOBAL;
/// Java's `SHARD_B`.
const SHARD_B: ShardIdentifier = MEXICO;
/// Java's `UNREGISTERED_SHARD`: no database has it, so its rows go to the default shard.
const UNREGISTERED_SHARD: ShardIdentifier = ShardIdentifier::new(2, 0);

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

/// Runs each case on `$suite`, printing its name once it passed.
macro_rules! cases {
    ($suite:expr, $dialect:expr, $($case:ident),* $(,)?) => {
        $(
            $case($suite).await;
            println!("[{:?}] {}", $dialect, stringify!($case));
        )*
    };
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    assert_eq!(registry.default_shard(), SHARD_A);
    let suite = Suite {
        repository: WalletRepository::new(registry.clone()),
        registry,
    };
    let s = &suite;
    cases!(
        s,
        dialect,
        should_add_to_correct_shard_and_find_on_that_shard,
        should_isolate_data_between_shards,
        should_update_on_correct_shard,
        should_rollback_on_correct_shard,
        should_add_without_transaction_routes_to_correct_shard,
        should_find_by_id_inside_transaction_on_correct_shard,
        should_add_all_in_transaction_on_correct_shard,
        should_update_all_in_transaction_on_correct_shard,
        should_rollback_add_all_on_correct_shard,
        transaction_on_shard_a_does_not_affect_shard_b,
        should_find_all_across_shards,
        should_count_across_shards,
        should_count_where_across_shards,
        should_find_all_where_across_shards,
        should_find_one_where_across_shards,
        should_exists_where_across_shards,
        should_exists_by_id_on_correct_shard,
        should_find_all_by_ids_across_shards,
        should_find_all_by_ids_with_nonexistent_ids,
        should_reject_add_all_across_shards,
        should_reject_add_all_no_result_across_shards,
        should_reject_update_all_across_shards,
        should_reject_update_all_no_result_across_shards,
        should_reject_cross_shard_batch_without_persisting_anything,
        should_add_unregistered_shard_to_default_shard,
        should_add_unregistered_shard_in_transaction_to_default_shard,
        should_update_unregistered_shard_on_default_shard,
        should_find_by_id_unregistered_shard_from_default_shard,
        should_exists_by_id_unregistered_shard_on_default_shard,
        should_find_all_by_ids_with_unregistered_shard,
        should_find_all_includes_unregistered_shard_data,
        should_count_includes_unregistered_shard_data,
        should_add_all_unregistered_shard_to_default_shard,
        should_reject_batch_mixing_registered_and_unregistered_shards,
        should_allow_batch_mixing_default_and_unregistered_shards,
    );
}

/// The sharded repository under test, over both shards.
struct Suite {
    registry: AsyncDatabaseRegistry,
    repository: WalletRepository,
}

impl Suite {
    /// Java's `databaseRegistry.transactionManager(shard)`.
    fn transaction_manager(&self, shard: ShardIdentifier) -> AsyncTransactionManager {
        self.registry.transaction_manager(shard).unwrap()
    }

    /// Java's `createRepository(singleShardRegistry(shard))`: a wallet repository whose registry
    /// holds only `shard`'s database (the same pools), its default shard then.
    fn single_shard_repository(&self, shard: ShardIdentifier) -> WalletRepository {
        let registry = AsyncDatabaseRegistry::builder()
            .with_database(self.transaction_manager(shard))
            .build()
            .unwrap();
        assert_eq!(registry.shards(), [shard]);
        WalletRepository::new(registry)
    }

    /// Java's `countDummies(shard)`: every row of the shard's table, on its primary.
    async fn count_dummies(&self, shard: ShardIdentifier) -> i64 {
        self.registry
            .primary(shard)
            .unwrap()
            .get_result(wallets::table.count())
            .await
            .unwrap()
    }

    async fn is_found(&self, wallet: &Wallet) -> bool {
        self.repository
            .find_by_id(wallet.id())
            .await
            .unwrap()
            .is_some()
    }
}

/// Java's `createShardedDummy(shard)`: a new EUR wallet of 10 with an id naming `shard`.
fn create_sharded_dummy(shard: ShardIdentifier) -> Wallet {
    create_sharded_dummy_in(shard, "EUR")
}

/// Java's `createShardedDummy(shard, currencyCode)`.
fn create_sharded_dummy_in(shard: ShardIdentifier, currency: &str) -> Wallet {
    Wallet::create_wallet(shard, Uuid::new_v4(), currency, Decimal::TEN, now())
        .build()
        .unwrap()
}

/// Java's `Instant.now()`, to the microsecond the databases keep.
fn now() -> Instant {
    SystemClock.instant()
}

fn ids(wallets: &[Wallet]) -> Vec<ShardedId<Wallet>> {
    wallets.iter().map(|wallet| *wallet.id()).collect()
}

/// The ids of `wallets` in order, for comparing lists whatever order the shards gave them in.
fn sorted_ids(wallets: &[Wallet]) -> Vec<Uuid> {
    let mut ids: Vec<Uuid> = wallets.iter().map(|wallet| wallet.id().uuid()).collect();
    ids.sort();
    ids
}

/// A random version-4 id, as Java's `randomUUID()`: it names no shard, so it is looked up on the
/// default one.
fn random_wallet_id() -> ShardedId<Wallet> {
    ShardedId::from_uuid(Uuid::new_v4())
}

/// The exception Java throws inside a transaction, as the block's `Err`.
fn rollback() -> Error {
    Error::Unexpected("rollback".to_owned())
}

/// The transaction ended with the block's own `Err`, so it was rolled back.
fn assert_rolled_back<T: std::fmt::Debug>(result: Result<T, Error>) {
    assert!(
        matches!(&result, Err(Error::Unexpected(m)) if m == "rollback"),
        "{result:?}"
    );
}

/// Java's `CrossShardException`: the batch's first shard, then the first that differs.
fn assert_cross_shard<T: std::fmt::Debug>(
    result: Result<T, Error>,
    first: ShardIdentifier,
    second: ShardIdentifier,
) {
    match result {
        Err(Error::CrossShard {
            first: was_first,
            second: was_second,
        }) => assert_eq!((was_first, was_second), (first, second)),
        other => panic!("not refused as cross-shard: {other:?}"),
    }
}

async fn should_add_to_correct_shard_and_find_on_that_shard(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);

    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy_a).await.map(drop))
        .await
        .unwrap();

    assert!(s.is_found(&dummy_a).await);
}

async fn should_isolate_data_between_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);

    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy_a).await.map(drop))
        .await
        .unwrap();
    s.transaction_manager(SHARD_B)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy_b).await.map(drop))
        .await
        .unwrap();

    // The sharded repository finds both, by the shard in each id.
    assert!(s.is_found(&dummy_a).await);
    assert!(s.is_found(&dummy_b).await);

    // Each shard's database holds its own wallet only.
    let shard_a_only = s.single_shard_repository(SHARD_A);
    let shard_b_only = s.single_shard_repository(SHARD_B);
    assert!(
        shard_a_only
            .find_by_id(dummy_a.id())
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(shard_a_only.find_by_id(dummy_b.id()).await.unwrap(), None);
    assert!(
        shard_b_only
            .find_by_id(dummy_b.id())
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(shard_b_only.find_by_id(dummy_a.id()).await.unwrap(), None);
}

async fn should_update_on_correct_shard(s: &Suite) {
    let dummy = create_sharded_dummy(SHARD_A);
    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy).await.map(drop))
        .await
        .unwrap();

    let updated = dummy.deposit(Decimal::from(50)).unwrap();
    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| s.repository.update(Some(tx), &updated).await.map(drop))
        .await
        .unwrap();

    let fetched = s.repository.find_by_id(dummy.id()).await.unwrap().unwrap();
    // 10 + 50
    assert_eq!(*fetched.balance(), Decimal::from(60));
}

async fn should_rollback_on_correct_shard(s: &Suite) {
    let dummy = create_sharded_dummy(SHARD_B);

    let failed = s
        .transaction_manager(SHARD_B)
        .in_transaction(async |tx| {
            s.repository.add(Some(tx), &dummy).await?;
            Err::<(), _>(rollback())
        })
        .await;
    assert_rolled_back(failed);

    assert!(!s.is_found(&dummy).await);
}

async fn should_add_without_transaction_routes_to_correct_shard(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);

    // No transaction: each goes to its id's shard's primary.
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();

    assert!(s.is_found(&dummy_a).await);
    assert!(s.is_found(&dummy_b).await);
    let shard_a_only = s.single_shard_repository(SHARD_A);
    let shard_b_only = s.single_shard_repository(SHARD_B);
    assert!(
        shard_a_only
            .find_by_id(dummy_a.id())
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(shard_a_only.find_by_id(dummy_b.id()).await.unwrap(), None);
    assert!(
        shard_b_only
            .find_by_id(dummy_b.id())
            .await
            .unwrap()
            .is_some()
    );
    assert_eq!(shard_b_only.find_by_id(dummy_a.id()).await.unwrap(), None);
}

async fn should_find_by_id_inside_transaction_on_correct_shard(s: &Suite) {
    let dummy = create_sharded_dummy(SHARD_B);
    s.transaction_manager(SHARD_B)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy).await.map(drop))
        .await
        .unwrap();

    // A ready-made read doesn't join the transaction (Java's `db(id)` neither); the wallet was
    // committed before, so it is seen.
    let found = s
        .transaction_manager(SHARD_B)
        .in_transaction(async |_| s.repository.find_by_id(dummy.id()).await)
        .await
        .unwrap();
    assert_eq!(found.map(|w| *w.id()), Some(*dummy.id()));
}

async fn should_add_all_in_transaction_on_correct_shard(s: &Suite) {
    let dummy1 = create_sharded_dummy(SHARD_A);
    let dummy2 = create_sharded_dummy(SHARD_A);

    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| {
            s.repository
                .add_all_no_result(Some(tx), &[dummy1.clone(), dummy2.clone()])
                .await
        })
        .await
        .unwrap();

    assert!(s.is_found(&dummy1).await);
    assert!(s.is_found(&dummy2).await);
    let shard_b_only = s.single_shard_repository(SHARD_B);
    assert_eq!(shard_b_only.find_by_id(dummy1.id()).await.unwrap(), None);
    assert_eq!(shard_b_only.find_by_id(dummy2.id()).await.unwrap(), None);
}

async fn should_update_all_in_transaction_on_correct_shard(s: &Suite) {
    let dummy1 = create_sharded_dummy(SHARD_A);
    let dummy2 = create_sharded_dummy(SHARD_A);
    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| {
            s.repository
                .add_all_no_result(Some(tx), &[dummy1.clone(), dummy2.clone()])
                .await
        })
        .await
        .unwrap();

    let updated1 = dummy1.deposit(Decimal::from(5)).unwrap();
    let updated2 = dummy2.deposit(Decimal::from(7)).unwrap();
    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| {
            s.repository
                .update_all_no_result(Some(tx), &[updated1, updated2])
                .await
        })
        .await
        .unwrap();

    let fetched1 = s.repository.find_by_id(dummy1.id()).await.unwrap().unwrap();
    let fetched2 = s.repository.find_by_id(dummy2.id()).await.unwrap().unwrap();
    // 10 + 5, 10 + 7
    assert_eq!(*fetched1.balance(), Decimal::from(15));
    assert_eq!(*fetched2.balance(), Decimal::from(17));
}

async fn should_rollback_add_all_on_correct_shard(s: &Suite) {
    let dummy1 = create_sharded_dummy(SHARD_B);
    let dummy2 = create_sharded_dummy(SHARD_B);

    let failed = s
        .transaction_manager(SHARD_B)
        .in_transaction(async |tx| {
            s.repository
                .add_all_no_result(Some(tx), &[dummy1.clone(), dummy2.clone()])
                .await?;
            Err::<(), _>(rollback())
        })
        .await;
    assert_rolled_back(failed);

    assert!(!s.is_found(&dummy1).await);
    assert!(!s.is_found(&dummy2).await);
}

async fn transaction_on_shard_a_does_not_affect_shard_b(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy_a).await.map(drop))
        .await
        .unwrap();
    s.transaction_manager(SHARD_B)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy_b).await.map(drop))
        .await
        .unwrap();

    let updated_a = dummy_a.deposit(Decimal::ONE_HUNDRED).unwrap();
    let failed = s
        .transaction_manager(SHARD_A)
        .in_transaction(async |tx| {
            s.repository.update(Some(tx), &updated_a).await?;
            Err::<(), _>(rollback())
        })
        .await;
    assert_rolled_back(failed);

    // Shard A's wallet is as it was: the update rolled back.
    let fetched_a = s
        .repository
        .find_by_id(dummy_a.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*fetched_a.balance(), Decimal::TEN);
    // Shard B's wallet is untouched.
    let fetched_b = s
        .repository
        .find_by_id(dummy_b.id())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(*fetched_b.balance(), Decimal::TEN);
}

async fn should_find_all_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();

    let all = ids(&s.repository.find_all().await.unwrap());

    assert!(all.contains(dummy_a.id()) && all.contains(dummy_b.id()));
}

async fn should_count_across_shards(s: &Suite) {
    let before_count = s.repository.count().await.unwrap();
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();

    assert_eq!(s.repository.count().await.unwrap(), before_count + 2);
}

async fn should_count_where_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy_in(SHARD_A, "EUR");
    let dummy_b = create_sharded_dummy_in(SHARD_B, "EUR");
    let dummy_c = create_sharded_dummy_in(SHARD_A, "USD");
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();
    s.repository.add(None, &dummy_c).await.unwrap();

    let eur_count = s
        .repository
        .count_where(wallets::currency.eq("EUR"))
        .await
        .unwrap();

    // At least the two EUR wallets, one on each shard.
    assert!(eur_count >= 2, "{eur_count}");
}

async fn should_find_all_where_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy_in(SHARD_A, "GBP");
    let dummy_b = create_sharded_dummy_in(SHARD_B, "GBP");
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();

    let gbp = ids(&s
        .repository
        .find_all_where(wallets::currency.eq("GBP"))
        .await
        .unwrap());

    assert!(gbp.contains(dummy_a.id()) && gbp.contains(dummy_b.id()));
}

async fn should_find_one_where_across_shards(s: &Suite) {
    // The only CHF wallet, on shard B.
    let dummy = create_sharded_dummy_in(SHARD_B, "CHF");
    s.repository.add(None, &dummy).await.unwrap();

    let found = s
        .repository
        .find_one_where(wallets::currency.eq("CHF"))
        .await
        .unwrap();

    assert_eq!(found.map(|w| *w.id()), Some(*dummy.id()));
}

async fn should_exists_where_across_shards(s: &Suite) {
    // The only SEK wallet, on shard B.
    let dummy = create_sharded_dummy_in(SHARD_B, "SEK");
    s.repository.add(None, &dummy).await.unwrap();

    assert!(
        s.repository
            .exists_where(wallets::currency.eq("SEK"))
            .await
            .unwrap()
    );
    assert!(
        !s.repository
            .exists_where(wallets::currency.eq("ZZZ"))
            .await
            .unwrap()
    );
}

async fn should_exists_by_id_on_correct_shard(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();

    assert!(s.repository.exists_by_id(dummy_a.id()).await.unwrap());
    assert!(s.repository.exists_by_id(dummy_b.id()).await.unwrap());
    assert!(
        !s.repository
            .exists_by_id(&random_wallet_id())
            .await
            .unwrap()
    );
}

async fn should_find_all_by_ids_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();

    let found = s
        .repository
        .find_all_by_ids(&[*dummy_a.id(), *dummy_b.id()])
        .await
        .unwrap();

    assert_eq!(found.len(), 2);
    assert_eq!(sorted_ids(&found), sorted_ids(&[dummy_a, dummy_b]));
}

async fn should_find_all_by_ids_with_nonexistent_ids(s: &Suite) {
    let dummy = create_sharded_dummy(SHARD_A);
    s.repository.add(None, &dummy).await.unwrap();

    let found = s
        .repository
        .find_all_by_ids(&[*dummy.id(), random_wallet_id()])
        .await
        .unwrap();

    assert_eq!(found.len(), 1);
    assert_eq!(found[0].id(), dummy.id());
}

async fn should_reject_add_all_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);

    let refused = s.repository.add_all(None, &[dummy_a, dummy_b]).await;

    assert_cross_shard(refused, SHARD_A, SHARD_B);
}

async fn should_reject_add_all_no_result_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);

    let refused = s
        .repository
        .add_all_no_result(None, &[dummy_a, dummy_b])
        .await;

    assert_cross_shard(refused, SHARD_A, SHARD_B);
}

async fn should_reject_update_all_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();
    let updated_a = dummy_a.deposit(Decimal::ONE).unwrap();
    let updated_b = dummy_b.deposit(Decimal::ONE).unwrap();

    let refused = s.repository.update_all(None, &[updated_a, updated_b]).await;

    assert_cross_shard(refused, SHARD_A, SHARD_B);
}

async fn should_reject_update_all_no_result_across_shards(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();
    let updated_a = dummy_a.deposit(Decimal::ONE).unwrap();
    let updated_b = dummy_b.deposit(Decimal::ONE).unwrap();

    let refused = s
        .repository
        .update_all_no_result(None, &[updated_a, updated_b])
        .await;

    assert_cross_shard(refused, SHARD_A, SHARD_B);
}

async fn should_reject_cross_shard_batch_without_persisting_anything(s: &Suite) {
    let before_a = s.count_dummies(SHARD_A).await;
    let before_b = s.count_dummies(SHARD_B).await;
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);

    let refused = s.repository.add_all(None, &[dummy_a, dummy_b]).await;
    assert_cross_shard(refused, SHARD_A, SHARD_B);

    // No new wallet on either shard.
    assert_eq!(s.count_dummies(SHARD_A).await, before_a);
    assert_eq!(s.count_dummies(SHARD_B).await, before_b);
}

async fn should_add_unregistered_shard_to_default_shard(s: &Suite) {
    let dummy = create_sharded_dummy(UNREGISTERED_SHARD);

    s.repository.add(None, &dummy).await.unwrap();

    assert!(s.is_found(&dummy).await);
    // Stored on the default shard (A), not on B.
    let shard_b_only = s.single_shard_repository(SHARD_B);
    assert_eq!(shard_b_only.find_by_id(dummy.id()).await.unwrap(), None);
}

async fn should_add_unregistered_shard_in_transaction_to_default_shard(s: &Suite) {
    let dummy = create_sharded_dummy(UNREGISTERED_SHARD);
    let before_a = s.count_dummies(SHARD_A).await;

    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| s.repository.add(Some(tx), &dummy).await.map(drop))
        .await
        .unwrap();

    assert_eq!(s.count_dummies(SHARD_A).await, before_a + 1);
    assert!(s.is_found(&dummy).await);
}

async fn should_update_unregistered_shard_on_default_shard(s: &Suite) {
    let dummy = create_sharded_dummy(UNREGISTERED_SHARD);
    s.repository.add(None, &dummy).await.unwrap();

    let updated = dummy.deposit(Decimal::from(25)).unwrap();
    s.transaction_manager(SHARD_A)
        .in_transaction(async |tx| s.repository.update(Some(tx), &updated).await.map(drop))
        .await
        .unwrap();

    let fetched = s.repository.find_by_id(dummy.id()).await.unwrap().unwrap();
    // 10 + 25
    assert_eq!(*fetched.balance(), Decimal::from(35));
}

async fn should_find_by_id_unregistered_shard_from_default_shard(s: &Suite) {
    let dummy_default = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    let dummy_unregistered = create_sharded_dummy(UNREGISTERED_SHARD);
    s.repository.add(None, &dummy_default).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();
    s.repository.add(None, &dummy_unregistered).await.unwrap();

    assert!(s.is_found(&dummy_default).await);
    assert!(s.is_found(&dummy_b).await);
    assert!(s.is_found(&dummy_unregistered).await);
}

async fn should_exists_by_id_unregistered_shard_on_default_shard(s: &Suite) {
    let dummy = create_sharded_dummy(UNREGISTERED_SHARD);
    s.repository.add(None, &dummy).await.unwrap();

    assert!(s.repository.exists_by_id(dummy.id()).await.unwrap());
}

async fn should_find_all_by_ids_with_unregistered_shard(s: &Suite) {
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_b = create_sharded_dummy(SHARD_B);
    let dummy_unregistered = create_sharded_dummy(UNREGISTERED_SHARD);
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();
    s.repository.add(None, &dummy_unregistered).await.unwrap();

    let found = s
        .repository
        .find_all_by_ids(&[*dummy_a.id(), *dummy_b.id(), *dummy_unregistered.id()])
        .await
        .unwrap();

    assert_eq!(found.len(), 3);
    assert_eq!(
        sorted_ids(&found),
        sorted_ids(&[dummy_a, dummy_b, dummy_unregistered])
    );
}

async fn should_find_all_includes_unregistered_shard_data(s: &Suite) {
    let dummy_a = create_sharded_dummy_in(SHARD_A, "NOK");
    let dummy_b = create_sharded_dummy_in(SHARD_B, "NOK");
    let dummy_unregistered = create_sharded_dummy_in(UNREGISTERED_SHARD, "NOK");
    s.repository.add(None, &dummy_a).await.unwrap();
    s.repository.add(None, &dummy_b).await.unwrap();
    s.repository.add(None, &dummy_unregistered).await.unwrap();

    // Java's case reads with findAllWhere, despite its name; `find_all`, as the name says, too.
    let nok = ids(&s
        .repository
        .find_all_where(wallets::currency.eq("NOK"))
        .await
        .unwrap());
    let all = ids(&s.repository.find_all().await.unwrap());

    // All three: the unregistered shard's wallet lives on the default shard.
    for dummy in [&dummy_a, &dummy_b, &dummy_unregistered] {
        assert!(nok.contains(dummy.id()));
        assert!(all.contains(dummy.id()));
    }
}

async fn should_count_includes_unregistered_shard_data(s: &Suite) {
    let before_count = s.repository.count().await.unwrap();
    for shard in [SHARD_A, SHARD_B, UNREGISTERED_SHARD] {
        s.repository
            .add(None, &create_sharded_dummy(shard))
            .await
            .unwrap();
    }

    assert_eq!(s.repository.count().await.unwrap(), before_count + 3);
}

async fn should_add_all_unregistered_shard_to_default_shard(s: &Suite) {
    let dummy1 = create_sharded_dummy(UNREGISTERED_SHARD);
    let dummy2 = create_sharded_dummy(UNREGISTERED_SHARD);
    let before_a = s.count_dummies(SHARD_A).await;

    s.repository
        .add_all(None, &[dummy1.clone(), dummy2.clone()])
        .await
        .unwrap();

    assert_eq!(s.count_dummies(SHARD_A).await, before_a + 2);
    assert!(s.is_found(&dummy1).await);
    assert!(s.is_found(&dummy2).await);
}

async fn should_reject_batch_mixing_registered_and_unregistered_shards(s: &Suite) {
    // One on B, one on the unregistered shard, which falls back to A.
    let dummy_b = create_sharded_dummy(SHARD_B);
    let dummy_unregistered = create_sharded_dummy(UNREGISTERED_SHARD);

    let refused = s
        .repository
        .add_all(None, &[dummy_b, dummy_unregistered])
        .await;

    assert_cross_shard(refused, SHARD_B, SHARD_A);
}

async fn should_allow_batch_mixing_default_and_unregistered_shards(s: &Suite) {
    // One on A, one on the unregistered shard: both end up on A, so no refusal.
    let dummy_a = create_sharded_dummy(SHARD_A);
    let dummy_unregistered = create_sharded_dummy(UNREGISTERED_SHARD);

    s.repository
        .add_all(None, &[dummy_a.clone(), dummy_unregistered.clone()])
        .await
        .unwrap();

    assert!(s.is_found(&dummy_a).await);
    assert!(s.is_found(&dummy_unregistered).await);
}
