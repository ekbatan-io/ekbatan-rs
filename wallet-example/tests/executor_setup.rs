//! What an executor is built from, as the Action and ActionExecutor pages say, with no database:
//! the action registry's one instance per type, the execution configuration's retry policies,
//! and the builders' required parts. The pools open nothing until used.

use std::sync::Arc;
use std::time::Duration;

use ekbatan::action::{ActionPlan, ActionRegistry, ExecutionConfiguration, RetryConfig, RetryOn};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncTransactionManager};
use ekbatan::blocking::ActionExecutor;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{
    ConnectionProvider, DataSourceConfig, Dialect, Error, ShardIdentifier, action, action_params,
};

#[action_params]
struct NoParams {}

/// Says which instance the registry handed back.
struct Labelled {
    label: &'static str,
}

#[action]
impl Labelled {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        Ok(())
    }
}

struct NeverRegistered;

#[action]
impl NeverRegistered {
    async fn perform(&self, _plan: &mut ActionPlan, _params: &NoParams) -> Result<(), Error> {
        Ok(())
    }
}

#[derive(Debug)]
struct Flaky;

impl std::fmt::Display for Flaky {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("flaky")
    }
}

impl std::error::Error for Flaky {}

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

#[test]
fn the_registry_keeps_one_instance_per_type_the_last_one_registered() {
    let actions = ActionRegistry::builder()
        .with_action(Labelled { label: "first" })
        .with_action(Labelled { label: "second" })
        .build();
    assert_eq!(actions.get::<Labelled>().unwrap().label, "second");
    let missing = actions.get::<NeverRegistered>().map(|_| ());
    assert!(
        matches!(&missing, Err(Error::Invalid(m)) if m == "No action registered for class NeverRegistered"),
        "{missing:?}"
    );
}

/// The policies as `(name, max_retries, delay)`.
fn policies(configuration: &ExecutionConfiguration) -> Vec<(&'static str, u32, Duration)> {
    configuration
        .retry_config_list()
        .iter()
        .map(|(on, config)| (on.name(), config.max_retries, config.delay))
        .collect()
}

#[test]
fn the_default_retries_a_stale_record_once_after_100_ms_and_refuses_cross_shard() {
    let default = ExecutionConfiguration::default();
    assert_eq!(
        policies(&default),
        [("StaleRecord", 1, Duration::from_millis(100))]
    );
    assert!(!default.is_cross_shard_allowed());
    assert_eq!(
        policies(&ExecutionConfiguration::builder()),
        policies(&default),
        "builder() starts from the default"
    );
    assert!(
        ExecutionConfiguration::builder()
            .allow_cross_shard(true)
            .build()
            .is_cross_shard_allowed()
    );
}

#[test]
fn with_retry_adds_or_replaces_retry_configs_replaces_all_no_retry_removes_all() {
    let flaky = std::any::type_name::<Flaky>();
    let added = ExecutionConfiguration::builder().with_retry(
        RetryOn::error::<Flaky>(),
        RetryConfig::new(2, Duration::from_millis(1)),
    );
    assert_eq!(
        policies(&added),
        [
            ("StaleRecord", 1, Duration::from_millis(100)),
            (flaky, 2, Duration::from_millis(1))
        ]
    );
    let replaced = added.clone().with_retry(
        RetryOn::stale_record(),
        RetryConfig::new(3, Duration::from_millis(50)),
    );
    assert_eq!(
        policies(&replaced),
        [
            (flaky, 2, Duration::from_millis(1)),
            ("StaleRecord", 3, Duration::from_millis(50))
        ]
    );
    let all = added.clone().retry_configs(vec![(
        RetryOn::error::<Flaky>(),
        RetryConfig::new(5, Duration::ZERO),
    )]);
    assert_eq!(policies(&all), [(flaky, 5, Duration::ZERO)]);
    assert!(policies(&added.no_retry()).is_empty());
}

#[test]
fn a_missing_part_is_named_when_the_executor_is_built() {
    let actions = || ActionRegistry::builder().build();
    let repositories = || RepositoryRegistry::builder().build();
    let refused = |built: Result<AsyncActionExecutor, Error>| match built {
        Err(Error::Invalid(message)) => message,
        other => panic!("{:?}", other.map(|_| ())),
    };
    assert_eq!(
        refused(
            AsyncActionExecutor::builder()
                .database_registry(registry())
                .action_registry(actions())
                .repository_registry(repositories())
                .build()
        ),
        "namespace is required"
    );
    assert_eq!(
        refused(
            AsyncActionExecutor::builder()
                .namespace("example.wallet")
                .action_registry(actions())
                .repository_registry(repositories())
                .build()
        ),
        "databaseRegistry is required"
    );
    assert_eq!(
        refused(
            AsyncActionExecutor::builder()
                .namespace("example.wallet")
                .database_registry(registry())
                .repository_registry(repositories())
                .build()
        ),
        "actionRegistry is required"
    );
    assert_eq!(
        refused(
            AsyncActionExecutor::builder()
                .namespace("example.wallet")
                .database_registry(registry())
                .action_registry(actions())
                .build()
        ),
        "repositoryRegistry is required"
    );
    let hyphen = refused(
        AsyncActionExecutor::builder()
            .namespace("my-service")
            .database_registry(registry())
            .action_registry(actions())
            .repository_registry(repositories())
            .build(),
    );
    assert!(
        hyphen.starts_with("namespace 'my-service' must be dot-separated identifiers")
            && hyphen.contains("write 'my_service' rather than 'my-service'"),
        "{hyphen}"
    );

    // The blocking builder: the same checks, and the async executor underneath.
    let blocking = ActionExecutor::builder()
        .database_registry(registry().blocking())
        .action_registry(actions())
        .repository_registry(repositories())
        .build();
    assert!(
        matches!(&blocking, Err(Error::Invalid(m)) if m == "namespace is required"),
        "{:?}",
        blocking.map(|_| ())
    );
    let blocking = ActionExecutor::builder()
        .namespace("example.wallet")
        .database_registry(registry().blocking())
        .action_registry(actions())
        .repository_registry(repositories())
        .build()
        .unwrap();
    assert_eq!(blocking.as_async().namespace(), "example.wallet");
    let wrapped = ActionExecutor::from(
        AsyncActionExecutor::builder()
            .namespace("example.wallet")
            .database_registry(registry())
            .action_registry(actions())
            .repository_registry(repositories())
            .build()
            .unwrap(),
    );
    assert_eq!(wrapped.namespace(), "example.wallet");
    let _persister: Arc<dyn ekbatan::action::EventPersister> =
        wrapped.as_async().event_persister.clone();
}
