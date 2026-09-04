use anyhow::Context;
use mimux_models::{
    CMD_PALETTE_ACTIONS_MAX, CmdPaletteActionConfiguration, CmdPaletteActionId, CmdPaletteItemLabel,
};
use sqlx::error::ErrorKind;
use thiserror::Error;

use super::action_storage;
use crate::database;

#[derive(Debug)]
pub struct CreateCmdPaletteAction {
    pub configuration: CmdPaletteActionConfiguration,
}

#[derive(Debug, Error)]
pub enum CreateCmdPaletteActionError {
    #[error("command palette action already exists: {0}")]
    AlreadyExists(CmdPaletteItemLabel),
    #[error("command palette action limit reached")]
    LimitReached,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: CreateCmdPaletteAction,
    connection: &mut sqlx::SqliteConnection,
) -> Result<CmdPaletteActionId, CreateCmdPaletteActionError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting command palette action create transaction")?;
    let storage = action_storage(command.configuration.definition());
    let cmd_palette_action_kind = storage.kind.as_str();
    let color_override = command
        .configuration
        .color_override()
        .map(|color| color.to_string());
    let display_name = command.configuration.label().map(AsRef::as_ref);
    let insert = sqlx::query_scalar!(
        r#"
        INSERT INTO cmd_palette_action (
            cmd_palette_action_kind,
            display_name,
            icon_id,
            keypress_key,
            keypress_modifier,
            terminal_text,
            terminal_text_submit,
            color_override
        )
        VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
        RETURNING cmd_palette_action_id AS "cmd_palette_action_id!: i64"
        "#,
        cmd_palette_action_kind,
        display_name,
        command.configuration.icon().as_ref(),
        storage.keypress_key,
        storage.keypress_modifier,
        storage.terminal_text,
        storage.terminal_text_submit,
        color_override,
    )
    .fetch_one(&mut *transaction)
    .await;
    let cmd_palette_action_id = match insert {
        Ok(cmd_palette_action_id) => CmdPaletteActionId::try_new(cmd_palette_action_id)
            .context("validating created command palette action identity")?,
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            let Some(label) = command.configuration.label().cloned() else {
                return Err(anyhow::Error::new(error)
                    .context("inserting unlabeled command palette action")
                    .into());
            };
            return Err(CreateCmdPaletteActionError::AlreadyExists(label));
        }
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context("inserting command palette action")
                .into());
        }
    };
    let count = sqlx::query_scalar!("SELECT COUNT(*) FROM cmd_palette_action")
        .fetch_one(&mut *transaction)
        .await
        .context("counting command palette actions")?;
    if usize::try_from(count).is_ok_and(|count| count > CMD_PALETTE_ACTIONS_MAX) {
        return Err(CreateCmdPaletteActionError::LimitReached);
    }

    transaction
        .commit()
        .await
        .context("committing command palette action create transaction")?;
    Ok(cmd_palette_action_id)
}
