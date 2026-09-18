use anyhow::Context;
use mimux_models::{
    TerminalActionId, TerminalKeybarConfiguration, terminal_keybar::TerminalKeybarId,
};
use thiserror::Error;

use super::find_missing_terminal_action;
use crate::database;

#[derive(Debug)]
pub struct ReplaceTerminalKeybar {
    pub terminal_keybar_id: TerminalKeybarId,
    pub configuration: TerminalKeybarConfiguration,
    pub title: Option<mimux_models::terminal_keybar::TerminalKeybarTitle>,
}

#[derive(Debug, Error)]
pub enum ReplaceTerminalKeybarError {
    #[error("terminal keybar not found: {0}")]
    KeybarNotFound(TerminalKeybarId),
    #[error("terminal action not found: {0}")]
    TerminalActionNotFound(TerminalActionId),
    #[error("terminal setup limit reached")]
    LimitReached,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: ReplaceTerminalKeybar,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), ReplaceTerminalKeybarError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting terminal keybar replacement transaction")?;
    let terminal_keybar_id = *command.terminal_keybar_id.as_ref();
    let keybar_exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM terminal_keybar WHERE terminal_keybar_id = ?1) AS `exists!: bool`",
        terminal_keybar_id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("resolving terminal keybar")?;
    if !keybar_exists {
        return Err(ReplaceTerminalKeybarError::KeybarNotFound(
            command.terminal_keybar_id,
        ));
    }
    let referenced_action_ids = command.configuration.placements().iter().copied();
    if let Some(action_id) =
        find_missing_terminal_action(&mut transaction, referenced_action_ids).await?
    {
        return Err(ReplaceTerminalKeybarError::TerminalActionNotFound(
            action_id,
        ));
    }

    if let Some(title) = command.title {
        sqlx::query!(
            "UPDATE terminal_keybar SET title = ?2 WHERE terminal_keybar_id = ?1",
            terminal_keybar_id,
            title.as_ref()
        )
        .execute(&mut *transaction)
        .await
        .context("renaming keybar")?;
    }

    sqlx::query!(
        "DELETE FROM terminal_keybar_action WHERE terminal_keybar_id = ?1",
        terminal_keybar_id,
    )
    .execute(&mut *transaction)
    .await
    .context("deleting replaced terminal keybar actions")?;
    for (position, target) in command.configuration.placements().iter().enumerate() {
        let position = i64::try_from(position).context("positioning terminal keybar action")?;
        sqlx::query!(
            r#"
            INSERT INTO terminal_keybar_action (
                terminal_keybar_id,
                position,
                terminal_action_id
            )
            VALUES (?1, ?2, ?3)
            "#,
            terminal_keybar_id,
            position,
            target.as_ref(),
        )
        .execute(&mut *transaction)
        .await
        .context("inserting terminal keybar action")?;
    }

    transaction
        .commit()
        .await
        .context("committing terminal keybar replacement transaction")?;
    Ok(())
}
