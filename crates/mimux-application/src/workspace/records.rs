//! Reads each record's value from the tables that hold its aggregate.

use anyhow::Context as _;
use mimux_models::{
    MachineName, ProjectId, SessionName, TerminalBuiltInAction,
    connections::PairedDeviceId,
    terminal_controls::TerminalControlWidget,
    workspace::{
        CmdPaletteMenuEntryValue, CmdPaletteMenuNodeValue, CmdPaletteMenuValue,
        PairedDevicePasscodeValue, PairedDeviceValue, ProfileOrderValue, ProfileProjectsValue,
        ProfileValue, ProjectTabValue, ProjectTabsValue, ProjectValue, SharedId,
        SystemSettingsValue, TerminalActionPayloadValue, TerminalActionReference,
        TerminalActionValue, TerminalBuiltInActionValue, TerminalControlPlacementValue,
        TerminalControlReference, TerminalControlsValue, TerminalControlsVariantValue,
        TerminalKeybarValue, TerminalLayoutValue, TerminalToolLayoutValue,
        TerminalWidgetControlValue, WorkspaceRecordId, WorkspaceRecordValue,
    },
};
use sqlx::{Row as _, SqliteConnection, sqlite::SqliteRow};

/// The value `id`'s aggregate holds now, or `None` when the aggregate does not exist.
pub(crate) async fn read_value(
    connection: &mut SqliteConnection,
    id: &WorkspaceRecordId,
) -> anyhow::Result<Option<WorkspaceRecordValue>> {
    match id {
        WorkspaceRecordId::TerminalAction(id) => Ok(terminal_action(connection, id)
            .await?
            .map(WorkspaceRecordValue::TerminalAction)),
        WorkspaceRecordId::TerminalBuiltInAction(action) => {
            Ok(built_in_action(connection, *action)
                .await?
                .map(WorkspaceRecordValue::TerminalBuiltInAction))
        }
        WorkspaceRecordId::TerminalWidgetControl(widget) => Ok(widget_control(connection, *widget)
            .await?
            .map(WorkspaceRecordValue::TerminalWidgetControl)),
        WorkspaceRecordId::TerminalKeybar(id) => Ok(keybar(connection, id)
            .await?
            .map(WorkspaceRecordValue::TerminalKeybar)),
        WorkspaceRecordId::CmdPaletteMenu(id) => Ok(cmd_palette_menu(connection, id)
            .await?
            .map(WorkspaceRecordValue::CmdPaletteMenu)),
        WorkspaceRecordId::TerminalControls(id) => Ok(controls(connection, id)
            .await?
            .map(WorkspaceRecordValue::TerminalControls)),
        WorkspaceRecordId::TerminalLayout(id) => Ok(layout(connection, id)
            .await?
            .map(WorkspaceRecordValue::TerminalLayout)),
        WorkspaceRecordId::SystemSettings => Ok(system_settings(connection)
            .await?
            .map(WorkspaceRecordValue::SystemSettings)),
        WorkspaceRecordId::TerminalToolLayout(tool) => Ok(tool_layout(connection, tool.as_str())
            .await?
            .map(WorkspaceRecordValue::TerminalToolLayout)),
        WorkspaceRecordId::Project(id) => Ok(project(connection, id)
            .await?
            .map(|project| WorkspaceRecordValue::Project(Box::new(project)))),
        WorkspaceRecordId::ProjectTabs(id) => Ok(project_tabs(connection, id)
            .await?
            .map(WorkspaceRecordValue::ProjectTabs)),
        WorkspaceRecordId::Profile(id) => Ok(profile(connection, id)
            .await?
            .map(WorkspaceRecordValue::Profile)),
        WorkspaceRecordId::ProfileOrder => Ok(Some(WorkspaceRecordValue::ProfileOrder(
            profile_order(connection).await?,
        ))),
        WorkspaceRecordId::ProfileProjects(id) => Ok(profile_projects(connection, id)
            .await?
            .map(WorkspaceRecordValue::ProfileProjects)),
        WorkspaceRecordId::PairedDevice(id) => Ok(paired_device(connection, id)
            .await?
            .map(WorkspaceRecordValue::PairedDevice)),
        WorkspaceRecordId::PairedDevicePasscode(id) => Ok(paired_device_passcode(connection, id)
            .await?
            .map(WorkspaceRecordValue::PairedDevicePasscode)),
    }
}

