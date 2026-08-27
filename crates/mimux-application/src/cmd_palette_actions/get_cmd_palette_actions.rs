use mimux_models::CmdPaletteAction;
use thiserror::Error;

use super::persistence::load_cmd_palette_actions;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct GetCmdPaletteActions;

#[derive(Debug, Error)]
pub enum GetCmdPaletteActionsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub async fn execute(
    _: GetCmdPaletteActions,
    database: &impl AppDbStore,
) -> Result<Vec<CmdPaletteAction>, GetCmdPaletteActionsError> {
    load_cmd_palette_actions(database.pool())
        .await
        .map_err(Into::into)
}
