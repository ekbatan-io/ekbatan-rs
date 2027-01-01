//! Java's `BaseRepositoryTest`, with its `PgRepositoryTest`, `MysqlRepositoryTest` and
//! `MariadbRepositoryTest`, ported: a repository's ready-made methods on one database, on
//! PostgreSQL, MySQL, MariaDB and SQLite. Each case is a function named after Java's, in
//! snake_case, and prints its name as it passes.
//!
//! Java's `Dummy` is a model with a plain id in an unsharded repository. Here it is the wallet, a
//! model, in the example's `WalletRepository`, each wallet made on the default shard (0/0), where
//! an unsharded repository keeps its rows. Dummy's `withdraw` is `withdraw` below (the wallet has
//! only `deposit`); its `delete` is `delete` below, which sets the state to DELETED. Where Java
//! reads with a random plain UUID, the case runs on notifications too: an entity with a plain id,
//! in an unsharded repository. Java's "in a transaction" is `in_transaction` on the default
//! shard, the repository joining it through `Some(tx)`; the exception Java throws inside is the
//! block's `Err`, which rolls it back. Java's `truncate("dummies")` is a DELETE of every wallet.
//!
//! Three of Java's cases are about columns the wallet doesn't have (Dummy's `reward_points`,
//! `aliases`, `due_at` and `alarm_time`): `should_updateAll_when_a_nullable_column_is_null_in_every_row`,
//! `should_keep_fractions_of_a_second_when_updateAll_has_null_times_in_some_rows` and
//! `should_preserve_converted_values_when_updateAll_batches_multiple_rows`. The schemagen-roundtrip
//! and schemagen-completeness crates write and read those kinds of column back, bulk updates
//! included.
//!
//! Rust's three refusals say what happened in their own words: the cases check the error's kind
//! and fields, and pin its message beside Java's.

mod common;

use diesel::prelude::*;
use diesel::sql_types::Text;
use ekbatan::aio::{AsyncDatabaseRegistry, AsyncRepository, AsyncTransactionManager};
use ekbatan::{
    Clock, DbUuid, Dialect, Error, Id, Instant, Model, Persistable, ShardedId, SystemClock,
};
use rust_decimal::Decimal;
use rust_decimal::prelude::ToPrimitive;
use uuid::Uuid;
use wallet_example::model::{Notification, Wallet, WalletState};
use wallet_example::repository::{NotificationRepository, WalletRepository};
use wallet_example::schema::wallets;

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
    let suite = Suite {
        wallets: WalletRepository::new(registry.clone()),
        notifications: NotificationRepository::new(registry.clone()),
        registry,
    };
    let s = &suite;
    cases!(
        s,
        dialect,
        should_add_correctly,
        should_add_correctly_in_transaction,
        should_rollback_add_in_transaction_upon_exception,
        should_add_no_result,
        should_add_no_result_in_transaction,
        should_add_all,
        should_add_all_in_transaction,
        should_rollback_add_all_in_transaction_when_exception,
        should_add_all_no_result,
        should_add_all_no_result_in_transaction,
        should_rollback_add_all_no_result_in_transaction_when_exception,
        should_update,
        should_update_in_transaction,
        should_not_update_in_transaction_when_exception,
        should_update_no_result,
        should_update_no_result_in_transaction,
        should_rollback_update_no_result_in_transaction_when_exception,
        should_throw_stale_record_exception_when_updating_stale_version,
        should_throw_stale_record_exception_when_updating_stale_version_with_update_method,
        should_update_all,
        should_update_all_in_transaction,
        should_throw_optimistic_lock_exception_when_update_all_with_stale_versions,
        should_preserve_exact_timestamps_when_update_all_batches_multiple_rows,
        should_update_all_and_update_store_identical_timestamps,
        should_rollback_update_all_in_transaction_when_exception,
        should_update_all_no_result,
        should_update_all_no_result_in_transaction,
        should_rollback_update_all_no_result_in_transaction_when_exception,
        should_throw_stale_record_exception_when_updating_all_with_stale_versions,
        should_find_by_id,
        should_return_empty_when_find_by_id_with_non_existent_id,
        should_return_empty_when_find_by_id_when_marked_as_deleted,
        should_get_by_id,
        should_throw_entity_not_found_exception_when_get_by_id_with_non_existent_id,
        should_throw_entity_not_found_exception_when_get_by_id_when_marked_as_deleted,
        should_find_all_by_ids,
        find_all_by_ids_should_return_non_deleted_items,
        should_return_empty_list_when_find_all_by_ids_with_empty_input,
        should_find_all,
        should_find_all_excludes_deleted,
        should_exists_by_id,
        should_exists_by_id_excludes_deleted,
        should_count_excludes_deleted,
        should_count_where_excludes_deleted,
        should_find_one_where_excludes_deleted,
        should_find_all_where_condition_excludes_deleted,
        should_exists_where_returns_true_when_exists,
        should_exists_where_returns_false_when_deleted,
    );
    // PgRepositoryTest's own case: PostgreSQL only, as in Java.
    if dialect == Dialect::Postgres {
        cases!(
            s,
            dialect,
            should_preserve_exact_timestamps_when_the_session_is_not_utc
        );
    }
}

