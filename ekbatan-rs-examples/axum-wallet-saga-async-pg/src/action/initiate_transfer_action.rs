//! Saga step 1, run by `POST /wallets/transfers`: debit the source. Java's
//! `InitiateTransferAction`.

use std::sync::Arc;

use ekbatan::action::ActionPlan;
use ekbatan::aio::AsyncRepository;
use ekbatan::{Error, ShardedId, action, action_params};
use rust_decimal::Decimal;
use uuid::Uuid;

use crate::model::Wallet;
use crate::repository::WalletRepository;

#[action_params]
pub struct Params {
    pub from_wallet_id: ShardedId<Wallet>,
    pub to_wallet_id: ShardedId<Wallet>,
    pub amount: Decimal,
}

pub struct Initiated {
    pub transfer_id: Uuid,
    pub source_wallet: Wallet,
}

pub struct InitiateTransferAction {
    pub wallet_repository: Arc<WalletRepository>,
}

#[action]
impl InitiateTransferAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Initiated, Error> {
        let transfer_id = Uuid::new_v4();
        let source = self
            .wallet_repository
            .get_by_id(&params.from_wallet_id)
            .await?;
        let debited =
            source.initiate_transfer_out(transfer_id, params.to_wallet_id, params.amount)?;
        let source_wallet = plan.update(debited)?;
        Ok(Initiated {
            transfer_id,
            source_wallet,
        })
    }
}
