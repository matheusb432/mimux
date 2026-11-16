use mimux_models::{
    MachineName, PushNotification, PushTarget, SessionName,
    terminal_activity::TerminalAttentionReason,
};
use thiserror::Error;

use super::{
    EnsureVapidKeyPairError, delete_subscription, ensure_vapid_key_pair, read_subscriptions,
};
use crate::ports::{PushGateway, PushGatewayError};

#[derive(Debug)]
pub struct SendAttentionPush {
    pub project: PushTarget,
    /// The machine that runs the session, which the notification's link names.
    pub machine: MachineName,
    pub session: SessionName,
    pub reason: TerminalAttentionReason,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct AttentionPushDelivery {
    pub delivered: usize,
    pub failed: usize,
    pub forgotten: usize,
}

#[derive(Debug, Error)]
pub enum SendAttentionPushError {
    #[error(transparent)]
    Key(#[from] EnsureVapidKeyPairError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: SendAttentionPush,
    connection: &mut sqlx::SqliteConnection,
    gateway: &impl PushGateway,
) -> Result<AttentionPushDelivery, SendAttentionPushError> {
    let subscriptions = read_subscriptions(connection).await?;
    let mut delivery = AttentionPushDelivery::default();
    if subscriptions.is_empty() {
        return Ok(delivery);
    }
    let key_pair = ensure_vapid_key_pair(connection, gateway).await?;
    let notification = PushNotification::for_attention(
        &command.project,
        &command.machine,
        &command.session,
        &command.reason,
    );
    for subscription in &subscriptions {
        match gateway.send(&key_pair, subscription, &notification).await {
            Ok(()) => delivery.delivered += 1,
            Err(PushGatewayError::SubscriptionGone) => {
                delete_subscription(connection, subscription.endpoint()).await?;
                delivery.forgotten += 1;
            }
            Err(PushGatewayError::Delivery(_)) => delivery.failed += 1,
        }
    }
    Ok(delivery)
}
