use anyhow::Context as _;
use mimux_models::{PROFILE_TERMINAL_TABS_MAX, ProfileId, ProfileTerminalTabs, SessionName};
use thiserror::Error;

use super::persistence;
use crate::database;

#[derive(Debug)]
pub struct OpenProfileTerminalTab {
    pub profile_id: ProfileId,
    pub session_name: SessionName,
}

#[derive(Debug, Error)]
pub enum OpenProfileTerminalTabError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("terminal session is not managed by profile {profile_id}: {session_name}")]
    SessionNotManaged {
        profile_id: ProfileId,
        session_name: SessionName,
    },
    #[error("profile terminal tabs are at capacity: {0}")]
    Capacity(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Saves one managed project session as an open tab.
#[cqrsy::command]
pub async fn execute(
    command: OpenProfileTerminalTab,
    connection: &mut sqlx::SqliteConnection,
) -> Result<ProfileTerminalTabs, OpenProfileTerminalTabError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile terminal tab open transaction")?;
    if !persistence::profile_exists(&mut transaction, command.profile_id).await? {
        return Err(OpenProfileTerminalTabError::ProfileNotFound(
            command.profile_id,
        ));
    }
    let owner = persistence::resolve_managed_project_session(
        &mut transaction,
        command.profile_id,
        &command.session_name,
    )
    .await?
    .ok_or_else(|| OpenProfileTerminalTabError::SessionNotManaged {
        profile_id: command.profile_id,
        session_name: command.session_name.clone(),
    })?;

    let exists = sqlx::query_scalar::<_, bool>(
        "SELECT EXISTS(SELECT 1 FROM profile_terminal_tab \
         WHERE profile_id = ?1 AND session_name = ?2)",
    )
    .bind(command.profile_id.as_ref())
    .bind(command.session_name.as_ref())
    .fetch_one(&mut *transaction)
    .await
    .context("checking existing profile terminal tab")?;
    if !exists {
        ensure_capacity(&mut transaction, command.profile_id).await?;
        sqlx::query(
            "INSERT INTO profile_terminal_tab (profile_id, project_id, session_name) \
             VALUES (?1, ?2, ?3)",
        )
        .bind(command.profile_id.as_ref())
        .bind(owner.project_id.as_ref())
        .bind(command.session_name.as_ref())
        .execute(&mut *transaction)
        .await
        .context("opening profile terminal tab")?;
    }

    let tabs = persistence::load_tabs(&mut transaction, command.profile_id)
        .await?
        .context("profile disappeared during terminal tab open")?;
    transaction
        .commit()
        .await
        .context("committing profile terminal tab open transaction")?;
    Ok(tabs)
}

async fn ensure_capacity(
    connection: &mut sqlx::SqliteConnection,
    profile_id: ProfileId,
) -> Result<(), OpenProfileTerminalTabError> {
    let tab_count = sqlx::query_scalar::<_, i64>(
        "SELECT count(*) FROM profile_terminal_tab WHERE profile_id = ?1",
    )
    .bind(profile_id.as_ref())
    .fetch_one(connection)
    .await
    .context("counting open profile terminal tabs")?;
    if usize::try_from(tab_count).unwrap_or(usize::MAX) >= PROFILE_TERMINAL_TABS_MAX {
        return Err(OpenProfileTerminalTabError::Capacity(profile_id));
    }
    Ok(())
}
