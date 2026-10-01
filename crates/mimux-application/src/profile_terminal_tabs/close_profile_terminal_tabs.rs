use std::collections::HashSet;

use anyhow::Context as _;
use mimux_models::{ProfileId, ProfileTerminalTabs, SessionName};
use thiserror::Error;

use super::persistence;
use crate::database;

#[derive(Debug)]
pub struct CloseProfileTerminalTabs {
    pub profile_id: ProfileId,
    pub session_names: Vec<SessionName>,
}

#[derive(Debug, Error)]
pub enum CloseProfileTerminalTabsError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Removes the named tabs owned by projects in one profile, including their other profiles.
#[cqrsy::command]
pub async fn execute(
    command: CloseProfileTerminalTabs,
    connection: &mut sqlx::SqliteConnection,
) -> Result<ProfileTerminalTabs, CloseProfileTerminalTabsError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile terminal tabs close transaction")?;
    if !persistence::profile_exists(&mut transaction, command.profile_id).await? {
        return Err(CloseProfileTerminalTabsError::ProfileNotFound(
            command.profile_id,
        ));
    }

    let mut unique_session_names = HashSet::new();
    for session_name in command.session_names {
        if !unique_session_names.insert(session_name.clone()) {
            continue;
        }
        sqlx::query(
            "DELETE FROM project_terminal_tab \
             WHERE session_name = ?1 AND project_id IN ( \
                 SELECT project_id FROM profile_project \
                 WHERE profile_id = ?2 AND position IS NOT NULL \
             )",
        )
        .bind(session_name.as_ref())
        .bind(command.profile_id.as_ref())
        .execute(&mut *transaction)
        .await
        .context("closing profile terminal tab")?;
    }

    let tabs = persistence::load_tabs(&mut transaction, command.profile_id)
        .await?
        .context("profile disappeared during terminal tabs close")?;
    transaction
        .commit()
        .await
        .context("committing profile terminal tabs close transaction")?;
    Ok(tabs)
}
