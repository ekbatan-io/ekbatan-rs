//! The blocking API and tokio's two runtimes, as docs/learn/blocking-or-async.md and actions.md
//! say. The database is SQLite: what is checked here is the runtime, not the database.
//!
//! - A blocking call inside async code panics on a single-threaded runtime, naming the fix, and
//!   works on the multi-threaded one. So does the blocking executor.
//! - A blocking action run by the async executor, and a blocking job in a `JobRegistry`, need the
//!   multi-threaded runtime: on a single-threaded one the action panics and every run of the job
//!   panics. (A blocking event handler is the exception: local_event_handler_ported's
//!   `a_blocking_handler_works_on_a_current_thread_runtime`.)
//! - `block_on` inside a blocking action works, from plain code and from async code.
//! - ekbatan's own runtime is multi-threaded, and a pool made outside any runtime lives on it.
//! - `block_on(jobs.start())` in a blocking program runs the jobs on ekbatan's own threads; a
//!   registry an async service started runs a blocking job on the service's threads.
//!
//! The ledger of these claims is docs/DOCS-CLAIMS-LEDGER-learn.md.

mod common;

use std::any::Any;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use ekbatan::action::{ActionPlan, ActionRegistry};
use ekbatan::aio::{AsyncActionExecutor, AsyncDatabaseRegistry, AsyncRepository};
use ekbatan::blocking::{self, block_on};
use ekbatan::distributed_jobs::{ExecutionContext, IntoSchedule, JobRegistry, Schedules};
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{ConnectionProvider, DataSourceConfig, Dialect, Error, ShardedId, action_params};
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

use common::{Cluster, GLOBAL, start};

/// The panic a blocking call makes on a single-threaded runtime.
const CURRENT_THREAD: &str = "ekbatan's blocking API was called on a single-threaded tokio \
                              runtime, where waiting would stall every task";

/// tokio's own panic for `block_in_place` on a single-threaded runtime.
const BLOCK_IN_PLACE: &str = "can call blocking only when running on the multi-threaded runtime";

#[action_params]
struct NoParams {}

/// A blocking action that calls an async repository method with `block_on`.
struct CountsWithBlockOn {
    wallets: Arc<WalletRepository>,
}

impl blocking::Action for CountsWithBlockOn {
    type Params = NoParams;
    type Result = i64;

    fn perform(
        &self,
        _plan: &mut ActionPlan,
        _principal: Option<&str>,
        _params: &NoParams,
    ) -> Result<i64, Error> {
        block_on(AsyncRepository::count(&*self.wallets))
    }
}

/// A blocking job that counts its runs and notes the thread each ran on.
struct Notes {
    runs: Arc<AtomicU32>,
    threads: Arc<Mutex<Vec<String>>>,
}

impl blocking::DistributedJob for Notes {
    fn name(&self) -> String {
        "runtime-flavors-notes".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(Schedules::fixed_delay(Duration::from_millis(100))?)
    }

    fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        self.runs.fetch_add(1, Ordering::SeqCst);
        let name = std::thread::current().name().unwrap_or("?").to_owned();
        self.threads.lock().unwrap().push(name);
        Ok(())
    }
}

fn message(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<String>()
        .cloned()
        .or_else(|| payload.downcast_ref::<&str>().map(|s| s.to_string()))
        .unwrap_or_default()
}

struct App {
    _cluster: Cluster,
    registry: AsyncDatabaseRegistry,
    wallets: Arc<WalletRepository>,
    executor: Arc<AsyncActionExecutor>,
}

async fn app() -> App {
    let cluster = start(Dialect::Sqlite).await;
    let registry = cluster.registry().await;
    let wallets = Arc::new(WalletRepository::new(registry.clone()));
    let executor = Arc::new(
        AsyncActionExecutor::builder()
            .namespace("example.wallet")
            .database_registry(registry.clone())
            .action_registry(
                ActionRegistry::builder()
                    .with_action(CountsWithBlockOn {
                        wallets: wallets.clone(),
                    })
                    .build(),
            )
            .repository_registry(
                RepositoryRegistry::builder()
                    .with_repository(wallets.clone())
                    .build(),
            )
            .build()
            .unwrap(),
    );
    App {
        _cluster: cluster,
        registry,
        wallets,
        executor,
    }
}

fn blocking_executor(app: &App) -> blocking::ActionExecutor {
    blocking::ActionExecutor::builder()
        .namespace("example.wallet")
        .database_registry(app.registry.blocking())
        .action_registry(
            ActionRegistry::builder()
                .with_action(CountsWithBlockOn {
                    wallets: app.wallets.clone(),
                })
                .build(),
        )
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(app.wallets.clone())
                .build(),
        )
        .build()
        .unwrap()
}

async fn notes_jobs(cluster: &Cluster, notes: Notes) -> JobRegistry {
    JobRegistry::builder()
        .connection_provider(ConnectionProvider::from_config(&cluster.config(GLOBAL)).unwrap())
        .poll_interval(Duration::from_millis(100))
        .heartbeat_interval(Duration::from_millis(500))
        .with_job(notes)
        .build()
        .await
        .unwrap()
}

