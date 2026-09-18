use mimux_models::terminal_layout::TerminalLayoutId;

use super::{TerminalLayoutError, write_error};
#[derive(Debug)]
pub struct SetDefaultTerminalLayout {
    pub id: TerminalLayoutId,
}
#[cqrsy::command]
pub async fn execute(
    command: SetDefaultTerminalLayout,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalLayoutError> {
    let result = sqlx::query!("UPDATE system_settings SET default_terminal_layout_id = ?1 WHERE system_settings_id = 1 AND EXISTS(SELECT 1 FROM terminal_layout WHERE terminal_layout_id = ?1)",command.id.as_ref()).execute(connection).await.map_err(write_error)?;
    if result.rows_affected() == 0 {
        return Err(TerminalLayoutError::NotFound);
    }
    Ok(())
}
