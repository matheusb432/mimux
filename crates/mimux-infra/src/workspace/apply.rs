//! Writes a peer's record into the tables that hold its aggregate, translating the identities
//! both boxes share into this database's row IDs. A reference that has not arrived refuses the
//! record before any write; a value this database's constraints reject refuses it after, and the
//! caller undoes what it wrote.

use anyhow::Context as _;
use mimux_application::workspace::workspace_store::WorkspaceApplied;
use mimux_models::{
    ProfileId, ProjectId,
    connections::PairedDeviceId,
    terminal_activity::TerminalTool,
    workspace::{
        CmdPaletteMenuEntryValue, CmdPaletteMenuValue, PairedDevicePasscodeValue,
        PairedDeviceValue, ProfileOrderValue, ProfileProjectsValue, ProfileValue, ProjectTabsValue,
        ProjectValue, SharedId, SystemSettingsValue, TerminalActionPayloadValue,
        TerminalActionReference, TerminalActionValue, TerminalBuiltInActionValue,
        TerminalControlReference, TerminalControlsValue, TerminalKeybarValue, TerminalLayoutValue,
        TerminalToolLayoutValue, TerminalWidgetControlValue, WorkspaceRecordId,
        WorkspaceRecordValue,
    },
};
use mimux_replica_models::{ReplicaApplyRefusal, ReplicaVersion};
use sqlx::{SqliteConnection, error::ErrorKind};

use super::store::{stamp_record, stamp_record_at};
use crate::{app_db::SqliteAppDbTransaction, projects::project_cache::before_project_write};

type Applied = Result<WorkspaceApplied, ReplicaApplyRefusal>;

const SQLITE_FOREIGN_KEY_FAILURE: &str = "FOREIGN KEY constraint failed";

/// Why a write failed: a refusal the record waits out, or an unexpected failure.
enum Failure {
    Refused(ReplicaApplyRefusal),
    Unexpected(anyhow::Error),
}

impl From<sqlx::Error> for Failure {
    fn from(error: sqlx::Error) -> Self {
        let Some(database) = error.as_database_error() else {
            return Self::Unexpected(error.into());
        };
        let message = database.message().to_owned();
        // SQLx leaves SQLite's foreign key failures unclassified; SQLite words them alike.
        let foreign_key = message.starts_with(SQLITE_FOREIGN_KEY_FAILURE);
        Self::Refused(match database.kind() {
            ErrorKind::UniqueViolation => ReplicaApplyRefusal::Clash(message),
            ErrorKind::ForeignKeyViolation => ReplicaApplyRefusal::Referenced,
            _ if foreign_key => ReplicaApplyRefusal::Referenced,
            _ => ReplicaApplyRefusal::Invalid(message),
        })
    }
}

impl From<anyhow::Error> for Failure {
    fn from(error: anyhow::Error) -> Self {
        Self::Unexpected(error)
    }
}

impl From<ReplicaApplyRefusal> for Failure {
    fn from(refusal: ReplicaApplyRefusal) -> Self {
        Self::Refused(refusal)
    }
}

type Written<T = ()> = Result<T, Failure>;

pub(super) async fn apply(
    id: &WorkspaceRecordId,
    value: Option<&WorkspaceRecordValue>,
    version: Option<&ReplicaVersion>,
    tx: &mut SqliteAppDbTransaction,
) -> anyhow::Result<Applied> {
    let written = match value {
        Some(value) => apply_value(id, value, tx).await,
        None => apply_tombstone(id, version, tx).await,
    };
    match written {
        Ok(applied) => Ok(Ok(applied)),
        Err(Failure::Refused(refusal)) => Ok(Err(refusal)),
        Err(Failure::Unexpected(error)) => Err(error),
    }
}

async fn apply_value(
    id: &WorkspaceRecordId,
    value: &WorkspaceRecordValue,
    tx: &mut SqliteAppDbTransaction,
) -> Written<WorkspaceApplied> {
    let none = WorkspaceApplied::default();
    match (id, value) {
        (WorkspaceRecordId::TerminalAction(id), WorkspaceRecordValue::TerminalAction(action)) => {
            put_terminal_action(tx.connection(), id, action).await?;
        }
        (
            WorkspaceRecordId::TerminalBuiltInAction(name),
            WorkspaceRecordValue::TerminalBuiltInAction(action),
        ) => put_built_in_action(tx.connection(), name.as_str(), action).await?,
        (
            WorkspaceRecordId::TerminalWidgetControl(widget),
            WorkspaceRecordValue::TerminalWidgetControl(control),
        ) => put_widget_control(tx.connection(), widget.id(), control).await?,
        (WorkspaceRecordId::TerminalKeybar(id), WorkspaceRecordValue::TerminalKeybar(keybar)) => {
            put_keybar(tx.connection(), id, keybar).await?;
        }
        (WorkspaceRecordId::CmdPaletteMenu(id), WorkspaceRecordValue::CmdPaletteMenu(menu)) => {
            put_cmd_palette_menu(tx.connection(), id, menu).await?;
        }
        (
            WorkspaceRecordId::TerminalControls(id),
            WorkspaceRecordValue::TerminalControls(controls),
        ) => put_controls(tx.connection(), id, controls).await?,
        (WorkspaceRecordId::TerminalLayout(id), WorkspaceRecordValue::TerminalLayout(layout)) => {
            put_layout(tx.connection(), id, layout).await?;
        }
        (WorkspaceRecordId::SystemSettings, WorkspaceRecordValue::SystemSettings(settings)) => {
            put_system_settings(tx.connection(), settings).await?;
        }
        (
            WorkspaceRecordId::TerminalToolLayout(tool),
            WorkspaceRecordValue::TerminalToolLayout(layout),
        ) => put_tool_layout(tx.connection(), *tool, layout).await?,
        (WorkspaceRecordId::Project(id), WorkspaceRecordValue::Project(project)) => {
            before_project_write(tx).await;
            let profiles = put_project(tx.connection(), id, project).await?;
            return Ok(WorkspaceApplied { profiles, ..none });
        }
        (WorkspaceRecordId::ProjectTabs(id), WorkspaceRecordValue::ProjectTabs(tabs)) => {
            put_project_tabs(tx.connection(), id, tabs).await?;
        }
        (WorkspaceRecordId::Profile(id), WorkspaceRecordValue::Profile(profile)) => {
            put_profile(tx.connection(), id, profile).await?;
        }
        (WorkspaceRecordId::ProfileOrder, WorkspaceRecordValue::ProfileOrder(order)) => {
            put_profile_order(tx.connection(), order).await?;
        }
        (
            WorkspaceRecordId::ProfileProjects(id),
            WorkspaceRecordValue::ProfileProjects(projects),
        ) => {
            let profile = put_profile_projects(tx.connection(), id, projects).await?;
            return Ok(WorkspaceApplied {
                profiles: vec![profile],
                ..none
            });
        }
        (WorkspaceRecordId::PairedDevice(id), WorkspaceRecordValue::PairedDevice(device)) => {
            put_paired_device(tx.connection(), id, device).await?;
        }
        (
            WorkspaceRecordId::PairedDevicePasscode(id),
            WorkspaceRecordValue::PairedDevicePasscode(passcode),
        ) => {
            put_paired_device_passcode(tx.connection(), id, passcode).await?;
            return Ok(WorkspaceApplied {
                device_passcode_changed: Some(id.clone()),
                ..none
            });
        }
        _ => {
            return Err(Failure::Unexpected(anyhow::anyhow!(
                "{id} carries a value of another kind"
            )));
        }
    }
    Ok(none)
}

