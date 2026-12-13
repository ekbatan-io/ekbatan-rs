//! The ready-made methods on Diesel (docs/DIESEL-REWRITE.md, steps 4 and 5), on each database:
//! every method of `AsyncRepository` against the wallets table, through the `TableRecord`
//! impl schemagen generates (wallet-example's `schema`).

mod common;

use common::{GLOBAL, MEXICO, start};
use diesel::prelude::*;
use ekbatan::aio::AsyncRepository;
use ekbatan::{
    AbstractRepository, Clock, DbUuid, Dialect, Error, Model, Persistable, ShardIdentifier,
    ShardedId, SystemClock, repository,
};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::{Wallet, WalletBuilder, WalletState};
use wallet_example::schema::{WalletsRecord, wallets};

// ---- The repository, as an app writes it. ----

#[repository(sharding = EmbeddedBits)]
pub struct WalletRepository;

impl AbstractRepository for WalletRepository {
    type Persistable = Wallet;
    type Record = WalletsRecord;

    fn from_record(record: WalletsRecord) -> Result<Wallet, Error> {
        let state = WalletState::parse(&record.state)
            .ok_or_else(|| Error::Mapping(format!("unknown wallet state {:?}", record.state)))?;
        WalletBuilder::new()
            .id(ShardedId::from_uuid(record.id.0))
            .version(record.version)
            .state(state)
            .owner_id(record.owner_id.0)
            .currency(record.currency)
            .balance(record.balance)
            .created_date(record.created_date.and_utc())
            .updated_date(record.updated_date.and_utc())
            .build()
    }

    fn to_record(wallet: &Wallet) -> WalletsRecord {
        WalletsRecord {
            id: DbUuid(wallet.id().uuid()),
            version: wallet.version(),
            state: wallet.state().as_str().to_owned(),
            owner_id: DbUuid(*wallet.owner_id()),
            currency: wallet.currency().clone(),
            balance: *wallet.balance(),
            created_date: wallet.created_date().naive_utc(),
            updated_date: wallet.updated_date().naive_utc(),
        }
    }
}

// ---- The scenario. ----

fn open(shard: ShardIdentifier, owner: Uuid, balance: i64) -> Wallet {
    Wallet::create_wallet(
        shard,
        owner,
        "EUR",
        Decimal::new(balance, 0),
        SystemClock.instant(),
    )
    .build()
    .unwrap()
}