#[tokio::test]
async fn a_blocking_call_on_a_current_thread_runtime_panics_naming_the_fix() {
    let app = app().await;
    let id = ShardedId::<Wallet>::generate(GLOBAL);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        blocking::Repository::get_by_id(&*app.wallets, &id)
    }));
    let message = message(&*caught.expect_err("a panic"));
    assert!(message.starts_with(CURRENT_THREAD), "{message}");
    assert!(message.contains("use ekbatan::aio there"), "{message}");
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocking_call_on_the_multi_threaded_runtime_works() {
    let app = app().await;
    let id = ShardedId::<Wallet>::generate(GLOBAL);
    assert!(
        blocking::Repository::find_by_id(&*app.wallets, &id)
            .unwrap()
            .is_none()
    );
}

#[tokio::test]
async fn the_blocking_executor_on_a_current_thread_runtime_panics() {
    let app = app().await;
    let executor = blocking_executor(&app);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        executor.execute::<CountsWithBlockOn>(None, NoParams {})
    }));
    let message = message(&*caught.expect_err("a panic"));
    assert!(message.starts_with(CURRENT_THREAD), "{message}");
}

#[tokio::test]
async fn a_blocking_action_in_the_async_executor_on_a_current_thread_runtime_panics() {
    let app = app().await;
    let executor = app.executor.clone();
    let joined = tokio::spawn(async move {
        executor
            .execute::<CountsWithBlockOn>(None, NoParams {})
            .await
    })
    .await;
    let error = joined.expect_err("a panic");
    assert!(error.is_panic());
    let message = message(&*error.into_panic());
    assert_eq!(message, BLOCK_IN_PLACE);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_blocking_action_in_the_async_executor_runs_and_block_on_inside_it_works() {
    let app = app().await;
    let counted = app
        .executor
        .execute::<CountsWithBlockOn>(None, NoParams {})
        .await
        .unwrap();
    assert_eq!(counted, 0);
}

#[test]
fn the_blocking_executor_from_plain_code_runs_an_action_that_calls_block_on() {
    let app = block_on(app());
    let counted = blocking_executor(&app)
        .execute::<CountsWithBlockOn>(None, NoParams {})
        .unwrap();
    assert_eq!(counted, 0);
    block_on(app.registry.close());
}

#[test]
fn ekbatans_runtime_is_multi_threaded_and_holds_a_pool_made_outside_any_runtime() {
    assert!(tokio::runtime::Handle::try_current().is_err());
    let runtime = blocking::runtime();
    assert_eq!(
        runtime.handle().runtime_flavor(),
        tokio::runtime::RuntimeFlavor::MultiThread
    );
    let before = runtime.metrics().num_alive_tasks();
    let dir = std::env::temp_dir().join(format!("runtime-flavors-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let config = DataSourceConfig::new(
        Dialect::Sqlite,
        format!("sqlite://{}/pool.db", dir.display()),
        2,
    );
    let pool = ConnectionProvider::from_config(&config).unwrap();
    assert!(
        runtime.metrics().num_alive_tasks() > before,
        "the pool's housekeeping task runs on ekbatan's runtime"
    );
    block_on(pool.close());
    let _ = std::fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn a_blocking_job_on_a_current_thread_runtime_panics_every_run() {
    common::capture_logs();
    let cluster = start(Dialect::Sqlite).await;
    cluster.migrate().await;
    let runs = Arc::new(AtomicU32::new(0));
    let jobs = notes_jobs(
        &cluster,
        Notes {
            runs: runs.clone(),
            threads: Arc::default(),
        },
    )
    .await;
    jobs.start().await.unwrap();
    tokio::time::sleep(Duration::from_secs(2)).await;
    jobs.stop().await;
    assert_eq!(runs.load(Ordering::SeqCst), 0);
    let logged = common::logged();
    let panicked =
        format!("Job 'runtime-flavors-notes' execution failed: it panicked: {BLOCK_IN_PLACE}");
    assert!(
        logged.lines().filter(|l| l.contains(&panicked)).count() >= 2,
        "{logged}"
    );
}

#[test]
fn block_on_jobs_start_runs_the_jobs_on_ekbatans_own_threads() {
    let cluster = block_on(start(Dialect::Sqlite));
    block_on(cluster.migrate());
    let threads = Arc::new(Mutex::new(Vec::new()));
    let jobs = block_on(notes_jobs(
        &cluster,
        Notes {
            runs: Arc::default(),
            threads: threads.clone(),
        },
    ));
    block_on(jobs.start()).unwrap();
    std::thread::sleep(Duration::from_millis(1500));
    block_on(jobs.stop());
    let threads = threads.lock().unwrap().clone();
    assert!(!threads.is_empty());
    assert!(
        threads.iter().all(|t| t == "ekbatan-blocking"),
        "{threads:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_registry_an_async_service_started_runs_a_blocking_job_on_its_threads() {
    let cluster = start(Dialect::Sqlite).await;
    cluster.migrate().await;
    let threads = Arc::new(Mutex::new(Vec::new()));
    let jobs = notes_jobs(
        &cluster,
        Notes {
            runs: Arc::default(),
            threads: threads.clone(),
        },
    )
    .await;
    jobs.start().await.unwrap();
    tokio::time::sleep(Duration::from_millis(1500)).await;
    jobs.stop().await;
    let threads = threads.lock().unwrap().clone();
    assert!(!threads.is_empty());
    assert!(
        threads.iter().all(|t| t != "ekbatan-blocking"),
        "{threads:?}"
    );
}
