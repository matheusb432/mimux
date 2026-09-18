use anyhow::Context as _;
use mimux_models::terminal_controls::{TerminalControlsId, TerminalControlsRevision};

use super::{TerminalControlsError, write_error};

#[derive(Debug)]
pub struct DeleteTerminalControls {
    pub id: TerminalControlsId,
    pub expected_revision: TerminalControlsRevision,
}
#[cqrsy::command]
pub async fn execute(
    command: DeleteTerminalControls,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalControlsError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting control arrangement deletion")?;
    let revision = sqlx::query_scalar!(
        "SELECT revision FROM terminal_controls WHERE terminal_controls_id = ?1",
        command.id.as_ref()
    )
    .fetch_optional(&mut *transaction)
    .await
    .context("reading control arrangement revision")?
    .ok_or(TerminalControlsError::NotFound)?;
    if revision != *command.expected_revision.as_ref() {
        return Err(TerminalControlsError::Conflict);
    }
    sqlx::query!(
        "DELETE FROM terminal_controls WHERE terminal_controls_id = ?1",
        command.id.as_ref()
    )
    .execute(&mut *transaction)
    .await
    .map_err(write_error)?;
    transaction
        .commit()
        .await
        .context("committing control arrangement deletion")?;
    Ok(())
}
