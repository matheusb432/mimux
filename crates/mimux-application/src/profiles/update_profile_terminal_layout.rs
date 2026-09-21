use anyhow::Context as _;
use mimux_models::{ProfileId, terminal_layout::TerminalLayoutId};
use thiserror::Error;

use crate::database;

#[derive(Debug)]
pub struct UpdateProfileTerminalLayout {
    pub profile_id: ProfileId,
    pub layout: Option<TerminalLayoutId>,
    pub observed: Option<TerminalLayoutId>,
}

#[derive(Debug, Error)]
pub enum UpdateProfileTerminalLayoutError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("terminal layout not found")]
    LayoutNotFound,
    #[error("profile terminal layout changed")]
    Conflict,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Changes the profile's default layout without overwriting a concurrent selection.
#[cqrsy::command]
pub async fn execute(
    command: UpdateProfileTerminalLayout,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateProfileTerminalLayoutError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile layout update")?;
    let row = sqlx::query!(
        "SELECT terminal_layout_id FROM profile WHERE profile_id = ?1",
        command.profile_id.as_ref()
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("reading profile layout")?
    .ok_or(UpdateProfileTerminalLayoutError::ProfileNotFound(
        command.profile_id,
    ))?;
    let selected = command.layout.map(|id| *id.as_ref());
    let observed = command.observed.map(|id| *id.as_ref());
    if row.terminal_layout_id != selected {
        if row.terminal_layout_id != observed {
            return Err(UpdateProfileTerminalLayoutError::Conflict);
        }
        if let Some(id) = selected {
            let exists = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM terminal_layout WHERE terminal_layout_id = ?1) AS `exists!: bool`", id)
                .fetch_one(&mut *transaction).await.context("checking profile layout selection")?;
            if !exists {
                return Err(UpdateProfileTerminalLayoutError::LayoutNotFound);
            }
        }
        sqlx::query!(
            "UPDATE profile SET terminal_layout_id = ?2 WHERE profile_id = ?1",
            command.profile_id.as_ref(),
            selected
        )
        .execute(&mut *transaction)
        .await
        .context("updating profile layout")?;
    }
    transaction
        .commit()
        .await
        .context("committing profile layout update")?;
    Ok(())
}
