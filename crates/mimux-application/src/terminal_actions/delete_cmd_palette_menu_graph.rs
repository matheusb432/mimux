use anyhow::Context;
use mimux_models::CmdPaletteMenuId;

use crate::terminal_layouts::{TerminalLayoutError, write_error};
#[derive(Debug)]
pub struct DeleteCmdPaletteMenuGraph {
    pub id: CmdPaletteMenuId,
}
#[cqrsy::command]
pub async fn execute(
    command: DeleteCmdPaletteMenuGraph,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalLayoutError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting menu deletion")?;
    let in_use = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM terminal_layout WHERE cmd_palette_menu_id = ?1) AS `in_use!: bool`", command.id.as_ref()).fetch_one(&mut *transaction).await.context("checking terminal setup usage")?;
    if in_use {
        return Err(TerminalLayoutError::InUse);
    }

    sqlx::query!(
        "DELETE FROM cmd_palette_menu_entry WHERE root_cmd_palette_menu_id = ?1",
        command.id.as_ref()
    )
    .execute(&mut *transaction)
    .await
    .map_err(write_error)?;
    let result = sqlx::query!(
        "DELETE FROM cmd_palette_menu WHERE root_cmd_palette_menu_id = ?1",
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
        .context("committing menu deletion")?;
    Ok(())
}
