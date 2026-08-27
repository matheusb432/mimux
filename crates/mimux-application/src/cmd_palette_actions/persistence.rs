use std::{collections::HashMap, str::FromStr};

use anyhow::Context;
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionDefinition,
    CmdPaletteActionId, CmdPaletteActionKind, CmdPaletteActionText, CmdPaletteBuiltInAction,
    CmdPaletteIcon, CmdPaletteItemLabel, CmdPaletteKeypress, CmdPaletteKeypressKey,
    CmdPaletteKeypressModifier, CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId,
    CmdPaletteMenuTarget, ProfileCmdPalette, ProfileName,
};

pub(super) struct CmdPaletteActionStorage<'action> {
    pub(super) kind: CmdPaletteActionKind,
    pub(super) keypress_key: Option<&'action str>,
    pub(super) keypress_modifier: Option<&'static str>,
    pub(super) terminal_text: Option<&'action str>,
}

struct StoredCmdPaletteAction {
    cmd_palette_action_id: i64,
    cmd_palette_action_kind: String,
    display_name: String,
    icon_id: String,
    keypress_key: Option<String>,
    keypress_modifier: Option<String>,
    terminal_text: Option<String>,
}

struct StoredProfileCmdPalette {
    profile_id: i64,
    root_cmd_palette_menu_id: Option<i64>,
}

struct StoredCmdPaletteMenu {
    cmd_palette_menu_id: i64,
    display_name: String,
    icon_id: String,
}

struct StoredCmdPaletteMenuEntry {
    cmd_palette_menu_id: i64,
    position: i64,
    cmd_palette_action_id: Option<i64>,
    built_in_action: Option<String>,
    child_cmd_palette_menu_id: Option<i64>,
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

pub(super) fn action_storage(
    definition: &CmdPaletteActionDefinition,
) -> CmdPaletteActionStorage<'_> {
    match definition {
        CmdPaletteActionDefinition::Keypress(keypress) => CmdPaletteActionStorage {
            kind: CmdPaletteActionKind::Keypress,
            keypress_key: Some(keypress.key().as_ref()),
            keypress_modifier: keypress.modifier().map(CmdPaletteKeypressModifier::as_str),
            terminal_text: None,
        },
        CmdPaletteActionDefinition::Text(text) => CmdPaletteActionStorage {
            kind: CmdPaletteActionKind::Text,
            keypress_key: None,
            keypress_modifier: None,
            terminal_text: Some(text.as_ref()),
        },
    }
}

pub(super) async fn load_cmd_palette_actions(
    pool: &sqlx::SqlitePool,
) -> anyhow::Result<Vec<CmdPaletteAction>> {
    let rows = sqlx::query_as!(
        StoredCmdPaletteAction,
        r#"
        SELECT
            cmd_palette_action_id AS "cmd_palette_action_id!",
            cmd_palette_action_kind AS "cmd_palette_action_kind!",
            display_name AS "display_name!",
            icon_id AS "icon_id!",
            keypress_key,
            keypress_modifier,
            terminal_text
        FROM cmd_palette_action
        ORDER BY display_name COLLATE NOCASE, cmd_palette_action_id
        "#,
    )
    .fetch_all(pool)
    .await
    .context("reading command palette actions")?;

    rows.into_iter().map(decode_cmd_palette_action).collect()
}

fn decode_cmd_palette_action(stored: StoredCmdPaletteAction) -> anyhow::Result<CmdPaletteAction> {
    let id = CmdPaletteActionId::try_new(stored.cmd_palette_action_id)
        .context("validating stored command palette action identity")?;
    let label = CmdPaletteItemLabel::try_new(stored.display_name)
        .context("validating stored command palette action label")?;
    let icon = CmdPaletteIcon::try_new(stored.icon_id)
        .context("validating stored command palette action icon")?;
    let kind = CmdPaletteActionKind::from_str(&stored.cmd_palette_action_kind)
        .context("validating stored command palette action kind")?;
    let definition = match (
        kind,
        stored.keypress_key,
        stored.keypress_modifier,
        stored.terminal_text,
    ) {
        (CmdPaletteActionKind::Keypress, Some(key), modifier, None) => {
            let key = CmdPaletteKeypressKey::try_new(key)
                .context("validating stored command palette action key")?;
            let modifier = modifier
                .map(|value| CmdPaletteKeypressModifier::from_str(&value))
                .transpose()
                .context("validating stored command palette action modifier")?;
            CmdPaletteActionDefinition::Keypress(
                CmdPaletteKeypress::try_new(key, modifier)
                    .context("validating stored command palette action keypress")?,
            )
        }
        (CmdPaletteActionKind::Text, None, None, Some(text)) => CmdPaletteActionDefinition::Text(
            CmdPaletteActionText::try_new(text)
                .context("validating stored command palette action text")?,
        ),
        _ => anyhow::bail!(
            "stored command palette action {} has incomplete fields",
            stored.cmd_palette_action_id
        ),
    };

    Ok(CmdPaletteAction::new(
        id,
        CmdPaletteActionConfiguration::new(label, icon, definition),
    ))
}