async fn apply_tombstone(
    id: &WorkspaceRecordId,
    version: Option<&ReplicaVersion>,
    tx: &mut SqliteAppDbTransaction,
) -> Written<WorkspaceApplied> {
    let mut applied = WorkspaceApplied::default();
    match id {
        WorkspaceRecordId::TerminalAction(id) => {
            sqlx::query("DELETE FROM terminal_action WHERE shared_id = ?1")
                .bind(id.as_str())
                .execute(tx.connection())
                .await?;
        }
        WorkspaceRecordId::TerminalKeybar(id) => {
            sqlx::query("DELETE FROM terminal_keybar WHERE shared_id = ?1")
                .bind(id.as_str())
                .execute(tx.connection())
                .await?;
        }
        WorkspaceRecordId::CmdPaletteMenu(id) => {
            if let Some(root) = menu_root_id(tx.connection(), id).await? {
                delete_cmd_palette_menu(tx.connection(), root).await?;
            }
        }
        WorkspaceRecordId::TerminalControls(id) => {
            sqlx::query("DELETE FROM terminal_controls WHERE shared_id = ?1")
                .bind(id.as_str())
                .execute(tx.connection())
                .await?;
        }
        WorkspaceRecordId::TerminalLayout(id) => delete_layout(tx, id, version).await?,
        WorkspaceRecordId::Project(id) => {
            applied.profiles = delete_project(tx, id, version).await?;
        }
        // A project's tabs and a profile's projects usually go with their owner, but an owner
        // that a later edit kept loses them here as it did on the peer.
        WorkspaceRecordId::ProjectTabs(id) => {
            sqlx::query("DELETE FROM project_terminal_tab WHERE project_id = ?1")
                .bind(id.as_ref())
                .execute(tx.connection())
                .await?;
        }
        WorkspaceRecordId::ProfileProjects(id) => {
            let profile: Option<i64> = sqlx::query_scalar(
                "SELECT profile_id FROM profile WHERE shared_id = ?1 \
                 AND EXISTS (SELECT 1 FROM profile_project \
                     WHERE profile_project.profile_id = profile.profile_id)",
            )
            .bind(id.as_str())
            .fetch_optional(tx.connection())
            .await?;
            if let Some(profile) = profile {
                sqlx::query("DELETE FROM profile_project WHERE profile_id = ?1")
                    .bind(profile)
                    .execute(tx.connection())
                    .await?;
                applied.profiles =
                    vec![ProfileId::try_new(profile).context("decoding a profile ID")?];
            }
        }
        WorkspaceRecordId::Profile(id) => {
            let profile: Option<i64> =
                sqlx::query_scalar("DELETE FROM profile WHERE shared_id = ?1 RETURNING profile_id")
                    .bind(id.as_str())
                    .fetch_optional(tx.connection())
                    .await?;
            applied.profiles = profile
                .map(ProfileId::try_new)
                .transpose()
                .context("decoding a deleted profile's ID")?
                .into_iter()
                .collect();
        }
        WorkspaceRecordId::PairedDevice(id) => {
            let deleted = sqlx::query("DELETE FROM paired_device WHERE device_id = ?1")
                .bind(id.as_str())
                .execute(tx.connection())
                .await?
                .rows_affected();
            if deleted > 0 {
                applied.device_removed = Some(id.clone());
            }
        }
        // A passcode's tombstone follows its device's; a device a later edit kept loses it here
        // as it did on the peer.
        WorkspaceRecordId::PairedDevicePasscode(id) => {
            let deleted = sqlx::query("DELETE FROM paired_device_passcode WHERE device_id = ?1")
                .bind(id.as_str())
                .execute(tx.connection())
                .await?
                .rows_affected();
            if deleted > 0 {
                applied.device_passcode_changed = Some(id.clone());
            }
        }
        // Built-in actions, widgets, tools' layouts, and the singletons are never deleted.
        WorkspaceRecordId::TerminalBuiltInAction(_)
        | WorkspaceRecordId::TerminalWidgetControl(_)
        | WorkspaceRecordId::TerminalToolLayout(_)
        | WorkspaceRecordId::SystemSettings
        | WorkspaceRecordId::ProfileOrder => {}
    }
    Ok(applied)
}

fn missing(what: impl std::fmt::Display) -> Failure {
    Failure::Refused(ReplicaApplyRefusal::MissingReference(what.to_string()))
}

async fn row_id(
    connection: &mut SqliteConnection,
    statement: &'static str,
    key: &str,
) -> Written<Option<i64>> {
    Ok(sqlx::query_scalar(statement)
        .bind(key)
        .fetch_optional(connection)
        .await?)
}

async fn layout_id(connection: &mut SqliteConnection, id: &SharedId) -> Written<i64> {
    row_id(
        connection,
        "SELECT terminal_layout_id FROM terminal_layout WHERE shared_id = ?1",
        id.as_str(),
    )
    .await?
    .ok_or_else(|| missing(format!("terminal layout {id}")))
}

