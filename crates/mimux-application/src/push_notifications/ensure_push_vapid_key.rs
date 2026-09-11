use mimux_models::PushVapidKeyPair;
use thiserror::Error;

use super::{EnsureVapidKeyPairError, ensure_vapid_key_pair};
use crate::ports::PushGateway;

#[derive(Clone, Copy, Debug)]
pub struct EnsurePushVapidKey;

#[derive(Debug, Error)]
pub enum EnsurePushVapidKeyError {
    #[error(transparent)]
    Key(#[from] EnsureVapidKeyPairError),
}

#[cqrsy::command]
pub async fn execute(
    _command: EnsurePushVapidKey,
    connection: &mut sqlx::SqliteConnection,
    gateway: &impl PushGateway,
) -> Result<PushVapidKeyPair, EnsurePushVapidKeyError> {
    Ok(ensure_vapid_key_pair(connection, gateway).await?)
}