/// The repositories under test, on the example's two shards (the cases use the default one).
struct Suite {
    registry: AsyncDatabaseRegistry,
    wallets: WalletRepository,
    notifications: NotificationRepository,
}

impl Suite {
    /// Java's `transactionManager`: the default shard's.
    fn transaction_manager(&self) -> AsyncTransactionManager {
        self.registry.transaction_manager(GLOBAL).unwrap()
    }

    /// Java's `dsl.truncate("dummies").execute()`: every wallet gone, on both shards.
    async fn truncate(&self) {
        for shard in [GLOBAL, MEXICO] {
            self.registry
                .primary(shard)
                .unwrap()
                .execute(diesel::delete(wallets::table))
                .await
                .unwrap();
        }
    }
}

/// Java's `createDummy(randomUUID(), currency, balance, createdDate).build()`: a new wallet on
/// the default shard, with a fresh owner.
fn create_dummy(currency: &str, balance: Decimal, created_date: Instant) -> Wallet {
    Wallet::create_wallet(GLOBAL, Uuid::new_v4(), currency, balance, created_date)
        .build()
        .unwrap()
}

/// `count` new wallets, the `i`th in `currency(i)` with `balance(i)`.
fn create_dummies(
    count: i64,
    currency: impl Fn(i64) -> &'static str,
    balance: impl Fn(i64) -> Decimal,
) -> Vec<Wallet> {
    (0..count)
        .map(|i| create_dummy(currency(i), balance(i), now()))
        .collect()
}

/// Dummy's `withdraw`: the same wallet with `amount` less.
fn withdraw(wallet: &Wallet, amount: Decimal) -> Wallet {
    wallet
        .copy()
        .balance(*wallet.balance() - amount)
        .build()
        .unwrap()
}

/// Dummy's `delete`: the same wallet, DELETED.
fn delete(wallet: &Wallet) -> Wallet {
    wallet.copy().state(WalletState::Deleted).build().unwrap()
}

/// Java's `Instant.now()`, to the microsecond the databases keep.
fn now() -> Instant {
    SystemClock.instant()
}

fn at(text: &str) -> Instant {
    text.parse().unwrap()
}

fn decimal(text: &str) -> Decimal {
    text.parse().unwrap()
}

fn ids(wallets: &[Wallet]) -> Vec<ShardedId<Wallet>> {
    wallets.iter().map(|wallet| *wallet.id()).collect()
}

/// `wallets` in id order, for comparing lists whatever order the database gave them in.
fn by_id(mut wallets: Vec<Wallet>) -> Vec<Wallet> {
    wallets.sort_by_key(|wallet| wallet.id().uuid());
    wallets
}

/// A random id that names no row: a version-4 UUID, as Java's `randomUUID()`, which names no
/// shard, so it is looked up on the default one.
fn random_wallet_id() -> ShardedId<Wallet> {
    ShardedId::from_uuid(Uuid::new_v4())
}

/// The exception Java throws inside a transaction, as the block's `Err`.
fn simulated_failure() -> Error {
    Error::Unexpected("Simulated transaction failure".to_owned())
}

/// The transaction ended with the block's own `Err`, so it was rolled back.
fn assert_rolled_back<T: std::fmt::Debug>(result: Result<T, Error>) {
    assert!(
        matches!(&result, Err(Error::Unexpected(m)) if m == "Simulated transaction failure"),
        "{result:?}"
    );
}

async fn should_add_correctly(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());

    let added = s.wallets.add(None, &dummy).await.unwrap();
    let found = s.wallets.find_by_id(dummy.id()).await.unwrap();

    let found = found.expect("the added wallet is found");
    for wallet in [&added, &found] {
        assert_eq!(wallet.id(), dummy.id());
        assert_eq!(wallet.state(), dummy.state());
        assert_eq!(wallet.owner_id(), dummy.owner_id());
        assert_eq!(wallet.currency(), "EUR");
        assert_eq!(*wallet.balance(), Decimal::TEN);
        assert_eq!(wallet.created_date(), dummy.created_date());
        assert_eq!(wallet.updated_date(), dummy.updated_date());
        assert_eq!(wallet.version(), 1);
    }
}

async fn should_add_correctly_in_transaction(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.add(Some(tx), &dummy).await.map(drop))
        .await
        .unwrap();

    let fetched = s.wallets.find_by_id(dummy.id()).await.unwrap();
    let fetched = fetched.expect("the wallet added in the transaction is found");
    assert_eq!(fetched.id(), dummy.id());
    assert_eq!(fetched.state(), dummy.state());
    assert_eq!(fetched.owner_id(), dummy.owner_id());
    assert_eq!(fetched.currency(), "EUR");
    assert_eq!(fetched.balance().to_i32(), Some(10));
    assert_eq!(fetched.created_date(), dummy.created_date());
    assert_eq!(fetched.updated_date(), dummy.updated_date());
}