fn shared_id(value: String) -> anyhow::Result<SharedId> {
    SharedId::try_new(value).context("decoding a stored shared ID")
}

fn optional_shared_id(value: Option<String>) -> anyhow::Result<Option<SharedId>> {
    value.map(shared_id).transpose()
}

/// An action reference from a row that names an action's shared ID and built-in name.
fn action_reference(row: &SqliteRow) -> anyhow::Result<TerminalActionReference> {
    let built_in: Option<String> = row.try_get("built_in_action")?;
    if let Some(built_in) = built_in {
        return built_in
            .parse::<TerminalBuiltInAction>()
            .map(TerminalActionReference::BuiltIn)
            .context("decoding a stored built-in action");
    }
    let custom: Option<String> = row.try_get("action_shared_id")?;
    Ok(TerminalActionReference::Custom(shared_id(
        custom.context("a referenced custom action has no shared ID")?,
    )?))
}

async fn terminal_action(
    connection: &mut SqliteConnection,
    id: &SharedId,
) -> anyhow::Result<Option<TerminalActionValue>> {
    let row = sqlx::query(
        "SELECT action.terminal_action_kind, action.display_name, action.icon_id, \
             action.color_override, text.terminal_text, text.submit, \
             combination.key, combination.modifier, control.opacity_behavior \
         FROM terminal_action AS action \
         LEFT JOIN terminal_action_text AS text \
           ON text.terminal_action_id = action.terminal_action_id \
         LEFT JOIN terminal_action_key_combination AS combination \
           ON combination.terminal_action_id = action.terminal_action_id \
         LEFT JOIN terminal_control AS control \
           ON control.terminal_action_id = action.terminal_action_id \
         WHERE action.shared_id = ?1",
    )
    .bind(id.as_str())
    .fetch_optional(connection)
    .await
    .context("reading a custom terminal action")?;
    let Some(row) = row else {
        return Ok(None);
    };
    let kind: String = row.try_get("terminal_action_kind")?;
    let payload = match kind.as_str() {
        "text" => TerminalActionPayloadValue::Text {
            text: row
                .try_get::<Option<String>, _>("terminal_text")?
                .context("a text action has no text")?,
            submit: row
                .try_get::<Option<bool>, _>("submit")?
                .context("a text action has no submit flag")?,
        },
        "key_combination" => TerminalActionPayloadValue::KeyCombination {
            key: row
                .try_get::<Option<String>, _>("key")?
                .context("a key combination action has no key")?,
            modifier: row.try_get("modifier")?,
        },
        other => anyhow::bail!("custom terminal action of kind {other}"),
    };
    Ok(Some(TerminalActionValue {
        display_name: row.try_get("display_name")?,
        icon_id: row.try_get("icon_id")?,
        color_override: row.try_get("color_override")?,
        payload,
        control_opacity: row.try_get("opacity_behavior")?,
    }))
}

async fn built_in_action(
    connection: &mut SqliteConnection,
    action: TerminalBuiltInAction,
) -> anyhow::Result<Option<TerminalBuiltInActionValue>> {
    let row = sqlx::query(
        "SELECT action.display_name, action.icon_id, action.color_override, \
             control.opacity_behavior \
         FROM terminal_action_built_in AS built_in \
         JOIN terminal_action AS action ON action.terminal_action_id = built_in.terminal_action_id \
         LEFT JOIN terminal_control AS control \
           ON control.terminal_action_id = action.terminal_action_id \
         WHERE built_in.built_in_action = ?1",
    )
    .bind(action.as_str())
    .fetch_optional(connection)
    .await
    .context("reading a built-in terminal action")?;
    row.map(|row| {
        Ok(TerminalBuiltInActionValue {
            display_name: row.try_get("display_name")?,
            icon_id: row.try_get("icon_id")?,
            color_override: row.try_get("color_override")?,
            control_opacity: row.try_get("opacity_behavior")?,
        })
    })
    .transpose()
}

