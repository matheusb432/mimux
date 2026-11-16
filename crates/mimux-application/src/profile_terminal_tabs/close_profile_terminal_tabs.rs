use std::collections::HashSet;

use anyhow::Context as _;
use mimux_models::{HostSession, MachineName, ProfileId, ProfileTerminalTabs};
use thiserror::Error;

use super::persistence;
use crate::database;

#[derive(Debug)]
pub struct CloseProfileTerminalTabs {
    pub profile_id: ProfileId,
    pub sessions: Vec<HostSession>,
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
    local_machine: &MachineName,
) -> Result<ProfileTerminalTabs, CloseProfileTerminalTabsError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile terminal tabs close transaction")?;
    if !persistence::profile_exists(&mut transaction, command.profile_id).await? {
        return Err(CloseProfileTerminalTabsError::ProfileNotFound(
            command.profile_id,
        ));
    }

    let mut unique_sessions = HashSet::new();
    for session in command.sessions {
        if !unique_sessions.insert(session.clone()) {
            continue;
        }
        sqlx::query(
            "DELETE FROM project_terminal_tab \
             WHERE host = ?1 AND session_name = ?2 AND project_id IN ( \
                 SELECT project_id FROM profile_project \
                 WHERE profile_id = ?3 AND position IS NOT NULL \
             )",
        )
        .bind(session.machine(local_machine).as_ref())
        .bind(session.name().as_ref())
        .bind(command.profile_id.as_ref())
        .execute(&mut *transaction)
        .await
        .context("closing profile terminal tab")?;
    }

    let tabs = persistence::load_tabs(&mut transaction, command.profile_id, local_machine)
        .await?
        .context("profile disappeared during terminal tabs close")?;
    transaction
        .commit()
        .await
        .context("committing profile terminal tabs close transaction")?;
    Ok(tabs)
}
