use mimux_models::PushSubscriptionEndpoint;
use thiserror::Error;

use super::delete_subscription;

#[derive(Debug)]
pub struct UnregisterPushSubscription {
    pub endpoint: PushSubscriptionEndpoint,
}

#[derive(Debug, Error)]
pub enum UnregisterPushSubscriptionError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: UnregisterPushSubscription,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UnregisterPushSubscriptionError> {
    delete_subscription(connection, &command.endpoint).await?;
    Ok(())
}
