use anyhow::Context;
use mimux_models::terminal_keybar::TerminalKeybarId;

use crate::terminal_layouts::{TerminalLayoutError, write_error};
#[derive(Debug)]
pub struct DeleteTerminalKeybar {
    pub id: TerminalKeybarId,
}
#[cqrsy::command]
pub async fn execute(
    command: DeleteTerminalKeybar,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalLayoutError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting terminal setup deletion")?;
    let in_use = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM terminal_layout WHERE terminal_keybar_id = ?1) AS `in_use!: bool`", command.id.as_ref()).fetch_one(&mut *transaction).await.context("checking terminal setup usage")?;
    if in_use {
        return Err(TerminalLayoutError::InUse);
    }

    let result = sqlx::query!(
        "DELETE FROM terminal_keybar WHERE terminal_keybar_id = ?1",
        command.id.as_ref()
    )
    .execute(&mut *transaction)
    .await
    .map_err(write_error)?;
    if result.rows_affected() == 0 {
        return Err(TerminalLayoutError::SetupNotFound);
    }
    transaction
        .commit()
        .await
        .context("committing terminal setup deletion")?;
    Ok(())
}