async fn should_rollback_add_in_transaction_upon_exception(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());

    let failed = s
        .transaction_manager()
        .in_transaction(async |tx| {
            s.wallets.add(Some(tx), &dummy).await?;
            Err::<(), _>(simulated_failure())
        })
        .await;
    assert_rolled_back(failed);

    assert_eq!(s.wallets.find_by_id(dummy.id()).await.unwrap(), None);
}

async fn should_add_no_result(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());

    s.wallets.add_no_result(None, &dummy).await.unwrap();

    let fetched = s.wallets.find_by_id(dummy.id()).await.unwrap();
    let fetched = fetched.expect("the wallet is found");
    assert_eq!(fetched.id(), dummy.id());
    assert_eq!(fetched.state(), dummy.state());
    assert_eq!(fetched.owner_id(), dummy.owner_id());
    assert_eq!(fetched.currency(), "EUR");
    assert_eq!(*fetched.balance(), Decimal::TEN);
}

async fn should_add_no_result_in_transaction(s: &Suite) {
    let dummy = create_dummy("USD", Decimal::ONE_HUNDRED, now());

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.add_no_result(Some(tx), &dummy).await)
        .await
        .unwrap();

    let fetched = s.wallets.find_by_id(dummy.id()).await.unwrap();
    let fetched = fetched.expect("the wallet is found");
    assert_eq!(fetched.id(), dummy.id());
    assert_eq!(fetched.state(), dummy.state());
    assert_eq!(fetched.owner_id(), dummy.owner_id());
    assert_eq!(fetched.currency(), "USD");
    assert_eq!(*fetched.balance(), Decimal::ONE_HUNDRED);
}

async fn should_add_all(s: &Suite) {
    let dummies = create_dummies(10, |_| "EUR", |_| Decimal::TEN);

    let added = s.wallets.add_all(None, &dummies).await.unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 10);
    assert_eq!(by_id(fetched), by_id(added));
}

async fn should_add_all_in_transaction(s: &Suite) {
    let dummies = create_dummies(10, |_| "EUR", |_| Decimal::TEN);

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.add_all(Some(tx), &dummies).await.map(drop))
        .await
        .unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 10);
}

async fn should_rollback_add_all_in_transaction_when_exception(s: &Suite) {
    let dummies = create_dummies(10, |_| "EUR", |_| Decimal::TEN);

    let failed = s
        .transaction_manager()
        .in_transaction(async |tx| {
            s.wallets.add_all(Some(tx), &dummies).await?;
            Err::<(), _>(simulated_failure())
        })
        .await;
    assert_rolled_back(failed);

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 0);
}

async fn should_add_all_no_result(s: &Suite) {
    let dummies = create_dummies(
        10,
        |i| if i % 2 == 0 { "EUR" } else { "USD" },
        |i| Decimal::TEN + Decimal::from(i),
    );

    s.wallets.add_all_no_result(None, &dummies).await.unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 10);
    for wallet in &fetched {
        assert!(["EUR", "USD"].contains(&wallet.currency().as_str()));
        assert!(*wallet.balance() >= Decimal::TEN);
    }
}

async fn should_add_all_no_result_in_transaction(s: &Suite) {
    let dummies = create_dummies(
        5,
        |i| if i % 2 == 0 { "GBP" } else { "CHF" },
        |i| Decimal::from(100 + i),
    );

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.add_all_no_result(Some(tx), &dummies).await)
        .await
        .unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 5);
    for wallet in &fetched {
        assert!(["GBP", "CHF"].contains(&wallet.currency().as_str()));
        assert!(*wallet.balance() >= Decimal::ONE_HUNDRED);
    }
}

async fn should_rollback_add_all_no_result_in_transaction_when_exception(s: &Suite) {
    let dummies = create_dummies(5, |_| "JPY", |i| Decimal::from(1000 + i));

    let failed = s
        .transaction_manager()
        .in_transaction(async |tx| {
            s.wallets.add_all_no_result(Some(tx), &dummies).await?;
            Err::<(), _>(simulated_failure())
        })
        .await;
    assert_rolled_back(failed);

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert!(fetched.is_empty());
}

async fn should_update(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, Decimal::TWO);

    let updated = s.wallets.update(None, &to_update).await.unwrap();

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), Decimal::from(8));
    assert_eq!(fetched.version(), 2);
    assert_eq!(*updated.balance(), Decimal::from(8));
    assert_eq!(updated.version(), 2);
}

async fn should_update_in_transaction(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, Decimal::TWO);

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.update(Some(tx), &to_update).await.map(drop))
        .await
        .unwrap();

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), Decimal::from(8));
    assert_eq!(fetched.version(), 2);
}

