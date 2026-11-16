//! Workspace records on the wire: their values reference other records by the identities every
//! box shares, never by a database's row numbers.

use mimux_models::{
    MachineName, ProjectId, SessionName, TerminalBuiltInAction,
    terminal_controls::TerminalControlWidget,
    workspace::{
        CmdPaletteMenuEntryValue, CmdPaletteMenuNodeValue, CmdPaletteMenuValue,
        EncodedWorkspaceRecord, PairedDeviceValue, ProfileOrderValue, ProfileProjectsValue,
        ProfileValue, ProjectTabValue, ProjectTabsValue, ProjectValue, SharedId,
        SystemSettingsValue, TerminalActionPayloadValue, TerminalActionReference,
        TerminalActionValue, TerminalBuiltInActionValue, TerminalControlPlacementValue,
        TerminalControlReference, TerminalControlsValue, TerminalControlsVariantValue,
        TerminalKeybarValue, TerminalLayoutValue, TerminalWidgetControlValue,
        UnreadWorkspaceRecord, WorkspaceAnnouncement, WorkspaceCursor, WorkspaceHlc,
        WorkspaceRecord, WorkspaceRecordId, WorkspaceRecordKind, WorkspaceRecordPage,
        WorkspaceRecordValue, WorkspaceStoreIncarnation, WorkspaceSyncRevision, WorkspaceVersion,
    },
};
use prost::Message as _;

use super::DecodeModelError;
use crate::{pb, streaming::FRAME_BYTES_MAX};

/// Bounds the records one response carries, below the stream's frame bound with room for the
/// frame's own fields.
const WORKSPACE_RECORDS_BYTES_MAX: usize = FRAME_BYTES_MAX - 64 * 1024;
/// What a repeated field adds to each element beyond its encoding: its tag and length.
const REPEATED_ELEMENT_OVERHEAD_BYTES: usize = 8;