#[tokio::test(flavor = "multi_thread")]
async fn on_postgres() {
    scenario(Dialect::Postgres).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mysql() {
    scenario(Dialect::MySql).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_mariadb() {
    scenario(Dialect::MariaDb).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn on_sqlite() {
    scenario(Dialect::Sqlite).await;
}

async fn scenario(dialect: Dialect) {
    let say = |what: &str| println!("[{dialect:?}] {what}");
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallets = WalletRepository::new(registry.clone());
    let owner = Uuid::new_v4();
    let mine = || wallets::owner_id.eq(DbUuid(owner));

    // add / get_by_id
    let global = open(GLOBAL, owner, 100);
    assert_eq!(wallets.add(None, &global).await.unwrap(), global);
    assert_eq!(wallets.get_by_id(global.id()).await.unwrap(), global);
    say("add + get_by_id: the wallet reads back equal");

    // add_all on one shard, add_all_no_result / add_no_result
    let (a, b) = (open(MEXICO, owner, 10), open(MEXICO, owner, 20));
    let added = wallets
        .add_all(None, &[a.clone(), b.clone()])
        .await
        .unwrap();
    assert_eq!(added, [a.clone(), b.clone()]);
    let c = open(MEXICO, owner, 30);
    wallets.add_no_result(None, &c).await.unwrap();
    let (d, e) = (open(GLOBAL, owner, 40), open(GLOBAL, owner, 50));
    wallets
        .add_all_no_result(None, &[d.clone(), e.clone()])
        .await
        .unwrap();
    let mixed = wallets
        .add_all(None, &[open(GLOBAL, owner, 1), open(MEXICO, owner, 1)])
        .await
        .unwrap_err();
    assert!(matches!(mixed, Error::CrossShard { .. }), "{mixed}");
    say("add_all, add_no_result, add_all_no_result; models on two shards refused (CrossShard)");

    // reads across shards
    let mut found = wallets
        .find_all_by_ids(&[*a.id(), *global.id(), *d.id(), *a.id()])
        .await
        .unwrap();
    found.sort_by_key(|w| *w.balance());
    assert_eq!(found, [a.clone(), d.clone(), global.clone()]);
    assert!(wallets.exists_by_id(c.id()).await.unwrap());
    assert!(
        !wallets
            .exists_by_id(&ShardedId::generate(GLOBAL))
            .await
            .unwrap()
    );
    assert_eq!(wallets.count_where(mine()).await.unwrap(), 6);
    assert!(wallets.count().await.unwrap() >= 6);
    say("find_all_by_ids (two shards, a repeat id), exists_by_id, count_where = 6, count");

    // typed conditions
    let rich = wallets
        .find_all_where(mine().and(wallets::balance.ge(Decimal::new(40, 0))))
        .await
        .unwrap();
    assert_eq!(rich.len(), 3);
    let one = wallets
        .find_one_where(mine().and(wallets::balance.eq(Decimal::new(30, 0))))
        .await
        .unwrap();
    assert_eq!(one, Some(c.clone()));
    let too_many = wallets.find_one_where(mine()).await.unwrap_err();
    assert!(matches!(too_many, Error::TooManyRows { .. }), "{too_many}");
    assert!(
        wallets
            .exists_where(mine().and(wallets::currency.eq("EUR")))
            .await
            .unwrap()
    );
    assert!(
        !wallets
            .exists_where(mine().and(wallets::currency.eq("JPY")))
            .await
            .unwrap()
    );
    say("find_all_where (balance >= 40: 3), find_one_where, TooManyRows, exists_where");

    // update with the version check
    let deposited = global.deposit(Decimal::new(5, 0)).unwrap();
    let saved = wallets.update(None, &deposited).await.unwrap();
    assert_eq!(saved.version(), global.version() + 1);
    assert_eq!(*saved.balance(), Decimal::new(105, 0));
    assert_eq!(wallets.get_by_id(global.id()).await.unwrap(), saved);
    let stale = wallets.update(None, &deposited).await.unwrap_err();
    assert!(matches!(stale, Error::StaleRecord { .. }), "{stale}");
    let stale = wallets
        .update_no_result(None, &deposited)
        .await
        .unwrap_err();
    assert!(matches!(stale, Error::StaleRecord { .. }), "{stale}");
    wallets
        .update_no_result(None, &saved.deposit(Decimal::new(1, 0)).unwrap())
        .await
        .unwrap();
    say(
        "update raises the version; a stale copy is refused (StaleRecord), also by update_no_result",
    );

    // update_all with the version check
    let updates = [
        a.deposit(Decimal::new(1, 0)).unwrap(),
        b.deposit(Decimal::new(2, 0)).unwrap(),
    ];
    let saved_all = wallets.update_all(None, &updates).await.unwrap();
    assert_eq!(
        saved_all
            .iter()
            .map(|w| (w.version(), *w.balance()))
            .collect::<Vec<_>>(),
        [
            (a.version() + 1, Decimal::new(11, 0)),
            (b.version() + 1, Decimal::new(22, 0))
        ]
    );
    let stale_all = wallets.update_all(None, &updates).await.unwrap_err();
    assert!(
        matches!(stale_all, Error::StaleRecords { updated: 0, .. }),
        "{stale_all}"
    );
    wallets
        .update_all_no_result(
            None,
            &[
                saved_all[0].deposit(Decimal::new(1, 0)).unwrap(),
                saved_all[1].clone(),
            ],
        )
        .await
        .unwrap();
    let half_stale = wallets
        .update_all_no_result(
            None,
            &[saved_all[0].clone(), c.deposit(Decimal::new(1, 0)).unwrap()],
        )
        .await
        .unwrap_err();
    assert!(
        matches!(half_stale, Error::StaleRecords { updated: 1, .. }),
        "{half_stale}"
    );
    say("update_all raises both versions; stale copies refused (StaleRecords), also partly stale");

    // soft delete
    let current = wallets.get_by_id(c.id()).await.unwrap();
    wallets
        .update(
            None,
            &current.copy().state(WalletState::Deleted).build().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(wallets.find_by_id(c.id()).await.unwrap(), None);
    assert!(!wallets.exists_by_id(c.id()).await.unwrap());
    assert_eq!(wallets.count_where(mine()).await.unwrap(), 5);
    say("soft delete: a DELETED wallet is no longer found, counted or reported as existing");

    // inside a transaction
    let manager = registry.transaction_manager(GLOBAL).unwrap();
    let in_tx = open(GLOBAL, owner, 7);
    let failed = manager
        .in_transaction(async |tx| {
            wallets.add(Some(tx), &in_tx).await?;
            assert!(wallets.tx_db(tx, in_tx.id()).is_ok());
            Err::<(), _>(Error::Invalid("roll it back".to_owned()))
        })
        .await
        .unwrap_err();
    assert!(matches!(failed, Error::Invalid(_)));
    assert_eq!(wallets.find_by_id(in_tx.id()).await.unwrap(), None);
    let wrong = manager
        .in_transaction(async |tx| {
            wallets
                .add(Some(tx), &open(MEXICO, owner, 1))
                .await
                .map(|_| ())
        })
        .await
        .unwrap_err();
    assert!(matches!(wrong, Error::WrongShard { .. }), "{wrong}");
    say(
        "in a transaction: add rolled back with the block; a row of another shard refused (WrongShard)",
    );
}
