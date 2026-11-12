use anyhow::Context as _;
use mimux_models::terminal_controls::{TerminalControlsId, TerminalControlsRevision};

use super::{TerminalControlsError, require_revision, write_error};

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
    require_revision(command.id, command.expected_revision, &mut transaction).await?;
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
