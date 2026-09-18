use anyhow::Context as _;
use mimux_models::terminal_controls::{
    TerminalControlAppearanceRevision, TerminalControlOpacityBehavior, TerminalControlTarget,
};

use super::{TerminalControlsError, terminal_control_id};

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
    let id = terminal_control_id(command.target, &mut transaction)
        .await?
        .ok_or(TerminalControlsError::ControlNotFound)?;
    let current = sqlx::query!(
        "SELECT opacity_behavior, revision FROM terminal_control WHERE terminal_control_id = ?1",
        id,
    )
    .fetch_one(&mut *transaction)
    .await
    .context("reading terminal control appearance")?;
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
        id,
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
