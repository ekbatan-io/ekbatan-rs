use ekbatan::action::ActionPlan;
use ekbatan::{Error, action, action_params};
use uuid::Uuid;

use crate::model::Notification;

/// Java's `CreateNotificationAction.Params`.
#[action_params]
pub struct Params {
    pub wallet_id: Uuid,
    pub kind: String,
    pub recipient: String,
    pub message: String,
}

/// Adds a notification: an entity, so it writes no events of its own.
#[derive(Default)]
pub struct CreateNotificationAction;

#[action]
impl CreateNotificationAction {
    async fn perform(&self, plan: &mut ActionPlan, params: &Params) -> Result<Notification, Error> {
        let notification = Notification::create_notification(
            params.wallet_id,
            &params.kind,
            &params.recipient,
            &params.message,
        )
        .build()?;
        plan.add(notification)
    }
}
