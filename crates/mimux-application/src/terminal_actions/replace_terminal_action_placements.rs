use std::collections::HashSet;

use anyhow::Context as _;
use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, TerminalActionId,
    TerminalActionPlacement, TerminalKeybarConfiguration, terminal_keybar::TerminalKeybarId,
};
use thiserror::Error;

use super::{
    get_cmd_palette_menu_graph::load_cmd_palette_menu_graph,
    get_terminal_keybar::load_terminal_keybar,
};

#[derive(Debug)]
pub struct ReplaceTerminalActionPlacements {
    pub terminal_action_id: TerminalActionId,
    pub placement: TerminalActionPlacement,
}
#[derive(Debug, Error)]
pub enum ReplaceTerminalActionPlacementsError {
    #[error("terminal action not found: {0}")]
    ActionNotFound(TerminalActionId),
    #[error("terminal action placements are invalid")]
    InvalidConfiguration(#[source] anyhow::Error),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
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
        keybar_id: TerminalKeybarId,
        position: usize,
    },
    AppendKeybar {
        keybar_id: TerminalKeybarId,
        position: usize,
    },
}
#[cqrsy::command]
pub async fn execute(
    command: ReplaceTerminalActionPlacements,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), ReplaceTerminalActionPlacementsError> {
    let mut transaction = crate::database::begin_write(connection)
        .await
        .context("starting action placement update")?;
    let exists = sqlx::query_scalar!("SELECT EXISTS(SELECT 1 FROM terminal_action WHERE terminal_action_id = ?1) AS `exists!: bool`",command.terminal_action_id.as_ref()).fetch_one(&mut *transaction).await.context("resolving action")?;
    if !exists {
        return Err(ReplaceTerminalActionPlacementsError::ActionNotFound(
            command.terminal_action_id,
        ));
    }
    let changes = plan_changes(
        &mut transaction,
        command.terminal_action_id,
        &command.placement,
    )
    .await?;
    for change in changes {
        match change {
            PlacementChange::RemoveCommandPalette { menu_id, position } => {
                remove_palette_placement(
                    &mut transaction,
                    command.terminal_action_id,
                    menu_id,
                    position,
                )
                .await?;
            }
            PlacementChange::AppendCommandPalette { menu_id, position } => {
                append_palette_placement(
                    &mut transaction,
                    command.terminal_action_id,
                    menu_id,
                    position,
                )
                .await?;
            }
            PlacementChange::RemoveKeybar {
                keybar_id,
                position,
            } => {
                remove_keybar_placement(
                    &mut transaction,
                    command.terminal_action_id,
                    keybar_id,
                    position,
                )
                .await?;
            }
            PlacementChange::AppendKeybar {
                keybar_id,
                position,
            } => {
                append_keybar_placement(
                    &mut transaction,
                    command.terminal_action_id,
                    keybar_id,
                    position,
                )
                .await?;
            }
        }
    }
    transaction
        .commit()
        .await
        .context("committing action placement update")?;
    Ok(())
}
async fn plan_changes(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: TerminalActionId,
    desired: &TerminalActionPlacement,
) -> Result<Vec<PlacementChange>, ReplaceTerminalActionPlacementsError> {
    let root_ids = sqlx::query_scalar!("SELECT cmd_palette_menu_id FROM cmd_palette_menu WHERE root_cmd_palette_menu_id = cmd_palette_menu_id ORDER BY cmd_palette_menu_id LIMIT 257").fetch_all(&mut **transaction).await.context("reading menu roots")?;
    let mut menu_ids = HashSet::new();
    let mut changes = Vec::new();
    for root_id in root_ids {
        let root_id = CmdPaletteMenuId::try_new(root_id).context("decoding root menu identity")?;
        let graph = load_cmd_palette_menu_graph(transaction, root_id)
            .await?
            .context("menu root disappeared")?;
        let graph_ids: HashSet<_> = graph.menus().iter().map(CmdPaletteMenu::id).collect();
        let selected: Vec<_> = desired
            .command_palette_menu_ids()
            .iter()
            .copied()
            .filter(|id| graph_ids.contains(id))
            .collect();
        menu_ids.extend(graph_ids);
        changes.extend(
            plan_command_palette_placement_changes(action_id, &graph, &selected)
                .map_err(ReplaceTerminalActionPlacementsError::InvalidConfiguration)?,
        );
    }
    let ids = sqlx::query_scalar!(
        "SELECT terminal_keybar_id FROM terminal_keybar ORDER BY terminal_keybar_id LIMIT 257"
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading keybar identities")?;
    let mut keybar_ids = HashSet::new();
    for id in ids {
        let id = TerminalKeybarId::try_new(id).context("decoding keybar identity")?;
        keybar_ids.insert(id);
        let keybar = load_terminal_keybar(transaction, id)
            .await?
            .context("keybar disappeared")?;
        changes.extend(
            plan_keybar_placement_change(
                action_id,
                id,
                &keybar,
                desired.keybar_ids().contains(&id),
            )
            .map_err(ReplaceTerminalActionPlacementsError::InvalidConfiguration)?,
        );
    }
    if desired
        .command_palette_menu_ids()
        .iter()
        .any(|id| !menu_ids.contains(id))
        || desired
            .keybar_ids()
            .iter()
            .any(|id| !keybar_ids.contains(id))
    {
        return Err(ReplaceTerminalActionPlacementsError::InvalidConfiguration(
            anyhow::anyhow!("terminal setup not found"),
        ));
    }
    Ok(changes)
}

fn plan_command_palette_placement_changes(
    action_id: TerminalActionId,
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

    let action_target = CmdPaletteMenuTarget::Action(action_id);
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
        resulting_menus.push(
            CmdPaletteMenu::try_new(
                menu.id(),
                menu.label().clone(),
                menu.icon().clone(),
                resulting_entries,
            )
            .context("validating resulting menu entries")?,
        );
    }
    CmdPaletteMenuGraph::try_new(graph.root_menu_id(), resulting_menus)
        .context("validating resulting command palette")?;
    Ok(changes)
}

