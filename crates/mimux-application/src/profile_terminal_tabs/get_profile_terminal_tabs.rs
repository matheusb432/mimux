use mimux_models::{MachineName, ProfileId, ProfileTerminalTabs};
use thiserror::Error;

use super::persistence;

#[derive(Debug)]
pub struct GetProfileTerminalTabs {
    pub profile_id: ProfileId,
}

#[derive(Debug, Error)]
pub enum GetProfileTerminalTabsError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the terminal tabs saved for one profile.
#[cqrsy::query]
pub async fn execute(
    query: GetProfileTerminalTabs,
    connection: &mut sqlx::SqliteConnection,
    local_machine: &MachineName,
) -> Result<ProfileTerminalTabs, GetProfileTerminalTabsError> {
    persistence::load_tabs(connection, query.profile_id, local_machine)
        .await?
        .ok_or(GetProfileTerminalTabsError::ProfileNotFound(
            query.profile_id,
        ))
}