async fn should_not_update_in_transaction_when_exception(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, Decimal::TWO);

    let failed = s
        .transaction_manager()
        .in_transaction(async |tx| {
            s.wallets.update(Some(tx), &to_update).await?;
            Err::<(), _>(simulated_failure())
        })
        .await;
    assert_rolled_back(failed);

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), *dummy.balance());
    assert_eq!(fetched.version(), 1);
}

async fn should_update_no_result(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, Decimal::TWO);

    s.wallets.update_no_result(None, &to_update).await.unwrap();

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), Decimal::from(8));
    assert_eq!(fetched.version(), 2);
}

async fn should_update_no_result_in_transaction(s: &Suite) {
    let dummy = create_dummy("USD", decimal("100.50"), now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, decimal("20.25"));

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.update_no_result(Some(tx), &to_update).await)
        .await
        .unwrap();

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), decimal("80.25"));
    assert_eq!(fetched.version(), 2);
}

async fn should_rollback_update_no_result_in_transaction_when_exception(s: &Suite) {
    let dummy = create_dummy("GBP", decimal("50.00"), now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, Decimal::TEN);

    let failed = s
        .transaction_manager()
        .in_transaction(async |tx| {
            s.wallets.update_no_result(Some(tx), &to_update).await?;
            Err::<(), _>(simulated_failure())
        })
        .await;
    assert_rolled_back(failed);

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), *dummy.balance());
    assert_eq!(fetched.version(), 1);
}

async fn should_throw_stale_record_exception_when_updating_stale_version(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, Decimal::ONE);
    let to_update_stale = withdraw(&dummy, Decimal::TWO);
    s.wallets.update_no_result(None, &to_update).await.unwrap();

    let refused = s
        .wallets
        .update_no_result(None, &to_update_stale)
        .await
        .unwrap_err();
    assert!(
        matches!(&refused, Error::StaleRecord { table, version: 1, .. } if table == "wallets"),
        "{refused:?}"
    );
    // Java: "Model Dummy[id=<id>, version=1] was concurrently modified or not found".
    assert_eq!(
        refused.to_string(),
        format!("wallets {} is no longer at version 1", dummy.id())
    );

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), *to_update.balance());
    assert_eq!(fetched.version(), 2);
}

async fn should_throw_stale_record_exception_when_updating_stale_version_with_update_method(
    s: &Suite,
) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    let to_update = withdraw(&dummy, Decimal::ONE);
    let to_update_stale = withdraw(&dummy, Decimal::TWO);
    s.wallets.update(None, &to_update).await.unwrap();

    let refused = s.wallets.update(None, &to_update_stale).await.unwrap_err();
    assert!(
        matches!(&refused, Error::StaleRecord { table, version: 1, .. } if table == "wallets"),
        "{refused:?}"
    );
    // Java: "Model Dummy[id=<id>, version=1] was concurrently modified or not found".
    assert_eq!(
        refused.to_string(),
        format!("wallets {} is no longer at version 1", dummy.id())
    );

    let fetched = s.wallets.get_by_id(dummy.id()).await.unwrap();
    assert_eq!(*fetched.balance(), *to_update.balance());
    assert_eq!(fetched.version(), 2);
}

async fn should_update_all(s: &Suite) {
    let dummies = create_dummies(5, |_| "EUR", |_| Decimal::TEN);
    s.wallets.add_all(None, &dummies).await.unwrap();
    let to_update: Vec<Wallet> = dummies.iter().map(|w| withdraw(w, Decimal::ONE)).collect();

    let updated = s.wallets.update_all(None, &to_update).await.unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 5);
    assert_eq!(by_id(fetched), by_id(updated.clone()));
    assert_eq!(updated.len(), 5);
    for wallet in &updated {
        assert_eq!(*wallet.balance(), Decimal::from(9));
        assert_eq!(wallet.version(), 2);
    }
}

async fn should_update_all_in_transaction(s: &Suite) {
    let dummies = create_dummies(5, |_| "EUR", |_| Decimal::TEN);
    s.wallets.add_all(None, &dummies).await.unwrap();
    let to_update: Vec<Wallet> = dummies.iter().map(|w| withdraw(w, Decimal::ONE)).collect();

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.update_all(Some(tx), &to_update).await.map(drop))
        .await
        .unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 5);
    for wallet in &fetched {
        assert_eq!(*wallet.balance(), Decimal::from(9));
        assert_eq!(wallet.version(), 2);
    }
}

