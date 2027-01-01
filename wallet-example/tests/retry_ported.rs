//! Java's `RetryTest`, `RetryConfigTest` and `ExecutionConfigurationTest`, ported. Each case keeps
//! Java's name.
//!
//! Java's `Retry` is a class of its own, run on a lambda. Here the retry loop is the executor's
//! (`AsyncActionExecutor::execute_with`), so each `RetryTest` case runs its lambda as an action's
//! `perform` through an executor, on PostgreSQL, MySQL, MariaDB and SQLite. Java's exception
//! classes are app error types here, returned in `Error::action(...)`; a retry is keyed on one
//! with `RetryOn::error::<E>()`, and an error's `source()` chain is Java's cause chain.
//! `RetryConfigTest` and `ExecutionConfigurationTest` need no database.

mod common;

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use ekbatan::action::{ActionPlan, ActionRegistry, ExecutionConfiguration, RetryConfig, RetryOn};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Dialect, Error, action, action_params};

use common::start;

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

// -- Java's exceptions, as app errors ----------------------------------------------------------

/// An error type with only a message, standing for one of Java's exception classes.
macro_rules! java_exception {
    ($name:ident) => {
        #[derive(Debug)]
        struct $name(&'static str);

        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(self.0)
            }
        }

        impl std::error::Error for $name {}
    };
}

// Java's `IllegalStateException`: the type the retries name.
java_exception!(IllegalState);
// Java's `IllegalArgumentException`: a type no retry names.
java_exception!(IllegalArgument);

/// Java's `RuntimeException(message, cause)`: its cause is its `source()`.
#[derive(Debug)]
struct Runtime {
    message: &'static str,
    cause: Box<dyn std::error::Error + Send + Sync>,
}

impl fmt::Display for Runtime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for Runtime {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&*self.cause)
    }
}

fn wrapped(
    message: &'static str,
    cause: impl std::error::Error + Send + Sync + 'static,
) -> Runtime {
    Runtime {
        message,
        cause: Box::new(cause),
    }
}

/// Java's exception with another added through `addSuppressed`: Rust errors have no such list, so
/// the nearest is an error held in a field but not given as the `source()`.
#[derive(Debug)]
struct WithSuppressed {
    message: &'static str,
    #[allow(dead_code)]
    suppressed: IllegalState,
}

impl fmt::Display for WithSuppressed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message)
    }
}

impl std::error::Error for WithSuppressed {}

/// Java's `CyclicCauseException`: its own cause.
#[derive(Debug)]
struct CyclicCause(&'static str);

impl fmt::Display for CyclicCause {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}

impl std::error::Error for CyclicCause {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(self)
    }
}

// -- Java's `retry.execute(lambda)`, through the executor ----------------------------------------

#[action_params]
struct NoParams {}

/// Java's lambda as an action: `operation` gets the attempt's number (from 1) and gives the
/// result or the failure.
struct Operation<F> {
    attempts: Arc<AtomicU32>,
    operation: F,
}

#[action]
impl<F: Fn(u32) -> Result<&'static str, Error> + Send + Sync + 'static> Operation<F> {
    async fn perform(
        &self,
        _plan: &mut ActionPlan,
        _params: &NoParams,
    ) -> Result<&'static str, Error> {
        let attempt = self.attempts.fetch_add(1, Ordering::SeqCst) + 1;
        (self.operation)(attempt)
    }
}

/// An executor running only `operation`, and its attempt counter.
fn executor_for<F>(
    registry: &AsyncDatabaseRegistry,
    operation: F,
) -> (AsyncActionExecutor, Arc<AtomicU32>)
where
    F: Fn(u32) -> Result<&'static str, Error> + Send + Sync + 'static,
{
    let attempts = Arc::new(AtomicU32::new(0));
    let executor = AsyncActionExecutor::builder()
        .namespace("retry.ported")
        .database_registry(registry.clone())
        .action_registry(
            ActionRegistry::builder()
                .with_action(Operation {
                    attempts: attempts.clone(),
                    operation,
                })
                .build(),
        )
        .repository_registry(RepositoryRegistry::builder().build())
        .build()
        .unwrap();
    (executor, attempts)
}

