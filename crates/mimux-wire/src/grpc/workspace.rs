//! Records on the replica stream: envelopes whose values each module encodes with its own wire
//! contract, and core's values, which reference other records by the identities every box
//! shares, never by a database's row numbers.

use mimux_models::{
    MachineName, ProjectBuildDelivery, ProjectId, SessionName, TerminalBuiltInAction,
    terminal_controls::TerminalControlWidget,
    workspace::{
        CmdPaletteMenuEntryValue, CmdPaletteMenuNodeValue, CmdPaletteMenuValue,
        PairedDevicePasscodeSecretsValue, PairedDevicePasscodeValue, PairedDeviceValue,
        ProfileOrderValue, ProfileProjectsValue, ProfileValue, ProjectTabValue, ProjectTabsValue,
        ProjectValue, SharedId, SystemSettingsValue, TerminalActionPayloadValue,
        TerminalActionReference, TerminalActionValue, TerminalBuiltInActionValue,
        TerminalControlPlacementValue, TerminalControlReference, TerminalControlsValue,
        TerminalControlsVariantValue, TerminalKeybarValue, TerminalLayoutValue,
        TerminalToolLayoutValue, TerminalWidgetControlValue, WorkspaceRecord, WorkspaceRecordId,
        WorkspaceRecordKind, WorkspaceRecordValue,
    },
};
use mimux_replica_models::{
    EncodedRecordValue, PresenceEntry, PresenceList, RecordEnvelope, RecordName, RecordPage,
    ReplicaAnnouncement, ReplicaCursor, ReplicaFormat, ReplicaHlc, ReplicaModuleName,
    ReplicaStoreIncarnation, ReplicaSyncRevision, ReplicaVersion,
};
use prost::Message as _;

use super::DecodeModelError;
use crate::{pb, streaming::FRAME_BYTES_MAX};

/// Bounds the records one response carries, below the stream's frame bound with room for the
/// frame's own fields.
const WORKSPACE_RECORDS_BYTES_MAX: usize = FRAME_BYTES_MAX - 64 * 1024;
/// What a repeated field adds to each element beyond its encoding: its tag and length.
const REPEATED_ELEMENT_OVERHEAD_BYTES: usize = 8;

