use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionId, CmdPaletteItemLabel,
};
use sqlx::error::ErrorKind;
use thiserror::Error;

use super::persistence::action_storage;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct UpdateCmdPaletteAction {
    pub cmd_palette_action_id: CmdPaletteActionId,
    pub configuration: CmdPaletteActionConfiguration,
}

#[derive(Debug, Error)]
pub enum UpdateCmdPaletteActionError {
    #[error("command palette action not found: {0}")]
    NotFound(CmdPaletteActionId),
    #[error("command palette action already exists: {0}")]
    AlreadyExists(CmdPaletteItemLabel),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: UpdateCmdPaletteAction,
    database: &impl AppDbStore,
) -> Result<CmdPaletteAction, UpdateCmdPaletteActionError> {
    let storage = action_storage(command.configuration.definition());
    let cmd_palette_action_kind = storage.kind.as_str();
    let update = sqlx::query!(
        r#"
        UPDATE cmd_palette_action
        SET
            cmd_palette_action_kind = ?2,
            display_name = ?3,
            icon_id = ?4,
            keypress_key = ?5,
            keypress_modifier = ?6,
            terminal_text = ?7
        WHERE cmd_palette_action_id = ?1
        "#,
        command.cmd_palette_action_id.as_ref(),
        cmd_palette_action_kind,
        command.configuration.label().as_ref(),
        command.configuration.icon().as_ref(),
        storage.keypress_key,
        storage.keypress_modifier,
        storage.terminal_text,
    )
    .execute(database.pool())
    .await;
    let update = match update {
        Ok(update) => update,
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            return Err(UpdateCmdPaletteActionError::AlreadyExists(
                command.configuration.label().clone(),
            ));
        }
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context("updating command palette action")
                .into());
        }
    };
    if update.rows_affected() == 0 {
        return Err(UpdateCmdPaletteActionError::NotFound(
            command.cmd_palette_action_id,
        ));
    }

    Ok(CmdPaletteAction::new(
        command.cmd_palette_action_id,
        command.configuration,
    ))
}
