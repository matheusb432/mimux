use anyhow::Context;
use mimux_models::{
    TERMINAL_ACTIONS_MAX, TerminalActionConfiguration, TerminalActionId, TerminalActionLabel,
};
use sqlx::error::ErrorKind;
use thiserror::Error;

use super::insert_definition;
use crate::database;

#[derive(Debug)]
pub struct CreateTerminalAction {
    pub configuration: TerminalActionConfiguration,
}

#[derive(Debug, Error)]
pub enum CreateTerminalActionError {
    #[error("terminal action already exists: {0}")]
    AlreadyExists(TerminalActionLabel),
    #[error("terminal action limit reached")]
    LimitReached,
    #[error("built-in definitions are supplied by the application")]
    BuiltInDefinition,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: CreateTerminalAction,
    connection: &mut sqlx::SqliteConnection,
) -> Result<TerminalActionId, CreateTerminalActionError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting terminal action create transaction")?;
    if matches!(
        command.configuration.definition(),
        mimux_models::TerminalActionDefinition::BuiltIn(_)
    ) {
        return Err(CreateTerminalActionError::BuiltInDefinition);
    }
    let terminal_action_kind = command.configuration.definition().kind().as_str();
    let color_override = command
        .configuration
        .color_override()
        .map(|color| color.to_string());
    let display_name = command.configuration.label().map(AsRef::as_ref);
    let insert = sqlx::query_scalar!(
        r#"
        INSERT INTO terminal_action (
            terminal_action_kind,
            display_name,
            icon_id,
            color_override
        )
        VALUES (?1, ?2, ?3, ?4)
        RETURNING terminal_action_id AS "terminal_action_id!: i64"
        "#,
        terminal_action_kind,
        display_name,
        command.configuration.icon().map(AsRef::as_ref),
        color_override,
    )
    .fetch_all(&mut *transaction)
    .await;
    let terminal_action_id = match insert {
        Ok(mut rows) => TerminalActionId::try_new(
            rows.pop()
                .context("created terminal action row is missing")?,
        )
        .context("validating created terminal action identity")?,
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            let Some(label) = command.configuration.label().cloned() else {
                return Err(anyhow::Error::new(error)
                    .context("inserting unlabeled terminal action")
                    .into());
            };
            return Err(CreateTerminalActionError::AlreadyExists(label));
        }
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context("inserting terminal action")
                .into());
        }
    };
    insert_definition(
        &mut transaction,
        terminal_action_id,
        command.configuration.definition(),
    )
    .await?;
    sqlx::query!(
        "INSERT INTO terminal_control (terminal_action_id, opacity_behavior) VALUES (?1, 'translucent_until_interaction')",
        terminal_action_id.as_ref(),
    )
    .execute(&mut *transaction)
    .await
    .context("creating floating control for terminal action")?;
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM terminal_action WHERE terminal_action_kind <> 'built_in'"
    )
    .fetch_one(&mut *transaction)
    .await
    .context("counting terminal actions")?;
    if usize::try_from(count).is_ok_and(|count| count > TERMINAL_ACTIONS_MAX) {
        return Err(CreateTerminalActionError::LimitReached);
    }

    transaction
        .commit()
        .await
        .context("committing terminal action create transaction")?;
    Ok(terminal_action_id)
}