/// Java's `Retry.with(retryConfigs, "TestAction").execute(operation)`: the outcome, and how many
/// attempts ran. `retry_configs` replaces every policy, the default stale-record one included, as
/// Java's map given to `Retry` is the whole policy.
async fn execute<F>(
    registry: &AsyncDatabaseRegistry,
    retry_configs: Vec<(RetryOn, RetryConfig)>,
    operation: F,
) -> (Result<&'static str, Error>, u32)
where
    F: Fn(u32) -> Result<&'static str, Error> + Send + Sync + 'static,
{
    let (executor, attempts) = executor_for(registry, operation);
    let configuration = ExecutionConfiguration::builder().retry_configs(retry_configs);
    let outcome = executor
        .execute_with::<Operation<F>>(None, NoParams {}, &configuration)
        .await;
    (outcome, attempts.load(Ordering::SeqCst))
}

fn on<E: std::error::Error + 'static>() -> RetryOn {
    RetryOn::error::<E>()
}

/// `RetryConfig(n, Duration.ZERO)`.
fn retries(n: u32) -> RetryConfig {
    RetryConfig::new(n, Duration::ZERO)
}

/// The app's error of type `E` the executor returned, with its message.
fn failed_with<E: std::error::Error + 'static>(outcome: &Result<&'static str, Error>) -> String {
    match outcome {
        Err(error) => match error.action_error::<E>() {
            Some(app_error) => app_error.to_string(),
            None => panic!("expected a {}, got {error:?}", std::any::type_name::<E>()),
        },
        Ok(result) => panic!("expected a failure, got {result:?}"),
    }
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let say = |case: &str| println!("[{dialect:?}] {case}");

    execute_returns_result_on_success(&registry).await;
    say("execute_returns_result_on_success");
    execute_throws_when_no_retry_configured(&registry).await;
    say("execute_throws_when_no_retry_configured");
    execute_retries_on_configured_exception(&registry).await;
    say("execute_retries_on_configured_exception");
    execute_retries_when_configured_exception_is_wrapped_as_cause(&registry).await;
    say("execute_retries_when_configured_exception_is_wrapped_as_cause");
    execute_retries_when_configured_exception_is_nested_in_cause_chain(&registry).await;
    say("execute_retries_when_configured_exception_is_nested_in_cause_chain");
    execute_throws_after_max_attempts_exhausted(&registry).await;
    say("execute_throws_after_max_attempts_exhausted");
    execute_does_not_retry_unconfigured_exception_type(&registry).await;
    say("execute_does_not_retry_unconfigured_exception_type");
    execute_does_not_retry_unrelated_wrapper_exception(&registry).await;
    say("execute_does_not_retry_unrelated_wrapper_exception");
    execute_does_not_retry_configured_exception_when_only_suppressed(&registry).await;
    say("execute_does_not_retry_configured_exception_when_only_suppressed");
    execute_does_not_loop_forever_on_cyclic_cause_chain(&registry).await;
    say("execute_does_not_loop_forever_on_cyclic_cause_chain");
    execute_with_zero_max_attempts_does_not_retry(&registry).await;
    say("execute_with_zero_max_attempts_does_not_retry");
    execute_retries_exact_number_of_times(&registry).await;
    say("execute_retries_exact_number_of_times");
    execute_restores_interrupt_flag_when_retry_delay_is_interrupted(&registry).await;
    say("execute_restores_interrupt_flag_when_retry_delay_is_interrupted");
}

async fn execute_returns_result_on_success(registry: &AsyncDatabaseRegistry) {
    let (outcome, _) = execute(registry, vec![], |_| Ok("ok")).await;

    assert_eq!(outcome.unwrap(), "ok");
}

