use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::aio::AsyncRepository;
use ekbatan::{Error, ShardedId, action, action_params};
use rust_decimal::Decimal;

use crate::model::Wallet;
use crate::repository::WalletRepository;

/// Java's `WalletDepositMoneyAction.Params`.
#[action_params]
pub struct Params {
    pub wallet_id: ShardedId<Wallet>,
    pub amount: Decimal,
    pub recipient: Option<String>,
}

pub struct WalletDepositMoneyAction {
    pub wallet_repository: Arc<WalletRepository>,
}

#[action]
impl WalletDepositMoneyAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id).await?;
        let updated = wallet.deposit(params.amount)?;
        plan.update(updated)
    }
}
