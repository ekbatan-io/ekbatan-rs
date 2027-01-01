//! Which clock dates an event row, and when: `started_date` is the executor's clock when the
//! attempt that wrote the row began, a retry's own; `completion_date` and `event_date` are the
//! executor's clock read again inside the shard's transaction, after `perform()`. Here the
//! executor and the action share a clock that moves one second on every reading, so each date
//! shows which reading it was.

mod common;

use std::sync::atomic::{AtomicI64, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::TimeZone;
use common::{GLOBAL, start};
use ekbatan::action::{
    ActionPlan, ActionRegistry, EventEntityRepository, ExecutionConfiguration, RetryConfig, RetryOn,
};
use ekbatan::aio::AsyncActionExecutor;
use ekbatan::repository::RepositoryRegistry;
use ekbatan::{Clock, Dialect, Error, Instant, action, action_params};
use rust_decimal::Decimal;
use uuid::Uuid;
use wallet_example::model::Wallet;
use wallet_example::repository::WalletRepository;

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

/// 2025-01-01T00:00:00Z, then one second later on every reading.
struct Ticking(AtomicI64);

impl Clock for Ticking {
    fn instant(&self) -> Instant {
        let n = self.0.fetch_add(1, Ordering::SeqCst);
        chrono::Utc.timestamp_opt(1_735_689_600 + n, 0).unwrap()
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

#[action_params]
struct OwnerParams {
    owner_id: Uuid,
}

/// Opens a wallet, failing its first attempt; notes the clock's reading at the start of each
/// attempt's `perform()`.
struct OpensOnSecondTry {
    clock: Arc<Ticking>,
    calls: AtomicU32,
    seen: Arc<Mutex<Vec<Instant>>>,
}

#[action]
impl OpensOnSecondTry {
    async fn perform(&self, plan: &mut ActionPlan, params: &OwnerParams) -> Result<(), Error> {
        let now = self.clock.instant();
        self.seen.lock().unwrap().push(now);
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            return Err(Error::action(Flaky));
        }
        plan.add(
            Wallet::create_wallet(GLOBAL, params.owner_id, "EUR", Decimal::ONE, now).build()?,
        )?;
        Ok(())
    }
}

async fn run(dialect: Dialect) {
    let cluster = start(dialect).await;
    let registry = cluster.registry().await;
    let clock = Arc::new(Ticking(AtomicI64::new(0)));
    let seen = Arc::new(Mutex::new(Vec::new()));
    let action = OpensOnSecondTry {
        clock: clock.clone(),
        calls: AtomicU32::new(0),
        seen: seen.clone(),
    };
    let executor = AsyncActionExecutor::builder()
        .namespace("io.example.wallet")
        .database_registry(registry.clone())
        .action_registry(ActionRegistry::builder().with_action(action).build())
        .repository_registry(
            RepositoryRegistry::builder()
                .with_repository(Arc::new(WalletRepository::new(registry.clone())))
                .build(),
        )
        .clock(clock.clone())
        .build()
        .unwrap();
    executor
        .execute_with::<OpensOnSecondTry>(
            None,
            OwnerParams {
                owner_id: Uuid::new_v4(),
            },
            &ExecutionConfiguration::builder().with_retry(
                RetryOn::error::<Flaky>(),
                RetryConfig::new(1, Duration::from_millis(1)),
            ),
        )
        .await
        .unwrap();

    let mut db = registry.primary(GLOBAL).unwrap();
    let rows: Vec<_> = EventEntityRepository::find_all(&mut db)
        .await
        .unwrap()
        .into_iter()
        .filter(|e| e.action_name == "OpensOnSecondTry")
        .collect();
    assert_eq!(rows.len(), 1, "{rows:?}");
    let row = &rows[0];
    let second_perform = seen.lock().unwrap()[1];
    let second = chrono::Duration::seconds(1);
    // The retry's own start: the reading just before its perform() read the clock.
    assert_eq!(row.started_date, second_perform - second);
    // Read again inside the transaction, after perform(): a later reading.
    assert!(row.completion_date > second_perform, "{row:?}");
    assert_eq!(row.event_date, row.completion_date);
    println!(
        "[{dialect:?}] started_date: the retry's start; completion_date = event_date: read in the \
         transaction, after perform()"
    );
}