pub(super) async fn load_profile_cmd_palette(
    connection: &mut sqlx::SqliteConnection,
    profile_name: &ProfileName,
) -> anyhow::Result<Option<ProfileCmdPalette>> {
    let Some(profile) = load_stored_profile_cmd_palette(connection, profile_name).await? else {
        return Ok(None);
    };
    let root_cmd_palette_menu_id = profile
        .root_cmd_palette_menu_id
        .context("stored profile has no root command palette menu")?;
    let actions = load_profile_cmd_palette_actions(connection, profile.profile_id).await?;
    let mut menus = load_cmd_palette_menu_builders(connection, profile.profile_id).await?;
    let menu_indices = menus
        .iter()
        .enumerate()
        .map(|(index, menu)| (*menu.id.as_ref(), index))
        .collect();
    append_cmd_palette_menu_entries(connection, profile.profile_id, &menu_indices, &mut menus)
        .await?;

    let menus = menus
        .into_iter()
        .map(CmdPaletteMenuBuilder::into_menu)
        .collect();
    let root_menu_id = CmdPaletteMenuId::try_new(root_cmd_palette_menu_id)
        .context("validating stored root command palette menu identity")?;
    let graph = CmdPaletteMenuGraph::try_new(root_menu_id, menus)
        .context("validating stored profile command palette graph")?;
    let cmd_palette = ProfileCmdPalette::try_new(profile_name.clone(), graph, actions)
        .context("validating expanded profile command palette")?;
    Ok(Some(cmd_palette))
}

async fn load_profile_cmd_palette_actions(
    connection: &mut sqlx::SqliteConnection,
    profile_id: i64,
) -> anyhow::Result<Vec<CmdPaletteAction>> {
    let rows = sqlx::query_as!(
        StoredCmdPaletteAction,
        r#"
        SELECT DISTINCT
            cmd_palette_action.cmd_palette_action_id AS "cmd_palette_action_id!",
            cmd_palette_action.cmd_palette_action_kind AS "cmd_palette_action_kind!",
            cmd_palette_action.display_name AS "display_name!",
            cmd_palette_action.icon_id AS "icon_id!",
            cmd_palette_action.keypress_key,
            cmd_palette_action.keypress_modifier,
            cmd_palette_action.terminal_text
        FROM cmd_palette_menu_entry
        JOIN cmd_palette_action
          ON cmd_palette_action.cmd_palette_action_id = cmd_palette_menu_entry.cmd_palette_action_id
        WHERE cmd_palette_menu_entry.profile_id = ?1
        ORDER BY cmd_palette_action.cmd_palette_action_id
        "#,
        profile_id,
    )
    .fetch_all(connection)
    .await
    .context("reading expanded profile command palette actions")?;

    rows.into_iter().map(decode_cmd_palette_action).collect()
}

async fn load_stored_profile_cmd_palette(
    connection: &mut sqlx::SqliteConnection,
    profile_name: &ProfileName,
) -> anyhow::Result<Option<StoredProfileCmdPalette>> {
    sqlx::query_as!(
        StoredProfileCmdPalette,
        r#"
        SELECT
            profile.profile_id AS "profile_id!",
            profile_cmd_palette.cmd_palette_menu_id AS "root_cmd_palette_menu_id?"
        FROM profile
        LEFT JOIN profile_cmd_palette
          ON profile_cmd_palette.profile_id = profile.profile_id
        WHERE profile.name = ?1
        "#,
        profile_name.as_str(),
    )
    .fetch_optional(&mut *connection)
    .await
    .context("resolving profile command palette")
}