async fn execute_throws_when_no_retry_configured(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![], |_| {
        Err(Error::action(IllegalState("fail")))
    })
    .await;

    assert_eq!(failed_with::<IllegalState>(&outcome), "fail");
    assert_eq!(attempts, 1);
}

async fn execute_retries_on_configured_exception(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(2))], |n| {
        if n <= 1 {
            return Err(Error::action(IllegalState("transient")));
        }
        Ok("recovered")
    })
    .await;

    assert_eq!(outcome.unwrap(), "recovered");
    assert_eq!(attempts, 2);
}

async fn execute_retries_when_configured_exception_is_wrapped_as_cause(
    registry: &AsyncDatabaseRegistry,
) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(2))], |n| {
        if n <= 1 {
            return Err(Error::action(wrapped("wrapped", IllegalState("transient"))));
        }
        Ok("recovered")
    })
    .await;

    assert_eq!(outcome.unwrap(), "recovered");
    assert_eq!(attempts, 2);
}

async fn execute_retries_when_configured_exception_is_nested_in_cause_chain(
    registry: &AsyncDatabaseRegistry,
) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(2))], |n| {
        if n <= 1 {
            return Err(Error::action(wrapped(
                "outer",
                wrapped("middle", IllegalState("transient")),
            )));
        }
        Ok("recovered")
    })
    .await;

    assert_eq!(outcome.unwrap(), "recovered");
    assert_eq!(attempts, 2);
}

async fn execute_throws_after_max_attempts_exhausted(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(1))], |_| {
        Err(Error::action(IllegalState("always fails")))
    })
    .await;

    assert_eq!(failed_with::<IllegalState>(&outcome), "always fails");
    // 1 initial + 1 retry = 2 total attempts.
    assert_eq!(attempts, 2);
}

async fn execute_does_not_retry_unconfigured_exception_type(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(3))], |_| {
        Err(Error::action(IllegalArgument("wrong type")))
    })
    .await;

    assert_eq!(failed_with::<IllegalArgument>(&outcome), "wrong type");
    assert_eq!(attempts, 1);
}

async fn execute_does_not_retry_unrelated_wrapper_exception(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(3))], |_| {
        Err(Error::action(wrapped(
            "unrelated",
            IllegalArgument("wrong type"),
        )))
    })
    .await;

    assert_eq!(failed_with::<Runtime>(&outcome), "unrelated");
    assert_eq!(attempts, 1);
}

async fn execute_does_not_retry_configured_exception_when_only_suppressed(
    registry: &AsyncDatabaseRegistry,
) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(3))], |_| {
        Err(Error::action(WithSuppressed {
            message: "main failure",
            suppressed: IllegalState("suppressed retryable"),
        }))
    })
    .await;

    assert_eq!(failed_with::<WithSuppressed>(&outcome), "main failure");
    assert_eq!(attempts, 1);
}

async fn execute_does_not_loop_forever_on_cyclic_cause_chain(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(3))], |_| {
        Err(Error::action(CyclicCause("cycle")))
    })
    .await;

    assert_eq!(failed_with::<CyclicCause>(&outcome), "cycle");
    assert_eq!(attempts, 1);
}

async fn execute_with_zero_max_attempts_does_not_retry(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(0))], |_| {
        Err(Error::action(IllegalState("no retry")))
    })
    .await;

    assert_eq!(failed_with::<IllegalState>(&outcome), "no retry");
    assert_eq!(attempts, 1);
}

async fn execute_retries_exact_number_of_times(registry: &AsyncDatabaseRegistry) {
    let (outcome, attempts) = execute(registry, vec![(on::<IllegalState>(), retries(3))], |n| {
        if n <= 3 {
            return Err(Error::action(IllegalState("transient")));
        }
        Ok("ok")
    })
    .await;

    assert_eq!(outcome.unwrap(), "ok");
    // 1 initial + 3 retries = 4 total.
    assert_eq!(attempts, 4);
}

