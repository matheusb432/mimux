use std::collections::{HashMap, HashSet};

use anyhow::Context as _;
use mimux_models::{
    CmdPaletteActionId, CmdPaletteActionPlacement, CmdPaletteMenu, CmdPaletteMenuGraph,
    CmdPaletteMenuId, CmdPaletteMenuTarget, ProfileId, ProfileKeybarConfiguration,
    TerminalActionTarget,
};
use thiserror::Error;

use super::{
    get_profile_cmd_palette::load_profile_cmd_palette, get_profile_keybar::load_profile_keybar,
};
use crate::database;

#[derive(Debug)]
pub struct ReplaceCmdPaletteActionPlacements {
    pub cmd_palette_action_id: CmdPaletteActionId,
    pub placements: Vec<CmdPaletteActionPlacement>,
}

#[derive(Debug, Error)]
pub enum ReplaceCmdPaletteActionPlacementsError {
    #[error("command palette action not found: {0}")]
    ActionNotFound(CmdPaletteActionId),
    #[error("profile not found: {0}")]
    ProfileNotFound(ProfileId),
    #[error("command palette action placements are invalid for profile {profile_id}")]
    InvalidConfiguration {
        profile_id: ProfileId,
        #[source]
        source: anyhow::Error,
    },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

struct ProfileTerminalConfiguration {
    profile_id: ProfileId,
    command_palette: CmdPaletteMenuGraph,
    keybar: ProfileKeybarConfiguration,
}

struct ProfilePlacementChanges {
    profile_id: ProfileId,
    changes: Vec<PlacementChange>,
}

#[derive(Clone, Copy)]
enum PlacementChange {
    RemoveCommandPalette {
        menu_id: CmdPaletteMenuId,
        position: usize,
    },
    AppendCommandPalette {
        menu_id: CmdPaletteMenuId,
        position: usize,
    },
    RemoveKeybar {
        position: usize,
    },
    AppendKeybar {
        position: usize,
    },
}

#[cqrsy::command]
pub async fn execute(
    command: ReplaceCmdPaletteActionPlacements,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), ReplaceCmdPaletteActionPlacementsError> {
    let mut transaction = database::begin_write(connection)
        .await
        .context("starting command palette action placement replacement transaction")?;
    ensure_action_exists(&mut transaction, command.cmd_palette_action_id).await?;
    let profiles = load_profile_terminal_configurations(&mut transaction).await?;
    let desired = validate_placements(&profiles, command.placements)?;
    let changes = plan_placement_changes(command.cmd_palette_action_id, &profiles, &desired)?;
    apply_placement_changes(&mut transaction, command.cmd_palette_action_id, &changes).await?;
    transaction
        .commit()
        .await
        .context("committing command palette action placement replacement transaction")?;
    Ok(())
}

async fn ensure_action_exists(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
) -> Result<(), ReplaceCmdPaletteActionPlacementsError> {
    let exists = sqlx::query_scalar!(
        "SELECT EXISTS(SELECT 1 FROM cmd_palette_action WHERE cmd_palette_action_id = ?1) AS `exists!: bool`",
        action_id.as_ref(),
    )
    .fetch_one(&mut **transaction)
    .await
    .context("resolving replaced command palette action placements")?;
    if !exists {
        return Err(ReplaceCmdPaletteActionPlacementsError::ActionNotFound(
            action_id,
        ));
    }
    Ok(())
}

async fn load_profile_terminal_configurations(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
) -> anyhow::Result<Vec<ProfileTerminalConfiguration>> {
    let rows = sqlx::query!(
        "SELECT profile_id AS `profile_id!` FROM profile ORDER BY position, profile_id"
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading profiles for command palette action placements")?;
    let mut profiles = Vec::with_capacity(rows.len());
    for row in rows {
        let profile_id =
            ProfileId::try_new(row.profile_id).context("validating stored profile identity")?;
        let command_palette = load_profile_cmd_palette(transaction, profile_id)
            .await?
            .context("stored profile has no command palette")?;
        let keybar = load_profile_keybar(transaction, profile_id)
            .await?
            .context("stored profile has no keybar")?;
        profiles.push(ProfileTerminalConfiguration {
            profile_id,
            command_palette,
            keybar,
        });
    }
    Ok(profiles)
}

fn validate_placements(
    profiles: &[ProfileTerminalConfiguration],
    placements: Vec<CmdPaletteActionPlacement>,
) -> Result<HashMap<ProfileId, CmdPaletteActionPlacement>, ReplaceCmdPaletteActionPlacementsError> {
    let profile_ids = profiles
        .iter()
        .map(|profile| profile.profile_id)
        .collect::<HashSet<_>>();
    let mut desired = HashMap::with_capacity(placements.len());
    for placement in placements {
        let profile_id = placement.profile_id();
        if !profile_ids.contains(&profile_id) {
            return Err(ReplaceCmdPaletteActionPlacementsError::ProfileNotFound(
                profile_id,
            ));
        }
        if desired.insert(profile_id, placement).is_some() {
            return Err(
                ReplaceCmdPaletteActionPlacementsError::InvalidConfiguration {
                    profile_id,
                    source: anyhow::anyhow!("profile appears more than once"),
                },
            );
        }
    }
    Ok(desired)
}

fn plan_placement_changes(
    action_id: CmdPaletteActionId,
    profiles: &[ProfileTerminalConfiguration],
    desired: &HashMap<ProfileId, CmdPaletteActionPlacement>,
) -> Result<Vec<ProfilePlacementChanges>, ReplaceCmdPaletteActionPlacementsError> {
    profiles
        .iter()
        .map(|profile| {
            plan_profile_placement_changes(action_id, profile, desired.get(&profile.profile_id))
                .map_err(
                    |source| ReplaceCmdPaletteActionPlacementsError::InvalidConfiguration {
                        profile_id: profile.profile_id,
                        source,
                    },
                )
        })
        .collect()
}

fn plan_profile_placement_changes(
    action_id: CmdPaletteActionId,
    profile: &ProfileTerminalConfiguration,
    desired: Option<&CmdPaletteActionPlacement>,
) -> anyhow::Result<ProfilePlacementChanges> {
    let desired_menu_ids = desired
        .map(CmdPaletteActionPlacement::command_palette_menu_ids)
        .unwrap_or_default();
    let mut changes = plan_command_palette_placement_changes(
        action_id,
        &profile.command_palette,
        desired_menu_ids,
    )?;
    if let Some(change) = plan_keybar_placement_change(
        action_id,
        &profile.keybar,
        desired.is_some_and(CmdPaletteActionPlacement::keybar),
    )? {
        changes.push(change);
    }
    Ok(ProfilePlacementChanges {
        profile_id: profile.profile_id,
        changes,
    })
}

fn plan_command_palette_placement_changes(
    action_id: CmdPaletteActionId,
    graph: &CmdPaletteMenuGraph,
    desired_menu_ids: &[CmdPaletteMenuId],
) -> anyhow::Result<Vec<PlacementChange>> {
    let available_menu_ids = graph
        .menus()
        .iter()
        .map(CmdPaletteMenu::id)
        .collect::<HashSet<_>>();
    if let Some(menu_id) = desired_menu_ids
        .iter()
        .find(|menu_id| !available_menu_ids.contains(menu_id))
    {
        anyhow::bail!("command palette menu was not found: {menu_id}");
    }

    let action_target = CmdPaletteMenuTarget::Action(TerminalActionTarget::Custom(action_id));
    let mut changes = Vec::new();
    let mut resulting_menus = Vec::with_capacity(graph.menus().len());
    for menu in graph.menus() {
        let existing_position = menu
            .entries()
            .iter()
            .position(|target| *target == action_target);
        let desired = desired_menu_ids.contains(&menu.id());
        let (resulting_entries, change) = match (existing_position, desired) {
            (Some(position), false) => (
                menu.entries()
                    .iter()
                    .copied()
                    .filter(|target| *target != action_target)
                    .collect(),
                Some(PlacementChange::RemoveCommandPalette {
                    menu_id: menu.id(),
                    position,
                }),
            ),
            (None, true) => {
                let mut entries = menu.entries().to_vec();
                let position = entries.len();
                entries.push(action_target);
                (
                    entries,
                    Some(PlacementChange::AppendCommandPalette {
                        menu_id: menu.id(),
                        position,
                    }),
                )
            }
            (Some(_), true) | (None, false) => (menu.entries().to_vec(), None),
        };
        if let Some(change) = change {
            changes.push(change);
        }
        resulting_menus.push(CmdPaletteMenu::new(
            menu.id(),
            menu.label().clone(),
            menu.icon().clone(),
            resulting_entries,
        ));
    }
    CmdPaletteMenuGraph::try_new(graph.root_menu_id(), resulting_menus)
        .context("validating resulting profile command palette")?;
    Ok(changes)
}

fn plan_keybar_placement_change(
    action_id: CmdPaletteActionId,
    configuration: &ProfileKeybarConfiguration,
    desired: bool,
) -> anyhow::Result<Option<PlacementChange>> {
    let action_target = TerminalActionTarget::Custom(action_id);
    let existing_position = configuration
        .placements()
        .iter()
        .position(|target| *target == action_target);
    let (resulting_placements, change) = match (existing_position, desired) {
        (Some(position), false) => (
            configuration
                .placements()
                .iter()
                .copied()
                .filter(|target| *target != action_target)
                .collect(),
            Some(PlacementChange::RemoveKeybar { position }),
        ),
        (None, true) => {
            let mut placements = configuration.placements().to_vec();
            let position = placements.len();
            placements.push(action_target);
            (placements, Some(PlacementChange::AppendKeybar { position }))
        }
        (Some(_), true) | (None, false) => (configuration.placements().to_vec(), None),
    };
    ProfileKeybarConfiguration::try_new(resulting_placements)
        .context("validating resulting profile keybar")?;
    Ok(change)
}

async fn apply_placement_changes(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
    profiles: &[ProfilePlacementChanges],
) -> anyhow::Result<()> {
    for profile in profiles {
        for change in &profile.changes {
            match *change {
                PlacementChange::RemoveCommandPalette { menu_id, position } => {
                    remove_palette_placement(transaction, action_id, menu_id, position).await?;
                }
                PlacementChange::AppendCommandPalette { menu_id, position } => {
                    append_palette_placement(
                        transaction,
                        action_id,
                        profile.profile_id,
                        menu_id,
                        position,
                    )
                    .await?;
                }
                PlacementChange::RemoveKeybar { position } => {
                    remove_keybar_placement(transaction, action_id, profile.profile_id, position)
                        .await?;
                }
                PlacementChange::AppendKeybar { position } => {
                    append_keybar_placement(transaction, action_id, profile.profile_id, position)
                        .await?;
                }
            }
        }
    }
    Ok(())
}

async fn remove_palette_placement(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
    menu_id: CmdPaletteMenuId,
    position: usize,
) -> anyhow::Result<()> {
    let position = i64::try_from(position).context("positioning removed command palette action")?;
    sqlx::query!(
        "DELETE FROM cmd_palette_menu_entry WHERE cmd_palette_menu_id = ?1 AND cmd_palette_action_id = ?2",
        menu_id.as_ref(),
        action_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("removing command palette action placement")?;
    let shifted = sqlx::query!(
        r#"
        SELECT cmd_palette_menu_entry_id AS "entry_id!", position AS "position!"
        FROM cmd_palette_menu_entry
        WHERE cmd_palette_menu_id = ?1 AND position > ?2
        ORDER BY position
        "#,
        menu_id.as_ref(),
        position,
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading shifted command palette entries")?;
    for row in shifted {
        let next_position = row.position - 1;
        sqlx::query!(
            "UPDATE cmd_palette_menu_entry SET position = ?1 WHERE cmd_palette_menu_entry_id = ?2",
            next_position,
            row.entry_id,
        )
        .execute(&mut **transaction)
        .await
        .context("compacting command palette entry positions")?;
    }
    Ok(())
}

async fn append_palette_placement(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
    profile_id: ProfileId,
    menu_id: CmdPaletteMenuId,
    position: usize,
) -> anyhow::Result<()> {
    let position =
        i64::try_from(position).context("positioning appended command palette action")?;
    sqlx::query!(
        r#"
        INSERT INTO cmd_palette_menu_entry (
            profile_id,
            cmd_palette_menu_id,
            position,
            cmd_palette_action_id
        )
        VALUES (?1, ?2, ?3, ?4)
        "#,
        profile_id.as_ref(),
        menu_id.as_ref(),
        position,
        action_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("appending command palette action placement")?;
    Ok(())
}

async fn remove_keybar_placement(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
    profile_id: ProfileId,
    position: usize,
) -> anyhow::Result<()> {
    let position = i64::try_from(position).context("positioning removed keybar action")?;
    sqlx::query!(
        "DELETE FROM profile_keybar_action WHERE profile_id = ?1 AND cmd_palette_action_id = ?2",
        profile_id.as_ref(),
        action_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("removing keybar action placement")?;
    let shifted = sqlx::query!(
        r#"
        SELECT profile_keybar_action_id AS "action_id!", position AS "position!"
        FROM profile_keybar_action
        WHERE profile_id = ?1 AND position > ?2
        ORDER BY position
        "#,
        profile_id.as_ref(),
        position,
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading shifted keybar actions")?;
    for row in shifted {
        let next_position = row.position - 1;
        sqlx::query!(
            "UPDATE profile_keybar_action SET position = ?1 WHERE profile_keybar_action_id = ?2",
            next_position,
            row.action_id,
        )
        .execute(&mut **transaction)
        .await
        .context("compacting keybar action positions")?;
    }
    Ok(())
}

async fn append_keybar_placement(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: CmdPaletteActionId,
    profile_id: ProfileId,
    position: usize,
) -> anyhow::Result<()> {
    let position = i64::try_from(position).context("positioning appended keybar action")?;
    sqlx::query!(
        r#"
        INSERT INTO profile_keybar_action (profile_id, position, cmd_palette_action_id)
        VALUES (?1, ?2, ?3)
        "#,
        profile_id.as_ref(),
        position,
        action_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("appending keybar action placement")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use sqlx::{Connection as _, SqliteConnection};

    use super::*;
    use crate::cmd_palette_actions::{
        get_cmd_palette_action_placements::{self, GetCmdPaletteActionPlacements},
        replace_cmd_palette_action_placements,
    };

    fn action_id() -> CmdPaletteActionId {
        CmdPaletteActionId::try_new(1).unwrap()
    }

    fn profile_id(value: i64) -> ProfileId {
        ProfileId::try_new(value).unwrap()
    }

    fn menu_id(value: i64) -> CmdPaletteMenuId {
        CmdPaletteMenuId::try_new(value).unwrap()
    }

    #[derive(Debug, PartialEq)]
    struct StableIds {
        menus: Vec<i64>,
        palette_entries: Vec<i64>,
        keybar_actions: Vec<i64>,
    }

    async fn stable_ids(connection: &mut SqliteConnection) -> StableIds {
        StableIds {
            menus: sqlx::query_scalar("SELECT cmd_palette_menu_id FROM cmd_palette_menu ORDER BY 1")
                .fetch_all(&mut *connection)
                .await
                .unwrap(),
            palette_entries: sqlx::query_scalar(
                "SELECT cmd_palette_menu_entry_id FROM cmd_palette_menu_entry WHERE cmd_palette_action_id IS NULL OR (cmd_palette_menu_id = 11 AND cmd_palette_action_id = 1) ORDER BY 1",
            )
            .fetch_all(&mut *connection)
            .await
            .unwrap(),
            keybar_actions: sqlx::query_scalar(
                "SELECT profile_keybar_action_id FROM profile_keybar_action WHERE built_in_action IS NOT NULL OR profile_id = 1 ORDER BY 1",
            )
            .fetch_all(&mut *connection)
            .await
            .unwrap(),
        }
    }

    async fn placement_connection() -> SqliteConnection {
        let mut connection = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        for statement in [
            "CREATE TABLE cmd_palette_action (cmd_palette_action_id INTEGER PRIMARY KEY) STRICT",
            "CREATE TABLE profile (profile_id INTEGER PRIMARY KEY, name TEXT NOT NULL, position INTEGER NOT NULL) STRICT",
            "CREATE TABLE cmd_palette_menu (cmd_palette_menu_id INTEGER PRIMARY KEY, profile_id INTEGER NOT NULL, display_name TEXT NOT NULL, icon_id TEXT NOT NULL) STRICT",
            "CREATE TABLE profile_cmd_palette (profile_id INTEGER PRIMARY KEY, cmd_palette_menu_id INTEGER NOT NULL) STRICT",
            "CREATE TABLE cmd_palette_menu_entry (cmd_palette_menu_entry_id INTEGER PRIMARY KEY, profile_id INTEGER NOT NULL, cmd_palette_menu_id INTEGER NOT NULL, position INTEGER NOT NULL, cmd_palette_action_id INTEGER, built_in_action TEXT, child_cmd_palette_menu_id INTEGER, UNIQUE (cmd_palette_menu_id, position)) STRICT",
            "CREATE TABLE profile_keybar_action (profile_keybar_action_id INTEGER PRIMARY KEY, profile_id INTEGER NOT NULL, position INTEGER NOT NULL, cmd_palette_action_id INTEGER, built_in_action TEXT, UNIQUE (profile_id, position)) STRICT",
            "INSERT INTO cmd_palette_action (cmd_palette_action_id) VALUES (1)",
            "INSERT INTO profile (profile_id, name, position) VALUES (1, 'work', 0), (2, 'phone', 1)",
            "INSERT INTO cmd_palette_menu (cmd_palette_menu_id, profile_id, display_name, icon_id) VALUES (11, 1, 'Main', 'terminal'), (12, 1, 'Tools', 'wrench'), (21, 2, 'Main', 'terminal')",
            "INSERT INTO profile_cmd_palette (profile_id, cmd_palette_menu_id) VALUES (1, 11), (2, 21)",
            "INSERT INTO cmd_palette_menu_entry (profile_id, cmd_palette_menu_id, position, built_in_action) VALUES (1, 11, 0, 'open_settings'), (1, 12, 0, 'cycle_theme'), (2, 21, 0, 'open_settings')",
            "INSERT INTO cmd_palette_menu_entry (profile_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id) VALUES (1, 11, 1, 12)",
            "INSERT INTO cmd_palette_menu_entry (profile_id, cmd_palette_menu_id, position, cmd_palette_action_id) VALUES (1, 11, 2, 1)",
            "INSERT INTO profile_keybar_action (profile_id, position, built_in_action) VALUES (1, 0, 'escape'), (2, 0, 'escape')",
            "INSERT INTO profile_keybar_action (profile_id, position, cmd_palette_action_id) VALUES (1, 1, 1)",
        ] {
            sqlx::query(statement)
                .execute(&mut connection)
                .await
                .unwrap();
        }
        connection
    }

    #[tokio::test]
    async fn replaces_multi_profile_placements_and_appends_only_new_usages() {
        let mut connection = placement_connection().await;
        let stable_ids_before = stable_ids(&mut connection).await;
        let work =
            CmdPaletteActionPlacement::try_new(profile_id(1), vec![menu_id(11), menu_id(12)], true)
                .unwrap();
        let phone =
            CmdPaletteActionPlacement::try_new(profile_id(2), vec![menu_id(21)], true).unwrap();

        replace_cmd_palette_action_placements::execute(
            ReplaceCmdPaletteActionPlacements {
                cmd_palette_action_id: action_id(),
                placements: vec![work, phone],
            },
            &mut connection,
        )
        .await
        .unwrap();

        assert_eq!(stable_ids(&mut connection).await, stable_ids_before);
        let work_main_position: i64 = sqlx::query_scalar(
            "SELECT position FROM cmd_palette_menu_entry WHERE cmd_palette_menu_id = 11 AND cmd_palette_action_id = 1",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(work_main_position, 2, "an unchanged usage keeps its order");
        let placements = get_cmd_palette_action_placements::execute(
            GetCmdPaletteActionPlacements {
                cmd_palette_action_id: action_id(),
            },
            &mut connection,
        )
        .await
        .unwrap();
        assert_eq!(placements.len(), 2);
        assert_eq!(
            placements[0].placement().command_palette_menu_ids(),
            [menu_id(11), menu_id(12)]
        );
        assert!(placements[0].placement().keybar());
        assert_eq!(
            placements[1].placement().command_palette_menu_ids(),
            [menu_id(21)]
        );
        assert!(placements[1].placement().keybar());
    }

    #[tokio::test]
    async fn invalid_later_profile_keeps_every_profile_unchanged() {
        let mut connection = placement_connection().await;
        sqlx::query(
            "INSERT INTO cmd_palette_menu_entry (profile_id, cmd_palette_menu_id, position, built_in_action) VALUES (2, 21, 1, 'paste_clipboard'), (2, 21, 2, 'begin_selection'), (2, 21, 3, 'cycle_theme'), (2, 21, 4, 'tab'), (2, 21, 5, 'backspace')",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        let work_removed =
            CmdPaletteActionPlacement::try_new(profile_id(1), Vec::new(), false).unwrap();
        let phone_full =
            CmdPaletteActionPlacement::try_new(profile_id(2), vec![menu_id(21)], false).unwrap();

        let error = replace_cmd_palette_action_placements::execute(
            ReplaceCmdPaletteActionPlacements {
                cmd_palette_action_id: action_id(),
                placements: vec![work_removed, phone_full],
            },
            &mut connection,
        )
        .await
        .unwrap_err();

        assert!(matches!(
            error,
            ReplaceCmdPaletteActionPlacementsError::InvalidConfiguration {
                profile_id: failed_profile_id,
                ..
            } if failed_profile_id == profile_id(2)
        ));
        let work_palette_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM cmd_palette_menu_entry WHERE profile_id = 1 AND cmd_palette_action_id = 1",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        let work_keybar_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM profile_keybar_action WHERE profile_id = 1 AND cmd_palette_action_id = 1",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!((work_palette_count, work_keybar_count), (1, 1));
    }
}
