use std::collections::HashMap;

use anyhow::Context;
use mimux_models::{CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, TerminalActionId};
use thiserror::Error;

use super::find_missing_terminal_action;
use crate::database;

#[derive(Debug)]
pub struct ReplaceCmdPaletteMenuGraph {
    pub root_cmd_palette_menu_id: CmdPaletteMenuId,
    pub graph: CmdPaletteMenuGraph,
}

#[derive(Debug, Error)]
pub enum ReplaceCmdPaletteMenuGraphError {
    #[error("command palette menu not found: {0}")]
    MenuNotFound(CmdPaletteMenuId),
    #[error("terminal action not found: {0}")]
    TerminalActionNotFound(TerminalActionId),
    #[error("terminal setup limit reached")]
    LimitReached,
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: ReplaceCmdPaletteMenuGraph,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), ReplaceCmdPaletteMenuGraphError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting command palette menu graph replacement transaction")?;
    ensure_root_menu_exists(&mut transaction, command.root_cmd_palette_menu_id).await?;
    let root_cmd_palette_menu_id = *command.root_cmd_palette_menu_id.as_ref();
    ensure_action_references_exist(&mut transaction, &command.graph).await?;
    delete_menu_graph_entries(&mut transaction, root_cmd_palette_menu_id).await?;
    let stored_menu_ids =
        insert_menus(&mut transaction, root_cmd_palette_menu_id, &command.graph).await?;
    insert_entries(
        &mut transaction,
        root_cmd_palette_menu_id,
        &command.graph,
        &stored_menu_ids,
    )
    .await?;
    transaction
        .commit()
        .await
        .context("committing command palette menu graph replacement transaction")?;
    Ok(())
}

async fn ensure_root_menu_exists(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    root_cmd_palette_menu_id: CmdPaletteMenuId,
) -> Result<(), ReplaceCmdPaletteMenuGraphError> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM cmd_palette_menu WHERE cmd_palette_menu_id = ?1 AND root_cmd_palette_menu_id = ?1) AS `exists!: bool`",
        root_cmd_palette_menu_id.as_ref(),
    )
    .fetch_one(&mut **transaction)
    .await
    .context("resolving command palette menu graph")?;
    if !exists {
        return Err(ReplaceCmdPaletteMenuGraphError::MenuNotFound(
            root_cmd_palette_menu_id,
        ));
    }
    Ok(())
}

pub(super) async fn ensure_action_references_exist(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    graph: &CmdPaletteMenuGraph,
) -> Result<(), ReplaceCmdPaletteMenuGraphError> {
    let referenced_action_ids = graph
        .menus()
        .iter()
        .flat_map(mimux_models::CmdPaletteMenu::entries)
        .filter_map(|target| match target {
            CmdPaletteMenuTarget::Action(action_id) => Some(*action_id),
            CmdPaletteMenuTarget::Menu(_) => None,
        });
    if let Some(terminal_action_id) =
        find_missing_terminal_action(transaction, referenced_action_ids).await?
    {
        return Err(ReplaceCmdPaletteMenuGraphError::TerminalActionNotFound(
            terminal_action_id,
        ));
    }
    Ok(())
}

async fn delete_menu_graph_entries(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    root_cmd_palette_menu_id: i64,
) -> anyhow::Result<()> {
    sqlx::query!(
        "DELETE FROM cmd_palette_menu_entry WHERE root_cmd_palette_menu_id = ?1",
        root_cmd_palette_menu_id,
    )
    .execute(&mut **transaction)
    .await
    .context("deleting replaced command palette menu graph entries")?;
    sqlx::query!(
        "DELETE FROM cmd_palette_menu WHERE root_cmd_palette_menu_id = ?1 AND cmd_palette_menu_id <> ?1",
        root_cmd_palette_menu_id
    )
    .execute(&mut **transaction)
    .await
    .context("deleting replaced command palette menu graph menus")?;
    Ok(())
}

