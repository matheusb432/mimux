use anyhow::Context as _;
use mimux_models::{
    TerminalActionConfiguration, TerminalActionDefinition, TerminalActionId, TerminalActionLabel,
};
use sqlx::error::ErrorKind;
use thiserror::Error;

use super::{get_terminal_actions::load_terminal_actions, insert_definition};
use crate::database;

#[derive(Debug)]
pub struct UpdateTerminalAction {
    pub terminal_action_id: TerminalActionId,
    pub configuration: TerminalActionConfiguration,
    pub configuration_observed: Option<TerminalActionConfiguration>,
}

#[derive(Debug, Error)]
pub enum UpdateTerminalActionError {
    #[error("terminal action not found: {0}")]
    NotFound(TerminalActionId),
    #[error("terminal action already exists: {0}")]
    AlreadyExists(TerminalActionLabel),
    #[error("built-in action definitions cannot be changed")]
    BuiltInDefinition,
    #[error("terminal action changed since it was opened")]
    Conflict,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: UpdateTerminalAction,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateTerminalActionError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting terminal action update")?;
    let current = load_terminal_actions(&mut transaction, Some(command.terminal_action_id))
        .await?
        .into_iter()
        .find(|action| action.id() == command.terminal_action_id)
        .ok_or(UpdateTerminalActionError::NotFound(
            command.terminal_action_id,
        ))?;
    if command
        .configuration_observed
        .as_ref()
        .is_some_and(|observed| {
            observed != current.configuration() && current.configuration() != &command.configuration
        })
    {
        return Err(UpdateTerminalActionError::Conflict);
    }
    let built_in = matches!(
        current.definition(),
        mimux_models::TerminalActionDefinition::BuiltIn(_)
    );
    ensure_definition_change(current.definition(), command.configuration.definition())?;
    let terminal_action_kind = command.configuration.definition().kind().as_str();
    let color_override = command
        .configuration
        .color_override()
        .map(|color| color.to_string());
    let display_name = command.configuration.label().map(AsRef::as_ref);
    let update = sqlx::query!(
        r#"
        UPDATE terminal_action
        SET
            terminal_action_kind = ?2,
            display_name = ?3,
            icon_id = ?4,
            color_override = ?5
        WHERE terminal_action_id = ?1
        "#,
        command.terminal_action_id.as_ref(),
        terminal_action_kind,
        display_name,
        command.configuration.icon().map(AsRef::as_ref),
        color_override,
    )
    .execute(&mut *transaction)
    .await;
    match update {
        Ok(_) => {}
        Err(error)
            if error.as_database_error().is_some_and(|database_error| {
                database_error.kind() == ErrorKind::UniqueViolation
            }) =>
        {
            let Some(label) = command.configuration.label().cloned() else {
                return Err(anyhow::Error::new(error)
                    .context("updating unlabeled terminal action")
                    .into());
            };
            return Err(UpdateTerminalActionError::AlreadyExists(label));
        }
        Err(error) => {
            return Err(anyhow::Error::new(error)
                .context("updating terminal action")
                .into());
        }
    }
    if !built_in {
        sqlx::query!(
            "DELETE FROM terminal_action_text WHERE terminal_action_id = ?1",
            command.terminal_action_id.as_ref()
        )
        .execute(&mut *transaction)
        .await
        .context("removing old text definition")?;
        sqlx::query!(
            "DELETE FROM terminal_action_key_combination WHERE terminal_action_id = ?1",
            command.terminal_action_id.as_ref()
        )
        .execute(&mut *transaction)
        .await
        .context("removing old key combination definition")?;
        insert_definition(
            &mut transaction,
            command.terminal_action_id,
            command.configuration.definition(),
        )
        .await?;
    }
    transaction
        .commit()
        .await
        .context("committing terminal action update")?;
    Ok(())
}

fn ensure_definition_change(
    current: &TerminalActionDefinition,
    desired: &TerminalActionDefinition,
) -> Result<(), UpdateTerminalActionError> {
    if matches!(
        (current, desired),
        (TerminalActionDefinition::BuiltIn(_), _) | (_, TerminalActionDefinition::BuiltIn(_))
    ) && current != desired
    {
        return Err(UpdateTerminalActionError::BuiltInDefinition);
    }
    Ok(())
}
