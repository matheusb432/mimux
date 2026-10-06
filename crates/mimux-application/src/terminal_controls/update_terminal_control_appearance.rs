use anyhow::Context as _;
use mimux_models::terminal_controls::{
    TerminalControlAppearanceRevision, TerminalControlOpacityBehavior, TerminalControlTarget,
};

use super::{TerminalControlsError, terminal_control_target_columns};

#[derive(Debug)]
pub struct UpdateTerminalControlAppearance {
    pub target: TerminalControlTarget,
    pub expected_revision: TerminalControlAppearanceRevision,
    pub opacity_behavior: TerminalControlOpacityBehavior,
}

#[cqrsy::command]
pub async fn execute(
    command: UpdateTerminalControlAppearance,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalControlsError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting terminal control appearance update")?;
    let (widget, action_id) = terminal_control_target_columns(command.target);
    let current = sqlx::query!(
        "SELECT terminal_control_id, opacity_behavior, revision FROM terminal_control \
         WHERE widget = ?1 OR terminal_action_id = ?2",
        widget,
        action_id,
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("reading terminal control appearance")?
    .ok_or(TerminalControlsError::ControlNotFound)?;
    let current_behavior =
        TerminalControlOpacityBehavior::try_from(current.opacity_behavior.as_str())
            .context("decoding terminal control opacity behavior")?;
    if current.revision != *command.expected_revision.as_ref() {
        if current_behavior == command.opacity_behavior {
            return Ok(());
        }
        return Err(TerminalControlsError::Conflict);
    }
    if current_behavior == command.opacity_behavior {
        return Ok(());
    }
    sqlx::query!(
        "UPDATE terminal_control SET opacity_behavior = ?2, revision = revision + 1 WHERE terminal_control_id = ?1",
        current.terminal_control_id,
        command.opacity_behavior.id(),
    )
    .execute(&mut *transaction)
    .await
    .context("updating terminal control appearance")?;
    transaction
        .commit()
        .await
        .context("committing terminal control appearance update")?;
    Ok(())
}
