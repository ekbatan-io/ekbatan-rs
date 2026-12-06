//! `#[repository]`: the field, `new()` and `RepositoryDatabases` it writes. No database: pools
//! open nothing until used.

use ekbatan::aio::{AsyncDatabaseRegistry, AsyncTransactionManager};
use ekbatan::{
    AbstractRepository, ConnectionProvider, DataSourceConfig, DatabaseRegistry, Dialect,
    RepositoryDatabases, ShardIdentifier, ShardingStrategy, TransactionManager, repository,
};
use wallet_example::model::Notification;
use wallet_example::repository::{NotificationRepository, WalletRepository};
use wallet_example::schema::NotificationsRecord;

fn registry() -> AsyncDatabaseRegistry {
    let config = DataSourceConfig::new(Dialect::Postgres, "postgres://localhost:1/none", 1);
    let shard = ShardIdentifier::DEFAULT;
    AsyncDatabaseRegistry::new(
        shard,
        [AsyncTransactionManager::new(
            shard,
            ConnectionProvider::from_config(&config).unwrap(),
            None,
        )],
    )
    .unwrap()
}

/// A repository with a field of its own, and no `sharding`.
#[repository]
pub struct LabelledNotifications {
    label: String,
}

impl AbstractRepository for LabelledNotifications {
    type Persistable = Notification;
    type Record = NotificationsRecord;

    fn from_record(record: NotificationsRecord) -> Result<Notification, ekbatan::Error> {
        <NotificationRepository as AbstractRepository>::from_record(record)
    }

    fn to_record(notification: &Notification) -> NotificationsRecord {
        <NotificationRepository as AbstractRepository>::to_record(notification)
    }
}

#[test]
fn the_macro_writes_the_field_new_and_the_databases() {
    let registry = registry();

    // A unit struct: new(database_registry), and the sharding it was given.
    let wallets = WalletRepository::new(registry.clone());
    assert_eq!(wallets.database_registry().shards(), registry.shards());
    assert_eq!(wallets.sharding_strategy(), ShardingStrategy::EmbeddedBits);
    let notifications = NotificationRepository::new(registry.clone());
    assert_eq!(
        notifications.sharding_strategy(),
        ShardingStrategy::NoSharding
    );

    // Own fields come after the registry in new(), in order, and stay as written.
    let labelled = LabelledNotifications::new(registry.clone(), "audit".to_owned());
    assert_eq!(labelled.label, "audit");
    assert_eq!(labelled.database_registry().shards(), registry.shards());

    // The blocking registry works too: the repository keeps the async face of the same pools.
    let blocking: DatabaseRegistry = registry.blocking();
    let from_blocking = WalletRepository::new(blocking.clone());
    assert_eq!(labelled.sharding_strategy(), ShardingStrategy::NoSharding);

    // And the ready-made selectors route through it.
    assert!(ekbatan::blocking::Repository::db(&wallets, ShardIdentifier::DEFAULT).is_ok());

    // One set of pools under both registries: closed through the blocking one, they are closed
    // for every repository, whichever registry it was made from.
    blocking.close();
    for counted in [
        ekbatan::blocking::Repository::count(&wallets),
        ekbatan::blocking::Repository::count(&from_blocking),
        ekbatan::blocking::Repository::count(&labelled),
    ] {
        assert!(
            matches!(&counted, Err(ekbatan::Error::Pool(why)) if why == "the pool is closed"),
            "{counted:?}"
        );
    }
}

/// A repository can derive `Debug`, and printing it never shows the login.
#[repository(sharding = EmbeddedBits)]
#[derive(Debug, Clone)]
pub struct PrintableWallets;

#[test]
fn a_repository_prints_without_its_login() {
    let password = "Pr1nt-Me-N0t-7f3a";
    let mut config =
        DataSourceConfig::new(Dialect::Postgres, "postgres://db.internal:5432/wallets", 1);
    config.username = Some("wallet_admin".to_owned());
    config.password = Some(password.to_owned());
    let shard = ShardIdentifier::DEFAULT;
    let registry = DatabaseRegistry::new(
        shard,
        [TransactionManager::new(
            shard,
            ConnectionProvider::from_config(&config).unwrap(),
            None,
        )],
    )
    .unwrap();
    let wallets = PrintableWallets::new(registry.clone());

    for printed in [
        format!("{wallets:?}"),
        format!("{wallets:#?}"),
        format!("{:?}", wallets.clone()),
        format!("{registry:?}"),
        format!("{:?}", registry.as_async()),
        format!("{:?}", registry.transaction_manager(shard).unwrap()),
        format!(
            "{:?}",
            registry.as_async().transaction_manager(shard).unwrap()
        ),
    ] {
        assert!(!printed.contains(password), "password printed: {printed}");
        assert!(
            !printed.contains("wallet_admin"),
            "username printed: {printed}"
        );
        assert!(
            !printed.contains("db.internal"),
            "address printed: {printed}"
        );
    }
    let printed = format!("{wallets:?}");
    assert!(printed.contains("PrintableWallets"), "{printed}");
    assert!(printed.contains("default_shard"), "{printed}");
    println!("{wallets:#?}");
}
