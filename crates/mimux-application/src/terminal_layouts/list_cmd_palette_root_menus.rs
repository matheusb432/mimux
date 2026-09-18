use anyhow::Context;
use mimux_models::{CmdPaletteMenuId, CmdPaletteMenuPlacementOption, TerminalActionLabel};

use super::TerminalLayoutError;
#[derive(Debug)]
pub struct ListCmdPaletteRootMenus;
#[cqrsy::query]
pub async fn execute(
    _: ListCmdPaletteRootMenus,
    connection: &mut sqlx::SqliteConnection,
) -> Result<Vec<CmdPaletteMenuPlacementOption>, TerminalLayoutError> {
    sqlx::query!("SELECT cmd_palette_menu_id, display_name FROM cmd_palette_menu WHERE root_cmd_palette_menu_id = cmd_palette_menu_id ORDER BY display_name, cmd_palette_menu_id LIMIT 257")
        .fetch_all(connection).await.context("listing root menus")?.into_iter().map(|row| Ok(CmdPaletteMenuPlacementOption::new(
            CmdPaletteMenuId::try_new(row.cmd_palette_menu_id).context("decoding menu identity")?,
            TerminalActionLabel::try_new(row.display_name).context("decoding menu title")?, true,
        ))).collect::<anyhow::Result<_>>().map_err(Into::into)
}
