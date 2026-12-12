use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::blocking::Repository;
use ekbatan::{Error, ShardedId, action, action_params};

use crate::model::Wallet;
use crate::repository::WalletRepository;

/// Java's `WalletCloseAction.Params`.
#[action_params]
pub struct Params {
    pub wallet_id: ShardedId<Wallet>,
}

pub struct WalletCloseAction {
    pub wallet_repository: Arc<WalletRepository>,
}

#[action]
impl WalletCloseAction {
    fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Wallet, Error> {
        let wallet = self.wallet_repository.get_by_id(&params.wallet_id)?;
        let closed = wallet.close()?;
        plan.update(closed)
    }
}