async fn widget_control(
    connection: &mut SqliteConnection,
    widget: TerminalControlWidget,
) -> anyhow::Result<Option<TerminalWidgetControlValue>> {
    let opacity = sqlx::query_scalar::<_, String>(
        "SELECT opacity_behavior FROM terminal_control WHERE widget = ?1",
    )
    .bind(widget.id())
    .fetch_optional(connection)
    .await
    .context("reading a widget control")?;
    Ok(opacity.map(|opacity| TerminalWidgetControlValue { opacity }))
}

async fn keybar(
    connection: &mut SqliteConnection,
    id: &SharedId,
) -> anyhow::Result<Option<TerminalKeybarValue>> {
    let row =
        sqlx::query("SELECT terminal_keybar_id, title FROM terminal_keybar WHERE shared_id = ?1")
            .bind(id.as_str())
            .fetch_optional(&mut *connection)
            .await
            .context("reading a terminal keybar")?;
    let Some(row) = row else {
        return Ok(None);
    };
    let keybar_id: i64 = row.try_get("terminal_keybar_id")?;
    let actions = sqlx::query(
        "SELECT action.shared_id AS action_shared_id, built_in.built_in_action \
         FROM terminal_keybar_action AS keybar_action \
         JOIN terminal_action AS action \
           ON action.terminal_action_id = keybar_action.terminal_action_id \
         LEFT JOIN terminal_action_built_in AS built_in \
           ON built_in.terminal_action_id = action.terminal_action_id \
         WHERE keybar_action.terminal_keybar_id = ?1 ORDER BY keybar_action.position",
    )
    .bind(keybar_id)
    .fetch_all(connection)
    .await
    .context("reading a terminal keybar's actions")?
    .iter()
    .map(action_reference)
    .collect::<anyhow::Result<_>>()?;
    Ok(Some(TerminalKeybarValue {
        title: row.try_get("title")?,
        actions,
    }))
}

async fn cmd_palette_menu(
    connection: &mut SqliteConnection,
    id: &SharedId,
) -> anyhow::Result<Option<CmdPaletteMenuValue>> {
    let root: Option<i64> = sqlx::query_scalar(
        "SELECT cmd_palette_menu_id FROM cmd_palette_menu \
         WHERE shared_id = ?1 AND root_cmd_palette_menu_id = cmd_palette_menu_id",
    )
    .bind(id.as_str())
    .fetch_optional(&mut *connection)
    .await
    .context("reading a command menu's root")?;
    let Some(root) = root else {
        return Ok(None);
    };
    let menus = sqlx::query(
        "SELECT cmd_palette_menu_id, display_name, icon_id FROM cmd_palette_menu \
         WHERE root_cmd_palette_menu_id = ?1 \
         ORDER BY cmd_palette_menu_id <> root_cmd_palette_menu_id, cmd_palette_menu_id",
    )
    .bind(root)
    .fetch_all(&mut *connection)
    .await
    .context("reading a command menu's menus")?;
    let menu_ids = menus
        .iter()
        .map(|row| row.try_get::<i64, _>("cmd_palette_menu_id"))
        .collect::<Result<Vec<_>, _>>()?;
    let mut nodes = menus
        .iter()
        .map(|row| {
            Ok(CmdPaletteMenuNodeValue {
                display_name: row.try_get("display_name")?,
                icon_id: row.try_get("icon_id")?,
                entries: Vec::new(),
            })
        })
        .collect::<anyhow::Result<Vec<_>>>()?;
    let entries = sqlx::query(
        "SELECT entry.cmd_palette_menu_id, entry.child_cmd_palette_menu_id, \
             action.shared_id AS action_shared_id, built_in.built_in_action \
         FROM cmd_palette_menu_entry AS entry \
         LEFT JOIN terminal_action AS action ON action.terminal_action_id = entry.terminal_action_id \
         LEFT JOIN terminal_action_built_in AS built_in \
           ON built_in.terminal_action_id = entry.terminal_action_id \
         WHERE entry.root_cmd_palette_menu_id = ?1 \
         ORDER BY entry.cmd_palette_menu_id, entry.position",
    )
    .bind(root)
    .fetch_all(connection)
    .await
    .context("reading a command menu's entries")?;
    let index_of = |menu: i64| {
        menu_ids
            .iter()
            .position(|id| *id == menu)
            .context("a command menu entry belongs to another graph")
    };
    for row in &entries {
        let menu = index_of(row.try_get("cmd_palette_menu_id")?)?;
        let child: Option<i64> = row.try_get("child_cmd_palette_menu_id")?;
        let entry = match child {
            Some(child) => CmdPaletteMenuEntryValue::Submenu(
                u32::try_from(index_of(child)?).context("numbering a submenu")?,
            ),
            None => CmdPaletteMenuEntryValue::Action(action_reference(row)?),
        };
        nodes[menu].entries.push(entry);
    }
    Ok(Some(CmdPaletteMenuValue { menus: nodes }))
}

