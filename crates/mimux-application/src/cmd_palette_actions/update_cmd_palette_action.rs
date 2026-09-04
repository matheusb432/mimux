use mimux_models::{CmdPaletteActionConfiguration, CmdPaletteActionId, CmdPaletteItemLabel};
use sqlx::error::ErrorKind;
use thiserror::Error;

use super::action_storage;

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
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateCmdPaletteActionError> {
    let storage = action_storage(command.configuration.definition());
    let cmd_palette_action_kind = storage.kind.as_str();
    let color_override = command
        .configuration
        .color_override()
        .map(|color| color.to_string());
    let display_name = command.configuration.label().map(AsRef::as_ref);
    let update = sqlx::query!(
        r#"
        UPDATE cmd_palette_action
        SET
            cmd_palette_action_kind = ?2,
            display_name = ?3,
            icon_id = ?4,
            keypress_key = ?5,
            keypress_modifier = ?6,
            terminal_text = ?7,
            terminal_text_submit = ?8,
            color_override = ?9
        WHERE cmd_palette_action_id = ?1
        "#,
        command.cmd_palette_action_id.as_ref(),
        cmd_palette_action_kind,
        display_name,
        command.configuration.icon().as_ref(),
        storage.keypress_key,
        storage.keypress_modifier,
        storage.terminal_text,
        storage.terminal_text_submit,
        color_override,
    )
    .execute(connection)
    .await;
    let update = match update {
        Ok(update) => update,
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            let Some(label) = command.configuration.label().cloned() else {
                return Err(anyhow::Error::new(error)
                    .context("updating unlabeled command palette action")
                    .into());
            };
            return Err(UpdateCmdPaletteActionError::AlreadyExists(label));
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

    Ok(())
}
