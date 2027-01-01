//! Java's `ActionRegistryTest`, `ActionRegistryBuilderTest` and `RepositoryRegistryTest`, ported.
//! Each case keeps Java's name. None needs a database: the repositories are built on a registry
//! whose pool points at a host that doesn't resolve, and a pool opens no connection until it is
//! first used (Java's namespace test builds its registry the same way).
//!
//! Java's registries expose their maps (`registry.actions`, `registry.repositories`); Rust's keep
//! them private, so "registered" is checked by looking the type up. An action is moved into the
//! registry, so "the same instance" is checked by the `Arc` it holds (`Arc::ptr_eq`); a repository
//! is given as an `Arc`, and the registry keeps that one (`Arc::strong_count`).

use std::sync::Arc;

use ekbatan::action::{ActionPlan, ActionRegistry};
use ekbatan::aio::{AsyncDatabaseRegistry, AsyncTransactionManager};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    Clock, ConnectionProvider, DataSourceConfig, Dialect, Error, ShardIdentifier, action,
    action_params,
};
use ekbatan_test_support::VirtualClock;
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::{Notification, Wallet};
use wallet_example::repository::{NotificationRepository, WalletRepository};

// -- Java's test actions --------------------------------------------------------------------------

/// Java's `CreateAction.Params`.
#[action_params]
struct CreateParams {
    name: String,
}

/// Java's `CreateAction`: stages a new model (a wallet here, its name as the currency).
struct CreateAction {
    clock: Arc<VirtualClock>,
}

#[action]
impl CreateAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &CreateParams) -> Result<Wallet, Error> {
        let wallet = Wallet::create_wallet(
            ShardIdentifier::DEFAULT,
            Uuid::new_v4(),
            &params.name,
            Decimal::ONE,
            self.clock.instant(),
        )
        .build()?;
        plan.add(wallet)
    }
}

/// Java's `FailingAction.Params`.
#[action_params]
struct FailingParams {
    message: String,
}

/// Java's `FailingAction`: always refuses.
struct FailingAction {
    #[allow(dead_code)]
    clock: Arc<VirtualClock>,
}

#[action]
impl FailingAction {
    async fn perform(
        &self,
        _plan: &mut ActionPlan,
        params: &FailingParams,
    ) -> Result<Wallet, Error> {
        Err(Error::Invalid(params.message.clone()))
    }
}

/// `ActionRegistryBuilderTest`'s `String` params.
#[action_params]
struct Text {
    value: String,
}

/// `ActionRegistryBuilderTest`'s `WidgetCreateAction`: the same signature as `NoteCreateAction`.
struct WidgetCreateAction {
    clock: Arc<dyn Clock>,
}

#[action]
impl WidgetCreateAction {
    async fn perform(&self, _plan: &mut ActionPlan, params: &Text) -> Result<String, Error> {
        Ok(params.value.clone())
    }
}

/// `ActionRegistryBuilderTest`'s `NoteCreateAction`.
struct NoteCreateAction {
    clock: Arc<dyn Clock>,
}

#[action]
impl NoteCreateAction {
    async fn perform(&self, _plan: &mut ActionPlan, params: &Text) -> Result<String, Error> {
        Ok(params.value.clone())
    }
}

/// Java's `ActionRegistryTest`.
mod action_registry_test {
    use super::*;

    /// Java checks the map is empty; here nothing can be had from it.
    #[test]
    fn build_creates_empty_registry() {
        let registry = ActionRegistry::builder().build();

        assert!(registry.get::<CreateAction>().is_err());
        assert!(registry.get::<FailingAction>().is_err());
    }

    #[test]
    fn with_action_registers_action_supplier() {
        let clock = Arc::new(VirtualClock::new());

        let registry = ActionRegistry::builder()
            .with_action(CreateAction { clock })
            .build();

        assert!(registry.get::<CreateAction>().is_ok());
        assert!(registry.get::<FailingAction>().is_err());
    }

    /// Java checks the action is a `CreateAction`; `get::<CreateAction>()` gives one by its type.
    #[test]
    fn get_returns_new_action_instance() {
        let clock = Arc::new(VirtualClock::new());
        let registry = ActionRegistry::builder()
            .with_action(CreateAction {
                clock: clock.clone(),
            })
            .build();

        let action: Arc<CreateAction> = registry.get::<CreateAction>().unwrap();

        assert!(Arc::ptr_eq(&action.clock, &clock));
    }

    /// An action is a singleton: registered once, shared by every execution.
    #[test]
    fn get_returns_the_registered_singleton_on_every_call() {
        let clock = Arc::new(VirtualClock::new());
        let registry = ActionRegistry::builder()
            .with_action(CreateAction {
                clock: clock.clone(),
            })
            .build();

        let first = registry.get::<CreateAction>().unwrap();
        let second = registry.get::<CreateAction>().unwrap();

        assert!(Arc::ptr_eq(&first, &second));
        // The instance registered: it holds the clock it was built with.
        assert!(Arc::ptr_eq(&first.clock, &clock));
    }

    #[test]
    fn get_throws_for_unregistered_action() {
        let registry = ActionRegistry::builder().build();

        let refused = registry.get::<CreateAction>().err().expect("refused");

        assert!(
            matches!(&refused, Error::Invalid(m) if m.contains("No action registered for class")),
            "{refused:?}"
        );
        assert_eq!(
            refused.to_string(),
            "No action registered for class CreateAction"
        );
    }

