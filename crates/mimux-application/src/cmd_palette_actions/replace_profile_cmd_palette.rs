use std::collections::{HashMap, HashSet};

use anyhow::Context;
use mimux_models::{
    CmdPaletteActionId, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget,
    ProfileCmdPalette, ProfileName,
};
use thiserror::Error;

use super::persistence::load_profile_cmd_palette;
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct ReplaceProfileCmdPalette {
    pub profile_name: ProfileName,
    pub graph: CmdPaletteMenuGraph,
}

#[derive(Debug, Error)]
pub enum ReplaceProfileCmdPaletteError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileName),
    #[error("command palette action not found: {0}")]
    CmdPaletteActionNotFound(CmdPaletteActionId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::command]
pub async fn execute(
    command: ReplaceProfileCmdPalette,
    database: &impl AppDbStore,
) -> Result<ProfileCmdPalette, ReplaceProfileCmdPaletteError> {
    let mut transaction = database
        .begin_write()
        .await
        .context("starting profile command palette replacement transaction")?;
    let profile_id = resolve_profile_id(&mut transaction, &command.profile_name).await?;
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
    let profile_cmd_palette = load_profile_cmd_palette(&mut transaction, &command.profile_name)
        .await?
        .context("replaced profile command palette is missing")?;
    transaction
        .commit()
        .await
        .context("committing profile command palette replacement transaction")?;
    Ok(profile_cmd_palette)
}

async fn resolve_profile_id(
    connection: &mut sqlx::SqliteConnection,
    profile_name: &ProfileName,
) -> Result<i64, ReplaceProfileCmdPaletteError> {
    sqlx::query_scalar!(
        "SELECT profile_id FROM profile WHERE name = ?1",
        profile_name.as_str(),
    )
    .fetch_optional(connection)
    .await
    .context("resolving profile for command palette replacement")?
    .ok_or_else(|| ReplaceProfileCmdPaletteError::ProfileNotFound(profile_name.clone()))
}

async fn ensure_action_references_exist(
    connection: &mut sqlx::SqliteConnection,
    graph: &CmdPaletteMenuGraph,
) -> Result<(), ReplaceProfileCmdPaletteError> {
    let stored_action_ids: HashSet<CmdPaletteActionId> = sqlx::query_scalar!(
        "SELECT cmd_palette_action_id AS `cmd_palette_action_id!` FROM cmd_palette_action"
    )
    .fetch_all(connection)
    .await
    .context("reading command palette action identities")?
    .into_iter()
    .map(CmdPaletteActionId::try_new)
    .collect::<Result<_, _>>()
    .context("validating stored command palette action identities")?;
    if let Some(cmd_palette_action_id) = graph
        .menus()
        .iter()
        .flat_map(mimux_models::CmdPaletteMenu::entries)
        .find_map(|target| match target {
            CmdPaletteMenuTarget::CmdPaletteAction(cmd_palette_action_id)
                if !stored_action_ids.contains(cmd_palette_action_id) =>
            {
                Some(*cmd_palette_action_id)
            }
            CmdPaletteMenuTarget::CmdPaletteAction(_)
            | CmdPaletteMenuTarget::BuiltIn(_)
            | CmdPaletteMenuTarget::Menu(_) => None,
        })
    {
        return Err(ReplaceProfileCmdPaletteError::CmdPaletteActionNotFound(
            cmd_palette_action_id,
        ));
    }
    Ok(())
}

async fn delete_profile_cmd_palette(
    connection: &mut sqlx::SqliteConnection,
    profile_id: i64,
) -> anyhow::Result<()> {
    sqlx::query!(
        "DELETE FROM cmd_palette_menu_entry WHERE profile_id = ?1",
        profile_id,
    )
    .execute(&mut *connection)
    .await
    .context("deleting replaced profile command palette entries")?;
    sqlx::query!(
        "DELETE FROM cmd_palette_menu WHERE profile_id = ?1",
        profile_id
    )
    .execute(connection)
    .await
    .context("deleting replaced profile command palette menus")?;
    Ok(())
}

async fn insert_menus(
    connection: &mut sqlx::SqliteConnection,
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
        .fetch_one(&mut *connection)
        .await
        .context("inserting profile command palette menu")?;
        let cmd_palette_menu_id = CmdPaletteMenuId::try_new(cmd_palette_menu_id)
            .context("validating created command palette menu identity")?;
        stored_menu_ids.insert(menu.id(), cmd_palette_menu_id);
    }
    Ok(stored_menu_ids)
}

async fn insert_entries(
    connection: &mut sqlx::SqliteConnection,
    profile_id: i64,
    graph: &CmdPaletteMenuGraph,
    stored_menu_ids: &HashMap<CmdPaletteMenuId, CmdPaletteMenuId>,
) -> anyhow::Result<()> {
    for menu in graph.menus() {
        let cmd_palette_menu_id = stored_menu_id(stored_menu_ids, menu.id())?;
        for (position, target) in menu.entries().iter().enumerate() {
            let position =
                i64::try_from(position).context("positioning command palette menu entry")?;
            let (cmd_palette_action_id, built_in_action, child_cmd_palette_menu_id) = match target {
                CmdPaletteMenuTarget::CmdPaletteAction(cmd_palette_action_id) => {
                    (Some(*cmd_palette_action_id.as_ref()), None, None)
                }
                CmdPaletteMenuTarget::BuiltIn(built_in_action) => {
                    (None, Some(built_in_action.as_str()), None)
                }
                CmdPaletteMenuTarget::Menu(child_cmd_palette_menu_id) => (
                    None,
                    None,
                    Some(*stored_menu_id(stored_menu_ids, *child_cmd_palette_menu_id)?.as_ref()),
                ),
            };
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
                cmd_palette_action_id,
                built_in_action,
                child_cmd_palette_menu_id,
            )
            .execute(&mut *connection)
            .await
            .context("inserting profile command palette menu entry")?;
        }
    }
    Ok(())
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
    connection: &mut sqlx::SqliteConnection,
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
    .execute(connection)
    .await
    .context("setting replacement profile command palette root")?;
    Ok(())
}
