//! The walk-through: each step is one call to the async API, awaited, and says what happened.

use std::sync::Arc;

use ekbatan::action::{ActionRegistry, EventEntityRepository};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository};
use ekbatan::migration::Migrator;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{EkbatanConfig, Error, Model, Persistable, SystemClock};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::action::{
    WalletCloseAction, WalletCreateAction, WalletDepositMoneyAction, wallet_close_action,
    wallet_create_action, wallet_deposit_money_action,
};
use crate::repository::{NotificationRepository, WalletRepository};

/// What the story ended with, for the test to check.
pub struct Ending {
    pub balance: Decimal,
    pub version: i64,
    pub state: String,
    pub event_types: Vec<String>,
    pub refused: String,
}

/// Runs the story against the database `config` names, printing each step through `say`.
pub async fn run(config: &EkbatanConfig, mut say: impl FnMut(String)) -> Result<Ending, Error> {
    // 1. The schema: the migrations in `migrations/`, applied once.
    let sharding = config
        .sharding
        .as_ref()
        .ok_or_else(|| Error::Config("ekbatan.sharding is required".to_owned()))?;
    let applied = Migrator::builder()
        .with_sharding_config(sharding)
        .locations([concat!(env!("CARGO_MANIFEST_DIR"), "/migrations")])
        .migrate()
        .await?;
    let executed: usize = applied.iter().map(|r| r.migrations_executed).sum();
    say(format!("1. migrated: {executed} migration file(s) applied"));

    // 2. The pieces: one database, two repositories, three actions, one executor.
    // The async registry: only async methods, so nothing here can block by mistake.
    let registry = AsyncDatabaseRegistry::from_sharding_config(sharding)?;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = AsyncActionExecutor::builder()
        .namespace(config.namespace.clone().unwrap_or_default())
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(WalletCreateAction {
                    clock: Arc::new(SystemClock),
                })
                .with_action(WalletDepositMoneyAction {
                    wallet_repository: wallets.clone(),
                })
                .with_action(WalletCloseAction {
                    wallet_repository: wallets.clone(),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(wallets.clone())
                .with_repository(Arc::new(NotificationRepository::new(registry.clone())))
                .build(),
        )
        .build()?;

    // 3. Open a wallet: the action stages it, the executor writes it with its event.
    let wallet = executor
        .execute::<WalletCreateAction>(
            Some("alice"),
            wallet_create_action::Params {
                country_code: None,
                owner_id: Uuid::new_v4(),
                currency: "EUR".to_owned(),
                initial_balance: Decimal::new(1000, 2),
            },
        )
        .await?;
    let id = *wallet.id();
    say(format!(
        "2. opened wallet {} with {} {} (version {})",
        id.uuid(),
        wallet.balance(),
        wallet.currency(),
        wallet.version()
    ));

    // 4. Deposit: a new version of the wallet, and an event, in one transaction.
    let deposited = executor
        .execute::<WalletDepositMoneyAction>(
            Some("alice"),
            wallet_deposit_money_action::Params {
                wallet_id: id,
                amount: Decimal::new(2550, 2),
                recipient: None,
            },
        )
        .await?;
    say(format!(
        "3. deposited 25.50: balance {} (version {})",
        deposited.balance(),
        deposited.version()
    ));

    // 5. Read it back, as stored.
    let stored = wallets.get_by_id(&id).await?;
    say(format!(
        "4. read back: balance {}, state {}, version {}",
        stored.balance(),
        stored.state().as_str(),
        stored.version()
    ));

    // 6. The event log: what each action recorded, in the same transactions as the wallet rows.
    let mut db = registry.primary(registry.default_shard())?;
    let events = EventEntityRepository::find_all(&mut db).await?;
    let event_types: Vec<String> = events
        .iter()
        .filter(|e| e.model_id.as_deref() == Some(id.uuid().to_string().as_str()))
        .map(|e| e.event_type.clone().unwrap_or_default())
        .collect();
    say(format!(
        "5. the wallet's events: {}",
        event_types.join(", ")
    ));

    // 7. Close it.
    let closed = executor
        .execute::<WalletCloseAction>(Some("alice"), wallet_close_action::Params { wallet_id: id })
        .await?;
    say(format!("6. closed: state {}", closed.state().as_str()));

    // 8. A deposit the model refuses: nothing is written.
    let refused = executor
        .execute::<WalletDepositMoneyAction>(
            Some("alice"),
            wallet_deposit_money_action::Params {
                wallet_id: id,
                amount: Decimal::new(-5, 0),
                recipient: None,
            },
        )
        .await
        .err()
        .map(|e| e.to_string())
        .unwrap_or_default();
    say(format!("7. a deposit of -5 is refused: {refused}"));

    registry.close().await;
    Ok(Ending {
        balance: *closed.balance(),
        version: closed.version(),
        state: closed.state().as_str().to_owned(),
        event_types,
        refused,
    })
}