/// Why a record from a peer cannot be read here.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DecodeWorkspaceRecordError {
    /// The peer runs a newer Mimux whose record kinds or values this build does not know; the
    /// record waits until this box is upgraded rather than reading as something else.
    #[error("the peer sent a {0} record this Mimux does not know; upgrade it")]
    Newer(&'static str),
    #[error(transparent)]
    Invalid(#[from] DecodeModelError),
}

impl From<&WorkspaceCursor> for pb::WorkspaceCursor {
    fn from(cursor: &WorkspaceCursor) -> Self {
        Self {
            incarnation: cursor.incarnation.get(),
            sync_rev: cursor.sync_rev.get(),
        }
    }
}

impl From<pb::WorkspaceCursor> for WorkspaceCursor {
    fn from(cursor: pb::WorkspaceCursor) -> Self {
        Self {
            incarnation: WorkspaceStoreIncarnation::new(cursor.incarnation),
            sync_rev: WorkspaceSyncRevision::new(cursor.sync_rev),
        }
    }
}

impl From<&WorkspaceAnnouncement> for pb::WorkspaceAnnouncement {
    fn from(announcement: &WorkspaceAnnouncement) -> Self {
        Self {
            machine: announcement.machine.to_string(),
            incarnation: announcement.incarnation.get(),
            sync_rev: announcement.sync_rev.get(),
            https_origin: None,
        }
    }
}

impl TryFrom<pb::WorkspaceAnnouncement> for WorkspaceAnnouncement {
    type Error = DecodeModelError;

    fn try_from(announcement: pb::WorkspaceAnnouncement) -> Result<Self, Self::Error> {
        Ok(Self {
            machine: MachineName::try_new(announcement.machine)
                .map_err(|_| DecodeModelError::InvalidField("announcement.machine"))?,
            incarnation: WorkspaceStoreIncarnation::new(announcement.incarnation),
            sync_rev: WorkspaceSyncRevision::new(announcement.sync_rev),
        })
    }
}

/// The responses that carry `page`, each within the stream's frame bound; every one but the last
/// runs through its own last record, and the last, sent even when empty, through the page's
/// revision, so a cursor moves past changes the page left out.
#[must_use]
pub fn workspace_records_responses(
    page: &WorkspaceRecordPage,
    committed: WorkspaceSyncRevision,
) -> Vec<pb::WatchWorkspaceResponse> {
    let mut responses = Vec::new();
    let mut batch: Vec<pb::WorkspaceRecord> = Vec::new();
    let mut batch_bytes = 0;
    for record in page.records() {
        let encoded = pb::WorkspaceRecord::from(record);
        let bytes = encoded.encoded_len() + REPEATED_ELEMENT_OVERHEAD_BYTES;
        if !batch.is_empty() && batch_bytes + bytes > WORKSPACE_RECORDS_BYTES_MAX {
            let through = batch.last().map_or(0, |record| record.sync_rev);
            responses.push(records_response(std::mem::take(&mut batch), through, true));
            batch_bytes = 0;
        }
        batch_bytes += bytes;
        batch.push(encoded);
    }
    responses.push(records_response(
        batch,
        page.through().get(),
        page.through() < committed,
    ));
    responses
}

const fn records_response(
    records: Vec<pb::WorkspaceRecord>,
    through: u64,
    more: bool,
) -> pb::WatchWorkspaceResponse {
    pb::WatchWorkspaceResponse {
        response: Some(pb::watch_workspace_response::Response::Records(
            pb::WorkspaceRecords {
                records,
                through_sync_rev: through,
                more,
            },
        )),
    }
}

/// Reads a page of a peer's records, failing at the first one this build cannot read.
pub fn decode_workspace_records(
    records: pb::WorkspaceRecords,
) -> Result<WorkspaceRecordPage, DecodeWorkspaceRecordError> {
    let decoded = records
        .records
        .into_iter()
        .map(WorkspaceRecord::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    WorkspaceRecordPage::try_new(
        decoded,
        WorkspaceSyncRevision::new(records.through_sync_rev),
    )
    .map_err(|_| DecodeModelError::InvalidField("records.through_sync_rev").into())
}

/// The longest kind and key a stored record names.
const RECORD_NAME_BYTES_MAX: usize = 64;

/// Decodes the records this build reads into a page, and keeps each one it cannot read, such as
/// a kind a newer peer added, apart, so that it holds back no other record. A record without a
/// readable identity and version fails the page, since nothing can keep it.
pub fn decode_readable_workspace_records(
    records: pb::WorkspaceRecords,
) -> Result<(WorkspaceRecordPage, Vec<UnreadWorkspaceRecord>), DecodeWorkspaceRecordError> {
    let mut readable = Vec::with_capacity(records.records.len());
    let mut unread = Vec::new();
    for record in records.records {
        let encoded = record.encode_to_vec();
        let (kind, key) = (record.kind.clone(), record.key.clone());
        let (version_hlc, version_machine) = (record.version_hlc, record.version_machine.clone());
        match WorkspaceRecord::try_from(record) {
            Ok(record) => readable.push(record),
            Err(reason) => {
                let named = (1..=RECORD_NAME_BYTES_MAX).contains(&kind.len())
                    && key.len() <= RECORD_NAME_BYTES_MAX;
                if !named || version_hlc < 0 {
                    return Err(DecodeModelError::InvalidField("records.records").into());
                }
                let machine = MachineName::try_new(version_machine)
                    .map_err(|_| DecodeModelError::InvalidField("records.version_machine"))?;
                unread.push(UnreadWorkspaceRecord {
                    record: EncodedWorkspaceRecord {
                        kind,
                        key,
                        version: WorkspaceVersion {
                            hlc: WorkspaceHlc::new(version_hlc),
                            machine,
                        },
                        encoded,
                    },
                    reason: reason.to_string(),
                });
            }
        }
    }
    let page = WorkspaceRecordPage::try_new(
        readable,
        WorkspaceSyncRevision::new(records.through_sync_rev),
    )
    .map_err(|_| DecodeModelError::InvalidField("records.through_sync_rev"))?;
    Ok((page, unread))
}

impl From<&WorkspaceRecord> for pb::WorkspaceRecord {
    fn from(record: &WorkspaceRecord) -> Self {
        Self {
            kind: record.id().kind().as_str().to_owned(),
            key: record.id().key().to_owned(),
            version_hlc: record.version().hlc.get(),
            version_machine: record.version().machine.to_string(),
            sync_rev: record.sync_rev().get(),
            deleted: record.value().is_none(),
            value: record.value().map(encode_value),
        }
    }
}

impl TryFrom<pb::WorkspaceRecord> for WorkspaceRecord {
    type Error = DecodeWorkspaceRecordError;

    fn try_from(record: pb::WorkspaceRecord) -> Result<Self, Self::Error> {
        let kind = WorkspaceRecordKind::parse(&record.kind)
            .ok_or(DecodeWorkspaceRecordError::Newer("kind of"))?;
        let id = WorkspaceRecordId::try_from_parts(kind, &record.key)
            .map_err(|_| DecodeModelError::InvalidField("record.key"))?;
        let version = WorkspaceVersion {
            hlc: WorkspaceHlc::new(record.version_hlc),
            machine: MachineName::try_new(record.version_machine)
                .map_err(|_| DecodeModelError::InvalidField("record.version_machine"))?,
        };
        let value = match (record.deleted, record.value) {
            (true, None) => None,
            (true, Some(_)) => return Err(DecodeModelError::InvalidField("record.deleted").into()),
            (false, None) => return Err(DecodeWorkspaceRecordError::Newer(kind.as_str())),
            (false, Some(value)) => Some(decode_value(value)?),
        };
        Self::try_new(
            id,
            version,
            WorkspaceSyncRevision::new(record.sync_rev),
            value,
        )
        .map_err(|_| DecodeModelError::InvalidField("record.value").into())
    }
}

fn encode_value(value: &WorkspaceRecordValue) -> pb::workspace_record::Value {
    use pb::workspace_record::Value;
    match value {
        WorkspaceRecordValue::TerminalAction(action) => {
            Value::TerminalAction(encode_terminal_action(action))
        }
        WorkspaceRecordValue::TerminalBuiltInAction(action) => {
            Value::TerminalBuiltInAction(pb::WorkspaceTerminalBuiltInAction {
                display_name: action.display_name.clone(),
                icon_id: action.icon_id.clone(),
                color_override: action.color_override.clone(),
                control_opacity: action.control_opacity.clone(),
            })
        }
        WorkspaceRecordValue::TerminalWidgetControl(control) => {
            Value::TerminalWidgetControl(pb::WorkspaceTerminalWidgetControl {
                opacity: control.opacity.clone(),
            })
        }
        WorkspaceRecordValue::TerminalKeybar(keybar) => {
            Value::TerminalKeybar(pb::WorkspaceTerminalKeybar {
                title: keybar.title.clone(),
                actions: keybar.actions.iter().map(encode_action_reference).collect(),
            })
        }
        WorkspaceRecordValue::CmdPaletteMenu(menu) => {
            Value::CmdPaletteMenu(encode_cmd_palette_menu(menu))
        }
        WorkspaceRecordValue::TerminalControls(controls) => {
            Value::TerminalControls(encode_controls(controls))
        }
        WorkspaceRecordValue::TerminalLayout(layout) => {
            Value::TerminalLayout(pb::WorkspaceTerminalLayout {
                title: layout.title.clone(),
                icon_id: layout.icon_id.clone(),
                color: layout.color.clone(),
                cmd_palette_menu: layout.cmd_palette_menu.to_string(),
                keybar: layout.keybar.to_string(),
                controls: layout.controls.to_string(),
            })
        }
        WorkspaceRecordValue::SystemSettings(settings) => {
            Value::SystemSettings(pb::WorkspaceSystemSettings {
                file_icon_theme: settings.file_icon_theme.clone(),
                terminal_tab_title_mode: settings.terminal_tab_title_mode.clone(),
                default_terminal_layout: settings.default_terminal_layout.to_string(),
            })
        }
        WorkspaceRecordValue::Project(project) => Value::Project(encode_project(project)),
        WorkspaceRecordValue::ProjectTabs(tabs) => Value::ProjectTabs(pb::WorkspaceProjectTabs {
            tabs: tabs
                .tabs
                .iter()
                .map(|tab| pb::WorkspaceProjectTab {
                    machine: tab.machine.to_string(),
                    session: tab.session.to_string(),
                })
                .collect(),
        }),
        WorkspaceRecordValue::Profile(profile) => Value::Profile(pb::WorkspaceProfile {
            name: profile.name.clone(),
            file_filter: profile.file_filter.clone(),
            appearance_icon: profile.appearance_icon.clone(),
            appearance_color: profile.appearance_color.clone(),
            terminal_layout: profile.terminal_layout.as_ref().map(ToString::to_string),
        }),
        WorkspaceRecordValue::ProfileOrder(order) => {
            Value::ProfileOrder(pb::WorkspaceProfileOrder {
                profiles: order.profiles.iter().map(ToString::to_string).collect(),
            })
        }
        WorkspaceRecordValue::ProfileProjects(projects) => {
            Value::ProfileProjects(pb::WorkspaceProfileProjects {
                shown: projects.shown.iter().map(ToString::to_string).collect(),
                paused: projects.paused.iter().map(ToString::to_string).collect(),
            })
        }
        WorkspaceRecordValue::PairedDevice(device) => {
            Value::PairedDevice(pb::WorkspacePairedDevice {
                credential_hash: device.credential_hash.to_vec(),
                label: device.label.clone(),
                origin: device.origin.clone(),
                created_at: device.created_at,
            })
        }
    }
}

fn encode_terminal_action(action: &TerminalActionValue) -> pb::WorkspaceTerminalAction {
    use pb::workspace_terminal_action::Payload;
    pb::WorkspaceTerminalAction {
        display_name: action.display_name.clone(),
        icon_id: action.icon_id.clone(),
        color_override: action.color_override.clone(),
        payload: Some(match &action.payload {
            TerminalActionPayloadValue::Text { text, submit } => {
                Payload::Text(pb::WorkspaceTerminalActionText {
                    text: text.clone(),
                    submit: *submit,
                })
            }
            TerminalActionPayloadValue::KeyCombination { key, modifier } => {
                Payload::KeyCombination(pb::WorkspaceTerminalActionKeyCombination {
                    key: key.clone(),
                    modifier: modifier.clone(),
                })
            }
        }),
        control_opacity: action.control_opacity.clone(),
    }
}

fn encode_cmd_palette_menu(menu: &CmdPaletteMenuValue) -> pb::WorkspaceCmdPaletteMenu {
    use pb::workspace_cmd_palette_menu_entry::Entry;
    let encode_entry = |entry: &CmdPaletteMenuEntryValue| pb::WorkspaceCmdPaletteMenuEntry {
        entry: Some(match entry {
            CmdPaletteMenuEntryValue::Action(action) => {
                Entry::Action(encode_action_reference(action))
            }
            CmdPaletteMenuEntryValue::Submenu(index) => Entry::Submenu(*index),
        }),
    };
    pb::WorkspaceCmdPaletteMenu {
        menus: menu
            .menus
            .iter()
            .map(|node| pb::WorkspaceCmdPaletteMenuNode {
                display_name: node.display_name.clone(),
                icon_id: node.icon_id.clone(),
                entries: node.entries.iter().map(encode_entry).collect(),
            })
            .collect(),
    }
}

fn encode_controls(controls: &TerminalControlsValue) -> pb::WorkspaceTerminalControls {
    let encode_placement =
        |placement: &TerminalControlPlacementValue| pb::WorkspaceTerminalControlPlacement {
            position: u32::from(placement.position),
            control: Some(encode_control_reference(&placement.control)),
            x: placement.x,
            y: placement.y,
        };
    pb::WorkspaceTerminalControls {
        title: controls.title.clone(),
        variants: controls
            .variants
            .iter()
            .map(|variant| pb::WorkspaceTerminalControlsVariant {
                keyboard_shown: variant.keyboard_shown,
                viewport_width: variant.viewport_width,
                viewport_height: variant.viewport_height,
                screen_width: variant.screen_width,
                screen_height: variant.screen_height,
                placements: variant.placements.iter().map(encode_placement).collect(),
            })
            .collect(),
    }
}

fn encode_project(project: &ProjectValue) -> pb::WorkspaceProject {
    pb::WorkspaceProject {
        display_name: project.display_name.clone(),
        directory: project.directory.clone(),
        mux_session_name: project.mux_session_name.clone(),
        color: project.color.clone(),
        appearance_icon: project.appearance_icon.clone(),
        appearance_color_override: project.appearance_color_override.clone(),
        created_at: project.created_at.clone(),
        paused_at: project.paused_at.clone(),
        viewable_extensions: project.viewable_extensions.clone(),
        file_ignore_mode: project.file_ignore_mode.clone(),
        upload_directory_kind: project.upload_directory_kind.clone(),
        upload_directory: project.upload_directory.clone(),
        push_notifications_enabled: project.push_notifications_enabled,
        terminal_tab_title: project.terminal_tab_title.clone(),
        quick_read_mode: project.quick_read_mode.clone(),
        terminal_layout: project.terminal_layout.as_ref().map(ToString::to_string),
    }
}

fn decode_value(
    value: pb::workspace_record::Value,
) -> Result<WorkspaceRecordValue, DecodeWorkspaceRecordError> {
    use pb::workspace_record::Value;
    Ok(match value {
        Value::TerminalAction(action) => {
            WorkspaceRecordValue::TerminalAction(decode_terminal_action(action)?)
        }
        Value::TerminalBuiltInAction(action) => {
            WorkspaceRecordValue::TerminalBuiltInAction(TerminalBuiltInActionValue {
                display_name: action.display_name,
                icon_id: action.icon_id,
                color_override: action.color_override,
                control_opacity: action.control_opacity,
            })
        }
        Value::TerminalWidgetControl(control) => {
            WorkspaceRecordValue::TerminalWidgetControl(TerminalWidgetControlValue {
                opacity: control.opacity,
            })
        }
        Value::TerminalKeybar(keybar) => {
            WorkspaceRecordValue::TerminalKeybar(TerminalKeybarValue {
                title: keybar.title,
                actions: keybar
                    .actions
                    .into_iter()
                    .map(decode_action_reference)
                    .collect::<Result<_, _>>()?,
            })
        }
        Value::CmdPaletteMenu(menu) => {
            WorkspaceRecordValue::CmdPaletteMenu(decode_cmd_palette_menu(menu)?)
        }
        Value::TerminalControls(controls) => {
            WorkspaceRecordValue::TerminalControls(decode_controls(controls)?)
        }
        Value::TerminalLayout(layout) => {
            WorkspaceRecordValue::TerminalLayout(TerminalLayoutValue {
                title: layout.title,
                icon_id: layout.icon_id,
                color: layout.color,
                cmd_palette_menu: shared_id(layout.cmd_palette_menu, "layout.cmd_palette_menu")?,
                keybar: shared_id(layout.keybar, "layout.keybar")?,
                controls: shared_id(layout.controls, "layout.controls")?,
            })
        }
        Value::SystemSettings(settings) => {
            WorkspaceRecordValue::SystemSettings(SystemSettingsValue {
                file_icon_theme: settings.file_icon_theme,
                terminal_tab_title_mode: settings.terminal_tab_title_mode,
                default_terminal_layout: shared_id(
                    settings.default_terminal_layout,
                    "settings.default_terminal_layout",
                )?,
            })
        }
        Value::Project(project) => {
            WorkspaceRecordValue::Project(Box::new(decode_project(project)?))
        }
        Value::ProjectTabs(tabs) => WorkspaceRecordValue::ProjectTabs(decode_project_tabs(tabs)?),
        Value::Profile(profile) => WorkspaceRecordValue::Profile(ProfileValue {
            name: profile.name,
            file_filter: profile.file_filter,
            appearance_icon: profile.appearance_icon,
            appearance_color: profile.appearance_color,
            terminal_layout: profile
                .terminal_layout
                .map(|layout| shared_id(layout, "profile.terminal_layout"))
                .transpose()?,
        }),
        Value::ProfileOrder(order) => WorkspaceRecordValue::ProfileOrder(ProfileOrderValue {
            profiles: order
                .profiles
                .into_iter()
                .map(|profile| shared_id(profile, "profile_order.profiles"))
                .collect::<Result<_, _>>()?,
        }),
        Value::ProfileProjects(projects) => {
            WorkspaceRecordValue::ProfileProjects(ProfileProjectsValue {
                shown: project_ids(projects.shown)?,
                paused: project_ids(projects.paused)?,
            })
        }
        Value::PairedDevice(device) => WorkspaceRecordValue::PairedDevice(PairedDeviceValue {
            credential_hash: device
                .credential_hash
                .try_into()
                .map_err(|_| DecodeModelError::InvalidField("device.credential_hash"))?,
            label: device.label,
            origin: device.origin,
            created_at: device.created_at,
        }),
    })
}

fn decode_terminal_action(
    action: pb::WorkspaceTerminalAction,
) -> Result<TerminalActionValue, DecodeWorkspaceRecordError> {
    use pb::workspace_terminal_action::Payload;
    let payload = match action.payload.ok_or(DecodeWorkspaceRecordError::Newer(
        "terminal action payload of",
    ))? {
        Payload::Text(text) => TerminalActionPayloadValue::Text {
            text: text.text,
            submit: text.submit,
        },
        Payload::KeyCombination(combination) => TerminalActionPayloadValue::KeyCombination {
            key: combination.key,
            modifier: combination.modifier,
        },
    };
    Ok(TerminalActionValue {
        display_name: action.display_name,
        icon_id: action.icon_id,
        color_override: action.color_override,
        payload,
        control_opacity: action.control_opacity,
    })
}

fn decode_cmd_palette_menu_entry(
    entry: pb::WorkspaceCmdPaletteMenuEntry,
) -> Result<CmdPaletteMenuEntryValue, DecodeWorkspaceRecordError> {
    use pb::workspace_cmd_palette_menu_entry::Entry;
    match entry
        .entry
        .ok_or(DecodeWorkspaceRecordError::Newer("command menu entry of"))?
    {
        Entry::Action(action) => Ok(CmdPaletteMenuEntryValue::Action(decode_action_reference(
            action,
        )?)),
        Entry::Submenu(index) => Ok(CmdPaletteMenuEntryValue::Submenu(index)),
    }
}

fn decode_cmd_palette_menu(
    menu: pb::WorkspaceCmdPaletteMenu,
) -> Result<CmdPaletteMenuValue, DecodeWorkspaceRecordError> {
    let menus = menu
        .menus
        .into_iter()
        .map(|node| {
            Ok(CmdPaletteMenuNodeValue {
                display_name: node.display_name,
                icon_id: node.icon_id,
                entries: node
                    .entries
                    .into_iter()
                    .map(decode_cmd_palette_menu_entry)
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect::<Result<_, DecodeWorkspaceRecordError>>()?;
    Ok(CmdPaletteMenuValue { menus })
}

fn decode_placement(
    placement: pb::WorkspaceTerminalControlPlacement,
) -> Result<TerminalControlPlacementValue, DecodeWorkspaceRecordError> {
    let control = placement
        .control
        .ok_or(DecodeModelError::MissingField("placement.control"))?;
    Ok(TerminalControlPlacementValue {
        position: u8::try_from(placement.position)
            .map_err(|_| DecodeModelError::InvalidField("placement.position"))?,
        control: decode_control_reference(control)?,
        x: placement.x,
        y: placement.y,
    })
}

fn decode_controls(
    controls: pb::WorkspaceTerminalControls,
) -> Result<TerminalControlsValue, DecodeWorkspaceRecordError> {
    let variants = controls
        .variants
        .into_iter()
        .map(|variant| {
            Ok(TerminalControlsVariantValue {
                keyboard_shown: variant.keyboard_shown,
                viewport_width: variant.viewport_width,
                viewport_height: variant.viewport_height,
                screen_width: variant.screen_width,
                screen_height: variant.screen_height,
                placements: variant
                    .placements
                    .into_iter()
                    .map(decode_placement)
                    .collect::<Result<_, _>>()?,
            })
        })
        .collect::<Result<_, DecodeWorkspaceRecordError>>()?;
    Ok(TerminalControlsValue {
        title: controls.title,
        variants,
    })
}

fn decode_project(project: pb::WorkspaceProject) -> Result<ProjectValue, DecodeModelError> {
    Ok(ProjectValue {
        display_name: project.display_name,
        directory: project.directory,
        mux_session_name: project.mux_session_name,
        color: project.color,
        appearance_icon: project.appearance_icon,
        appearance_color_override: project.appearance_color_override,
        created_at: project.created_at,
        paused_at: project.paused_at,
        viewable_extensions: project.viewable_extensions,
        file_ignore_mode: project.file_ignore_mode,
        upload_directory_kind: project.upload_directory_kind,
        upload_directory: project.upload_directory,
        push_notifications_enabled: project.push_notifications_enabled,
        terminal_tab_title: project.terminal_tab_title,
        quick_read_mode: project.quick_read_mode,
        terminal_layout: project
            .terminal_layout
            .map(|layout| shared_id(layout, "project.terminal_layout"))
            .transpose()?,
    })
}

fn decode_project_tabs(
    tabs: pb::WorkspaceProjectTabs,
) -> Result<ProjectTabsValue, DecodeModelError> {
    let tabs = tabs
        .tabs
        .into_iter()
        .map(|tab| {
            Ok(ProjectTabValue {
                machine: MachineName::try_new(tab.machine)
                    .map_err(|_| DecodeModelError::InvalidField("tab.machine"))?,
                session: SessionName::try_new(tab.session)
                    .map_err(|_| DecodeModelError::InvalidField("tab.session"))?,
            })
        })
        .collect::<Result<_, DecodeModelError>>()?;
    Ok(ProjectTabsValue { tabs })
}

fn shared_id(value: String, field: &'static str) -> Result<SharedId, DecodeModelError> {
    SharedId::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

fn project_ids(values: Vec<String>) -> Result<Vec<ProjectId>, DecodeModelError> {
    values
        .into_iter()
        .map(|value| {
            ProjectId::try_new(value)
                .map_err(|_| DecodeModelError::InvalidField("profile_projects.project"))
        })
        .collect()
}

fn encode_action_reference(
    action: &TerminalActionReference,
) -> pb::WorkspaceTerminalActionReference {
    use pb::workspace_terminal_action_reference::Action;
    pb::WorkspaceTerminalActionReference {
        action: Some(match action {
            TerminalActionReference::BuiltIn(action) => Action::BuiltIn(action.as_str().to_owned()),
            TerminalActionReference::Custom(id) => Action::Custom(id.to_string()),
        }),
    }
}

fn decode_action_reference(
    action: pb::WorkspaceTerminalActionReference,
) -> Result<TerminalActionReference, DecodeWorkspaceRecordError> {
    use pb::workspace_terminal_action_reference::Action;
    match action.action.ok_or(DecodeWorkspaceRecordError::Newer(
        "terminal action reference of",
    ))? {
        Action::BuiltIn(name) => name
            .parse::<TerminalBuiltInAction>()
            .map(TerminalActionReference::BuiltIn)
            .map_err(|_| DecodeWorkspaceRecordError::Newer("built-in action of")),
        Action::Custom(id) => Ok(TerminalActionReference::Custom(shared_id(
            id,
            "action_reference.custom",
        )?)),
    }
}

fn encode_control_reference(
    control: &TerminalControlReference,
) -> pb::WorkspaceTerminalControlReference {
    use pb::workspace_terminal_control_reference::Control;
    pb::WorkspaceTerminalControlReference {
        control: Some(match control {
            TerminalControlReference::Widget(widget) => Control::Widget(widget.id().to_owned()),
            TerminalControlReference::Action(action) => {
                Control::Action(encode_action_reference(action))
            }
        }),
    }
}

fn decode_control_reference(
    control: pb::WorkspaceTerminalControlReference,
) -> Result<TerminalControlReference, DecodeWorkspaceRecordError> {
    use pb::workspace_terminal_control_reference::Control;
    match control
        .control
        .ok_or(DecodeWorkspaceRecordError::Newer("control reference of"))?
    {
        Control::Widget(widget) => TerminalControlWidget::try_from(widget.as_str())
            .map(TerminalControlReference::Widget)
            .map_err(|_| DecodeWorkspaceRecordError::Newer("widget of")),
        Control::Action(action) => Ok(TerminalControlReference::Action(decode_action_reference(
            action,
        )?)),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::connections::PairedDeviceId;

    use super::*;

    fn version() -> WorkspaceVersion {
        WorkspaceVersion {
            hlc: WorkspaceHlc::new(42),
            machine: MachineName::try_new("tower".to_owned()).unwrap(),
        }
    }

    fn id(byte: u8) -> SharedId {
        SharedId::from_random_bytes([byte; 16])
    }

    fn record(
        sync_rev: u64,
        id: WorkspaceRecordId,
        value: Option<WorkspaceRecordValue>,
    ) -> WorkspaceRecord {
        WorkspaceRecord::try_new(id, version(), WorkspaceSyncRevision::new(sync_rev), value)
            .unwrap()
    }

    fn records_of(response: pb::WatchWorkspaceResponse) -> Option<pb::WorkspaceRecords> {
        match response.response {
            Some(pb::watch_workspace_response::Response::Records(records)) => Some(records),
            _ => None,
        }
    }

    fn values() -> Vec<WorkspaceRecord> {
        let custom = TerminalActionReference::Custom(id(1));
        vec![
            record(
                1,
                WorkspaceRecordId::TerminalAction(id(1)),
                Some(WorkspaceRecordValue::TerminalAction(TerminalActionValue {
                    display_name: Some("Deploy".to_owned()),
                    icon_id: Some("rocket".to_owned()),
                    color_override: None,
                    payload: TerminalActionPayloadValue::KeyCombination {
                        key: "c".to_owned(),
                        modifier: Some("control".to_owned()),
                    },
                    control_opacity: Some("opaque".to_owned()),
                })),
            ),
            record(
                2,
                WorkspaceRecordId::TerminalKeybar(id(2)),
                Some(WorkspaceRecordValue::TerminalKeybar(TerminalKeybarValue {
                    title: "Keys".to_owned(),
                    actions: vec![
                        TerminalActionReference::BuiltIn(TerminalBuiltInAction::Escape),
                        custom.clone(),
                    ],
                })),
            ),
            record(
                3,
                WorkspaceRecordId::CmdPaletteMenu(id(3)),
                Some(WorkspaceRecordValue::CmdPaletteMenu(CmdPaletteMenuValue {
                    menus: vec![
                        CmdPaletteMenuNodeValue {
                            display_name: "Commands".to_owned(),
                            icon_id: "terminal".to_owned(),
                            entries: vec![
                                CmdPaletteMenuEntryValue::Submenu(1),
                                CmdPaletteMenuEntryValue::Action(custom.clone()),
                            ],
                        },
                        CmdPaletteMenuNodeValue {
                            display_name: "More".to_owned(),
                            icon_id: "folder".to_owned(),
                            entries: Vec::new(),
                        },
                    ],
                })),
            ),
            record(
                4,
                WorkspaceRecordId::TerminalControls(id(4)),
                Some(WorkspaceRecordValue::TerminalControls(
                    TerminalControlsValue {
                        title: "Phone".to_owned(),
                        variants: vec![TerminalControlsVariantValue {
                            keyboard_shown: true,
                            viewport_width: 390.0,
                            viewport_height: 844.0,
                            screen_width: 390.0,
                            screen_height: 844.0,
                            placements: vec![TerminalControlPlacementValue {
                                position: 2,
                                control: TerminalControlReference::Widget(
                                    TerminalControlWidget::QuickRead,
                                ),
                                x: 10.5,
                                y: 20.0,
                            }],
                        }],
                    },
                )),
            ),
            record(
                5,
                WorkspaceRecordId::ProjectTabs(ProjectId::try_new("MUX".to_owned()).unwrap()),
                Some(WorkspaceRecordValue::ProjectTabs(ProjectTabsValue {
                    tabs: vec![ProjectTabValue {
                        machine: MachineName::try_new("gus".to_owned()).unwrap(),
                        session: SessionName::try_new("mimux-2".to_owned()).unwrap(),
                    }],
                })),
            ),
            record(
                6,
                WorkspaceRecordId::PairedDevice(PairedDeviceId::parse("ab".repeat(16)).unwrap()),
                Some(WorkspaceRecordValue::PairedDevice(PairedDeviceValue {
                    credential_hash: [7; 32],
                    label: "Phone".to_owned(),
                    origin: "https://tower.example".to_owned(),
                    created_at: 1,
                })),
            ),
            record(7, WorkspaceRecordId::Profile(id(5)), None),
        ]
    }

    #[test]
    fn records_round_trip_with_their_references_and_tombstones() {
        let page = WorkspaceRecordPage::try_new(values(), WorkspaceSyncRevision::new(9)).unwrap();
        let responses = workspace_records_responses(&page, WorkspaceSyncRevision::new(9));
        assert_eq!(responses.len(), 1);
        let records = records_of(responses.into_iter().next().unwrap()).unwrap();
        assert!(!records.more);
        assert_eq!(decode_workspace_records(records).unwrap(), page);
    }

    #[test]
    fn a_record_this_build_cannot_read_is_kept_apart_from_the_rest_of_its_page() {
        let page = WorkspaceRecordPage::try_new(values(), WorkspaceSyncRevision::new(9)).unwrap();
        let responses = workspace_records_responses(&page, WorkspaceSyncRevision::new(9));
        let mut records = records_of(responses.into_iter().next().unwrap()).unwrap();
        records.records[0].kind = "terminal_theme".to_owned();
        let unknown = records.records[0].clone();

        let (readable, unread) = decode_readable_workspace_records(records.clone()).unwrap();

        assert_eq!(readable.records(), &page.records()[1..]);
        assert_eq!(readable.through(), page.through());
        assert_eq!(
            unread
                .iter()
                .map(|unread| (unread.record.kind.as_str(), unread.reason.clone()))
                .collect::<Vec<_>>(),
            [(
                "terminal_theme",
                DecodeWorkspaceRecordError::Newer("kind of").to_string()
            )]
        );
        assert_eq!(unread[0].record.encoded, unknown.encode_to_vec());
        assert_eq!(unread[0].record.version, *page.records()[0].version());

        records.records[0].version_machine = String::new();
        assert!(decode_readable_workspace_records(records).is_err());
    }

    #[test]
    fn records_this_build_cannot_read_come_from_a_newer_peer() {
        let mut unknown_kind = pb::WorkspaceRecord::from(&values()[0]);
        unknown_kind.kind = "terminal_theme".to_owned();
        assert_eq!(
            WorkspaceRecord::try_from(unknown_kind),
            Err(DecodeWorkspaceRecordError::Newer("kind of"))
        );
        let mut unknown_value = pb::WorkspaceRecord::from(&values()[0]);
        unknown_value.value = None;
        assert!(matches!(
            WorkspaceRecord::try_from(unknown_value),
            Err(DecodeWorkspaceRecordError::Newer(_))
        ));
        let mut wrong_key = pb::WorkspaceRecord::from(&values()[0]);
        wrong_key.key = "MUX".to_owned();
        assert!(matches!(
            WorkspaceRecord::try_from(wrong_key),
            Err(DecodeWorkspaceRecordError::Invalid(_))
        ));
    }

    #[test]
    fn a_page_splits_into_frames_that_each_run_through_their_last_record_and_say_more_follow() {
        let tabs = |sync_rev| {
            record(
                sync_rev,
                WorkspaceRecordId::ProjectTabs(ProjectId::try_new("MUX".to_owned()).unwrap()),
                Some(WorkspaceRecordValue::ProjectTabs(ProjectTabsValue {
                    tabs: vec![
                        ProjectTabValue {
                            machine: MachineName::try_new("g".repeat(250)).unwrap(),
                            session: SessionName::try_new("mimux".to_owned()).unwrap(),
                        };
                        1_000
                    ],
                })),
            )
        };
        let page = WorkspaceRecordPage::try_new(
            (1..=8).map(tabs).collect(),
            WorkspaceSyncRevision::new(20),
        )
        .unwrap();
        for (committed, last_more) in [(20, false), (30, true)] {
            let responses =
                workspace_records_responses(&page, WorkspaceSyncRevision::new(committed));
            assert!(responses.len() > 1);
            let frames: Vec<(u64, bool)> = responses
                .into_iter()
                .map(|response| {
                    assert!(response.encoded_len() <= FRAME_BYTES_MAX);
                    let records = records_of(response).unwrap();
                    (records.through_sync_rev, records.more)
                })
                .collect();
            assert_eq!(frames.last(), Some(&(20, last_more)));
            assert!(
                frames
                    .windows(2)
                    .all(|pair| pair[0].0 < pair[1].0 && pair[0].1)
            );
        }
    }
}
