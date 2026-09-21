use mimux_models::SystemSettings;
use thiserror::Error;

#[derive(Debug)]
pub struct GetSystemSettings;

#[derive(Debug, Error)]
pub enum GetSystemSettingsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the global settings row.
#[cqrsy::query]
pub async fn execute(
    _query: GetSystemSettings,
    connection: &mut sqlx::SqliteConnection,
) -> Result<SystemSettings, GetSystemSettingsError> {
    super::load(connection).await.map_err(Into::into)
}
