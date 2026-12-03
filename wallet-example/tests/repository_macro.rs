//! `#[repository]`: the field, `new()` and `RepositoryDatabases` it writes. No database: pools
//! open nothing until used.

use std::sync::Arc;

use ekbatan::{
    AbstractRepository, ConnectionProvider, DataSourceConfig, DatabaseRegistry, Dialect,
    RepositoryDatabases, ShardIdentifier, ShardingStrategy, TransactionManager, repository,
};
use wallet_example::model::Notification;
use wallet_example::repository::{NotificationRepository, WalletRepository};
use wallet_example::schema::NotificationsRecord;

fn registry() -> Arc<DatabaseRegistry> {
    let config = DataSourceConfig::new(Dialect::Postgres, "postgres://localhost:1/none", 1);
    let shard = ShardIdentifier::DEFAULT;
    Arc::new(
        DatabaseRegistry::new(
            shard,
            [TransactionManager::new(
                shard,
                ConnectionProvider::from_config(&config).unwrap(),
                None,
            )],
        )
        .unwrap(),
    )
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
    assert!(std::ptr::eq(wallets.database_registry(), &*registry));
    assert_eq!(wallets.sharding_strategy(), ShardingStrategy::EmbeddedBits);
    let notifications = NotificationRepository::new(registry.clone());
    assert_eq!(
        notifications.sharding_strategy(),
        ShardingStrategy::NoSharding
    );

    // Own fields come after the registry in new(), in order, and stay as written.
    let labelled = LabelledNotifications::new(registry.clone(), "audit".to_owned());
    assert_eq!(labelled.label, "audit");
    assert!(std::ptr::eq(labelled.database_registry(), &*registry));
    assert_eq!(labelled.sharding_strategy(), ShardingStrategy::NoSharding);

    // And the ready-made selectors route through it.
    assert!(ekbatan::blocking::Repository::db(&wallets, ShardIdentifier::DEFAULT).is_ok());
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
    let registry = Arc::new(
        DatabaseRegistry::new(
            shard,
            [TransactionManager::new(
                shard,
                ConnectionProvider::from_config(&config).unwrap(),
                None,
            )],
        )
        .unwrap(),
    );
    let wallets = PrintableWallets::new(registry.clone());

    for printed in [
        format!("{wallets:?}"),
        format!("{wallets:#?}"),
        format!("{:?}", wallets.clone()),
        format!("{:?}", registry.as_async()),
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