fn plan_keybar_placement_change(
    action_id: TerminalActionId,
    keybar_id: TerminalKeybarId,
    configuration: &TerminalKeybarConfiguration,
    desired: bool,
) -> anyhow::Result<Option<PlacementChange>> {
    let action_target = action_id;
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
            Some(PlacementChange::RemoveKeybar {
                keybar_id,
                position,
            }),
        ),
        (None, true) => {
            let mut placements = configuration.placements().to_vec();
            let position = placements.len();
            placements.push(action_target);
            (
                placements,
                Some(PlacementChange::AppendKeybar {
                    keybar_id,
                    position,
                }),
            )
        }
        (Some(_), true) | (None, false) => (configuration.placements().to_vec(), None),
    };
    TerminalKeybarConfiguration::try_new(resulting_placements)
        .context("validating resulting keybar")?;
    Ok(change)
}

async fn remove_palette_placement(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: TerminalActionId,
    menu_id: CmdPaletteMenuId,
    position: usize,
) -> anyhow::Result<()> {
    let position = i64::try_from(position).context("positioning removed terminal action")?;
    sqlx::query!(
        "DELETE FROM cmd_palette_menu_entry WHERE cmd_palette_menu_id = ?1 AND terminal_action_id = ?2",
        menu_id.as_ref(),
        action_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("removing terminal action placement")?;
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
    action_id: TerminalActionId,
    menu_id: CmdPaletteMenuId,
    position: usize,
) -> anyhow::Result<()> {
    let position = i64::try_from(position).context("positioning appended terminal action")?;
    sqlx::query!(
        r#"
        INSERT INTO cmd_palette_menu_entry (
            root_cmd_palette_menu_id,
            cmd_palette_menu_id,
            position,
            terminal_action_id
        )
        SELECT root_cmd_palette_menu_id, ?1, ?2, ?3 FROM cmd_palette_menu WHERE cmd_palette_menu_id = ?1
        "#,
        menu_id.as_ref(),
        position,
        action_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("appending terminal action placement")?;
    Ok(())
}

async fn remove_keybar_placement(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    action_id: TerminalActionId,
    terminal_keybar_id: TerminalKeybarId,
    position: usize,
) -> anyhow::Result<()> {
    let position = i64::try_from(position).context("positioning removed keybar action")?;
    sqlx::query!(
        "DELETE FROM terminal_keybar_action WHERE terminal_keybar_id = ?1 AND terminal_action_id = ?2",
        terminal_keybar_id.as_ref(),
        action_id.as_ref(),
    )
    .execute(&mut **transaction)
    .await
    .context("removing keybar action placement")?;
    let shifted = sqlx::query!(
        r#"
        SELECT terminal_keybar_action_id AS "action_id!", position AS "position!"
        FROM terminal_keybar_action
        WHERE terminal_keybar_id = ?1 AND position > ?2
        ORDER BY position
        "#,
        terminal_keybar_id.as_ref(),
        position,
    )
    .fetch_all(&mut **transaction)
    .await
    .context("reading shifted keybar actions")?;
    for row in shifted {
        let next_position = row.position - 1;
        sqlx::query!(
            "UPDATE terminal_keybar_action SET position = ?1 WHERE terminal_keybar_action_id = ?2",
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
    action_id: TerminalActionId,
    terminal_keybar_id: TerminalKeybarId,
    position: usize,
) -> anyhow::Result<()> {
    let position = i64::try_from(position).context("positioning appended keybar action")?;
    sqlx::query!(
        r#"
        INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id)
        VALUES (?1, ?2, ?3)
        "#,
        terminal_keybar_id.as_ref(),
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
    use crate::terminal_actions::{
        get_terminal_action_placements::{self, GetTerminalActionPlacements},
        replace_terminal_action_placements,
    };

    fn action_id() -> TerminalActionId {
        TerminalActionId::try_new(1).unwrap()
    }

    fn keybar_id(value: i64) -> TerminalKeybarId {
        TerminalKeybarId::try_new(value).unwrap()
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
                "SELECT cmd_palette_menu_entry_id FROM cmd_palette_menu_entry WHERE terminal_action_id IS NULL OR (cmd_palette_menu_id = 11 AND terminal_action_id = 1) ORDER BY 1",
            )
            .fetch_all(&mut *connection)
            .await
            .unwrap(),
            keybar_actions: sqlx::query_scalar(
                "SELECT terminal_keybar_action_id FROM terminal_keybar_action WHERE terminal_action_id >= 100 OR terminal_keybar_id = 1 ORDER BY 1",
            )
            .fetch_all(&mut *connection)
            .await
            .unwrap(),
        }
    }

    async fn placement_connection() -> SqliteConnection {
        let mut connection = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        for statement in [
            "CREATE TABLE terminal_action (terminal_action_id INTEGER PRIMARY KEY) STRICT",
            "CREATE TABLE terminal_keybar (terminal_keybar_id INTEGER PRIMARY KEY, title TEXT NOT NULL) STRICT",
            "CREATE TABLE cmd_palette_menu (cmd_palette_menu_id INTEGER PRIMARY KEY, root_cmd_palette_menu_id INTEGER NOT NULL, display_name TEXT NOT NULL, icon_id TEXT NOT NULL) STRICT",
            "CREATE TABLE cmd_palette_menu_entry (cmd_palette_menu_entry_id INTEGER PRIMARY KEY, root_cmd_palette_menu_id INTEGER NOT NULL, cmd_palette_menu_id INTEGER NOT NULL, position INTEGER NOT NULL, terminal_action_id INTEGER, child_cmd_palette_menu_id INTEGER, UNIQUE (cmd_palette_menu_id, position)) STRICT",
            "CREATE TABLE terminal_keybar_action (terminal_keybar_action_id INTEGER PRIMARY KEY, terminal_keybar_id INTEGER NOT NULL, position INTEGER NOT NULL, terminal_action_id INTEGER, UNIQUE (terminal_keybar_id, position)) STRICT",
            "INSERT INTO terminal_action (terminal_action_id) VALUES (1)",
            "INSERT INTO terminal_keybar VALUES (1, 'work'), (2, 'phone')",
            "INSERT INTO cmd_palette_menu (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id) VALUES (11, 11, 'Main', 'terminal'), (12, 11, 'Tools', 'wrench'), (21, 21, 'Main', 'terminal')",
            "INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id) VALUES (11, 11, 0, 100), (11, 12, 0, 101), (21, 21, 0, 100)",
            "INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, cmd_palette_menu_id, position, child_cmd_palette_menu_id) VALUES (11, 11, 1, 12)",
            "INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id) VALUES (11, 11, 2, 1)",
            "INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id) VALUES (1, 0, 102), (2, 0, 102)",
            "INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id) VALUES (1, 1, 1)",
        ] {
            sqlx::query(statement)
                .execute(&mut connection)
                .await
                .unwrap();
        }
        connection
    }

    #[tokio::test]
    async fn replaces_shared_placements_and_appends_only_new_usages() {
        let mut connection = placement_connection().await;
        let stable_ids_before = stable_ids(&mut connection).await;
        let placement = TerminalActionPlacement::try_new(
            vec![menu_id(11), menu_id(12), menu_id(21)],
            vec![keybar_id(1), keybar_id(2)],
        )
        .unwrap();

        replace_terminal_action_placements::execute(
            ReplaceTerminalActionPlacements {
                terminal_action_id: action_id(),
                placement,
            },
            &mut connection,
        )
        .await
        .unwrap();

        assert_eq!(stable_ids(&mut connection).await, stable_ids_before);
        let work_main_position: i64 = sqlx::query_scalar(
            "SELECT position FROM cmd_palette_menu_entry WHERE cmd_palette_menu_id = 11 AND terminal_action_id = 1",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!(work_main_position, 2, "an unchanged usage keeps its order");
        let placements = get_terminal_action_placements::execute(
            GetTerminalActionPlacements {
                terminal_action_id: action_id(),
            },
            &mut connection,
        )
        .await
        .unwrap();
        assert_eq!(
            placements.placement().command_palette_menu_ids(),
            [menu_id(11), menu_id(12), menu_id(21)]
        );
        assert_eq!(
            placements.placement().keybar_ids(),
            [keybar_id(1), keybar_id(2)]
        );
    }

    #[tokio::test]
    async fn full_menu_keeps_every_setup_unchanged() {
        let mut connection = placement_connection().await;
        sqlx::query(
            "INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, cmd_palette_menu_id, position, terminal_action_id) VALUES (21, 21, 1, 103), (21, 21, 2, 104), (21, 21, 3, 101), (21, 21, 4, 105), (21, 21, 5, 106)",
        )
        .execute(&mut connection)
        .await
        .unwrap();
        let error = replace_terminal_action_placements::execute(
            ReplaceTerminalActionPlacements {
                terminal_action_id: action_id(),
                placement: TerminalActionPlacement::try_new(vec![menu_id(21)], vec![]).unwrap(),
            },
            &mut connection,
        )
        .await
        .unwrap_err();

        assert!(matches!(
            error,
            ReplaceTerminalActionPlacementsError::InvalidConfiguration(_)
        ));
        let work_palette_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM cmd_palette_menu_entry WHERE root_cmd_palette_menu_id = 11 AND terminal_action_id = 1",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        let work_keybar_count: i64 = sqlx::query_scalar(
            "SELECT COUNT(*) FROM terminal_keybar_action WHERE terminal_keybar_id = 1 AND terminal_action_id = 1",
        )
        .fetch_one(&mut connection)
        .await
        .unwrap();
        assert_eq!((work_palette_count, work_keybar_count), (1, 1));
    }
}
