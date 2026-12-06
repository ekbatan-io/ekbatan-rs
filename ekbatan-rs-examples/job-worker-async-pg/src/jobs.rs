//! The worker's two jobs, async (`ekbatan::aio::AsyncDistributedJob`). Like every distributed
//! job, each runs at most once per slot across all instances: three workers running this app
//! share one `scheduled_tasks` row per job, so each slot runs once, not three times.

use std::sync::Arc;
use std::time::Duration;

use ekbatan::aio::{
    AsyncActionExecutor, AsyncDistributedJob, AsyncKeyedLockProvider, AsyncRepository,
};
use ekbatan::distributed_jobs::{ExecutionContext, IntoSchedule, Schedules};
use ekbatan::keyed_lock::SqlKeyedLockProvider;
use ekbatan::{Error, Persistable, ShardedId};
use rust_decimal::Decimal;
use tracing::{info, warn};

use crate::action::{WalletDepositMoneyAction, wallet_deposit_money_action};
use crate::model::Wallet;
use crate::repository::WalletRepository;

/// A read-only report: counts the wallets and sums their balances, and logs it. Java's
/// `WalletReportJob`: the "scheduled query" shape (dashboards, metrics, freshness probes).
pub struct WalletReportJob {
    wallets: Arc<WalletRepository>,
}

impl WalletReportJob {
    pub fn new(wallets: Arc<WalletRepository>) -> Self {
        WalletReportJob { wallets }
    }
}

impl AsyncDistributedJob for WalletReportJob {
    fn name(&self) -> String {
        "wallet-report".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(Schedules::fixed_delay(Duration::from_secs(5))?)
    }

    async fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        let wallets = self.wallets.find_all().await?;
        let total: Decimal = wallets.iter().map(|w| *w.balance()).sum();
        info!(
            "WalletReportJob: {} wallets, total balance = {total}",
            wallets.len()
        );
        Ok(())
    }
}

/// Wallets below this balance get a top-up on each run.
pub const THRESHOLD: Decimal = Decimal::from_parts(10000, 0, 0, false, 2);
/// What each top-up deposits.
pub const STIPEND: Decimal = Decimal::from_parts(1000, 0, 0, false, 2);

/// Tops up every open wallet under `THRESHOLD`: Java's `WalletStipendJob`, the "job runs an
/// action" shape. Each deposit is the usual action, in its own transaction, under the wallet's
/// keyed lock, and its event reaches the handler as a request's would. One wallet failing is
/// logged and skipped, so one bad row doesn't stop the run.
pub struct WalletStipendJob {
    executor: Arc<AsyncActionExecutor>,
    locks: Arc<SqlKeyedLockProvider>,
    wallets: Arc<WalletRepository>,
}

impl WalletStipendJob {
    pub fn new(
        executor: Arc<AsyncActionExecutor>,
        locks: Arc<SqlKeyedLockProvider>,
        wallets: Arc<WalletRepository>,
    ) -> Self {
        WalletStipendJob {
            executor,
            locks,
            wallets,
        }
    }
}

impl AsyncDistributedJob for WalletStipendJob {
    /// Unique across the cluster: the `scheduled_tasks` row's key.
    fn name(&self) -> String {
        "wallet-stipend".to_owned()
    }

    fn schedule(&self) -> Result<impl IntoSchedule, Error> {
        Ok(Schedules::fixed_delay(Duration::from_secs(2))?)
    }

    async fn execute(&self, _ctx: &ExecutionContext) -> Result<(), Error> {
        let under_funded = self.wallets.find_open_with_balance_below(THRESHOLD).await?;
        if under_funded.is_empty() {
            return Ok(());
        }
        info!(
            "WalletStipendJob: depositing {STIPEND} to {} wallet(s)",
            under_funded.len()
        );
        for wallet in under_funded {
            let id = *wallet.id();
            if let Err(e) = self.top_up(id).await {
                warn!(
                    "WalletStipendJob: deposit failed for wallet {} - skipping: {e}",
                    id.uuid()
                );
            }
        }
        Ok(())
    }
}

impl WalletStipendJob {
    /// One deposit, holding the wallet's keyed lock until it has committed.
    async fn top_up(&self, id: ShardedId<Wallet>) -> Result<Wallet, Error> {
        let lease = self
            .locks
            .acquire(&format!("wallet:{}", id.uuid()), Duration::from_secs(10))
            .await?;
        let deposited = self
            .executor
            .execute::<WalletDepositMoneyAction>(
                Some("wallet-stipend-job"),
                wallet_deposit_money_action::Params {
                    wallet_id: id,
                    amount: STIPEND,
                    recipient: Some("stipend@system.local".to_owned()),
                },
            )
            .await;
        lease.release().await;
        deposited
    }
}