async fn controls(
    connection: &mut SqliteConnection,
    id: &SharedId,
) -> anyhow::Result<Option<TerminalControlsValue>> {
    let row = sqlx::query(
        "SELECT terminal_controls_id, title FROM terminal_controls WHERE shared_id = ?1",
    )
    .bind(id.as_str())
    .fetch_optional(&mut *connection)
    .await
    .context("reading terminal controls")?;
    let Some(row) = row else {
        return Ok(None);
    };
    let controls_id: i64 = row.try_get("terminal_controls_id")?;
    let mut variants = sqlx::query(
        "SELECT keyboard_shown, viewport_width, viewport_height, screen_width, screen_height \
         FROM terminal_control_variant WHERE terminal_controls_id = ?1 ORDER BY keyboard_shown",
    )
    .bind(controls_id)
    .fetch_all(&mut *connection)
    .await
    .context("reading terminal control variants")?
    .iter()
    .map(|variant| {
        Ok(TerminalControlsVariantValue {
            keyboard_shown: variant.try_get("keyboard_shown")?,
            viewport_width: variant.try_get("viewport_width")?,
            viewport_height: variant.try_get("viewport_height")?,
            screen_width: variant.try_get("screen_width")?,
            screen_height: variant.try_get("screen_height")?,
            placements: Vec::new(),
        })
    })
    .collect::<anyhow::Result<Vec<_>>>()?;
    let placements = sqlx::query(
        "SELECT placement.keyboard_shown, placement.position, placement.x, placement.y, \
             control.widget, action.shared_id AS action_shared_id, built_in.built_in_action \
         FROM terminal_control_placement AS placement \
         JOIN terminal_control AS control \
           ON control.terminal_control_id = placement.terminal_control_id \
         LEFT JOIN terminal_action AS action ON action.terminal_action_id = control.terminal_action_id \
         LEFT JOIN terminal_action_built_in AS built_in \
           ON built_in.terminal_action_id = control.terminal_action_id \
         WHERE placement.terminal_controls_id = ?1 \
         ORDER BY placement.keyboard_shown, placement.position",
    )
    .bind(controls_id)
    .fetch_all(connection)
    .await
    .context("reading terminal control placements")?;
    for placement in &placements {
        let keyboard_shown: bool = placement.try_get("keyboard_shown")?;
        let widget: Option<String> = placement.try_get("widget")?;
        let control = match widget {
            Some(widget) => TerminalControlReference::Widget(
                TerminalControlWidget::try_from(widget.as_str())
                    .context("decoding a placed widget")?,
            ),
            None => TerminalControlReference::Action(action_reference(placement)?),
        };
        let variant = variants
            .iter_mut()
            .find(|variant| variant.keyboard_shown == keyboard_shown)
            .context("a control placement has no variant")?;
        variant.placements.push(TerminalControlPlacementValue {
            position: u8::try_from(placement.try_get::<i64, _>("position")?)
                .context("decoding a control placement position")?,
            control,
            x: placement.try_get("x")?,
            y: placement.try_get("y")?,
        });
    }
    Ok(Some(TerminalControlsValue {
        title: row.try_get("title")?,
        variants,
    }))
}

