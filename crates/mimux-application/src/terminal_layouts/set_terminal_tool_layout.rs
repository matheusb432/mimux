use anyhow::Context as _;
use mimux_models::{terminal_activity::TerminalTool, terminal_layout::TerminalLayoutId};

use super::{TerminalLayoutError, write_error};
#[derive(Debug)]
pub struct SetTerminalToolLayout {
    pub tool: TerminalTool,
    /// `None` leaves the tool without a layout of its own.
    pub layout: Option<TerminalLayoutId>,
}
#[cqrsy::command]
pub async fn execute(
    command: SetTerminalToolLayout,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), TerminalLayoutError> {
    let tool = command.tool.as_str();
    let layout = command.layout.map(|id| *id.as_ref());
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting tool layout selection")?;
    if let Some(layout) = layout {
        let exists = sqlx::query_scalar!(
            "SELECT EXISTS(SELECT 1 FROM terminal_layout WHERE terminal_layout_id = ?1) AS `exists!: bool`",
            layout
        )
        .fetch_one(&mut *transaction)
        .await
        .context("resolving the tool's layout")?;
        if !exists {
            return Err(TerminalLayoutError::NotFound);
        }
    }
    sqlx::query!(
        "INSERT INTO terminal_tool_layout (terminal_tool, terminal_layout_id) VALUES (?1, ?2) ON CONFLICT (terminal_tool) DO UPDATE SET terminal_layout_id = excluded.terminal_layout_id",
        tool,
        layout
    )
    .execute(&mut *transaction)
    .await
    .map_err(write_error)?;
    transaction
        .commit()
        .await
        .context("committing tool layout selection")?;
    Ok(())
}