async fn should_throw_optimistic_lock_exception_when_update_all_with_stale_versions(s: &Suite) {
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("USD", Decimal::TEN, now());
    s.wallets
        .add_all(None, &[dummy1.clone(), dummy2.clone()])
        .await
        .unwrap();
    let dummy1_changed = withdraw(&dummy1, Decimal::ONE);
    s.wallets.update(None, &dummy1_changed).await.unwrap();
    // Read at version 1, while the row is at version 2 now.
    let dummy1_stale_changed = withdraw(&dummy1, Decimal::ONE);
    let dummy2_changed = withdraw(&dummy2, Decimal::ONE);

    let refused = s
        .wallets
        .update_all(None, &[dummy2_changed, dummy1_stale_changed])
        .await
        .unwrap_err();
    assert!(
        matches!(
            &refused,
            Error::StaleRecords { table, expected: 2, updated: 1 } if table == "wallets"
        ),
        "{refused:?}"
    );
    // Java: "Expected to update 2 records but only updated 1".
    assert_eq!(
        refused.to_string(),
        "expected to update 2 rows of wallets but updated 1"
    );

    // One statement, in no transaction: the row it could change stays changed, as in Java.
    let fetched = s
        .wallets
        .find_all_by_ids(&[*dummy1.id(), *dummy2.id()])
        .await
        .unwrap();
    assert_eq!(fetched.len(), 2);
    let dummy1_fetched = fetched.iter().find(|w| w.id() == dummy1.id()).unwrap();
    assert_eq!(*dummy1_fetched.balance(), Decimal::from(9));
    assert_eq!(dummy1_fetched.version(), 2);
    let dummy2_fetched = fetched.iter().find(|w| w.id() == dummy2.id()).unwrap();
    assert_eq!(*dummy2_fetched.balance(), Decimal::from(9));
    assert_eq!(dummy2_fetched.version(), 2);
}

async fn should_preserve_exact_timestamps_when_update_all_batches_multiple_rows(s: &Suite) {
    // Two rows, so update_all can't take the one-row path and writes the batch statement.
    let created_date = at("2026-01-01T10:00:00Z");
    let dummies: Vec<Wallet> = (0..2)
        .map(|_| create_dummy("EUR", Decimal::TEN, created_date))
        .collect();
    s.wallets.add_all(None, &dummies).await.unwrap();

    let to_update: Vec<Wallet> = dummies.iter().map(|w| withdraw(w, Decimal::ONE)).collect();
    s.wallets.update_all(None, &to_update).await.unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 2);
    for wallet in &fetched {
        assert_eq!(wallet.created_date(), created_date);
    }
}

async fn should_update_all_and_update_store_identical_timestamps(s: &Suite) {
    // One wallet through the one-row path, two through the batch statement.
    let created_date = at("2026-01-01T10:00:00Z");
    let single = create_dummy("EUR", Decimal::TEN, created_date);
    let batched: Vec<Wallet> = (0..2)
        .map(|_| create_dummy("EUR", Decimal::TEN, created_date))
        .collect();
    s.wallets.add_all(None, &batched).await.unwrap();
    s.wallets.add(None, &single).await.unwrap();

    s.wallets
        .update_all(None, &[withdraw(&single, Decimal::ONE)])
        .await
        .unwrap();
    let batched_updates: Vec<Wallet> = batched.iter().map(|w| withdraw(w, Decimal::ONE)).collect();
    s.wallets.update_all(None, &batched_updates).await.unwrap();

    let single_fetched = s.wallets.get_by_id(single.id()).await.unwrap();
    let batched_fetched = s.wallets.find_all_by_ids(&ids(&batched)).await.unwrap();
    assert_eq!(batched_fetched.len(), 2);
    for wallet in &batched_fetched {
        assert_eq!(wallet.created_date(), single_fetched.created_date());
    }
    assert_eq!(single_fetched.created_date(), created_date);
}

async fn should_rollback_update_all_in_transaction_when_exception(s: &Suite) {
    let dummies = create_dummies(5, |_| "EUR", |_| Decimal::TEN);
    s.wallets.add_all(None, &dummies).await.unwrap();
    let original_balances: Vec<(ShardedId<Wallet>, Decimal)> =
        dummies.iter().map(|w| (*w.id(), *w.balance())).collect();
    let to_update: Vec<Wallet> = dummies.iter().map(|w| withdraw(w, Decimal::ONE)).collect();

    let failed = s
        .transaction_manager()
        .in_transaction(async |tx| {
            s.wallets.update_all(Some(tx), &to_update).await?;
            Err::<(), _>(simulated_failure())
        })
        .await;
    assert_rolled_back(failed);

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 5);
    for wallet in &fetched {
        let (_, original) = original_balances
            .iter()
            .find(|(id, _)| id == wallet.id())
            .unwrap();
        assert_eq!(wallet.balance(), original);
        assert_eq!(wallet.version(), 1);
    }
}

async fn should_update_all_no_result(s: &Suite) {
    let dummies = create_dummies(
        5,
        |i| if i % 2 == 0 { "EUR" } else { "USD" },
        |i| Decimal::TEN + Decimal::from(i),
    );
    s.wallets.add_all(None, &dummies).await.unwrap();
    let to_update: Vec<Wallet> = dummies.iter().map(|w| withdraw(w, Decimal::ONE)).collect();

    s.wallets
        .update_all_no_result(None, &to_update)
        .await
        .unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 5);
    for wallet in &fetched {
        assert!(["EUR", "USD"].contains(&wallet.currency().as_str()));
        // 10 - 1, 11 - 1, ...
        assert!(*wallet.balance() >= Decimal::from(9));
        assert_eq!(wallet.version(), 2);
    }
}