async fn layout(
    connection: &mut SqliteConnection,
    id: &SharedId,
) -> anyhow::Result<Option<TerminalLayoutValue>> {
    let row = sqlx::query(
        "SELECT layout.title, layout.icon_id, layout.color, menu.shared_id AS menu, \
             keybar.shared_id AS keybar, controls.shared_id AS controls \
         FROM terminal_layout AS layout \
         JOIN cmd_palette_menu AS menu ON menu.cmd_palette_menu_id = layout.cmd_palette_menu_id \
         JOIN terminal_keybar AS keybar ON keybar.terminal_keybar_id = layout.terminal_keybar_id \
         JOIN terminal_layout_controls AS layout_controls \
           ON layout_controls.terminal_layout_id = layout.terminal_layout_id \
         JOIN terminal_controls AS controls \
           ON controls.terminal_controls_id = layout_controls.terminal_controls_id \
         WHERE layout.shared_id = ?1",
    )
    .bind(id.as_str())
    .fetch_optional(connection)
    .await
    .context("reading a terminal layout")?;
    row.map(|row| {
        Ok(TerminalLayoutValue {
            title: row.try_get("title")?,
            icon_id: row.try_get("icon_id")?,
            color: row.try_get("color")?,
            cmd_palette_menu: shared_id(row.try_get("menu")?)?,
            keybar: shared_id(row.try_get("keybar")?)?,
            controls: shared_id(row.try_get("controls")?)?,
        })
    })
    .transpose()
}

