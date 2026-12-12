use ekbatan::Error;
use ekbatan::action::ActionPlan;
use ekbatan::action_params;
use ekbatan::aio::AsyncAction;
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

impl AsyncAction for CreateNotificationAction {
    type Params = Params;
    type Result = Notification;

    async fn perform(
        &self,
        plan: &mut ActionPlan,
        _principal: Option<&str>,
        params: &Params,
    ) -> Result<Notification, Error> {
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
