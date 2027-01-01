//! Reads across shards ask every shard at the same time, the answers in shard order; a failing
//! shard fails the read with its own error, named in a WARN line. `find_one_where` and
//! `exists_where` answer as a shard-by-shard read does: a broken shard after the one with the
//! answer fails nothing. The blocking API waits on the same reads.

mod common;

use std::time::{Duration, Instant};

use common::{Cluster, GLOBAL, MEXICO, Session, capture_logs, logged, start};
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
            .created_date(record.created_date)
            .updated_date(record.updated_date)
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
            created_date: wallet.created_date(),
            updated_date: wallet.updated_date(),
        }
    }
}

fn open(shard: ShardIdentifier, balance: i64) -> Wallet {
    Wallet::create_wallet(
        shard,
        Uuid::new_v4(),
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
    capture_logs();
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let wallet_repository = WalletRepository::new(registry.clone());
    let here = open(GLOBAL, 1);
    let there = open(MEXICO, 2);
    wallet_repository.add(None, &here).await.unwrap();
    wallet_repository.add(None, &there).await.unwrap();

    // SQLite's readers are never held back by a lock (its WAL), so the overlap is shown on the
    // servers only; the answers are checked everywhere.
    if dialect != Dialect::Sqlite {
        both_shards_are_read_at_once(&cluster, &registry, |reader| {
            Box::pin(async move { reader.find_all().await.map(|found| found.len()) })
        })
        .await;
        // A query of the app's own on `dbs()` or `readonly_dbs()`: the same.
        both_shards_are_read_at_once(&cluster, &registry, |reader| {
            Box::pin(async move {
                let records: Vec<WalletsRecord> = reader
                    .dbs()
                    .load(wallets::table.select(WalletsRecord::as_select()))
                    .await?;
                Ok(records.len())
            })
        })
        .await;
        both_shards_are_read_at_once(&cluster, &registry, |reader| {
            Box::pin(async move {
                let counts: Vec<i64> = reader
                    .readonly_dbs()
                    .get_results(wallets::table.count())
                    .await?;
                Ok(counts.into_iter().sum::<i64>() as usize)
            })
        })
        .await;
    }
    let found = wallet_repository.find_all().await.unwrap();
    assert_eq!(found, [here.clone(), there.clone()], "first shard first");
    assert_eq!(wallet_repository.count().await.unwrap(), 2);
    let on = |wallet: &Wallet| wallets::id.eq(DbUuid(wallet.id().uuid()));
    assert!(wallet_repository.exists_where(on(&there)).await.unwrap());
    assert_eq!(
        wallet_repository.find_one_where(on(&there)).await.unwrap(),
        Some(there.clone())
    );
    let by_ids = wallet_repository
        .find_all_by_ids(&[*there.id(), *here.id()])
        .await
        .unwrap();
    assert_eq!(
        by_ids,
        [there.clone(), here.clone()],
        "in the ids' shard order"
    );

    a_broken_shard_is_named(&cluster, &wallet_repository, &here, &there).await;
    println!("[{dialect:?}] reads across shards: at once, in shard order, a broken shard named");
}

/// Each shard's `wallets` is locked by a session of the test's own, so each read waits there: both
/// shards show a read waiting at the same moment. Read one after another, the second shard would
/// not be asked while the first waits. `read` is a ready-made read, or a query of the app's own on
/// `dbs()` or `readonly_dbs()`.
async fn both_shards_are_read_at_once(
    cluster: &Cluster,
    registry: &ekbatan::aio::AsyncDatabaseRegistry,
    read: impl FnOnce(WalletRepository) -> ReadAll,
) {
    let mut holders = Vec::new();
    for shard in [GLOBAL, MEXICO] {
        let s = cluster.shard(shard);
        let holder = s.server.session(&s.database).await;
        holder.run(lock(cluster.dialect)).await;
        holders.push(holder);
    }
    let reader = WalletRepository::new(registry.clone());
    let reading = tokio::spawn(read(reader));
    let started = Instant::now();
    loop {
        let mut waiting = Vec::new();
        for shard in [GLOBAL, MEXICO] {
            let s = cluster.shard(shard);
            waiting.push(
                s.server
                    .numbers(&s.database, waiting_reads(cluster.dialect))
                    .await[0],
            );
        }
        if waiting == [1, 1] {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "the two shards' reads never waited at the same time: {waiting:?} reads waiting"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    for holder in &holders {
        release(holder, cluster.dialect).await;
    }
    assert_eq!(reading.await.unwrap().unwrap(), 2);
}

/// A read across both shards, giving how many rows it found.
type ReadAll =
    std::pin::Pin<Box<dyn std::future::Future<Output = Result<usize, Error>> + Send + 'static>>;

fn lock(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => "BEGIN; LOCK TABLE wallets IN ACCESS EXCLUSIVE MODE",
        _ => "LOCK TABLES wallets WRITE",
    }
}

async fn release(holder: &Session, dialect: Dialect) {
    holder
        .run(match dialect {
            Dialect::Postgres => "COMMIT",
            _ => "UNLOCK TABLES",
        })
        .await;
}

/// How many of the app's reads of `wallets` wait for the test's lock on this database.
fn waiting_reads(dialect: Dialect) -> &'static str {
    match dialect {
        Dialect::Postgres => {
            "SELECT count(*) FROM pg_stat_activity WHERE datname = current_database() \
             AND wait_event_type = 'Lock' AND query LIKE '%wallets%' AND pid <> pg_backend_pid()"
        }
        _ => {
            "SELECT count(*) FROM information_schema.processlist WHERE db = DATABASE() \
             AND state = 'Waiting for table metadata lock' AND info LIKE '%wallets%' \
             AND id <> CONNECTION_ID()"
        }
    }
}

/// The second shard loses its table. A read across shards fails with that shard's own error
/// (the one a read on that shard alone gives), a WARN line names the shard, and the first shard
/// still reads; an answer the first shard has is given without the second.
async fn a_broken_shard_is_named(
    cluster: &Cluster,
    wallet_repository: &WalletRepository,
    here: &Wallet,
    there: &Wallet,
) {
    cluster.run_sql(MEXICO, "DROP TABLE wallets").await;
    let alone = wallet_repository.find_by_id(there.id()).await.unwrap_err();
    let on = |wallet: &Wallet| wallets::id.eq(DbUuid(wallet.id().uuid()));

    let across = wallet_repository.find_all().await.unwrap_err();
    assert!(matches!(across, Error::Database(_)), "{across:?}");
    assert_eq!(across.to_string(), alone.to_string());
    let warning = format!(
        "Reading wallets failed on one shard, so the read across shards failed [shard=(1,0)]: \
         {alone}"
    );
    assert!(logged().contains(&warning), "not logged: {warning}");
    for failed in [
        wallet_repository.count().await.unwrap_err(),
        wallet_repository
            .find_all_where(wallets::version.ge(0))
            .await
            .unwrap_err(),
        wallet_repository
            .find_one_where(on(there))
            .await
            .unwrap_err(),
        wallet_repository.exists_where(on(there)).await.unwrap_err(),
    ] {
        assert_eq!(failed.to_string(), alone.to_string());
    }
    // The first shard answers first: the second is not needed, as when read one by one.
    assert_eq!(
        wallet_repository.find_one_where(on(here)).await.unwrap(),
        Some(here.clone())
    );
    assert!(wallet_repository.exists_where(on(here)).await.unwrap());
    assert_eq!(
        wallet_repository.find_by_id(here.id()).await.unwrap(),
        Some(here.clone())
    );

    // The blocking API, which waits on the same reads.
    let blocking = ekbatan::blocking::Repository::find_all(wallet_repository).unwrap_err();
    assert_eq!(blocking.to_string(), alone.to_string());
    assert_eq!(
        ekbatan::blocking::Repository::find_one_where(wallet_repository, on(here)).unwrap(),
        Some(here.clone())
    );
}