async fn system_settings(
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<SystemSettingsValue>> {
    let row = sqlx::query(
        "SELECT settings.file_icon_theme, settings.terminal_tab_title_mode, \
             layout.shared_id AS default_layout \
         FROM system_settings AS settings \
         JOIN terminal_layout AS layout \
           ON layout.terminal_layout_id = settings.default_terminal_layout_id",
    )
    .fetch_optional(connection)
    .await
    .context("reading the shared system settings")?;
    row.map(|row| {
        Ok(SystemSettingsValue {
            file_icon_theme: row.try_get("file_icon_theme")?,
            terminal_tab_title_mode: row.try_get("terminal_tab_title_mode")?,
            default_terminal_layout: shared_id(row.try_get("default_layout")?)?,
        })
    })
    .transpose()
}

async fn tool_layout(
    connection: &mut SqliteConnection,
    tool: &str,
) -> anyhow::Result<Option<TerminalToolLayoutValue>> {
    let row = sqlx::query(
        "SELECT layout.shared_id AS layout FROM terminal_tool_layout AS tool \
         LEFT JOIN terminal_layout AS layout \
           ON layout.terminal_layout_id = tool.terminal_layout_id \
         WHERE tool.terminal_tool = ?1",
    )
    .bind(tool)
    .fetch_optional(connection)
    .await
    .context("reading a tool's layout")?;
    row.map(|row| {
        Ok(TerminalToolLayoutValue {
            terminal_layout: optional_shared_id(row.try_get("layout")?)?,
        })
    })
    .transpose()
}

async fn project(
    connection: &mut SqliteConnection,
    id: &ProjectId,
) -> anyhow::Result<Option<ProjectValue>> {
    let row = sqlx::query(
        "SELECT project.display_name, project.directory, project.mux_session_name, \
             project.color, project.appearance_icon, project.appearance_color_override, \
             project.created_at, project.paused_at, project.viewable_extensions, \
             project.file_ignore_mode, project.upload_directory_kind, project.upload_directory, \
             project.push_notifications_enabled, project.terminal_tab_title, \
             project.quick_read_mode, layout.shared_id AS layout, project.git_remote, \
             project.affiliation, project.include_in_full_export, project.build_delivery, \
             project.paused_by, project.unmanaged_at \
         FROM project \
         LEFT JOIN terminal_layout AS layout \
           ON layout.terminal_layout_id = project.terminal_layout_id \
         WHERE project.project_id = ?1",
    )
    .bind(id.as_ref())
    .fetch_optional(&mut *connection)
    .await
    .context("reading a project")?;
    let Some(row) = row else {
        return Ok(None);
    };
    let groups = sqlx::query_scalar(
        "SELECT group_name FROM project_group WHERE project_id = ?1 ORDER BY group_name",
    )
    .bind(id.as_ref())
    .fetch_all(connection)
    .await
    .context("reading a project's groups")?;
    Ok(Some(ProjectValue {
        display_name: row.try_get("display_name")?,
        directory: row.try_get("directory")?,
        mux_session_name: row.try_get("mux_session_name")?,
        color: row.try_get("color")?,
        appearance_icon: row.try_get("appearance_icon")?,
        appearance_color_override: row.try_get("appearance_color_override")?,
        created_at: row.try_get("created_at")?,
        paused_at: row.try_get("paused_at")?,
        viewable_extensions: row.try_get("viewable_extensions")?,
        file_ignore_mode: row.try_get("file_ignore_mode")?,
        upload_directory_kind: row.try_get("upload_directory_kind")?,
        upload_directory: row.try_get("upload_directory")?,
        push_notifications_enabled: row.try_get("push_notifications_enabled")?,
        terminal_tab_title: row.try_get("terminal_tab_title")?,
        quick_read_mode: row.try_get("quick_read_mode")?,
        terminal_layout: optional_shared_id(row.try_get("layout")?)?,
        git_remote: row.try_get("git_remote")?,
        affiliation: row.try_get("affiliation")?,
        groups,
        include_in_full_export: row.try_get("include_in_full_export")?,
        build_delivery: row.try_get("build_delivery")?,
        paused_by: row.try_get("paused_by")?,
        unmanaged_at: row.try_get("unmanaged_at")?,
    }))
}

async fn project_tabs(
    connection: &mut SqliteConnection,
    id: &ProjectId,
) -> anyhow::Result<Option<ProjectTabsValue>> {
    let exists =
        sqlx::query_scalar::<_, bool>("SELECT EXISTS(SELECT 1 FROM project WHERE project_id = ?1)")
            .bind(id.as_ref())
            .fetch_one(&mut *connection)
            .await
            .context("checking a project for its tabs")?;
    if !exists {
        return Ok(None);
    }
    let tabs = sqlx::query(
        "SELECT ifnull(tab.host, (SELECT name FROM local_machine)) AS machine, tab.session_name \
         FROM project_terminal_tab AS tab WHERE tab.project_id = ?1 ORDER BY tab.position",
    )
    .bind(id.as_ref())
    .fetch_all(connection)
    .await
    .context("reading a project's saved tabs")?
    .iter()
    .map(|row| {
        Ok(ProjectTabValue {
            machine: MachineName::try_new(
                row.try_get::<Option<String>, _>("machine")?
                    .context("a saved tab names no machine before this one is named")?,
            )
            .context("decoding a saved tab's machine")?,
            session: SessionName::try_new(row.try_get("session_name")?)
                .context("decoding a saved tab's session")?,
        })
    })
    .collect::<anyhow::Result<_>>()?;
    Ok(Some(ProjectTabsValue { tabs }))
}

async fn profile(
    connection: &mut SqliteConnection,
    id: &SharedId,
) -> anyhow::Result<Option<ProfileValue>> {
    let row = sqlx::query(
        "SELECT profile.name, profile.file_filter, profile.appearance_icon, \
             profile.appearance_color, layout.shared_id AS layout \
         FROM profile \
         LEFT JOIN terminal_layout AS layout \
           ON layout.terminal_layout_id = profile.terminal_layout_id \
         WHERE profile.shared_id = ?1",
    )
    .bind(id.as_str())
    .fetch_optional(connection)
    .await
    .context("reading a profile")?;
    row.map(|row| {
        Ok(ProfileValue {
            name: row.try_get("name")?,
            file_filter: row.try_get("file_filter")?,
            appearance_icon: row.try_get("appearance_icon")?,
            appearance_color: row.try_get("appearance_color")?,
            terminal_layout: optional_shared_id(row.try_get("layout")?)?,
        })
    })
    .transpose()
}

async fn profile_order(connection: &mut SqliteConnection) -> anyhow::Result<ProfileOrderValue> {
    let profiles = sqlx::query_scalar::<_, String>(
        "SELECT shared_id FROM profile WHERE shared_id IS NOT NULL ORDER BY position",
    )
    .fetch_all(connection)
    .await
    .context("reading the profile order")?
    .into_iter()
    .map(shared_id)
    .collect::<anyhow::Result<_>>()?;
    Ok(ProfileOrderValue { profiles })
}

async fn profile_projects(
    connection: &mut SqliteConnection,
    id: &SharedId,
) -> anyhow::Result<Option<ProfileProjectsValue>> {
    let profile: Option<i64> =
        sqlx::query_scalar("SELECT profile_id FROM profile WHERE shared_id = ?1")
            .bind(id.as_str())
            .fetch_optional(&mut *connection)
            .await
            .context("reading a profile for its projects")?;
    let Some(profile) = profile else {
        return Ok(None);
    };
    let rows = sqlx::query(
        "SELECT project_id, position FROM profile_project WHERE profile_id = ?1 \
         ORDER BY position IS NULL, position, project_id",
    )
    .bind(profile)
    .fetch_all(connection)
    .await
    .context("reading a profile's projects")?;
    let mut value = ProfileProjectsValue {
        shown: Vec::new(),
        paused: Vec::new(),
    };
    for row in rows {
        let project = ProjectId::try_new(row.try_get("project_id")?)
            .context("decoding a profile's project")?;
        if row.try_get::<Option<i64>, _>("position")?.is_some() {
            value.shown.push(project);
        } else {
            value.paused.push(project);
        }
    }
    Ok(Some(value))
}

async fn paired_device(
    connection: &mut SqliteConnection,
    id: &PairedDeviceId,
) -> anyhow::Result<Option<PairedDeviceValue>> {
    let row = sqlx::query(
        "SELECT credential_hash, label, origin, created_at FROM paired_device \
         WHERE device_id = ?1",
    )
    .bind(id.as_str())
    .fetch_optional(connection)
    .await
    .context("reading a paired device")?;
    row.map(|row| {
        Ok(PairedDeviceValue {
            credential_hash: row
                .try_get::<Vec<u8>, _>("credential_hash")?
                .try_into()
                .ok()
                .context("a stored credential hash is not 32 bytes")?,
            label: row.try_get("label")?,
            origin: row.try_get("origin")?,
            created_at: row.try_get("created_at")?,
        })
    })
    .transpose()
}

async fn paired_device_passcode(
    connection: &mut SqliteConnection,
    id: &PairedDeviceId,
) -> anyhow::Result<Option<PairedDevicePasscodeValue>> {
    let row = sqlx::query_as::<_, crate::connections::PasscodeRow>(
        "SELECT passcode_salt, passcode_hash, unlock_key, changed_at \
         FROM paired_device_passcode WHERE device_id = ?1",
    )
    .bind(id.as_str())
    .fetch_optional(connection)
    .await
    .context("reading a paired device's passcode")?;
    row.map(crate::connections::decode_passcode_row)
        .transpose()
        .context("decoding a paired device's passcode")
}