/// Java interrupts the thread, so the delay's `Thread.sleep` throws and the retry never runs.
/// Rust has no interrupt flag: a caller stops a call by dropping it (a timeout, a client gone).
/// Dropped during the delay, the call ends there, and no retry runs later in the background.
async fn execute_restores_interrupt_flag_when_retry_delay_is_interrupted(
    registry: &AsyncDatabaseRegistry,
) {
    type Failing = fn(u32) -> Result<&'static str, Error>;
    let operation: Failing = |_| Err(Error::action(IllegalState("transient")));
    let (executor, attempts) = executor_for(registry, operation);
    let configuration = ExecutionConfiguration::builder().retry_configs(vec![(
        on::<IllegalState>(),
        RetryConfig::new(1, Duration::from_secs(1)),
    )]);

    let call = executor.execute_with::<Operation<Failing>>(None, NoParams {}, &configuration);
    let stopped = tokio::time::timeout(Duration::from_millis(300), call).await;

    assert!(stopped.is_err(), "still in the delay when dropped");
    tokio::time::sleep(Duration::from_millis(1500)).await;
    assert_eq!(attempts.load(Ordering::SeqCst), 1);
}

// -- RetryConfigTest ------------------------------------------------------------------------------

#[test]
fn constructor_sets_fields() {
    let config = RetryConfig::new(3, Duration::from_millis(200));

    assert_eq!(config.max_retries, 3);
    assert_eq!(config.delay, Duration::from_millis(200));
}

#[test]
fn constructor_allows_zero_attempts() {
    let config = RetryConfig::new(0, Duration::ZERO);

    assert_eq!(config.max_retries, 0);
}

// -- ExecutionConfigurationTest --------------------------------------------------------------------

/// The policy `configuration` holds for `on`: Java's `config.retryConfigs.get(type)`.
fn policy(configuration: &ExecutionConfiguration, on: RetryOn) -> Option<RetryConfig> {
    configuration
        .retry_config_list()
        .iter()
        .find(|(existing, _)| *existing == on)
        .map(|(_, config)| *config)
}

#[test]
fn default_config_has_stale_record_retry() {
    let config = ExecutionConfiguration::builder().build();

    let retry_config = policy(&config, RetryOn::stale_record()).expect("a stale-record policy");
    assert_eq!(retry_config.max_retries, 1);
    assert_eq!(retry_config.delay, Duration::from_millis(100));
}

#[test]
fn with_retry_adds_custom_exception_retry() {
    let config = ExecutionConfiguration::builder()
        .with_retry(
            on::<IllegalState>(),
            RetryConfig::new(3, Duration::from_secs(1)),
        )
        .build();

    assert_eq!(config.retry_config_list().len(), 2);
    assert!(policy(&config, RetryOn::stale_record()).is_some());
    assert_eq!(
        policy(&config, on::<IllegalState>()).map(|c| c.max_retries),
        Some(3)
    );
}

#[test]
fn with_retry_overrides_existing_exception_config() {
    let config = ExecutionConfiguration::builder()
        .with_retry(
            RetryOn::stale_record(),
            RetryConfig::new(5, Duration::from_secs(2)),
        )
        .build();

    assert_eq!(config.retry_config_list().len(), 1);
    assert_eq!(
        policy(&config, RetryOn::stale_record()).map(|c| c.max_retries),
        Some(5)
    );
}

#[test]
fn retry_configs_replaces_all_configs() {
    let custom_configs = vec![(on::<IllegalArgument>(), RetryConfig::new(2, Duration::ZERO))];

    let config = ExecutionConfiguration::builder()
        .retry_configs(custom_configs)
        .build();

    assert_eq!(config.retry_config_list().len(), 1);
    assert!(policy(&config, on::<IllegalArgument>()).is_some());
    assert!(policy(&config, RetryOn::stale_record()).is_none());
}

#[test]
fn no_retry_clears_all_configs() {
    let config = ExecutionConfiguration::builder().no_retry().build();

    assert!(config.retry_config_list().is_empty());
}
