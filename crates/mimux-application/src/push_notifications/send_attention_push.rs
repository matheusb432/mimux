use mimux_models::{
    MachineName, PushNotification, PushTarget, SessionName,
    terminal_activity::TerminalAttentionReason,
};

use super::{PushDelivery, SendPushError, send_to_subscribed_devices};
use crate::ports::PushGateway;

#[derive(Debug)]
pub struct SendAttentionPush {
    pub project: PushTarget,
    /// The machine that runs the session, which the notification's link names.
    pub machine: MachineName,
    pub session: SessionName,
    pub reason: TerminalAttentionReason,
}

#[cqrsy::command]
pub async fn execute(
    command: SendAttentionPush,
    connection: &mut sqlx::SqliteConnection,
    gateway: &impl PushGateway,
) -> Result<PushDelivery, SendPushError> {
    let notification = PushNotification::for_attention(
        &command.project,
        &command.machine,
        &command.session,
        &command.reason,
    );
    send_to_subscribed_devices(connection, gateway, &notification).await
}