async fn optional_layout_id(
    connection: &mut SqliteConnection,
    id: Option<&SharedId>,
) -> Written<Option<i64>> {
    match id {
        Some(id) => layout_id(connection, id).await.map(Some),
        None => Ok(None),
    }
}

async fn menu_root_id(connection: &mut SqliteConnection, id: &SharedId) -> Written<Option<i64>> {
    row_id(
        connection,
        "SELECT cmd_palette_menu_id FROM cmd_palette_menu \
         WHERE shared_id = ?1 AND root_cmd_palette_menu_id = cmd_palette_menu_id",
        id.as_str(),
    )
    .await
}

async fn action_id(
    connection: &mut SqliteConnection,
    action: &TerminalActionReference,
) -> Written<i64> {
    match action {
        TerminalActionReference::BuiltIn(name) => row_id(
            connection,
            "SELECT terminal_action_id FROM terminal_action_built_in WHERE built_in_action = ?1",
            name.as_str(),
        )
        .await?
        .ok_or_else(|| missing(format!("built-in action {name}"))),
        TerminalActionReference::Custom(id) => row_id(
            connection,
            "SELECT terminal_action_id FROM terminal_action WHERE shared_id = ?1",
            id.as_str(),
        )
        .await?
        .ok_or_else(|| missing(format!("terminal action {id}"))),
    }
}

async fn control_id(
    connection: &mut SqliteConnection,
    control: &TerminalControlReference,
) -> Written<i64> {
    match control {
        TerminalControlReference::Widget(widget) => row_id(
            connection,
            "SELECT terminal_control_id FROM terminal_control WHERE widget = ?1",
            widget.id(),
        )
        .await?
        .ok_or_else(|| missing(format!("widget {}", widget.id()))),
        TerminalControlReference::Action(action) => {
            let action = action_id(connection, action).await?;
            let control: Option<i64> = sqlx::query_scalar(
                "SELECT terminal_control_id FROM terminal_control WHERE terminal_action_id = ?1",
            )
            .bind(action)
            .fetch_optional(connection)
            .await?;
            control.ok_or_else(|| missing(format!("the control of action {action}")))
        }
    }
}

/// Sets an action's control's opacity, advancing its revision so an edit that observed the old
/// one conflicts.
async fn put_action_control_opacity(
    connection: &mut SqliteConnection,
    action_id: i64,
    opacity: &str,
) -> Written {
    sqlx::query(
        "UPDATE terminal_control SET opacity_behavior = ?2, revision = revision + 1 \
         WHERE terminal_action_id = ?1 AND opacity_behavior IS NOT ?2",
    )
    .bind(action_id)
    .bind(opacity)
    .execute(connection)
    .await?;
    Ok(())
}

/// Rewrites a custom action's row, dropping its payload for the caller to write again.
async fn update_terminal_action_row(
    connection: &mut SqliteConnection,
    action_id: i64,
    kind: &str,
    action: &TerminalActionValue,
) -> Written<i64> {
    sqlx::query("DELETE FROM terminal_action_text WHERE terminal_action_id = ?1")
        .bind(action_id)
        .execute(&mut *connection)
        .await?;
    sqlx::query("DELETE FROM terminal_action_key_combination WHERE terminal_action_id = ?1")
        .bind(action_id)
        .execute(&mut *connection)
        .await?;
    sqlx::query(
        "UPDATE terminal_action SET terminal_action_kind = ?2, display_name = ?3, \
         icon_id = ?4, color_override = ?5 WHERE terminal_action_id = ?1",
    )
    .bind(action_id)
    .bind(kind)
    .bind(action.display_name.as_deref())
    .bind(action.icon_id.as_deref())
    .bind(action.color_override.as_deref())
    .execute(connection)
    .await?;
    Ok(action_id)
}

/// Inserts a custom action's row and its control, as creating an action does, for the caller to
/// write its payload.
async fn insert_terminal_action_row(
    connection: &mut SqliteConnection,
    id: &SharedId,
    kind: &str,
    action: &TerminalActionValue,
) -> Written<i64> {
    let action_id: i64 = sqlx::query_scalar(
        "INSERT INTO terminal_action \
         (terminal_action_kind, display_name, icon_id, color_override, shared_id) \
         VALUES (?1, ?2, ?3, ?4, ?5) RETURNING terminal_action_id",
    )
    .bind(kind)
    .bind(action.display_name.as_deref())
    .bind(action.icon_id.as_deref())
    .bind(action.color_override.as_deref())
    .bind(id.as_str())
    .fetch_one(&mut *connection)
    .await?;
    sqlx::query(
        "INSERT INTO terminal_control (terminal_action_id, opacity_behavior) \
         VALUES (?1, 'translucent_until_interaction')",
    )
    .bind(action_id)
    .execute(connection)
    .await?;
    Ok(action_id)
}

async fn put_terminal_action(
    connection: &mut SqliteConnection,
    id: &SharedId,
    action: &TerminalActionValue,
) -> Written {
    let kind = match action.payload {
        TerminalActionPayloadValue::Text { .. } => "text",
        TerminalActionPayloadValue::KeyCombination { .. } => "key_combination",
    };
    let existing: Option<i64> =
        sqlx::query_scalar("SELECT terminal_action_id FROM terminal_action WHERE shared_id = ?1")
            .bind(id.as_str())
            .fetch_optional(&mut *connection)
            .await?;
    let action_id = match existing {
        Some(action_id) => update_terminal_action_row(connection, action_id, kind, action).await?,
        None => insert_terminal_action_row(connection, id, kind, action).await?,
    };
    match &action.payload {
        TerminalActionPayloadValue::Text { text, submit } => {
            sqlx::query(
                "INSERT INTO terminal_action_text (terminal_action_id, terminal_text, submit) \
                 VALUES (?1, ?2, ?3)",
            )
            .bind(action_id)
            .bind(text)
            .bind(submit)
            .execute(&mut *connection)
            .await?;
        }
        TerminalActionPayloadValue::KeyCombination { key, modifier } => {
            sqlx::query(
                "INSERT INTO terminal_action_key_combination (terminal_action_id, key, modifier) \
                 VALUES (?1, ?2, ?3)",
            )
            .bind(action_id)
            .bind(key)
            .bind(modifier.as_deref())
            .execute(&mut *connection)
            .await?;
        }
    }
    if let Some(opacity) = &action.control_opacity {
        put_action_control_opacity(connection, action_id, opacity).await?;
    }
    Ok(())
}