async fn should_update_all_no_result_in_transaction(s: &Suite) {
    let dummies = create_dummies(3, |_| "GBP", |i| decimal("100.00") + Decimal::from(i * 10));
    s.wallets.add_all(None, &dummies).await.unwrap();
    let to_update: Vec<Wallet> = dummies
        .iter()
        .map(|w| withdraw(w, decimal("5.50")))
        .collect();

    s.transaction_manager()
        .in_transaction(async |tx| s.wallets.update_all_no_result(Some(tx), &to_update).await)
        .await
        .unwrap();

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 3);
    for wallet in &fetched {
        assert_eq!(wallet.currency(), "GBP");
        assert_eq!(wallet.version(), 2);
    }
    let balance_of = |wallet: &Wallet| {
        *fetched
            .iter()
            .find(|w| w.id() == wallet.id())
            .unwrap()
            .balance()
    };
    // 100.00 - 5.50, 110.00 - 5.50, 120.00 - 5.50
    assert_eq!(balance_of(&dummies[0]), decimal("94.50"));
    assert_eq!(balance_of(&dummies[1]), decimal("104.50"));
    assert_eq!(balance_of(&dummies[2]), decimal("114.50"));
}

async fn should_rollback_update_all_no_result_in_transaction_when_exception(s: &Suite) {
    let dummies = create_dummies(
        4,
        |_| "JPY",
        |i| Decimal::from(1000) + Decimal::from(i * 100),
    );
    s.wallets.add_all(None, &dummies).await.unwrap();
    let to_update: Vec<Wallet> = dummies
        .iter()
        .map(|w| withdraw(w, Decimal::ONE_HUNDRED))
        .collect();

    let failed = s
        .transaction_manager()
        .in_transaction(async |tx| {
            s.wallets.update_all_no_result(Some(tx), &to_update).await?;
            Err::<(), _>(simulated_failure())
        })
        .await;
    assert_rolled_back(failed);

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 4);
    for wallet in &fetched {
        assert_eq!(wallet.version(), 1);
        assert!(*wallet.balance() >= Decimal::from(1000));
    }
}

async fn should_throw_stale_record_exception_when_updating_all_with_stale_versions(s: &Suite) {
    let dummies = create_dummies(3, |_| "EUR", |_| decimal("50.00"));
    s.wallets.add_all(None, &dummies).await.unwrap();
    let to_update: Vec<Wallet> = dummies.iter().map(|w| withdraw(w, Decimal::TEN)).collect();
    s.wallets
        .update_no_result(None, &to_update[0])
        .await
        .unwrap();

    let refused = s
        .wallets
        .update_all_no_result(None, &to_update)
        .await
        .unwrap_err();
    assert!(
        matches!(
            &refused,
            Error::StaleRecords { table, expected: 3, updated: 2 } if table == "wallets"
        ),
        "{refused:?}"
    );
}

async fn should_find_by_id(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    let dummy = s.wallets.add(None, &dummy).await.unwrap();

    let found = s.wallets.find_by_id(dummy.id()).await.unwrap();

    assert_eq!(found, Some(dummy));
}

async fn should_return_empty_when_find_by_id_with_non_existent_id(s: &Suite) {
    let found = s.wallets.find_by_id(&random_wallet_id()).await.unwrap();
    assert_eq!(found, None);

    // A plain id, as Java's Dummy has.
    let found = s
        .notifications
        .find_by_id(&Id::of(Uuid::new_v4()))
        .await
        .unwrap();
    assert_eq!(found, None);
}

async fn should_return_empty_when_find_by_id_when_marked_as_deleted(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    s.wallets.update(None, &delete(&dummy)).await.unwrap();

    let found = s.wallets.find_by_id(dummy.id()).await.unwrap();

    assert_eq!(found, None);
}

async fn should_get_by_id(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    let dummy = s.wallets.add(None, &dummy).await.unwrap();

    let found = s.wallets.get_by_id(dummy.id()).await.unwrap();

    assert_eq!(found, dummy);
}

async fn should_throw_entity_not_found_exception_when_get_by_id_with_non_existent_id(s: &Suite) {
    let id = random_wallet_id();

    let refused = s.wallets.get_by_id(&id).await.unwrap_err();
    assert!(
        matches!(&refused, Error::NotFound { table, id: missing }
            if table == "wallets" && *missing == id.to_string()),
        "{refused:?}"
    );
    // Java: "No entity found with id: Dummy[id=<id>]".
    assert_eq!(refused.to_string(), format!("no row {id} in wallets"));

    // A plain id, as Java's Dummy has.
    let id: Id<Notification> = Id::of(Uuid::new_v4());
    let refused = s.notifications.get_by_id(&id).await.unwrap_err();
    assert!(matches!(&refused, Error::NotFound { .. }), "{refused:?}");
    assert_eq!(refused.to_string(), format!("no row {id} in notifications"));
}

