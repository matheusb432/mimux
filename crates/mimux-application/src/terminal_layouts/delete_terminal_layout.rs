use anyhow::Context;
use mimux_models::terminal_layout::TerminalLayoutId;

use super::TerminalLayoutError;
use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    terminal_layouts::terminal_layout_store::TerminalLayoutStore,
};
#[derive(Debug)]
pub struct DeleteTerminalLayout {
    pub id: TerminalLayoutId,
}
#[cqrsy::command]
pub async fn execute(
    command: DeleteTerminalLayout,
    db: &impl AppDb,
) -> Result<(), TerminalLayoutError> {
    let mut tx = db
        .begin_write()
        .await
        .context("starting terminal layout deletion")?;
    if db
        .terminal_layouts()
        .is_default(command.id, &mut tx)
        .await?
    {
        return Err(TerminalLayoutError::InUse);
    }
    if !db.terminal_layouts().delete(command.id, &mut tx).await? {
        return Err(TerminalLayoutError::NotFound);
    }
    tx.commit()
        .await
        .context("committing terminal layout deletion")?;
    Ok(())
}