async fn put_built_in_action(
    connection: &mut SqliteConnection,
    name: &str,
    action: &TerminalBuiltInActionValue,
) -> Written {
    let action_id = row_id(
        &mut *connection,
        "SELECT terminal_action_id FROM terminal_action_built_in WHERE built_in_action = ?1",
        name,
    )
    .await?
    .ok_or_else(|| missing(format!("built-in action {name}")))?;
    sqlx::query(
        "UPDATE terminal_action SET display_name = ?2, icon_id = ?3, color_override = ?4 \
         WHERE terminal_action_id = ?1",
    )
    .bind(action_id)
    .bind(action.display_name.as_deref())
    .bind(action.icon_id.as_deref())
    .bind(action.color_override.as_deref())
    .execute(&mut *connection)
    .await?;
    if let Some(opacity) = &action.control_opacity {
        put_action_control_opacity(connection, action_id, opacity).await?;
    }
    Ok(())
}

async fn put_widget_control(
    connection: &mut SqliteConnection,
    widget: &str,
    control: &TerminalWidgetControlValue,
) -> Written {
    row_id(
        &mut *connection,
        "SELECT terminal_control_id FROM terminal_control WHERE widget = ?1",
        widget,
    )
    .await?
    .ok_or_else(|| missing(format!("widget {widget}")))?;
    sqlx::query(
        "UPDATE terminal_control SET opacity_behavior = ?2, revision = revision + 1 \
         WHERE widget = ?1 AND opacity_behavior IS NOT ?2",
    )
    .bind(widget)
    .bind(&control.opacity)
    .execute(connection)
    .await?;
    Ok(())
}