    #[test]
    fn multiple_actions_registered() {
        let clock = Arc::new(VirtualClock::new());

        let registry = ActionRegistry::builder()
            .with_action(CreateAction {
                clock: clock.clone(),
            })
            .with_action(FailingAction { clock })
            .build();

        let create: Arc<CreateAction> = registry.get::<CreateAction>().unwrap();
        let failing: Arc<FailingAction> = registry.get::<FailingAction>().unwrap();
        assert!(Arc::ptr_eq(&create.clock, &failing.clock));
    }
}

/// Java's `ActionRegistryBuilderTest`.
mod action_registry_builder_test {
    use super::*;

    /// Java's `withActions(List.of(...))` takes the actions a DI container found; Rust has no DI, so
    /// each is registered with `with_action`. Two actions of one signature are two entries, each
    /// under its own type.
    #[test]
    fn with_actions_indexes_each_action_by_its_concrete_class() {
        let clock: Arc<dyn Clock> = Arc::new(ekbatan::SystemClock);
        let widget_clock: Arc<dyn Clock> = Arc::new(ekbatan::SystemClock);

        let registry = ActionRegistry::builder()
            .with_action(WidgetCreateAction {
                clock: widget_clock.clone(),
            })
            .with_action(NoteCreateAction {
                clock: clock.clone(),
            })
            .build();

        assert!(Arc::ptr_eq(
            &registry.get::<WidgetCreateAction>().unwrap().clock,
            &widget_clock
        ));
        assert!(Arc::ptr_eq(
            &registry.get::<NoteCreateAction>().unwrap().clock,
            &clock
        ));
    }

    #[test]
    fn with_actions_returns_the_same_singleton_on_every_call() {
        let clock: Arc<dyn Clock> = Arc::new(ekbatan::SystemClock);
        let registry = ActionRegistry::builder()
            .with_action(WidgetCreateAction {
                clock: clock.clone(),
            })
            .build();

        let first = registry.get::<WidgetCreateAction>().unwrap();
        let second = registry.get::<WidgetCreateAction>().unwrap();

        assert!(Arc::ptr_eq(&first, &second));
        assert!(Arc::ptr_eq(&first.clock, &clock));
    }
}

/// Java's `RepositoryRegistryTest`.
mod repository_registry_test {
    use super::*;

    /// One shard, on a host that doesn't resolve: building it opens no connection.
    fn unreachable_registry() -> AsyncDatabaseRegistry {
        let config = DataSourceConfig {
            username: Some("u".to_owned()),
            password: Some("p".to_owned()),
            ..DataSourceConfig::new(Dialect::Postgres, "postgres://nowhere-9e3f:5432/db", 1)
        };
        let provider = ConnectionProvider::from_config(&config).unwrap();
        AsyncDatabaseRegistry::new(
            ShardIdentifier::DEFAULT,
            [AsyncTransactionManager::new(
                ShardIdentifier::DEFAULT,
                provider,
                None,
            )],
        )
        .unwrap()
    }

    #[test]
    fn build_creates_empty_registry() {
        let registry = RepositoryRegistry::builder().build();

        assert!(registry.repository::<Wallet>().is_none());
        assert!(registry.repository::<Notification>().is_none());
    }

    /// Java's `withModelRepository(StubModel.class, repo)`: Rust's `with_repository` takes the
    /// repository, whose type names what it writes (a model here).
    #[test]
    fn with_model_repository_registers_and_retrieves() {
        let repo = Arc::new(WalletRepository::new(unreachable_registry()));

        let registry = RepositoryRegistry::builder()
            .with_repository(repo.clone())
            .build();

        assert!(registry.repository::<Wallet>().is_some());
        // Kept, not copied: the registry holds this repository.
        assert_eq!(Arc::strong_count(&repo), 2);
    }

    /// Java's `withEntityRepository`: the same `with_repository`, for an entity.
    #[test]
    fn with_entity_repository_registers_and_retrieves() {
        let repo = Arc::new(NotificationRepository::new(unreachable_registry()));

        let registry = RepositoryRegistry::builder()
            .with_repository(repo.clone())
            .build();

        assert!(registry.repository::<Notification>().is_some());
        assert_eq!(Arc::strong_count(&repo), 2);
    }

    #[test]
    fn repository_returns_null_for_unregistered_type() {
        let repo = Arc::new(WalletRepository::new(unreachable_registry()));
        let registry = RepositoryRegistry::builder().with_repository(repo).build();

        assert!(registry.repository::<Notification>().is_none());
    }

    #[test]
    fn multiple_repositories_registered() {
        let databases = unreachable_registry();
        let model_repo = Arc::new(WalletRepository::new(databases.clone()));
        let entity_repo = Arc::new(NotificationRepository::new(databases));

        let registry = RepositoryRegistry::builder()
            .with_repository(model_repo.clone())
            .with_repository(entity_repo.clone())
            .build();

        assert!(registry.repository::<Wallet>().is_some());
        assert!(registry.repository::<Notification>().is_some());
        assert_eq!(Arc::strong_count(&model_repo), 2);
        assert_eq!(Arc::strong_count(&entity_repo), 2);
    }
}