pub(super) async fn insert_menus(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    root_cmd_palette_menu_id: i64,
    graph: &CmdPaletteMenuGraph,
) -> anyhow::Result<HashMap<CmdPaletteMenuId, CmdPaletteMenuId>> {
    let mut stored_menu_ids = HashMap::with_capacity(graph.menus().len());
    for menu in graph.menus() {
        if menu.id() == graph.root_menu_id() {
            sqlx::query!("UPDATE cmd_palette_menu SET display_name = ?2, icon_id = ?3 WHERE cmd_palette_menu_id = ?1",
                root_cmd_palette_menu_id, menu.label().as_ref(), menu.icon().as_ref(),
            ).execute(&mut **transaction).await.context("updating root menu")?;
            stored_menu_ids.insert(
                menu.id(),
                CmdPaletteMenuId::try_new(root_cmd_palette_menu_id)
                    .context("decoding root menu identity")?,
            );
            continue;
        }
        let cmd_palette_menu_id = sqlx::query_scalar!(
            r#"
            INSERT INTO cmd_palette_menu (root_cmd_palette_menu_id, display_name, icon_id)
            VALUES (?1, ?2, ?3)
            RETURNING cmd_palette_menu_id AS "cmd_palette_menu_id!: i64"
            "#,
            root_cmd_palette_menu_id,
            menu.label().as_ref(),
            menu.icon().as_ref(),
        )
        .fetch_all(&mut **transaction)
        .await
        .context("inserting command palette menu graph menu")?
        .pop()
        .context("created command palette menu row is missing")?;
        let cmd_palette_menu_id = CmdPaletteMenuId::try_new(cmd_palette_menu_id)
            .context("validating created command palette menu identity")?;
        stored_menu_ids.insert(menu.id(), cmd_palette_menu_id);
    }
    Ok(stored_menu_ids)
}

pub(super) async fn insert_entries(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    root_cmd_palette_menu_id: i64,
    graph: &CmdPaletteMenuGraph,
    stored_menu_ids: &HashMap<CmdPaletteMenuId, CmdPaletteMenuId>,
) -> anyhow::Result<()> {
    for menu in graph.menus() {
        let cmd_palette_menu_id = stored_menu_id(stored_menu_ids, menu.id())?;
        for (position, target) in menu.entries().iter().enumerate() {
            let position =
                i64::try_from(position).context("positioning command palette menu entry")?;
            let stored_target = stored_entry_target(target, stored_menu_ids)?;
            sqlx::query!(
                r#"
                INSERT INTO cmd_palette_menu_entry (
                    root_cmd_palette_menu_id,
                    cmd_palette_menu_id,
                    position,
                    terminal_action_id,
                    child_cmd_palette_menu_id
                )
                VALUES (?1, ?2, ?3, ?4, ?5)
                "#,
                root_cmd_palette_menu_id,
                cmd_palette_menu_id.as_ref(),
                position,
                stored_target.terminal_action_id,
                stored_target.child_cmd_palette_menu_id,
            )
            .execute(&mut **transaction)
            .await
            .context("inserting command palette menu graph menu entry")?;
        }
    }
    Ok(())
}

struct StoredMenuEntryTarget {
    terminal_action_id: Option<i64>,
    child_cmd_palette_menu_id: Option<i64>,
}

fn stored_entry_target(
    target: &CmdPaletteMenuTarget,
    stored_menu_ids: &HashMap<CmdPaletteMenuId, CmdPaletteMenuId>,
) -> anyhow::Result<StoredMenuEntryTarget> {
    let target = match target {
        CmdPaletteMenuTarget::Action(action) => StoredMenuEntryTarget {
            terminal_action_id: Some(*action.as_ref()),
            child_cmd_palette_menu_id: None,
        },
        CmdPaletteMenuTarget::Menu(child_cmd_palette_menu_id) => StoredMenuEntryTarget {
            terminal_action_id: None,
            child_cmd_palette_menu_id: Some(
                *stored_menu_id(stored_menu_ids, *child_cmd_palette_menu_id)?.as_ref(),
            ),
        },
    };
    Ok(target)
}

fn stored_menu_id(
    stored_menu_ids: &HashMap<CmdPaletteMenuId, CmdPaletteMenuId>,
    request_menu_id: CmdPaletteMenuId,
) -> anyhow::Result<CmdPaletteMenuId> {
    stored_menu_ids
        .get(&request_menu_id)
        .copied()
        .with_context(|| format!("command palette request menu {request_menu_id} was not inserted"))
}
