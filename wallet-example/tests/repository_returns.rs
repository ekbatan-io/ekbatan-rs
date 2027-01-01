//! What the ready-made writes give back on each database: `add` and `add_all` the rows read back
//! (`RETURNING`) on PostgreSQL and MariaDB, the values as given on MySQL and SQLite; `update` and
//! `update_all` the rows read back on PostgreSQL, the values at version + 1 elsewhere. A row read
//! back carries no events; a value given back as passed keeps the events it carried, which is how
//! the two are told apart here.

mod common;

use common::{GLOBAL, start};
use ekbatan::aio::AsyncRepository;
use ekbatan::{Clock, Dialect, Model, Persistable, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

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

/// A new wallet, carrying its `WalletCreatedEvent`.
fn open(owner: Uuid) -> Wallet {
    Wallet::create_wallet(GLOBAL, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

/// The same wallet, richer: `copy()` keeps the creation event.
fn richer(wallet: &Wallet) -> Wallet {
    wallet
        .copy()
        .balance(*wallet.balance() + Decimal::TEN)
        .build()
        .unwrap()
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let wallet_repository = WalletRepository::new(cluster.registry().await);
    let owner = Uuid::new_v4();
    let add_reads_back = matches!(dialect, Dialect::Postgres | Dialect::MariaDb);
    let update_reads_back = dialect == Dialect::Postgres;
    let events =
        |reads_back: bool, given: &Wallet| if reads_back { 0 } else { given.events().len() };

    let one = open(owner);
    assert_eq!(one.events().len(), 1);
    let added = wallet_repository.add(None, &one).await.unwrap();
    assert_eq!(added, one);
    assert_eq!(added.events().len(), events(add_reads_back, &one));

    let batch = [open(owner), open(owner)];
    let added_all = wallet_repository.add_all(None, &batch).await.unwrap();
    assert_eq!(added_all, batch);
    for wallet in &added_all {
        assert_eq!(wallet.events().len(), events(add_reads_back, &batch[0]));
    }

    let changed = richer(&one);
    let updated = wallet_repository.update(None, &changed).await.unwrap();
    assert_eq!(updated.version(), 2);
    assert_eq!(updated, changed.next_version());
    assert_eq!(updated.events().len(), events(update_reads_back, &changed));

    let changed_all: Vec<Wallet> = batch.iter().map(richer).collect();
    let updated_all = wallet_repository
        .update_all(None, &changed_all)
        .await
        .unwrap();
    let mut expected: Vec<Wallet> = changed_all.iter().map(Wallet::next_version).collect();
    let mut got = updated_all.clone();
    expected.sort_by_key(|w| *w.id());
    got.sort_by_key(|w| *w.id());
    assert_eq!(got, expected);
    for wallet in &updated_all {
        assert_eq!(wallet.version(), 2);
        assert_eq!(
            wallet.events().len(),
            events(update_reads_back, &changed_all[0])
        );
    }

    // A row read back has no events, on every database.
    let read = wallet_repository.get_by_id(one.id()).await.unwrap();
    assert_eq!(read, updated);
    assert!(read.events().is_empty());
    println!(
        "[{dialect:?}] add: {}; update: {}",
        if add_reads_back {
            "rows read back"
        } else {
            "values as given"
        },
        if update_reads_back {
            "rows read back"
        } else {
            "values at version + 1"
        }
    );
}