async fn should_throw_entity_not_found_exception_when_get_by_id_when_marked_as_deleted(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    s.wallets.update(None, &delete(&dummy)).await.unwrap();

    // Java's case reads with findById, despite its name.
    let found = s.wallets.find_by_id(dummy.id()).await.unwrap();
    assert_eq!(found, None);

    // And get_by_id, as its name says, refuses it.
    let refused = s.wallets.get_by_id(dummy.id()).await.unwrap_err();
    assert!(matches!(&refused, Error::NotFound { .. }), "{refused:?}");
}

async fn should_find_all_by_ids(s: &Suite) {
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("USD", Decimal::ONE, now());
    let dummy3 = create_dummy("GBP", Decimal::ZERO, now());
    s.wallets
        .add_all(None, &[dummy1.clone(), dummy2.clone(), dummy3.clone()])
        .await
        .unwrap();

    let found = s
        .wallets
        .find_all_by_ids(&[*dummy1.id(), *dummy3.id(), random_wallet_id()])
        .await
        .unwrap();

    assert_eq!(found.len(), 2);
    assert_eq!(
        by_id(found).iter().map(|w| *w.id()).collect::<Vec<_>>(),
        ids(&by_id(vec![dummy1, dummy3]))
    );
}

async fn find_all_by_ids_should_return_non_deleted_items(s: &Suite) {
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("USD", Decimal::ONE, now());
    s.wallets
        .add_all(None, &[dummy1.clone(), dummy2.clone()])
        .await
        .unwrap();
    s.wallets.update(None, &delete(&dummy2)).await.unwrap();

    let found = s
        .wallets
        .find_all_by_ids(&[*dummy1.id(), *dummy2.id()])
        .await
        .unwrap();

    assert_eq!(ids(&found), [*dummy1.id()]);
}

async fn should_return_empty_list_when_find_all_by_ids_with_empty_input(s: &Suite) {
    let found = s.wallets.find_all_by_ids(&[]).await.unwrap();

    assert!(found.is_empty());
}

async fn should_find_all(s: &Suite) {
    s.truncate().await;
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("USD", Decimal::ONE, now());
    let dummy3 = create_dummy("GBP", Decimal::ZERO, now());
    let dummy4 = create_dummy("GBP", Decimal::ZERO, now());
    s.wallets
        .add_all(
            None,
            &[
                dummy1.clone(),
                dummy2.clone(),
                dummy3.clone(),
                dummy4.clone(),
            ],
        )
        .await
        .unwrap();
    s.wallets.update(None, &delete(&dummy3)).await.unwrap();

    let result = s.wallets.find_all().await.unwrap();

    assert_eq!(result.len(), 3);
    assert_eq!(
        ids(&by_id(result)),
        ids(&by_id(vec![dummy1, dummy2, dummy4]))
    );
}

async fn should_find_all_excludes_deleted(s: &Suite) {
    s.truncate().await;
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("USD", Decimal::ONE, now());
    s.wallets
        .add_all(None, &[dummy1.clone(), dummy2.clone()])
        .await
        .unwrap();
    s.wallets.update(None, &delete(&dummy1)).await.unwrap();

    let result = s.wallets.find_all().await.unwrap();

    assert_eq!(ids(&result), [*dummy2.id()]);
}

async fn should_exists_by_id(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    let dummy = s.wallets.add(None, &dummy).await.unwrap();

    let exists = s.wallets.exists_by_id(dummy.id()).await.unwrap();
    let not_exists = s.wallets.exists_by_id(&random_wallet_id()).await.unwrap();

    assert!(exists);
    assert!(!not_exists);

    // A plain id, as Java's Dummy has.
    let not_exists = s
        .notifications
        .exists_by_id(&Id::of(Uuid::new_v4()))
        .await
        .unwrap();
    assert!(!not_exists);
}

async fn should_exists_by_id_excludes_deleted(s: &Suite) {
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    s.wallets.update(None, &delete(&dummy)).await.unwrap();

    let exists = s.wallets.exists_by_id(dummy.id()).await.unwrap();

    assert!(!exists);
}

async fn should_count_excludes_deleted(s: &Suite) {
    s.truncate().await;
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("USD", Decimal::TEN, now());
    let dummy3 = create_dummy("GBP", Decimal::TEN, now());
    s.wallets
        .add_all(None, &[dummy1, dummy2.clone(), dummy3])
        .await
        .unwrap();
    s.wallets.update(None, &delete(&dummy2)).await.unwrap();

    let count = s.wallets.count().await.unwrap();

    assert_eq!(count, 2);
}

