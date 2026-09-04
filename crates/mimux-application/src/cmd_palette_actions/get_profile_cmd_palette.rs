use std::collections::HashMap;

use anyhow::Context;
use mimux_models::{
    CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId,
    CmdPaletteMenuTarget, ProfileId,
};
use sqlx::Acquire as _;
use thiserror::Error;

use super::decode_terminal_action_target;

#[derive(Debug)]
pub struct GetProfileCmdPalette {
    pub profile_id: ProfileId,
}

#[derive(Debug, Error)]
pub enum GetProfileCmdPaletteError {
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

struct CmdPaletteMenuBuilder {
    id: CmdPaletteMenuId,
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
    entries: Vec<CmdPaletteMenuTarget>,
}

impl CmdPaletteMenuBuilder {
    fn into_menu(self) -> CmdPaletteMenu {
        CmdPaletteMenu::new(self.id, self.label, self.icon, self.entries)
    }
}

#[cqrsy::query]
pub async fn execute(
    query: GetProfileCmdPalette,
    connection: &mut sqlx::SqliteConnection,
) -> Result<CmdPaletteMenuGraph, GetProfileCmdPaletteError> {
    let mut transaction = connection
        .begin()
        .await
        .context("starting profile command palette read transaction")?;
    let graph = load_profile_cmd_palette(&mut transaction, query.profile_id)
        .await?
        .ok_or(GetProfileCmdPaletteError::ProfileNotFound(query.profile_id))?;
    transaction
        .commit()
        .await
        .context("committing profile command palette read transaction")?;
    Ok(graph)
}

pub(super) async fn load_profile_cmd_palette(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: ProfileId,
) -> anyhow::Result<Option<CmdPaletteMenuGraph>> {
    let Some(root_cmd_palette_menu_id) = sqlx::query_scalar!(
        r#"
        SELECT profile_cmd_palette.cmd_palette_menu_id AS "root_cmd_palette_menu_id?"
        FROM profile
        LEFT JOIN profile_cmd_palette
          ON profile_cmd_palette.profile_id = profile.profile_id
        WHERE profile.profile_id = ?1
        "#,
        profile_id.as_ref(),
    )
    .fetch_optional(&mut **transaction)
    .await
    .context("resolving profile command palette")?
    else {
        return Ok(None);
    };
    let root_cmd_palette_menu_id =
        root_cmd_palette_menu_id.context("stored profile has no root command palette menu")?;
    let mut menus = load_menu_builders(transaction, profile_id).await?;
    let menu_indices = menus
        .iter()
        .enumerate()
        .map(|(index, menu)| (*menu.id.as_ref(), index))
        .collect();
    append_menu_entries(transaction, profile_id, &menu_indices, &mut menus).await?;

    let menus = menus
        .into_iter()
        .map(CmdPaletteMenuBuilder::into_menu)
        .collect();
    let root_menu_id = CmdPaletteMenuId::try_new(root_cmd_palette_menu_id)
        .context("validating stored root command palette menu identity")?;
    CmdPaletteMenuGraph::try_new(root_menu_id, menus)
        .context("validating stored profile command palette graph")
        .map(Some)
}

async fn load_menu_builders(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: ProfileId,
) -> anyhow::Result<Vec<CmdPaletteMenuBuilder>> {
    let rows = sqlx::query!(
        r#"
        SELECT
            cmd_palette_menu_id AS "cmd_palette_menu_id!",
            display_name AS "display_name!",
            icon_id AS "icon_id!"
        FROM cmd_palette_menu
        WHERE profile_id = ?1
        ORDER BY cmd_palette_menu_id
        "#,
        profile_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading profile command palette menus")?;
    rows.into_iter()
        .map(|row| {
            Ok(CmdPaletteMenuBuilder {
                id: CmdPaletteMenuId::try_new(row.cmd_palette_menu_id)
                    .context("validating stored command palette menu identity")?,
                label: CmdPaletteItemLabel::try_new(row.display_name)
                    .context("validating stored command palette menu label")?,
                icon: CmdPaletteIcon::try_new(row.icon_id)
                    .context("validating stored command palette menu icon")?,
                entries: Vec::new(),
            })
        })
        .collect()
}

async fn append_menu_entries(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: ProfileId,
    menu_indices: &HashMap<i64, usize>,
    menus: &mut [CmdPaletteMenuBuilder],
) -> anyhow::Result<()> {
    let rows = sqlx::query!(
        r#"
        SELECT
            cmd_palette_menu_id AS "cmd_palette_menu_id!",
            position AS "position!",
            cmd_palette_action_id,
            built_in_action,
            child_cmd_palette_menu_id
        FROM cmd_palette_menu_entry
        WHERE profile_id = ?1
        ORDER BY cmd_palette_menu_id, position
        "#,
        profile_id.as_ref(),
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading profile command palette menu entries")?;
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
            row.cmd_palette_action_id,
            row.built_in_action.as_deref(),
            row.child_cmd_palette_menu_id,
        )?);
    }
    Ok(())
}

fn decode_menu_target(
    parent_menu_id: i64,
    cmd_palette_action_id: Option<i64>,
    built_in_action: Option<&str>,
    child_cmd_palette_menu_id: Option<i64>,
) -> anyhow::Result<CmdPaletteMenuTarget> {
    match (
        cmd_palette_action_id,
        built_in_action,
        child_cmd_palette_menu_id,
    ) {
        (cmd_palette_action_id, built_in_action, None) => Ok(CmdPaletteMenuTarget::Action(
            decode_terminal_action_target(cmd_palette_action_id, built_in_action)?,
        )),
        (None, None, Some(cmd_palette_menu_id)) => Ok(CmdPaletteMenuTarget::Menu(
            CmdPaletteMenuId::try_new(cmd_palette_menu_id)
                .context("validating stored child command palette menu reference")?,
        )),
        _ => anyhow::bail!(
            "stored command palette menu entry for menu {parent_menu_id} has incomplete targets"
        ),
    }
}
