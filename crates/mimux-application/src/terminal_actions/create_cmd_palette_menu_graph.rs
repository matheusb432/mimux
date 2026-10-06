use anyhow::Context;
use mimux_models::{CmdPaletteMenuGraph, CmdPaletteMenuId};

use super::replace_cmd_palette_menu_graph::{
    ReplaceCmdPaletteMenuGraphError, ensure_action_references_exist, insert_entries, insert_menus,
};

#[derive(Debug)]
pub struct CreateCmdPaletteMenuGraph {
    pub graph: CmdPaletteMenuGraph,
}
#[cqrsy::command]
pub async fn execute(
    command: CreateCmdPaletteMenuGraph,
    connection: &mut sqlx::SqliteConnection,
) -> Result<CmdPaletteMenuId, ReplaceCmdPaletteMenuGraphError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting menu graph creation")?;
    let count = sqlx::query_scalar!(
        "SELECT COUNT(*) FROM cmd_palette_menu WHERE root_cmd_palette_menu_id = cmd_palette_menu_id"
    )
    .fetch_one(&mut *transaction)
    .await
    .context("counting menu graphs")?;
    if count >= 256 {
        return Err(ReplaceCmdPaletteMenuGraphError::LimitReached);
    }
    ensure_action_references_exist(&mut transaction, &command.graph).await?;
    let root = command
        .graph
        .menus()
        .iter()
        .find(|menu| menu.id() == command.graph.root_menu_id())
        .context("resolving graph root")?;
    let root_id = sqlx::query_scalar!("INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id) SELECT COALESCE(MAX(cmd_palette_menu_id), 0) + 1, COALESCE(MAX(cmd_palette_menu_id), 0) + 1, ?1, ?2 FROM cmd_palette_menu RETURNING cmd_palette_menu_id AS `id!: i64`", root.label().as_ref(),root.icon().as_ref()).fetch_all(&mut *transaction).await.context("creating root menu")?
        .pop().context("created root menu row is missing")?;
    let ids = insert_menus(&mut transaction, root_id, &command.graph).await?;
    insert_entries(&mut transaction, root_id, &command.graph, &ids).await?;
    let root_id = CmdPaletteMenuId::try_new(root_id).context("decoding created menu identity")?;
    transaction
        .commit()
        .await
        .context("committing menu graph creation")?;
    Ok(root_id)
}