/// Why core cannot read a record's value.
#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
pub enum DecodeWorkspaceRecordError {
    /// The value holds something this build does not know, such as a built-in action a newer
    /// Mimux added; the record waits until this box is upgraded rather than reading as something
    /// else.
    #[error("the {0} record holds something this Mimux does not know")]
    Newer(&'static str),
    /// The record is not one of core's kinds.
    #[error("{0} is not one of core's record kinds")]
    NotCore(&'static str),
    #[error(transparent)]
    Invalid(#[from] DecodeModelError),
}

impl From<&ReplicaCursor> for pb::WorkspaceCursor {
    fn from(cursor: &ReplicaCursor) -> Self {
        Self {
            incarnation: cursor.incarnation.get(),
            sync_rev: cursor.sync_rev.get(),
        }
    }
}

impl From<pb::WorkspaceCursor> for ReplicaCursor {
    fn from(cursor: pb::WorkspaceCursor) -> Self {
        Self {
            incarnation: ReplicaStoreIncarnation::new(cursor.incarnation),
            sync_rev: ReplicaSyncRevision::new(cursor.sync_rev),
        }
    }
}

impl From<&ReplicaAnnouncement> for pb::WorkspaceAnnouncement {
    fn from(announcement: &ReplicaAnnouncement) -> Self {
        Self {
            machine: announcement.machine.to_string(),
            incarnation: announcement.incarnation.get(),
            sync_rev: announcement.sync_rev.get(),
            https_origin: None,
            format: announcement.format.get(),
        }
    }
}

impl TryFrom<pb::WorkspaceAnnouncement> for ReplicaAnnouncement {
    type Error = DecodeModelError;

    fn try_from(announcement: pb::WorkspaceAnnouncement) -> Result<Self, Self::Error> {
        Ok(Self {
            machine: MachineName::try_new(announcement.machine)
                .map_err(|_| DecodeModelError::InvalidField("announcement.machine"))?,
            incarnation: ReplicaStoreIncarnation::new(announcement.incarnation),
            sync_rev: ReplicaSyncRevision::new(announcement.sync_rev),
            format: ReplicaFormat::new(announcement.format),
        })
    }
}

impl From<&PresenceList> for pb::WorkspacePresence {
    fn from(presence: &PresenceList) -> Self {
        Self {
            module: presence.module().to_string(),
            entries: presence
                .entries()
                .iter()
                .map(|entry| entry.as_bytes().to_vec())
                .collect(),
            acknowledgement: None,
        }
    }
}

impl TryFrom<pb::WorkspacePresence> for PresenceList {
    type Error = DecodeModelError;

    fn try_from(presence: pb::WorkspacePresence) -> Result<Self, Self::Error> {
        let module = ReplicaModuleName::try_new(presence.module)
            .map_err(|_| DecodeModelError::InvalidField("presence.module"))?;
        let entries = presence
            .entries
            .into_iter()
            .map(PresenceEntry::try_new)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| DecodeModelError::InvalidField("presence.entries"))?;
        Self::try_new(module, entries)
            .map_err(|_| DecodeModelError::InvalidField("presence.entries"))
    }
}

/// The response that carries a module's presence list, asking the peer for `acknowledgement` once
/// it took the list.
#[must_use]
pub fn presence_response(
    presence: &PresenceList,
    acknowledgement: Option<u64>,
) -> pb::WatchWorkspaceResponse {
    pb::WatchWorkspaceResponse {
        response: Some(pb::watch_workspace_response::Response::Presence(
            pb::WorkspacePresence {
                acknowledgement,
                ..presence.into()
            },
        )),
    }
}

/// The responses that carry `page`, each within the stream's frame bound; every one but the last
/// runs through its own last record, and the last, sent even when empty, through the page's
/// revision, so a cursor moves past changes the page left out.
#[must_use]
pub fn workspace_records_responses(
    page: &RecordPage,
    committed: ReplicaSyncRevision,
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

/// Reads a page of a peer's records. A record of a kind this build does not register still
/// reads, and waits parked; one without a readable identity and version fails the page, since
/// nothing can keep it.
pub fn decode_workspace_records(
    records: pb::WorkspaceRecords,
) -> Result<RecordPage, DecodeModelError> {
    let decoded = records
        .records
        .into_iter()
        .map(RecordEnvelope::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    RecordPage::try_new(decoded, ReplicaSyncRevision::new(records.through_sync_rev))
        .map_err(|_| DecodeModelError::InvalidField("records.through_sync_rev"))
}

impl From<&RecordEnvelope> for pb::WorkspaceRecord {
    fn from(record: &RecordEnvelope) -> Self {
        Self {
            kind: record.name.kind.to_string(),
            key: record.name.key.as_str().to_owned(),
            version_hlc: record.version.hlc.get(),
            version_machine: record.version.machine.to_string(),
            sync_rev: record.sync_rev.get(),
            deleted: record.value.is_none(),
            value: record.value.as_ref().map(|value| value.as_bytes().to_vec()),
        }
    }
}

impl TryFrom<pb::WorkspaceRecord> for RecordEnvelope {
    type Error = DecodeModelError;

    fn try_from(record: pb::WorkspaceRecord) -> Result<Self, Self::Error> {
        let name = RecordName::try_from_parts(record.kind, record.key)
            .map_err(|_| DecodeModelError::InvalidField("record.kind"))?;
        if record.version_hlc < 0 {
            return Err(DecodeModelError::InvalidField("record.version_hlc"));
        }
        let version = ReplicaVersion {
            hlc: ReplicaHlc::new(record.version_hlc),
            machine: MachineName::try_new(record.version_machine)
                .map_err(|_| DecodeModelError::InvalidField("record.version_machine"))?,
        };
        let value = match (record.deleted, record.value) {
            (true, None) => None,
            (false, Some(value)) => Some(EncodedRecordValue::new(value)),
            (true, Some(_)) | (false, None) => {
                return Err(DecodeModelError::InvalidField("record.deleted"));
            }
        };
        Ok(Self {
            name,
            version,
            sync_rev: ReplicaSyncRevision::new(record.sync_rev),
            value,
        })
    }
}

/// Core's record as the replica layer carries it.
pub fn encode_workspace_record(
    record: &WorkspaceRecord,
) -> Result<RecordEnvelope, DecodeModelError> {
    Ok(RecordEnvelope {
        name: record
            .id()
            .record_name()
            .map_err(|_| DecodeModelError::InvalidField("record.key"))?,
        version: record.version().clone(),
        sync_rev: record.sync_rev(),
        value: record.value().map(encode_workspace_record_value),
    })
}

/// Reads one of core's records from its envelope.
pub fn decode_workspace_record(
    record: &RecordEnvelope,
) -> Result<WorkspaceRecord, DecodeWorkspaceRecordError> {
    let kind = WorkspaceRecordKind::parse(record.name.kind.as_str())
        .ok_or(DecodeWorkspaceRecordError::NotCore("the record's kind"))?;
    let id = WorkspaceRecordId::try_from_parts(kind, record.name.key.as_str())
        .map_err(|_| DecodeModelError::InvalidField("record.key"))?;
    let value = record
        .value
        .as_ref()
        .map(|value| decode_workspace_record_value(kind, value))
        .transpose()?;
    WorkspaceRecord::try_new(id, record.version.clone(), record.sync_rev, value)
        .map_err(|_| DecodeModelError::InvalidField("record.value").into())
}

/// Core's value encoded with its kind's message.
#[must_use]
pub fn encode_workspace_record_value(value: &WorkspaceRecordValue) -> EncodedRecordValue {
    EncodedRecordValue::new(match encode_value(value) {
        CoreValue::TerminalAction(message) => message.encode_to_vec(),
        CoreValue::TerminalBuiltInAction(message) => message.encode_to_vec(),
        CoreValue::TerminalWidgetControl(message) => message.encode_to_vec(),
        CoreValue::TerminalKeybar(message) => message.encode_to_vec(),
        CoreValue::CmdPaletteMenu(message) => message.encode_to_vec(),
        CoreValue::TerminalControls(message) => message.encode_to_vec(),
        CoreValue::TerminalLayout(message) => message.encode_to_vec(),
        CoreValue::SystemSettings(message) => message.encode_to_vec(),
        CoreValue::TerminalToolLayout(message) => message.encode_to_vec(),
        CoreValue::Project(message) => message.encode_to_vec(),
        CoreValue::ProjectTabs(message) => message.encode_to_vec(),
        CoreValue::Profile(message) => message.encode_to_vec(),
        CoreValue::ProfileOrder(message) => message.encode_to_vec(),
        CoreValue::ProfileProjects(message) => message.encode_to_vec(),
        CoreValue::PairedDevice(message) => message.encode_to_vec(),
        CoreValue::PairedDevicePasscode(message) => message.encode_to_vec(),
    })
}

/// Reads a value of core's `kind` from its kind's message.
pub fn decode_workspace_record_value(
    kind: WorkspaceRecordKind,
    value: &EncodedRecordValue,
) -> Result<WorkspaceRecordValue, DecodeWorkspaceRecordError> {
    let bytes = value.as_bytes();
    let invalid = |_| DecodeModelError::InvalidField("record.value");
    let message = match kind {
        WorkspaceRecordKind::TerminalAction => {
            CoreValue::TerminalAction(pb::WorkspaceTerminalAction::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::TerminalBuiltInAction => CoreValue::TerminalBuiltInAction(
            pb::WorkspaceTerminalBuiltInAction::decode(bytes).map_err(invalid)?,
        ),
        WorkspaceRecordKind::TerminalWidgetControl => CoreValue::TerminalWidgetControl(
            pb::WorkspaceTerminalWidgetControl::decode(bytes).map_err(invalid)?,
        ),
        WorkspaceRecordKind::TerminalKeybar => {
            CoreValue::TerminalKeybar(pb::WorkspaceTerminalKeybar::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::CmdPaletteMenu => {
            CoreValue::CmdPaletteMenu(pb::WorkspaceCmdPaletteMenu::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::TerminalControls => CoreValue::TerminalControls(
            pb::WorkspaceTerminalControls::decode(bytes).map_err(invalid)?,
        ),
        WorkspaceRecordKind::TerminalLayout => {
            CoreValue::TerminalLayout(pb::WorkspaceTerminalLayout::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::SystemSettings => {
            CoreValue::SystemSettings(pb::WorkspaceSystemSettings::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::TerminalToolLayout => CoreValue::TerminalToolLayout(
            pb::WorkspaceTerminalToolLayout::decode(bytes).map_err(invalid)?,
        ),
        WorkspaceRecordKind::Project => CoreValue::Project(Box::new(
            pb::WorkspaceProject::decode(bytes).map_err(invalid)?,
        )),
        WorkspaceRecordKind::ProjectTabs => {
            CoreValue::ProjectTabs(pb::WorkspaceProjectTabs::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::Profile => {
            CoreValue::Profile(pb::WorkspaceProfile::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::ProfileOrder => {
            CoreValue::ProfileOrder(pb::WorkspaceProfileOrder::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::ProfileProjects => CoreValue::ProfileProjects(
            pb::WorkspaceProfileProjects::decode(bytes).map_err(invalid)?,
        ),
        WorkspaceRecordKind::PairedDevice => {
            CoreValue::PairedDevice(pb::WorkspacePairedDevice::decode(bytes).map_err(invalid)?)
        }
        WorkspaceRecordKind::PairedDevicePasscode => CoreValue::PairedDevicePasscode(
            pb::WorkspacePairedDevicePasscode::decode(bytes).map_err(invalid)?,
        ),
    };
    decode_value(message)
}

/// Core's value messages, one per kind.
enum CoreValue {
    TerminalAction(pb::WorkspaceTerminalAction),
    TerminalBuiltInAction(pb::WorkspaceTerminalBuiltInAction),
    TerminalWidgetControl(pb::WorkspaceTerminalWidgetControl),
    TerminalKeybar(pb::WorkspaceTerminalKeybar),
    CmdPaletteMenu(pb::WorkspaceCmdPaletteMenu),
    TerminalControls(pb::WorkspaceTerminalControls),
    TerminalLayout(pb::WorkspaceTerminalLayout),
    SystemSettings(pb::WorkspaceSystemSettings),
    TerminalToolLayout(pb::WorkspaceTerminalToolLayout),
    Project(Box<pb::WorkspaceProject>),
    ProjectTabs(pb::WorkspaceProjectTabs),
    Profile(pb::WorkspaceProfile),
    ProfileOrder(pb::WorkspaceProfileOrder),
    ProfileProjects(pb::WorkspaceProfileProjects),
    PairedDevice(pb::WorkspacePairedDevice),
    PairedDevicePasscode(pb::WorkspacePairedDevicePasscode),
}

fn encode_value(value: &WorkspaceRecordValue) -> CoreValue {
    match value {
        WorkspaceRecordValue::TerminalAction(action) => {
            CoreValue::TerminalAction(encode_terminal_action(action))
        }
        WorkspaceRecordValue::TerminalBuiltInAction(action) => {
            CoreValue::TerminalBuiltInAction(pb::WorkspaceTerminalBuiltInAction {
                display_name: action.display_name.clone(),
                icon_id: action.icon_id.clone(),
                color_override: action.color_override.clone(),
                control_opacity: action.control_opacity.clone(),
            })
        }
        WorkspaceRecordValue::TerminalWidgetControl(control) => {
            CoreValue::TerminalWidgetControl(pb::WorkspaceTerminalWidgetControl {
                opacity: control.opacity.clone(),
            })
        }
        WorkspaceRecordValue::TerminalKeybar(keybar) => {
            CoreValue::TerminalKeybar(pb::WorkspaceTerminalKeybar {
                title: keybar.title.clone(),
                actions: keybar.actions.iter().map(encode_action_reference).collect(),
            })
        }
        WorkspaceRecordValue::CmdPaletteMenu(menu) => {
            CoreValue::CmdPaletteMenu(encode_cmd_palette_menu(menu))
        }
        WorkspaceRecordValue::TerminalControls(controls) => {
            CoreValue::TerminalControls(encode_controls(controls))
        }
        WorkspaceRecordValue::TerminalLayout(layout) => {
            CoreValue::TerminalLayout(pb::WorkspaceTerminalLayout {
                title: layout.title.clone(),
                icon_id: layout.icon_id.clone(),
                color: layout.color.clone(),
                cmd_palette_menu: layout.cmd_palette_menu.to_string(),
                keybar: layout.keybar.to_string(),
                controls: layout.controls.to_string(),
            })
        }
        WorkspaceRecordValue::SystemSettings(settings) => {
            CoreValue::SystemSettings(pb::WorkspaceSystemSettings {
                file_icon_theme: settings.file_icon_theme.clone(),
                terminal_tab_title_mode: settings.terminal_tab_title_mode.clone(),
                default_terminal_layout: settings.default_terminal_layout.to_string(),
            })
        }
        WorkspaceRecordValue::TerminalToolLayout(tool) => {
            CoreValue::TerminalToolLayout(pb::WorkspaceTerminalToolLayout {
                terminal_layout: tool.terminal_layout.as_ref().map(ToString::to_string),
            })
        }
        WorkspaceRecordValue::Project(project) => {
            CoreValue::Project(Box::new(encode_project(project)))
        }
        WorkspaceRecordValue::ProjectTabs(tabs) => {
            CoreValue::ProjectTabs(pb::WorkspaceProjectTabs {
                tabs: tabs
                    .tabs
                    .iter()
                    .map(|tab| pb::WorkspaceProjectTab {
                        machine: tab.machine.to_string(),
                        session: tab.session.to_string(),
                    })
                    .collect(),
            })
        }
        WorkspaceRecordValue::Profile(profile) => CoreValue::Profile(pb::WorkspaceProfile {
            name: profile.name.clone(),
            file_filter: profile.file_filter.clone(),
            appearance_icon: profile.appearance_icon.clone(),
            appearance_color: profile.appearance_color.clone(),
            terminal_layout: profile.terminal_layout.as_ref().map(ToString::to_string),
        }),
        WorkspaceRecordValue::ProfileOrder(order) => {
            CoreValue::ProfileOrder(pb::WorkspaceProfileOrder {
                profiles: order.profiles.iter().map(ToString::to_string).collect(),
            })
        }
        WorkspaceRecordValue::ProfileProjects(projects) => {
            CoreValue::ProfileProjects(pb::WorkspaceProfileProjects {
                shown: projects.shown.iter().map(ToString::to_string).collect(),
                paused: projects.paused.iter().map(ToString::to_string).collect(),
            })
        }
        WorkspaceRecordValue::PairedDevice(device) => {
            CoreValue::PairedDevice(pb::WorkspacePairedDevice {
                credential_hash: device.credential_hash.to_vec(),
                label: device.label.clone(),
                origin: device.origin.clone(),
                created_at: device.created_at,
            })
        }
        WorkspaceRecordValue::PairedDevicePasscode(passcode) => {
            CoreValue::PairedDevicePasscode(encode_passcode(passcode))
        }
    }
}

fn encode_passcode(passcode: &PairedDevicePasscodeValue) -> pb::WorkspacePairedDevicePasscode {
    pb::WorkspacePairedDevicePasscode {
        secrets: passcode.secrets.as_ref().map(|secrets| {
            pb::WorkspacePairedDevicePasscodeSecrets {
                passcode_salt: secrets.passcode_salt.to_vec(),
                passcode_hash: secrets.passcode_hash.to_vec(),
                unlock_key: secrets.unlock_key.to_vec(),
            }
        }),
        changed_at: passcode.changed_at,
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
        git_remote: project.git_remote.clone(),
        affiliation: project.affiliation.clone(),
        groups: project.groups.clone(),
        include_in_full_export: project.include_in_full_export,
        build_delivery: Some(project.build_delivery.clone()),
        paused_by: project.paused_by.clone(),
        unmanaged_at: project.unmanaged_at.clone(),
    }
}

fn decode_value(value: CoreValue) -> Result<WorkspaceRecordValue, DecodeWorkspaceRecordError> {
    Ok(match value {
        CoreValue::TerminalAction(action) => {
            WorkspaceRecordValue::TerminalAction(decode_terminal_action(action)?)
        }
        CoreValue::TerminalBuiltInAction(action) => {
            WorkspaceRecordValue::TerminalBuiltInAction(TerminalBuiltInActionValue {
                display_name: action.display_name,
                icon_id: action.icon_id,
                color_override: action.color_override,
                control_opacity: action.control_opacity,
            })
        }
        CoreValue::TerminalWidgetControl(control) => {
            WorkspaceRecordValue::TerminalWidgetControl(TerminalWidgetControlValue {
                opacity: control.opacity,
            })
        }
        CoreValue::TerminalKeybar(keybar) => {
            WorkspaceRecordValue::TerminalKeybar(TerminalKeybarValue {
                title: keybar.title,
                actions: keybar
                    .actions
                    .into_iter()
                    .map(decode_action_reference)
                    .collect::<Result<_, _>>()?,
            })
        }
        CoreValue::CmdPaletteMenu(menu) => {
            WorkspaceRecordValue::CmdPaletteMenu(decode_cmd_palette_menu(menu)?)
        }
        CoreValue::TerminalControls(controls) => {
            WorkspaceRecordValue::TerminalControls(decode_controls(controls)?)
        }
        CoreValue::TerminalLayout(layout) => {
            WorkspaceRecordValue::TerminalLayout(TerminalLayoutValue {
                title: layout.title,
                icon_id: layout.icon_id,
                color: layout.color,
                cmd_palette_menu: shared_id(layout.cmd_palette_menu, "layout.cmd_palette_menu")?,
                keybar: shared_id(layout.keybar, "layout.keybar")?,
                controls: shared_id(layout.controls, "layout.controls")?,
            })
        }
        CoreValue::SystemSettings(settings) => {
            WorkspaceRecordValue::SystemSettings(SystemSettingsValue {
                file_icon_theme: settings.file_icon_theme,
                terminal_tab_title_mode: settings.terminal_tab_title_mode,
                default_terminal_layout: shared_id(
                    settings.default_terminal_layout,
                    "settings.default_terminal_layout",
                )?,
            })
        }
        CoreValue::TerminalToolLayout(tool) => {
            WorkspaceRecordValue::TerminalToolLayout(TerminalToolLayoutValue {
                terminal_layout: tool
                    .terminal_layout
                    .map(|id| shared_id(id, "tool_layout.terminal_layout"))
                    .transpose()?,
            })
        }
        CoreValue::Project(project) => {
            WorkspaceRecordValue::Project(Box::new(decode_project(*project)?))
        }
        CoreValue::ProjectTabs(tabs) => {
            WorkspaceRecordValue::ProjectTabs(decode_project_tabs(tabs)?)
        }
        CoreValue::Profile(profile) => WorkspaceRecordValue::Profile(ProfileValue {
            name: profile.name,
            file_filter: profile.file_filter,
            appearance_icon: profile.appearance_icon,
            appearance_color: profile.appearance_color,
            terminal_layout: profile
                .terminal_layout
                .map(|layout| shared_id(layout, "profile.terminal_layout"))
                .transpose()?,
        }),
        CoreValue::ProfileOrder(order) => WorkspaceRecordValue::ProfileOrder(ProfileOrderValue {
            profiles: order
                .profiles
                .into_iter()
                .map(|profile| shared_id(profile, "profile_order.profiles"))
                .collect::<Result<_, _>>()?,
        }),
        CoreValue::ProfileProjects(projects) => {
            WorkspaceRecordValue::ProfileProjects(ProfileProjectsValue {
                shown: project_ids(projects.shown)?,
                paused: project_ids(projects.paused)?,
            })
        }
        CoreValue::PairedDevice(device) => {
            WorkspaceRecordValue::PairedDevice(decode_paired_device(device)?)
        }
        CoreValue::PairedDevicePasscode(passcode) => {
            WorkspaceRecordValue::PairedDevicePasscode(decode_passcode(passcode)?)
        }
    })
}

fn decode_paired_device(
    device: pb::WorkspacePairedDevice,
) -> Result<PairedDeviceValue, DecodeModelError> {
    Ok(PairedDeviceValue {
        credential_hash: device
            .credential_hash
            .try_into()
            .map_err(|_| DecodeModelError::InvalidField("device.credential_hash"))?,
        label: device.label,
        origin: device.origin,
        created_at: device.created_at,
    })
}

fn decode_passcode(
    passcode: pb::WorkspacePairedDevicePasscode,
) -> Result<PairedDevicePasscodeValue, DecodeModelError> {
    let secrets = passcode
        .secrets
        .map(|secrets| {
            let invalid = DecodeModelError::InvalidField;
            Ok::<_, DecodeModelError>(PairedDevicePasscodeSecretsValue {
                passcode_salt: (secrets.passcode_salt.try_into())
                    .map_err(|_| invalid("passcode.secrets.passcode_salt"))?,
                passcode_hash: (secrets.passcode_hash.try_into())
                    .map_err(|_| invalid("passcode.secrets.passcode_hash"))?,
                unlock_key: (secrets.unlock_key.try_into())
                    .map_err(|_| invalid("passcode.secrets.unlock_key"))?,
            })
        })
        .transpose()?;
    Ok(PairedDevicePasscodeValue {
        secrets,
        changed_at: passcode.changed_at,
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
        git_remote: project.git_remote,
        affiliation: project.affiliation,
        groups: project.groups,
        include_in_full_export: project.include_in_full_export,
        build_delivery: project
            .build_delivery
            .unwrap_or_else(|| ProjectBuildDelivery::On.as_str().to_owned()),
        paused_by: project.paused_by,
        unmanaged_at: project.unmanaged_at,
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
    use mimux_models::{connections::PairedDeviceId, terminal_activity::TerminalTool};

    use super::*;

    fn version() -> ReplicaVersion {
        ReplicaVersion {
            hlc: ReplicaHlc::new(42),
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
        WorkspaceRecord::try_new(id, version(), ReplicaSyncRevision::new(sync_rev), value).unwrap()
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
        .into_iter()
        .chain(tool_layout_values())
        .chain(passcode_values())
        .collect()
    }

    fn passcode_values() -> [WorkspaceRecord; 2] {
        let device = || PairedDeviceId::parse("ab".repeat(16)).unwrap();
        [
            record(
                10,
                WorkspaceRecordId::PairedDevicePasscode(device()),
                Some(WorkspaceRecordValue::PairedDevicePasscode(
                    PairedDevicePasscodeValue {
                        secrets: Some(PairedDevicePasscodeSecretsValue {
                            passcode_salt: [1; 16],
                            passcode_hash: [2; 32],
                            unlock_key: [3; 32],
                        }),
                        changed_at: 2,
                    },
                )),
            ),
            record(
                11,
                WorkspaceRecordId::PairedDevicePasscode(device()),
                Some(WorkspaceRecordValue::PairedDevicePasscode(
                    PairedDevicePasscodeValue {
                        secrets: None,
                        changed_at: 3,
                    },
                )),
            ),
        ]
    }

    fn tool_layout_values() -> [WorkspaceRecord; 2] {
        [
            record(
                8,
                WorkspaceRecordId::TerminalToolLayout(TerminalTool::Pwf),
                Some(WorkspaceRecordValue::TerminalToolLayout(
                    TerminalToolLayoutValue {
                        terminal_layout: Some(id(6)),
                    },
                )),
            ),
            record(
                9,
                WorkspaceRecordId::TerminalToolLayout(TerminalTool::Gtl),
                Some(WorkspaceRecordValue::TerminalToolLayout(
                    TerminalToolLayoutValue {
                        terminal_layout: None,
                    },
                )),
            ),
        ]
    }

    fn envelopes(records: &[WorkspaceRecord]) -> Vec<RecordEnvelope> {
        records
            .iter()
            .map(|record| encode_workspace_record(record).unwrap())
            .collect()
    }

    #[test]
    fn core_records_round_trip_through_envelopes_with_their_references_and_tombstones() {
        let records = values();
        let through = ReplicaSyncRevision::new(11);
        let page = RecordPage::try_new(envelopes(&records), through).unwrap();
        let responses = workspace_records_responses(&page, through);
        assert_eq!(responses.len(), 1);
        let decoded = records_of(responses.into_iter().next().unwrap()).unwrap();
        assert!(!decoded.more);
        let decoded = decode_workspace_records(decoded).unwrap();
        assert_eq!(decoded, page);
        assert_eq!(
            decoded
                .records()
                .iter()
                .map(|record| decode_workspace_record(record).unwrap())
                .collect::<Vec<_>>(),
            records
        );
        assert_eq!(page.records()[0].name.kind.as_str(), "core.terminal_action");
    }

    #[test]
    fn a_project_record_from_a_box_that_predates_build_delivery_delivers_builds() {
        let older = pb::WorkspaceProject {
            display_name: "Mimux".to_owned(),
            build_delivery: None,
            ..pb::WorkspaceProject::default()
        };

        let decoded = decode_workspace_record_value(
            WorkspaceRecordKind::Project,
            &EncodedRecordValue::new(older.encode_to_vec()),
        )
        .unwrap();

        assert!(
            matches!(
                &decoded,
                WorkspaceRecordValue::Project(project) if project.build_delivery == "on"
            ),
            "{decoded:?}"
        );
    }

    #[test]
    fn a_passcode_record_refuses_secrets_of_the_wrong_length() {
        let secrets = pb::WorkspacePairedDevicePasscodeSecrets {
            passcode_salt: vec![1; 16],
            passcode_hash: vec![2; 32],
            unlock_key: vec![3; 32],
        };
        for wrong in [
            pb::WorkspacePairedDevicePasscodeSecrets {
                passcode_salt: vec![1; 32],
                ..secrets.clone()
            },
            pb::WorkspacePairedDevicePasscodeSecrets {
                passcode_hash: vec![2; 16],
                ..secrets.clone()
            },
            pb::WorkspacePairedDevicePasscodeSecrets {
                unlock_key: Vec::new(),
                ..secrets.clone()
            },
        ] {
            let message = pb::WorkspacePairedDevicePasscode {
                secrets: Some(wrong),
                changed_at: 1,
            };
            assert!(matches!(
                decode_workspace_record_value(
                    WorkspaceRecordKind::PairedDevicePasscode,
                    &EncodedRecordValue::new(message.encode_to_vec()),
                ),
                Err(DecodeWorkspaceRecordError::Invalid(_))
            ));
        }
    }

    #[test]
    fn a_record_of_a_kind_this_build_does_not_know_still_reads_as_an_envelope() {
        let mut unknown = pb::WorkspaceRecord::from(&envelopes(&values())[0]);
        unknown.kind = "tasks.task".to_owned();
        let envelope = RecordEnvelope::try_from(unknown).unwrap();
        assert_eq!(envelope.name.kind.module(), "tasks");
        assert_eq!(
            decode_workspace_record(&envelope),
            Err(DecodeWorkspaceRecordError::NotCore("the record's kind"))
        );
    }

    #[test]
    fn a_record_without_a_readable_identity_version_or_value_fails() {
        let valid = pb::WorkspaceRecord::from(&envelopes(&values())[0]);
        let mut unprefixed = valid.clone();
        unprefixed.kind = "terminal_action".to_owned();
        let mut nameless = valid.clone();
        nameless.version_machine = String::new();
        let mut valueless = valid.clone();
        valueless.value = None;
        let mut deleted_with_value = valid.clone();
        deleted_with_value.deleted = true;
        for record in [unprefixed, nameless, valueless, deleted_with_value] {
            assert!(RecordEnvelope::try_from(record).is_err());
        }
        let mut wrong_key = envelopes(&values())[0].clone();
        wrong_key.name.key = mimux_replica_models::RecordKey::try_new("MUX".to_owned()).unwrap();
        assert!(matches!(
            decode_workspace_record(&wrong_key),
            Err(DecodeWorkspaceRecordError::Invalid(_))
        ));
        let mut garbled = envelopes(&values())[0].clone();
        garbled.value = Some(EncodedRecordValue::new(vec![0xff; 3]));
        assert!(decode_workspace_record(&garbled).is_err());
    }

    #[test]
    fn presence_lists_round_trip_and_bound_their_entries() {
        let module = ReplicaModuleName::try_new("tasks".to_owned()).unwrap();
        let entry = PresenceEntry::try_new(b"MUX-0489".to_vec()).unwrap();
        let presence = PresenceList::try_new(module, vec![entry]).unwrap();
        let encoded = pb::WorkspacePresence::from(&presence);
        assert_eq!(
            presence_response(&presence, None).response,
            Some(pb::watch_workspace_response::Response::Presence(
                encoded.clone()
            ))
        );
        assert_eq!(
            presence_response(&presence, Some(7)).response,
            Some(pb::watch_workspace_response::Response::Presence(
                pb::WorkspacePresence {
                    acknowledgement: Some(7),
                    ..encoded.clone()
                }
            ))
        );
        assert_eq!(PresenceList::try_from(encoded.clone()).unwrap(), presence);
        let mut oversized = encoded;
        oversized.entries = vec![Vec::new(); mimux_replica_models::PRESENCE_ENTRIES_MAX + 1];
        assert!(PresenceList::try_from(oversized).is_err());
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
        let records: Vec<_> = (1..=8).map(tabs).collect();
        let page = RecordPage::try_new(envelopes(&records), ReplicaSyncRevision::new(20)).unwrap();
        for (committed, last_more) in [(20, false), (30, true)] {
            let responses = workspace_records_responses(&page, ReplicaSyncRevision::new(committed));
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
