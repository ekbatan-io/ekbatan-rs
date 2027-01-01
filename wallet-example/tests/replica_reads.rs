//! Which database each read goes to when a shard has a replica (`secondary_config`): the
//! ready-made reads go to the primary, never the replica; `readonly_db`, `readonly_dbs` and
//! `registry.secondary` go to the replica; and a shard with no replica reads its primary for
//! them. Here the replica is a database of its own holding other rows, so each answer shows where
//! it was read.

mod common;

use common::{Cluster, GLOBAL, MEXICO, start};
use diesel::prelude::*;
use ekbatan::aio::{AsyncDatabaseRegistry, AsyncRepository, AsyncTransactionManager};
use ekbatan::{Clock, ConnectionProvider, DbUuid, Dialect, Persistable, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;
use wallet_example::schema::{WalletsRecord, wallets};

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

/// The replica of `GLOBAL`'s database: another database on its server (a file on SQLite), with
/// the example's `wallets` table.
async fn replica_of_global(cluster: &Cluster) -> String {
    let s = cluster.shard(GLOBAL);
    let (database, folder) = match cluster.dialect {
        Dialect::Postgres => ("replica", "postgres"),
        Dialect::MySql => ("replica", "mysql"),
        Dialect::MariaDb => ("replica", "mariadb"),
        Dialect::Sqlite => ("replica.db", "sqlite"),
    };
    if cluster.dialect != Dialect::Sqlite {
        s.server
            .run_sql(&s.database, &format!("CREATE DATABASE {database}"))
            .await;
    }
    let ddl = std::fs::read_to_string(format!(
        "{}/migrations/{folder}/V0003__wallets.sql",
        env!("CARGO_MANIFEST_DIR")
    ))
    .unwrap();
    s.server.run_sql(database, &ddl).await;
    database.to_owned()
}

fn open(shard: ekbatan::ShardIdentifier, owner: Uuid) -> Wallet {
    Wallet::create_wallet(shard, owner, "EUR", Decimal::ONE, SystemClock.instant())
        .build()
        .unwrap()
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    cluster.migrate().await;
    let replica = replica_of_global(&cluster).await;
    let owner = Uuid::new_v4();

    // GLOBAL reads its replica from a database of its own; MEXICO has no replica.
    let global_server = &cluster.shard(GLOBAL).server;
    let pool = |config| ConnectionProvider::from_config(&config).unwrap();
    let registry = AsyncDatabaseRegistry::new(
        GLOBAL,
        [
            AsyncTransactionManager::new(
                GLOBAL,
                pool(cluster.config(GLOBAL)),
                Some(pool(global_server.config(&replica))),
            ),
            AsyncTransactionManager::new(MEXICO, pool(cluster.config(MEXICO)), None),
        ],
    )
    .unwrap();
    let wallet_repository = WalletRepository::new(registry.clone());

    // One wallet on each primary, and one only the replica has.
    let on_primary = open(GLOBAL, owner);
    let on_mexico = open(MEXICO, owner);
    wallet_repository.add(None, &on_primary).await.unwrap();
    wallet_repository.add(None, &on_mexico).await.unwrap();
    let replica_only = AsyncDatabaseRegistry::new(
        GLOBAL,
        [AsyncTransactionManager::new(
            GLOBAL,
            pool(global_server.config(&replica)),
            None,
        )],
    )
    .unwrap();
    let on_replica = open(GLOBAL, owner);
    WalletRepository::new(replica_only)
        .add(None, &on_replica)
        .await
        .unwrap();

    // The ready-made reads: the primaries only.
    let mut found: Vec<_> = wallet_repository
        .find_all()
        .await
        .unwrap()
        .iter()
        .map(|w| *w.id())
        .collect();
    found.sort();
    let mut expected = vec![*on_primary.id(), *on_mexico.id()];
    expected.sort();
    assert_eq!(found, expected);
    assert_eq!(wallet_repository.count().await.unwrap(), 2);
    assert!(
        wallet_repository
            .find_by_id(on_replica.id())
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        !wallet_repository
            .exists_by_id(on_replica.id())
            .await
            .unwrap()
    );
    let of_owner = || wallets::owner_id.eq(DbUuid(owner));
    assert_eq!(wallet_repository.count_where(of_owner()).await.unwrap(), 2);
    assert_eq!(
        wallet_repository
            .find_all_where(of_owner())
            .await
            .unwrap()
            .len(),
        2
    );
    assert_eq!(
        wallet_repository
            .find_all_by_ids(&[*on_primary.id(), *on_replica.id()])
            .await
            .unwrap(),
        std::slice::from_ref(&on_primary)
    );

    // The selectors: `db` the primary, `readonly_db` the replica, or the primary where there is
    // none.
    let ids_in = |records: Vec<WalletsRecord>| -> Vec<Uuid> {
        let mut ids: Vec<Uuid> = records.into_iter().map(|r| r.id.0).collect();
        ids.sort();
        ids
    };
    let all = || wallets::table.select(WalletsRecord::as_select());
    assert_eq!(
        ids_in(
            wallet_repository
                .db(GLOBAL)
                .unwrap()
                .load(all())
                .await
                .unwrap()
        ),
        [on_primary.id().uuid()]
    );
    assert_eq!(
        ids_in(
            wallet_repository
                .readonly_db(GLOBAL)
                .unwrap()
                .load(all())
                .await
                .unwrap()
        ),
        [on_replica.id().uuid()]
    );
    assert_eq!(
        ids_in(
            wallet_repository
                .readonly_db(MEXICO)
                .unwrap()
                .load(all())
                .await
                .unwrap()
        ),
        [on_mexico.id().uuid()]
    );
    let mut replicas = vec![on_replica.id().uuid(), on_mexico.id().uuid()];
    replicas.sort();
    assert_eq!(
        ids_in(wallet_repository.readonly_dbs().load(all()).await.unwrap()),
        replicas
    );
    let mut primaries = vec![on_primary.id().uuid(), on_mexico.id().uuid()];
    primaries.sort();
    assert_eq!(
        ids_in(wallet_repository.dbs().load(all()).await.unwrap()),
        primaries
    );
    // The registry's own: `secondary` is the replica, or the primary.
    assert_eq!(
        ids_in(
            registry
                .secondary(GLOBAL)
                .unwrap()
                .load(all())
                .await
                .unwrap()
        ),
        [on_replica.id().uuid()]
    );
    assert_eq!(
        ids_in(registry.primary(GLOBAL).unwrap().load(all()).await.unwrap()),
        [on_primary.id().uuid()]
    );
    assert_eq!(
        ids_in(
            registry
                .secondary(MEXICO)
                .unwrap()
                .load(all())
                .await
                .unwrap()
        ),
        [on_mexico.id().uuid()]
    );
    let version = wallet_repository
        .get_by_id(on_primary.id())
        .await
        .unwrap()
        .version();
    assert_eq!(version, 1);
    println!(
        "[{dialect:?}] ready-made reads on the primary; readonly_db on the replica, or the \
         primary without one"
    );
}