async fn should_count_where_excludes_deleted(s: &Suite) {
    s.truncate().await;
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("EUR", Decimal::TEN, now());
    let dummy3 = create_dummy("EUR", Decimal::TEN, now());
    let dummy4 = create_dummy("USD", Decimal::TEN, now());
    s.wallets
        .add_all(None, &[dummy1, dummy2, dummy3.clone(), dummy4])
        .await
        .unwrap();
    s.wallets.update(None, &delete(&dummy3)).await.unwrap();

    let count = s
        .wallets
        .count_where(wallets::currency.eq("EUR"))
        .await
        .unwrap();

    assert_eq!(count, 2);
}

async fn should_find_one_where_excludes_deleted(s: &Suite) {
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("USD", Decimal::TEN, now());
    s.wallets
        .add_all(None, &[dummy1.clone(), dummy2.clone()])
        .await
        .unwrap();
    s.wallets.update(None, &delete(&dummy1)).await.unwrap();

    let found_deleted = s
        .wallets
        .find_one_where(wallets::id.eq(DbUuid(dummy1.id().uuid())))
        .await
        .unwrap();
    let found_active = s
        .wallets
        .find_one_where(wallets::id.eq(DbUuid(dummy2.id().uuid())))
        .await
        .unwrap();

    assert_eq!(found_deleted, None);
    assert_eq!(found_active.map(|w| *w.id()), Some(*dummy2.id()));
}

async fn should_find_all_where_condition_excludes_deleted(s: &Suite) {
    s.truncate().await;
    let dummy1 = create_dummy("EUR", Decimal::TEN, now());
    let dummy2 = create_dummy("EUR", Decimal::from(20), now());
    let dummy3 = create_dummy("USD", Decimal::from(30), now());
    s.wallets
        .add_all(None, &[dummy1.clone(), dummy2.clone(), dummy3])
        .await
        .unwrap();
    s.wallets.update(None, &delete(&dummy1)).await.unwrap();

    let result = s
        .wallets
        .find_all_where(wallets::currency.eq("EUR"))
        .await
        .unwrap();

    assert_eq!(ids(&result), [*dummy2.id()]);
}

async fn should_exists_where_returns_true_when_exists(s: &Suite) {
    s.truncate().await;
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();

    let exists = s
        .wallets
        .exists_where(wallets::currency.eq("EUR"))
        .await
        .unwrap();

    assert!(exists);
}

async fn should_exists_where_returns_false_when_deleted(s: &Suite) {
    s.truncate().await;
    let dummy = create_dummy("EUR", Decimal::TEN, now());
    s.wallets.add(None, &dummy).await.unwrap();
    s.wallets.update(None, &delete(&dummy)).await.unwrap();

    let exists = s
        .wallets
        .exists_where(wallets::currency.eq("EUR"))
        .await
        .unwrap();

    assert!(!exists);
}

/// PgRepositoryTest's own case. Timestamps sit in `TIMESTAMP` columns, with no zone: a batch
/// update whose values PostgreSQL took as `timestamp with time zone` would be moved by the
/// session's zone on the way in. `SET LOCAL` changes the zone for this transaction only.
async fn should_preserve_exact_timestamps_when_the_session_is_not_utc(s: &Suite) {
    let created_date = at("2026-01-01T10:00:00Z");
    let dummies: Vec<Wallet> = (0..2)
        .map(|_| create_dummy("EUR", Decimal::TEN, created_date))
        .collect();
    s.wallets.add_all(None, &dummies).await.unwrap();
    let to_update: Vec<Wallet> = dummies.iter().map(|w| withdraw(w, Decimal::ONE)).collect();

    let zone = s
        .transaction_manager()
        .in_transaction(async |tx| {
            tx.db()
                .execute(diesel::sql_query("SET LOCAL TIME ZONE 'America/New_York'"))
                .await?;
            let zone: String = tx
                .db()
                .get_result(diesel::select(diesel::dsl::sql::<Text>(
                    "current_setting('TimeZone')",
                )))
                .await?;
            s.wallets.update_all(Some(tx), &to_update).await?;
            Ok(zone)
        })
        .await
        .unwrap();
    assert_eq!(zone, "America/New_York");

    let fetched = s.wallets.find_all_by_ids(&ids(&dummies)).await.unwrap();
    assert_eq!(fetched.len(), 2);
    for wallet in &fetched {
        assert_eq!(wallet.created_date(), created_date);
        assert_eq!(wallet.version(), 2);
    }
    // And the column holds that time, as text in a UTC session.
    let uuids: Vec<DbUuid> = dummies.iter().map(|w| DbUuid(w.id().uuid())).collect();
    let stored: Vec<String> = s
        .registry
        .primary(GLOBAL)
        .unwrap()
        .load(
            wallets::table
                .filter(wallets::id.eq_any(uuids))
                .select(diesel::dsl::sql::<Text>("created_date::text")),
        )
        .await
        .unwrap();
    assert_eq!(stored, ["2026-01-01 10:00:00", "2026-01-01 10:00:00"]);
}