async fn put_keybar(
    connection: &mut SqliteConnection,
    id: &SharedId,
    keybar: &TerminalKeybarValue,
) -> Written {
    let mut actions = Vec::with_capacity(keybar.actions.len());
    for action in &keybar.actions {
        actions.push(action_id(&mut *connection, action).await?);
    }
    let existing = row_id(
        &mut *connection,
        "SELECT terminal_keybar_id FROM terminal_keybar WHERE shared_id = ?1",
        id.as_str(),
    )
    .await?;
    let keybar_id = match existing {
        Some(keybar_id) => {
            sqlx::query("UPDATE terminal_keybar SET title = ?2 WHERE terminal_keybar_id = ?1")
                .bind(keybar_id)
                .bind(&keybar.title)
                .execute(&mut *connection)
                .await?;
            sqlx::query("DELETE FROM terminal_keybar_action WHERE terminal_keybar_id = ?1")
                .bind(keybar_id)
                .execute(&mut *connection)
                .await?;
            keybar_id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO terminal_keybar (title, shared_id) VALUES (?1, ?2) \
                 RETURNING terminal_keybar_id",
            )
            .bind(&keybar.title)
            .bind(id.as_str())
            .fetch_one(&mut *connection)
            .await?
        }
    };
    for (position, action) in actions.into_iter().enumerate() {
        sqlx::query(
            "INSERT INTO terminal_keybar_action (terminal_keybar_id, position, terminal_action_id) \
             VALUES (?1, ?2, ?3)",
        )
        .bind(keybar_id)
        .bind(i64::try_from(position).context("positioning a keybar action")?)
        .bind(action)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

async fn delete_cmd_palette_menu(connection: &mut SqliteConnection, root: i64) -> Written {
    sqlx::query("DELETE FROM cmd_palette_menu_entry WHERE root_cmd_palette_menu_id = ?1")
        .bind(root)
        .execute(&mut *connection)
        .await?;
    sqlx::query("DELETE FROM cmd_palette_menu WHERE root_cmd_palette_menu_id = ?1")
        .bind(root)
        .execute(connection)
        .await?;
    Ok(())
}

/// What a menu entry opens here: an action by its row ID, or a submenu by its place in the graph.
async fn menu_entry_target(
    connection: &mut SqliteConnection,
    entry: &CmdPaletteMenuEntryValue,
    menus: usize,
) -> Written<(Option<i64>, Option<usize>)> {
    match entry {
        CmdPaletteMenuEntryValue::Action(action) => {
            Ok((Some(action_id(connection, action).await?), None))
        }
        CmdPaletteMenuEntryValue::Submenu(index) => {
            let index = usize::try_from(*index).context("numbering a submenu")?;
            if index == 0 || index >= menus {
                return Err(ReplicaApplyRefusal::Invalid(
                    "a command menu entry opens no submenu of its graph".to_owned(),
                )
                .into());
            }
            Ok((None, Some(index)))
        }
    }
}

async fn put_cmd_palette_menu(
    connection: &mut SqliteConnection,
    id: &SharedId,
    menu: &CmdPaletteMenuValue,
) -> Written {
    let Some(root) = menu.menus.first() else {
        return Err(
            ReplicaApplyRefusal::Invalid("a command menu without a root".to_owned()).into(),
        );
    };
    let mut entries = Vec::new();
    for node in &menu.menus {
        let mut node_entries = Vec::with_capacity(node.entries.len());
        for entry in &node.entries {
            node_entries.push(menu_entry_target(&mut *connection, entry, menu.menus.len()).await?);
        }
        entries.push(node_entries);
    }
    let root_id = match menu_root_id(&mut *connection, id).await? {
        Some(root_id) => {
            sqlx::query("DELETE FROM cmd_palette_menu_entry WHERE root_cmd_palette_menu_id = ?1")
                .bind(root_id)
                .execute(&mut *connection)
                .await?;
            sqlx::query(
                "DELETE FROM cmd_palette_menu \
                 WHERE root_cmd_palette_menu_id = ?1 AND cmd_palette_menu_id <> ?1",
            )
            .bind(root_id)
            .execute(&mut *connection)
            .await?;
            sqlx::query(
                "UPDATE cmd_palette_menu SET display_name = ?2, icon_id = ?3 \
                 WHERE cmd_palette_menu_id = ?1",
            )
            .bind(root_id)
            .bind(&root.display_name)
            .bind(&root.icon_id)
            .execute(&mut *connection)
            .await?;
            root_id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO cmd_palette_menu \
                 (cmd_palette_menu_id, root_cmd_palette_menu_id, display_name, icon_id, shared_id) \
                 SELECT ifnull(max(cmd_palette_menu_id), 0) + 1, \
                     ifnull(max(cmd_palette_menu_id), 0) + 1, ?1, ?2, ?3 \
                 FROM cmd_palette_menu RETURNING cmd_palette_menu_id",
            )
            .bind(&root.display_name)
            .bind(&root.icon_id)
            .bind(id.as_str())
            .fetch_one(&mut *connection)
            .await?
        }
    };
    let mut menu_ids = vec![root_id];
    for node in menu.menus.iter().skip(1) {
        let menu_id: i64 = sqlx::query_scalar(
            "INSERT INTO cmd_palette_menu (root_cmd_palette_menu_id, display_name, icon_id) \
             VALUES (?1, ?2, ?3) RETURNING cmd_palette_menu_id",
        )
        .bind(root_id)
        .bind(&node.display_name)
        .bind(&node.icon_id)
        .fetch_one(&mut *connection)
        .await?;
        menu_ids.push(menu_id);
    }
    for (menu_id, node_entries) in menu_ids.iter().zip(entries) {
        for (position, (action, submenu)) in node_entries.into_iter().enumerate() {
            sqlx::query(
                "INSERT INTO cmd_palette_menu_entry (root_cmd_palette_menu_id, \
                 cmd_palette_menu_id, position, terminal_action_id, child_cmd_palette_menu_id) \
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )
            .bind(root_id)
            .bind(menu_id)
            .bind(i64::try_from(position).context("positioning a menu entry")?)
            .bind(action)
            .bind(submenu.map(|index| menu_ids[index]))
            .execute(&mut *connection)
            .await?;
        }
    }
    Ok(())
}

async fn put_controls(
    connection: &mut SqliteConnection,
    id: &SharedId,
    controls: &TerminalControlsValue,
) -> Written {
    let mut placements = Vec::new();
    for variant in &controls.variants {
        for placement in &variant.placements {
            placements.push((
                variant.keyboard_shown,
                placement.position,
                control_id(&mut *connection, &placement.control).await?,
                placement.x,
                placement.y,
            ));
        }
    }
    let existing = row_id(
        &mut *connection,
        "SELECT terminal_controls_id FROM terminal_controls WHERE shared_id = ?1",
        id.as_str(),
    )
    .await?;
    let controls_id = match existing {
        Some(controls_id) => {
            sqlx::query(
                "UPDATE terminal_controls SET title = ?2, revision = revision + 1 \
                 WHERE terminal_controls_id = ?1",
            )
            .bind(controls_id)
            .bind(&controls.title)
            .execute(&mut *connection)
            .await?;
            sqlx::query("DELETE FROM terminal_control_variant WHERE terminal_controls_id = ?1")
                .bind(controls_id)
                .execute(&mut *connection)
                .await?;
            controls_id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO terminal_controls (title, shared_id) VALUES (?1, ?2) \
                 RETURNING terminal_controls_id",
            )
            .bind(&controls.title)
            .bind(id.as_str())
            .fetch_one(&mut *connection)
            .await?
        }
    };
    for variant in &controls.variants {
        sqlx::query(
            "INSERT INTO terminal_control_variant (terminal_controls_id, keyboard_shown, \
             viewport_width, viewport_height, screen_width, screen_height) \
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(controls_id)
        .bind(variant.keyboard_shown)
        .bind(variant.viewport_width)
        .bind(variant.viewport_height)
        .bind(variant.screen_width)
        .bind(variant.screen_height)
        .execute(&mut *connection)
        .await?;
    }
    for (keyboard_shown, position, control, x, y) in placements {
        sqlx::query(
            "INSERT INTO terminal_control_placement (terminal_controls_id, keyboard_shown, \
             position, terminal_control_id, x, y) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        )
        .bind(controls_id)
        .bind(keyboard_shown)
        .bind(i64::from(position))
        .bind(control)
        .bind(x)
        .bind(y)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

async fn put_layout(
    connection: &mut SqliteConnection,
    id: &SharedId,
    layout: &TerminalLayoutValue,
) -> Written {
    let menu = menu_root_id(&mut *connection, &layout.cmd_palette_menu)
        .await?
        .ok_or_else(|| missing(format!("command menu {}", layout.cmd_palette_menu)))?;
    let keybar = row_id(
        &mut *connection,
        "SELECT terminal_keybar_id FROM terminal_keybar WHERE shared_id = ?1",
        layout.keybar.as_str(),
    )
    .await?
    .ok_or_else(|| missing(format!("keybar {}", layout.keybar)))?;
    let controls = row_id(
        &mut *connection,
        "SELECT terminal_controls_id FROM terminal_controls WHERE shared_id = ?1",
        layout.controls.as_str(),
    )
    .await?
    .ok_or_else(|| missing(format!("controls {}", layout.controls)))?;
    let existing = row_id(
        &mut *connection,
        "SELECT terminal_layout_id FROM terminal_layout WHERE shared_id = ?1",
        id.as_str(),
    )
    .await?;
    let layout_id = match existing {
        Some(layout_id) => {
            sqlx::query(
                "UPDATE terminal_layout SET title = ?2, icon_id = ?3, color = ?4, \
                 cmd_palette_menu_id = ?5, terminal_keybar_id = ?6 WHERE terminal_layout_id = ?1",
            )
            .bind(layout_id)
            .bind(&layout.title)
            .bind(&layout.icon_id)
            .bind(&layout.color)
            .bind(menu)
            .bind(keybar)
            .execute(&mut *connection)
            .await?;
            layout_id
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO terminal_layout (title, icon_id, color, cmd_palette_menu_id, \
                 terminal_keybar_id, shared_id) VALUES (?1, ?2, ?3, ?4, ?5, ?6) \
                 RETURNING terminal_layout_id",
            )
            .bind(&layout.title)
            .bind(&layout.icon_id)
            .bind(&layout.color)
            .bind(menu)
            .bind(keybar)
            .bind(id.as_str())
            .fetch_one(&mut *connection)
            .await?
        }
    };
    sqlx::query(
        "INSERT INTO terminal_layout_controls (terminal_layout_id, terminal_controls_id) \
         VALUES (?1, ?2) ON CONFLICT (terminal_layout_id) DO UPDATE SET \
         terminal_controls_id = excluded.terminal_controls_id",
    )
    .bind(layout_id)
    .bind(controls)
    .execute(connection)
    .await?;
    Ok(())
}

/// Stamps a record a deletion changed beyond its own, at the deletion's version when it has one.
async fn stamp_cascaded(
    connection: &mut SqliteConnection,
    id: &WorkspaceRecordId,
    version: Option<&ReplicaVersion>,
) -> Written {
    match version {
        Some(version) => stamp_record_at(connection, id, version).await?,
        None => stamp_record(connection, id, false).await?,
    }
    Ok(())
}

/// Deletes a layout, which clears it from the profiles, projects, and tools that used it, and
/// stamps those records, since this box may hold some its peer does not.
async fn delete_layout(
    tx: &mut SqliteAppDbTransaction,
    id: &SharedId,
    version: Option<&ReplicaVersion>,
) -> Written {
    before_project_write(tx).await;
    let connection = tx.connection();
    let profiles: Vec<String> = sqlx::query_scalar(
        "SELECT profile.shared_id FROM profile JOIN terminal_layout AS layout \
         ON layout.terminal_layout_id = profile.terminal_layout_id \
         WHERE layout.shared_id = ?1 AND profile.shared_id IS NOT NULL",
    )
    .bind(id.as_str())
    .fetch_all(&mut *connection)
    .await?;
    let projects: Vec<String> = sqlx::query_scalar(
        "SELECT project.project_id FROM project JOIN terminal_layout AS layout \
         ON layout.terminal_layout_id = project.terminal_layout_id WHERE layout.shared_id = ?1",
    )
    .bind(id.as_str())
    .fetch_all(&mut *connection)
    .await?;
    let tools: Vec<String> = sqlx::query_scalar(
        "SELECT tool.terminal_tool FROM terminal_tool_layout AS tool \
         JOIN terminal_layout AS layout ON layout.terminal_layout_id = tool.terminal_layout_id \
         WHERE layout.shared_id = ?1",
    )
    .bind(id.as_str())
    .fetch_all(&mut *connection)
    .await?;
    sqlx::query("DELETE FROM terminal_layout WHERE shared_id = ?1")
        .bind(id.as_str())
        .execute(&mut *connection)
        .await?;
    for profile in profiles {
        let id = SharedId::try_new(profile).context("decoding a profile's shared ID")?;
        stamp_cascaded(&mut *connection, &WorkspaceRecordId::Profile(id), version).await?;
    }
    for project in projects {
        let id = ProjectId::try_new(project).context("decoding a project ID")?;
        stamp_cascaded(&mut *connection, &WorkspaceRecordId::Project(id), version).await?;
    }
    for tool in tools {
        let tool = TerminalTool::parse(&tool).context("decoding a tool's name")?;
        stamp_cascaded(
            &mut *connection,
            &WorkspaceRecordId::TerminalToolLayout(tool),
            version,
        )
        .await?;
    }
    Ok(())
}

async fn put_tool_layout(
    connection: &mut SqliteConnection,
    tool: TerminalTool,
    value: &TerminalToolLayoutValue,
) -> Written {
    let layout = optional_layout_id(&mut *connection, value.terminal_layout.as_ref()).await?;
    sqlx::query(
        "INSERT INTO terminal_tool_layout (terminal_tool, terminal_layout_id) VALUES (?1, ?2) \
         ON CONFLICT (terminal_tool) DO UPDATE SET terminal_layout_id = excluded.terminal_layout_id",
    )
    .bind(tool.as_str())
    .bind(layout)
    .execute(connection)
    .await?;
    Ok(())
}

async fn put_system_settings(
    connection: &mut SqliteConnection,
    settings: &SystemSettingsValue,
) -> Written {
    let layout = layout_id(&mut *connection, &settings.default_terminal_layout).await?;
    sqlx::query(
        "UPDATE system_settings SET file_icon_theme = ?1, terminal_tab_title_mode = ?2, \
         default_terminal_layout_id = ?3 WHERE system_settings_id = 1",
    )
    .bind(&settings.file_icon_theme)
    .bind(&settings.terminal_tab_title_mode)
    .bind(layout)
    .execute(connection)
    .await?;
    Ok(())
}

/// Writes a project with its groups; when that makes it active or inactive here, positions it in
/// its profiles as pausing and resuming here would, and returns those profiles.
async fn put_project(
    connection: &mut SqliteConnection,
    id: &ProjectId,
    project: &ProjectValue,
) -> Written<Vec<ProfileId>> {
    let layout = optional_layout_id(&mut *connection, project.terminal_layout.as_ref()).await?;
    let was_inactive: Option<bool> = sqlx::query_scalar(
        "SELECT paused_at IS NOT NULL OR unmanaged_at IS NOT NULL FROM project \
         WHERE project_id = ?1",
    )
    .bind(id.as_ref())
    .fetch_optional(&mut *connection)
    .await?;
    sqlx::query(
        "INSERT INTO project (project_id, display_name, directory, mux_session_name, color, \
             appearance_icon, appearance_color_override, created_at, paused_at, \
             viewable_extensions, file_ignore_mode, upload_directory_kind, upload_directory, \
             push_notifications_enabled, terminal_tab_title, quick_read_mode, terminal_layout_id, \
             git_remote, affiliation, include_in_full_export, paused_by, unmanaged_at, \
             build_delivery) \
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, \
             ?18, ?19, ?20, ?21, ?22, ?23) \
         ON CONFLICT (project_id) DO UPDATE SET \
             display_name = excluded.display_name, directory = excluded.directory, \
             mux_session_name = excluded.mux_session_name, color = excluded.color, \
             appearance_icon = excluded.appearance_icon, \
             appearance_color_override = excluded.appearance_color_override, \
             created_at = excluded.created_at, paused_at = excluded.paused_at, \
             viewable_extensions = excluded.viewable_extensions, \
             file_ignore_mode = excluded.file_ignore_mode, \
             upload_directory_kind = excluded.upload_directory_kind, \
             upload_directory = excluded.upload_directory, \
             push_notifications_enabled = excluded.push_notifications_enabled, \
             terminal_tab_title = excluded.terminal_tab_title, \
             quick_read_mode = excluded.quick_read_mode, \
             terminal_layout_id = excluded.terminal_layout_id, \
             git_remote = excluded.git_remote, affiliation = excluded.affiliation, \
             include_in_full_export = excluded.include_in_full_export, \
             paused_by = excluded.paused_by, unmanaged_at = excluded.unmanaged_at, \
             build_delivery = excluded.build_delivery",
    )
    .bind(id.as_ref())
    .bind(&project.display_name)
    .bind(&project.directory)
    .bind(&project.mux_session_name)
    .bind(project.color.as_deref())
    .bind(&project.appearance_icon)
    .bind(project.appearance_color_override.as_deref())
    .bind(&project.created_at)
    .bind(project.paused_at.as_deref())
    .bind(&project.viewable_extensions)
    .bind(&project.file_ignore_mode)
    .bind(&project.upload_directory_kind)
    .bind(&project.upload_directory)
    .bind(project.push_notifications_enabled)
    .bind(&project.terminal_tab_title)
    .bind(&project.quick_read_mode)
    .bind(layout)
    .bind(project.git_remote.as_deref())
    .bind(&project.affiliation)
    .bind(project.include_in_full_export)
    .bind(project.paused_by.as_deref())
    .bind(project.unmanaged_at.as_deref())
    .bind(&project.build_delivery)
    .execute(&mut *connection)
    .await?;
    sqlx::query("DELETE FROM project_group WHERE project_id = ?1")
        .bind(id.as_ref())
        .execute(&mut *connection)
        .await?;
    for group in &project.groups {
        sqlx::query("INSERT INTO project_group (project_id, group_name) VALUES (?1, ?2)")
            .bind(id.as_ref())
            .bind(group)
            .execute(&mut *connection)
            .await?;
    }
    let inactive = project.paused_at.is_some() || project.unmanaged_at.is_some();
    if was_inactive.is_none_or(|was_inactive| was_inactive == inactive) {
        return Ok(Vec::new());
    }
    let profiles: Vec<i64> =
        sqlx::query_scalar("SELECT profile_id FROM profile_project WHERE project_id = ?1")
            .bind(id.as_ref())
            .fetch_all(&mut *connection)
            .await?;
    let mut changed = Vec::with_capacity(profiles.len());
    for profile in profiles {
        position_profile_projects(&mut *connection, profile).await?;
        changed.push(ProfileId::try_new(profile).context("decoding a profile ID")?);
    }
    Ok(changed)
}

/// Gives a profile's active projects consecutive positions in their order, those without one
/// last, and its paused or unmanaged projects none, which is what pausing and resuming here leave.
async fn position_profile_projects(connection: &mut SqliteConnection, profile: i64) -> Written {
    let active: Vec<String> = sqlx::query_scalar(
        "SELECT member.project_id FROM profile_project AS member \
         JOIN project ON project.project_id = member.project_id \
         WHERE member.profile_id = ?1 AND project.paused_at IS NULL \
           AND project.unmanaged_at IS NULL \
         ORDER BY member.position IS NULL, member.position, member.project_id",
    )
    .bind(profile)
    .fetch_all(&mut *connection)
    .await?;
    sqlx::query("UPDATE profile_project SET position = NULL WHERE profile_id = ?1")
        .bind(profile)
        .execute(&mut *connection)
        .await?;
    for (position, project) in active.iter().enumerate() {
        sqlx::query(
            "UPDATE profile_project SET position = ?3 WHERE profile_id = ?1 AND project_id = ?2",
        )
        .bind(profile)
        .bind(project)
        .bind(i64::try_from(position).context("positioning a profile's project")?)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

/// Deletes a project, which removes it from the profiles that held it; stamps their projects,
/// since this box may hold memberships its peer does not, and returns those profiles.
async fn delete_project(
    tx: &mut SqliteAppDbTransaction,
    id: &ProjectId,
    version: Option<&ReplicaVersion>,
) -> Written<Vec<ProfileId>> {
    before_project_write(tx).await;
    let connection = tx.connection();
    let profiles: Vec<(i64, Option<String>)> = sqlx::query_as(
        "SELECT profile.profile_id, profile.shared_id FROM profile_project \
         JOIN profile ON profile.profile_id = profile_project.profile_id \
         WHERE profile_project.project_id = ?1",
    )
    .bind(id.as_ref())
    .fetch_all(&mut *connection)
    .await?;
    sqlx::query("DELETE FROM project WHERE project_id = ?1")
        .bind(id.as_ref())
        .execute(&mut *connection)
        .await?;
    let mut changed = Vec::with_capacity(profiles.len());
    for (profile, shared_id) in profiles {
        if let Some(shared_id) = shared_id {
            let shared_id = SharedId::try_new(shared_id).context("decoding a shared ID")?;
            stamp_cascaded(
                &mut *connection,
                &WorkspaceRecordId::ProfileProjects(shared_id),
                version,
            )
            .await?;
        }
        changed.push(ProfileId::try_new(profile).context("decoding a profile ID")?);
    }
    Ok(changed)
}

async fn put_project_tabs(
    connection: &mut SqliteConnection,
    id: &ProjectId,
    tabs: &ProjectTabsValue,
) -> Written {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM project WHERE project_id = ?1)")
            .bind(id.as_ref())
            .fetch_one(&mut *connection)
            .await?;
    if !exists {
        return Err(missing(format!("project {id}")));
    }
    sqlx::query("DELETE FROM project_terminal_tab WHERE project_id = ?1")
        .bind(id.as_ref())
        .execute(&mut *connection)
        .await?;
    for (position, tab) in tabs.tabs.iter().enumerate() {
        sqlx::query(
            "INSERT INTO project_terminal_tab (project_id, host, session_name, position) \
             VALUES (?1, ?2, ?3, ?4)",
        )
        .bind(id.as_ref())
        .bind(tab.machine.as_ref())
        .bind(tab.session.as_ref())
        .bind(i64::try_from(position).context("positioning a saved tab")?)
        .execute(&mut *connection)
        .await?;
    }
    Ok(())
}

async fn put_profile(
    connection: &mut SqliteConnection,
    id: &SharedId,
    profile: &ProfileValue,
) -> Written {
    let layout = optional_layout_id(&mut *connection, profile.terminal_layout.as_ref()).await?;
    let existing = row_id(
        &mut *connection,
        "SELECT profile_id FROM profile WHERE shared_id = ?1",
        id.as_str(),
    )
    .await?;
    match existing {
        Some(profile_id) => {
            sqlx::query(
                "UPDATE profile SET name = ?2, file_filter = ?3, appearance_icon = ?4, \
                 appearance_color = ?5, terminal_layout_id = ?6 WHERE profile_id = ?1",
            )
            .bind(profile_id)
            .bind(&profile.name)
            .bind(&profile.file_filter)
            .bind(&profile.appearance_icon)
            .bind(&profile.appearance_color)
            .bind(layout)
            .execute(connection)
            .await?;
        }
        None => {
            sqlx::query(
                "INSERT INTO profile (name, position, file_filter, appearance_icon, \
                 appearance_color, terminal_layout_id, shared_id) \
                 SELECT ?1, ifnull(max(position) + 1, 0), ?2, ?3, ?4, ?5, ?6 FROM profile",
            )
            .bind(&profile.name)
            .bind(&profile.file_filter)
            .bind(&profile.appearance_icon)
            .bind(&profile.appearance_color)
            .bind(layout)
            .bind(id.as_str())
            .execute(connection)
            .await?;
        }
    }
    Ok(())
}

/// Orders the profiles as the record does, then the profiles it does not name in their order
/// here; positions first move past every position in use, since they are unique.
async fn put_profile_order(
    connection: &mut SqliteConnection,
    order: &ProfileOrderValue,
) -> Written {
    let held: Vec<(i64, Option<String>)> =
        sqlx::query_as("SELECT profile_id, shared_id FROM profile ORDER BY position")
            .fetch_all(&mut *connection)
            .await?;
    let mut ordered: Vec<i64> = order
        .profiles
        .iter()
        .filter_map(|wanted| {
            held.iter()
                .find(|(_, shared_id)| shared_id.as_deref() == Some(wanted.as_str()))
                .map(|(profile_id, _)| *profile_id)
        })
        .collect();
    for (profile_id, _) in &held {
        if !ordered.contains(profile_id) {
            ordered.push(*profile_id);
        }
    }
    sqlx::query(
        "UPDATE profile SET position = position + (SELECT ifnull(max(position), 0) + 1 FROM profile)",
    )
    .execute(&mut *connection)
    .await?;
    for (position, profile_id) in ordered.into_iter().enumerate() {
        sqlx::query("UPDATE profile SET position = ?2 WHERE profile_id = ?1")
            .bind(profile_id)
            .bind(i64::try_from(position).context("positioning a profile")?)
            .execute(&mut *connection)
            .await?;
    }
    Ok(())
}

async fn put_profile_projects(
    connection: &mut SqliteConnection,
    id: &SharedId,
    projects: &ProfileProjectsValue,
) -> Written<ProfileId> {
    let profile_id = row_id(
        &mut *connection,
        "SELECT profile_id FROM profile WHERE shared_id = ?1",
        id.as_str(),
    )
    .await?
    .ok_or_else(|| missing(format!("profile {id}")))?;
    // Whether each project is active here decides its position, whatever the peer held, so a
    // project paused on one box and moved on the other is neither shown paused nor hidden.
    let mut positioned = Vec::with_capacity(projects.shown.len() + projects.paused.len());
    let mut next_position = 0_i64;
    for project in projects.shown.iter().chain(&projects.paused) {
        let paused: Option<bool> = sqlx::query_scalar(
            "SELECT paused_at IS NOT NULL OR unmanaged_at IS NOT NULL FROM project \
             WHERE project_id = ?1",
        )
        .bind(project.as_ref())
        .fetch_optional(&mut *connection)
        .await?;
        let position = match paused {
            None => return Err(missing(format!("project {project}"))),
            Some(true) => None,
            Some(false) => {
                next_position += 1;
                Some(next_position - 1)
            }
        };
        positioned.push((project, position));
    }
    sqlx::query("DELETE FROM profile_project WHERE profile_id = ?1")
        .bind(profile_id)
        .execute(&mut *connection)
        .await?;
    for (project, position) in positioned {
        sqlx::query(
            "INSERT INTO profile_project (profile_id, project_id, position) VALUES (?1, ?2, ?3)",
        )
        .bind(profile_id)
        .bind(project.as_ref())
        .bind(position)
        .execute(&mut *connection)
        .await?;
    }
    ProfileId::try_new(profile_id)
        .context("decoding a profile ID")
        .map_err(Failure::from)
}

async fn put_paired_device(
    connection: &mut SqliteConnection,
    id: &PairedDeviceId,
    device: &PairedDeviceValue,
) -> Written {
    sqlx::query(
        "INSERT INTO paired_device (device_id, credential_hash, label, origin, created_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (device_id) DO UPDATE SET \
             credential_hash = excluded.credential_hash, label = excluded.label, \
             origin = excluded.origin, created_at = excluded.created_at",
    )
    .bind(id.as_str())
    .bind(device.credential_hash.as_slice())
    .bind(&device.label)
    .bind(&device.origin)
    .bind(device.created_at)
    .execute(connection)
    .await?;
    Ok(())
}

/// Writes a device's passcode, which waits for its device to arrive.
async fn put_paired_device_passcode(
    connection: &mut SqliteConnection,
    id: &PairedDeviceId,
    passcode: &PairedDevicePasscodeValue,
) -> Written {
    let device: Option<i64> =
        sqlx::query_scalar("SELECT 1 FROM paired_device WHERE device_id = ?1")
            .bind(id.as_str())
            .fetch_optional(&mut *connection)
            .await?;
    if device.is_none() {
        return Err(missing(format!("device {}", id.as_str())));
    }
    let secrets = passcode.secrets.as_ref();
    sqlx::query(
        "INSERT INTO paired_device_passcode \
             (device_id, passcode_salt, passcode_hash, unlock_key, changed_at) \
         VALUES (?1, ?2, ?3, ?4, ?5) ON CONFLICT (device_id) DO UPDATE SET \
             passcode_salt = excluded.passcode_salt, passcode_hash = excluded.passcode_hash, \
             unlock_key = excluded.unlock_key, changed_at = excluded.changed_at",
    )
    .bind(id.as_str())
    .bind(secrets.map(|secrets| secrets.passcode_salt.as_slice()))
    .bind(secrets.map(|secrets| secrets.passcode_hash.as_slice()))
    .bind(secrets.map(|secrets| secrets.unlock_key.as_slice()))
    .bind(passcode.changed_at)
    .execute(connection)
    .await?;
    Ok(())
}