async fn load_cmd_palette_menu_builders(
    connection: &mut sqlx::SqliteConnection,
    profile_id: i64,
) -> anyhow::Result<Vec<CmdPaletteMenuBuilder>> {
    let rows = sqlx::query_as!(
        StoredCmdPaletteMenu,
        r#"
        SELECT
            cmd_palette_menu_id AS "cmd_palette_menu_id!",
            display_name AS "display_name!",
            icon_id AS "icon_id!"
        FROM cmd_palette_menu
        WHERE profile_id = ?1
        ORDER BY cmd_palette_menu_id
        "#,
        profile_id,
    )
    .fetch_all(&mut *connection)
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

async fn append_cmd_palette_menu_entries(
    connection: &mut sqlx::SqliteConnection,
    profile_id: i64,
    menu_indices: &HashMap<i64, usize>,
    menus: &mut [CmdPaletteMenuBuilder],
) -> anyhow::Result<()> {
    let rows = sqlx::query_as!(
        StoredCmdPaletteMenuEntry,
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
        profile_id,
    )
    .fetch_all(&mut *connection)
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
        entries.push(decode_cmd_palette_menu_target(&row)?);
    }
    Ok(())
}

fn decode_cmd_palette_menu_target(
    row: &StoredCmdPaletteMenuEntry,
) -> anyhow::Result<CmdPaletteMenuTarget> {
    match (
        row.cmd_palette_action_id,
        row.built_in_action.as_deref(),
        row.child_cmd_palette_menu_id,
    ) {
        (Some(cmd_palette_action_id), None, None) => Ok(CmdPaletteMenuTarget::CmdPaletteAction(
            CmdPaletteActionId::try_new(cmd_palette_action_id)
                .context("validating stored command palette action reference")?,
        )),
        (None, Some(built_in_action), None) => Ok(CmdPaletteMenuTarget::BuiltIn(
            CmdPaletteBuiltInAction::from_str(built_in_action)
                .context("validating stored built-in command palette action")?,
        )),
        (None, None, Some(cmd_palette_menu_id)) => Ok(CmdPaletteMenuTarget::Menu(
            CmdPaletteMenuId::try_new(cmd_palette_menu_id)
                .context("validating stored child command palette menu reference")?,
        )),
        _ => anyhow::bail!(
            "stored command palette menu entry for menu {} has incomplete targets",
            row.cmd_palette_menu_id
        ),
    }
}

pub(crate) async fn insert_default_profile_cmd_palette(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    profile_id: i64,
) -> anyhow::Result<()> {
    let cmd_palette_menu_id = sqlx::query_scalar!(
        r#"
        INSERT INTO cmd_palette_menu (profile_id, display_name, icon_id)
        VALUES (?1, 'Main', 'circle-dot')
        RETURNING cmd_palette_menu_id AS "cmd_palette_menu_id!: i64"
        "#,
        profile_id,
    )
    .fetch_one(&mut **transaction)
    .await
    .context("creating default profile command palette menu")?;
    sqlx::query!(
        r#"
        INSERT INTO profile_cmd_palette (profile_id, cmd_palette_menu_id)
        VALUES (?1, ?2)
        "#,
        profile_id,
        cmd_palette_menu_id,
    )
    .execute(&mut **transaction)
    .await
    .context("setting default profile command palette menu")?;
    for (position, built_in_action) in CmdPaletteBuiltInAction::PROFILE_DEFAULTS
        .into_iter()
        .enumerate()
    {
        let position =
            i64::try_from(position).context("positioning default command palette action")?;
        sqlx::query!(
            r#"
            INSERT INTO cmd_palette_menu_entry (
                profile_id,
                cmd_palette_menu_id,
                position,
                built_in_action
            )
            VALUES (?1, ?2, ?3, ?4)
            "#,
            profile_id,
            cmd_palette_menu_id,
            position,
            built_in_action.as_str(),
        )
        .execute(&mut **transaction)
        .await
        .context("adding default profile command palette action")?;
    }
    Ok(())
}
