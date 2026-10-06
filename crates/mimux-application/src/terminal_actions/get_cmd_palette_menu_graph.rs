use std::collections::HashMap;

use anyhow::Context;
use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget,
    TerminalActionIcon, TerminalActionId, TerminalActionLabel,
};
use sqlx::Acquire as _;
use thiserror::Error;

#[derive(Debug)]
pub struct GetCmdPaletteMenuGraph {
    pub root_cmd_palette_menu_id: CmdPaletteMenuId,
}

#[derive(Debug, Error)]
pub enum GetCmdPaletteMenuGraphError {
    #[error("command palette menu not found: {0}")]
    MenuNotFound(CmdPaletteMenuId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

struct CmdPaletteMenuBuilder {
    id: CmdPaletteMenuId,
    label: TerminalActionLabel,
    icon: TerminalActionIcon,
    entries: Vec<CmdPaletteMenuTarget>,
}

impl CmdPaletteMenuBuilder {
    fn into_menu(self) -> anyhow::Result<CmdPaletteMenu> {
        CmdPaletteMenu::try_new(self.id, self.label, self.icon, self.entries)
            .context("decoding menu entries")
    }
}

#[cqrsy::query]
pub async fn execute(
    query: GetCmdPaletteMenuGraph,
    connection: &mut sqlx::SqliteConnection,
) -> Result<CmdPaletteMenuGraph, GetCmdPaletteMenuGraphError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting command palette menu graph read transaction")?;
    let graph = load_cmd_palette_menu_graph(&mut transaction, query.root_cmd_palette_menu_id)
        .await?
        .ok_or(GetCmdPaletteMenuGraphError::MenuNotFound(
            query.root_cmd_palette_menu_id,
        ))?;
    transaction
        .commit()
        .await
        .context("committing command palette menu graph read transaction")?;
    Ok(graph)
}

pub(super) async fn load_cmd_palette_menu_graph(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    root_cmd_palette_menu_id: CmdPaletteMenuId,
) -> anyhow::Result<Option<CmdPaletteMenuGraph>> {
    let mut menus = load_menu_builders(transaction, root_cmd_palette_menu_id).await?;
    if menus.is_empty() {
        return Ok(None);
    }
    let menu_indices = menus
        .iter()
        .enumerate()
        .map(|(index, menu)| (*menu.id.as_ref(), index))
        .collect();
    append_menu_entries(
        transaction,
        root_cmd_palette_menu_id,
        &menu_indices,
        &mut menus,
    )
    .await?;

    let menus = menus
        .into_iter()
        .map(CmdPaletteMenuBuilder::into_menu)
        .collect::<anyhow::Result<Vec<_>>>()?;
    let root_menu_id = root_cmd_palette_menu_id;
    CmdPaletteMenuGraph::try_new(root_menu_id, menus)
        .context("validating stored command palette menu graph graph")
        .map(Some)
}

async fn load_menu_builders(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    root_cmd_palette_menu_id: CmdPaletteMenuId,
) -> anyhow::Result<Vec<CmdPaletteMenuBuilder>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            menu.cmd_palette_menu_id AS "cmd_palette_menu_id!",
            menu.display_name AS "display_name!",
            menu.icon_id AS "icon_id!"
        FROM cmd_palette_menu AS menu
        JOIN cmd_palette_menu AS root
          ON root.cmd_palette_menu_id = menu.root_cmd_palette_menu_id
         AND root.root_cmd_palette_menu_id = root.cmd_palette_menu_id
        WHERE menu.root_cmd_palette_menu_id = ?1
        ORDER BY menu.cmd_palette_menu_id
        "#,
        root_cmd_palette_menu_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading command palette menu graph menus")?;
    rows.into_iter()
        .map(|row| {
            Ok(CmdPaletteMenuBuilder {
                id: CmdPaletteMenuId::try_new(row.cmd_palette_menu_id)
                    .context("validating stored command palette menu identity")?,
                label: TerminalActionLabel::try_new(row.display_name)
                    .context("validating stored command palette menu label")?,
                icon: TerminalActionIcon::try_new(row.icon_id)
                    .context("validating stored command palette menu icon")?,
                entries: Vec::new(),
            })
        })
        .collect()
}

async fn append_menu_entries(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    root_cmd_palette_menu_id: CmdPaletteMenuId,
    menu_indices: &HashMap<i64, usize>,
    menus: &mut [CmdPaletteMenuBuilder],
) -> anyhow::Result<()> {
    let rows = sqlx::query!(
        r#"
        SELECT
            cmd_palette_menu_id AS "cmd_palette_menu_id!",
            position AS "position!",
            terminal_action_id,
            child_cmd_palette_menu_id
        FROM cmd_palette_menu_entry
        WHERE root_cmd_palette_menu_id = ?1
        ORDER BY cmd_palette_menu_id, position
        "#,
        root_cmd_palette_menu_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading command palette menu graph menu entries")?;
    for row in rows {
        let menu_index = *menu_indices
            .get(&row.cmd_palette_menu_id)
            .context("stored command palette entry references an unknown parent menu")?;
        let entries = &mut menus
            .get_mut(menu_index)
            .context("stored command palette menu index is out of bounds")?
            .entries;
        let expected_position =
            i64::try_from(entries.len()).context("counting command palette entries")?;
        anyhow::ensure!(
            row.position == expected_position,
            "stored command palette menu {} has noncontiguous positions",
            row.cmd_palette_menu_id
        );
        entries.push(decode_menu_target(
            row.cmd_palette_menu_id,
            row.terminal_action_id,
            row.child_cmd_palette_menu_id,
        )?);
    }
    Ok(())
}

fn decode_menu_target(
    parent_menu_id: i64,
    terminal_action_id: Option<i64>,
    child_cmd_palette_menu_id: Option<i64>,
) -> anyhow::Result<CmdPaletteMenuTarget> {
    match (terminal_action_id, child_cmd_palette_menu_id) {
        (Some(terminal_action_id), None) => Ok(CmdPaletteMenuTarget::Action(
            TerminalActionId::try_new(terminal_action_id)
                .context("decoding menu action identity")?,
        )),
        (None, Some(cmd_palette_menu_id)) => Ok(CmdPaletteMenuTarget::Menu(
            CmdPaletteMenuId::try_new(cmd_palette_menu_id)
                .context("validating stored child command palette menu reference")?,
        )),
        _ => anyhow::bail!(
            "stored command palette menu entry for menu {parent_menu_id} has incomplete targets"
        ),
    }
}
