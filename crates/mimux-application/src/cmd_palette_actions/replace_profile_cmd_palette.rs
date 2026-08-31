use std::collections::HashMap;

use anyhow::Context;
use mimux_models::{
    CmdPaletteActionId, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, ProfileId,
    TerminalActionTarget,
};
use thiserror::Error;

use super::{find_missing_cmd_palette_action, terminal_action_target_storage};
use crate::database;

#[derive(Debug)]
pub struct ReplaceProfileCmdPalette {
    pub profile_id: ProfileId,
    pub graph: CmdPaletteMenuGraph,
}

#[derive(Debug, Error)]
pub enum ReplaceProfileCmdPaletteError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("command palette action not found: {0}")]
    CmdPaletteActionNotFound(CmdPaletteActionId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: ReplaceProfileCmdPalette,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), ReplaceProfileCmdPaletteError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting profile command palette replacement transaction")?;
    ensure_profile_exists(&mut transaction, command.profile_id).await?;
    let profile_id = *command.profile_id.as_ref();
    ensure_action_references_exist(&mut transaction, &command.graph).await?;
    delete_profile_cmd_palette(&mut transaction, profile_id).await?;
    let stored_menu_ids = insert_menus(&mut transaction, profile_id, &command.graph).await?;
    insert_entries(
        &mut transaction,
        profile_id,
        &command.graph,
        &stored_menu_ids,
    )
    .await?;
    set_root_menu(
        &mut transaction,
        profile_id,
        stored_menu_id(&stored_menu_ids, command.graph.root_menu_id())?,
    )
    .await?;
    transaction
        .commit()
        .await
        .context("committing profile command palette replacement transaction")?;
    Ok(())
}

async fn ensure_profile_exists(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: ProfileId,
) -> Result<(), ReplaceProfileCmdPaletteError> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM profile WHERE profile_id = ?1) AS `exists!: bool`",
        profile_id.as_ref(),
    )
    .fetch_one(&mut **transaction)
    .await
    .context("resolving profile command palette")?;
    if !exists {
        return Err(ReplaceProfileCmdPaletteError::ProfileNotFound(profile_id));
    }
    Ok(())
}

async fn ensure_action_references_exist(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    graph: &CmdPaletteMenuGraph,
) -> Result<(), ReplaceProfileCmdPaletteError> {
    let referenced_action_ids = graph
        .menus()
        .iter()
        .flat_map(mimux_models::CmdPaletteMenu::entries)
        .filter_map(|target| match target {
            CmdPaletteMenuTarget::Action(TerminalActionTarget::Custom(action_id)) => {
                Some(*action_id)
            }
            CmdPaletteMenuTarget::Action(TerminalActionTarget::BuiltIn(_))
            | CmdPaletteMenuTarget::Menu(_) => None,
        });
    if let Some(cmd_palette_action_id) =
        find_missing_cmd_palette_action(transaction, referenced_action_ids).await?
    {
        return Err(ReplaceProfileCmdPaletteError::CmdPaletteActionNotFound(
            cmd_palette_action_id,
        ));
    }
    Ok(())
}

async fn delete_profile_cmd_palette(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
) -> anyhow::Result<()> {
    sqlx::query!(
        "DELETE FROM cmd_palette_menu_entry WHERE profile_id = ?1",
        profile_id,
    )
    .execute(&mut **transaction)
    .await
    .context("deleting replaced profile command palette entries")?;
    sqlx::query!(
        "DELETE FROM cmd_palette_menu WHERE profile_id = ?1",
        profile_id
    )
    .execute(&mut **transaction)
    .await
    .context("deleting replaced profile command palette menus")?;
    Ok(())
}

async fn insert_menus(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
    graph: &CmdPaletteMenuGraph,
) -> anyhow::Result<HashMap<CmdPaletteMenuId, CmdPaletteMenuId>> {
    let mut stored_menu_ids = HashMap::with_capacity(graph.menus().len());
    for menu in graph.menus() {
        let cmd_palette_menu_id = sqlx::query_scalar!(
            r#"
            INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id)
            VALUES (?1, ?2, ?3)
            RETURNING cmd_palette_menu_id AS "cmd_palette_menu_id!: i64"
            "#,
            profile_id,
            menu.label().as_ref(),
            menu.icon().as_ref(),
        )
        .fetch_one(&mut **transaction)
        .await
        .context("inserting profile command palette menu")?;
        let cmd_palette_menu_id = CmdPaletteMenuId::try_new(cmd_palette_menu_id)
            .context("validating created command palette menu identity")?;
        stored_menu_ids.insert(menu.id(), cmd_palette_menu_id);
    }
    Ok(stored_menu_ids)
}

async fn insert_entries(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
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
                    profile_id,
                    cmd_palette_menu_id,
                    position,
                    cmd_palette_action_id,
                    built_in_action,
                    child_cmd_palette_menu_id
                )
                VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                "#,
                profile_id,
                cmd_palette_menu_id.as_ref(),
                position,
                stored_target.cmd_palette_action_id,
                stored_target.built_in_action,
                stored_target.child_cmd_palette_menu_id,
            )
            .execute(&mut **transaction)
            .await
            .context("inserting profile command palette menu entry")?;
        }
    }
    Ok(())
}

struct StoredMenuEntryTarget {
    cmd_palette_action_id: Option<i64>,
    built_in_action: Option<&'static str>,
    child_cmd_palette_menu_id: Option<i64>,
}

fn stored_entry_target(
    target: &CmdPaletteMenuTarget,
    stored_menu_ids: &HashMap<CmdPaletteMenuId, CmdPaletteMenuId>,
) -> anyhow::Result<StoredMenuEntryTarget> {
    let target = match target {
        CmdPaletteMenuTarget::Action(action) => {
            let action = terminal_action_target_storage(*action);
            StoredMenuEntryTarget {
                cmd_palette_action_id: action.cmd_palette_action_id,
                built_in_action: action.built_in_action,
                child_cmd_palette_menu_id: None,
            }
        }
        CmdPaletteMenuTarget::Menu(child_cmd_palette_menu_id) => StoredMenuEntryTarget {
            cmd_palette_action_id: None,
            built_in_action: None,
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

async fn set_root_menu(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
    root_cmd_palette_menu_id: CmdPaletteMenuId,
) -> anyhow::Result<()> {
    sqlx::query!(
        r#"
        INSERT INTO profile_cmd_palette (profile_id, cmd_palette_menu_id)
        VALUES (?1, ?2)
        "#,
        profile_id,
        root_cmd_palette_menu_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("setting replacement profile command palette root")?;
    Ok(())
}
