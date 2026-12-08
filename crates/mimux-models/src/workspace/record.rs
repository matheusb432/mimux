//! Records: the aggregates boxes replicate, each one versioned and replaced as a whole. Their
//! values carry columns in their stored form, which the receiving database's constraints check
//! as it applies them, and reference other records by identities every box shares.

use mimux_replica_models::{
    RecordKey, RecordKindName, RecordName, ReplicaSyncRevision, ReplicaVersion,
};
use thiserror::Error;

use super::SharedId;
use crate::{
    MachineName, ProjectId, SessionName, TerminalBuiltInAction, connections::PairedDeviceId,
    terminal_activity::TerminalTool, terminal_controls::TerminalControlWidget,
};

/// The kinds of record, in the order a page applies their values: a record's references point
/// only to kinds before it.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub enum WorkspaceRecordKind {
    TerminalAction,
    TerminalBuiltInAction,
    TerminalWidgetControl,
    TerminalKeybar,
    CmdPaletteMenu,
    TerminalControls,
    TerminalLayout,
    SystemSettings,
    TerminalToolLayout,
    Project,
    ProjectTabs,
    Profile,
    ProfileOrder,
    ProfileProjects,
    PairedDevice,
    PairedDevicePasscode,
}

impl WorkspaceRecordKind {
    pub const ALL: [Self; 16] = [
        Self::TerminalAction,
        Self::TerminalBuiltInAction,
        Self::TerminalWidgetControl,
        Self::TerminalKeybar,
        Self::CmdPaletteMenu,
        Self::TerminalControls,
        Self::TerminalLayout,
        Self::SystemSettings,
        Self::TerminalToolLayout,
        Self::Project,
        Self::ProjectTabs,
        Self::Profile,
        Self::ProfileOrder,
        Self::ProfileProjects,
        Self::PairedDevice,
        Self::PairedDevicePasscode,
    ];

    /// The kind's name, which core registers with the replica module.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::TerminalAction => "core.terminal_action",
            Self::TerminalBuiltInAction => "core.terminal_built_in_action",
            Self::TerminalWidgetControl => "core.terminal_widget_control",
            Self::TerminalKeybar => "core.terminal_keybar",
            Self::CmdPaletteMenu => "core.cmd_palette_menu",
            Self::TerminalControls => "core.terminal_controls",
            Self::TerminalLayout => "core.terminal_layout",
            Self::SystemSettings => "core.system_settings",
            Self::TerminalToolLayout => "core.terminal_tool_layout",
            Self::Project => "core.project",
            Self::ProjectTabs => "core.project_tabs",
            Self::Profile => "core.profile",
            Self::ProfileOrder => "core.profile_order",
            Self::ProfileProjects => "core.profile_projects",
            Self::PairedDevice => "core.paired_device",
            Self::PairedDevicePasscode => "core.paired_device_passcode",
        }
    }

    #[must_use]
    pub fn parse(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|kind| kind.as_str() == value)
    }

    pub fn name(self) -> Result<RecordKindName, WorkspaceRecordIdError> {
        RecordKindName::try_new(self.as_str().to_owned()).map_err(|_| WorkspaceRecordIdError)
    }
}

/// A record's kind and key: the identity both boxes give it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum WorkspaceRecordId {
    TerminalAction(SharedId),
    TerminalBuiltInAction(TerminalBuiltInAction),
    TerminalWidgetControl(TerminalControlWidget),
    TerminalKeybar(SharedId),
    CmdPaletteMenu(SharedId),
    TerminalControls(SharedId),
    TerminalLayout(SharedId),
    SystemSettings,
    TerminalToolLayout(TerminalTool),
    Project(ProjectId),
    ProjectTabs(ProjectId),
    Profile(SharedId),
    ProfileOrder,
    ProfileProjects(SharedId),
    PairedDevice(PairedDeviceId),
    PairedDevicePasscode(PairedDeviceId),
}

impl WorkspaceRecordId {
    #[must_use]
    pub const fn kind(&self) -> WorkspaceRecordKind {
        match self {
            Self::TerminalAction(_) => WorkspaceRecordKind::TerminalAction,
            Self::TerminalBuiltInAction(_) => WorkspaceRecordKind::TerminalBuiltInAction,
            Self::TerminalWidgetControl(_) => WorkspaceRecordKind::TerminalWidgetControl,
            Self::TerminalKeybar(_) => WorkspaceRecordKind::TerminalKeybar,
            Self::CmdPaletteMenu(_) => WorkspaceRecordKind::CmdPaletteMenu,
            Self::TerminalControls(_) => WorkspaceRecordKind::TerminalControls,
            Self::TerminalLayout(_) => WorkspaceRecordKind::TerminalLayout,
            Self::SystemSettings => WorkspaceRecordKind::SystemSettings,
            Self::TerminalToolLayout(_) => WorkspaceRecordKind::TerminalToolLayout,
            Self::Project(_) => WorkspaceRecordKind::Project,
            Self::ProjectTabs(_) => WorkspaceRecordKind::ProjectTabs,
            Self::Profile(_) => WorkspaceRecordKind::Profile,
            Self::ProfileOrder => WorkspaceRecordKind::ProfileOrder,
            Self::ProfileProjects(_) => WorkspaceRecordKind::ProfileProjects,
            Self::PairedDevice(_) => WorkspaceRecordKind::PairedDevice,
            Self::PairedDevicePasscode(_) => WorkspaceRecordKind::PairedDevicePasscode,
        }
    }

    /// The key the replica store holds; singletons have the empty key.
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Self::TerminalAction(id)
            | Self::TerminalKeybar(id)
            | Self::CmdPaletteMenu(id)
            | Self::TerminalControls(id)
            | Self::TerminalLayout(id)
            | Self::Profile(id)
            | Self::ProfileProjects(id) => id.as_str(),
            Self::TerminalBuiltInAction(action) => action.as_str(),
            Self::TerminalWidgetControl(widget) => widget.id(),
            Self::TerminalToolLayout(tool) => tool.as_str(),
            Self::SystemSettings | Self::ProfileOrder => "",
            Self::Project(id) | Self::ProjectTabs(id) => id.as_ref(),
            Self::PairedDevice(id) | Self::PairedDevicePasscode(id) => id.as_str(),
        }
    }

    pub fn try_from_parts(
        kind: WorkspaceRecordKind,
        key: &str,
    ) -> Result<Self, WorkspaceRecordIdError> {
        let shared = || SharedId::try_new(key.to_owned()).map_err(|_| WorkspaceRecordIdError);
        let project = || ProjectId::try_new(key.to_owned()).map_err(|_| WorkspaceRecordIdError);
        let device = || PairedDeviceId::parse(key.to_owned()).map_err(|_| WorkspaceRecordIdError);
        let singleton = |id| {
            if key.is_empty() {
                Ok(id)
            } else {
                Err(WorkspaceRecordIdError)
            }
        };
        match kind {
            WorkspaceRecordKind::TerminalAction => shared().map(Self::TerminalAction),
            WorkspaceRecordKind::TerminalBuiltInAction => key
                .parse()
                .map(Self::TerminalBuiltInAction)
                .map_err(|_| WorkspaceRecordIdError),
            WorkspaceRecordKind::TerminalWidgetControl => TerminalControlWidget::try_from(key)
                .map(Self::TerminalWidgetControl)
                .map_err(|_| WorkspaceRecordIdError),
            WorkspaceRecordKind::TerminalKeybar => shared().map(Self::TerminalKeybar),
            WorkspaceRecordKind::CmdPaletteMenu => shared().map(Self::CmdPaletteMenu),
            WorkspaceRecordKind::TerminalControls => shared().map(Self::TerminalControls),
            WorkspaceRecordKind::TerminalLayout => shared().map(Self::TerminalLayout),
            WorkspaceRecordKind::SystemSettings => singleton(Self::SystemSettings),
            WorkspaceRecordKind::TerminalToolLayout => TerminalTool::parse(key)
                .map(Self::TerminalToolLayout)
                .ok_or(WorkspaceRecordIdError),
            WorkspaceRecordKind::Project => project().map(Self::Project),
            WorkspaceRecordKind::ProjectTabs => project().map(Self::ProjectTabs),
            WorkspaceRecordKind::Profile => shared().map(Self::Profile),
            WorkspaceRecordKind::ProfileOrder => singleton(Self::ProfileOrder),
            WorkspaceRecordKind::ProfileProjects => shared().map(Self::ProfileProjects),
            WorkspaceRecordKind::PairedDevice => device().map(Self::PairedDevice),
            WorkspaceRecordKind::PairedDevicePasscode => device().map(Self::PairedDevicePasscode),
        }
    }
}

impl WorkspaceRecordId {
    /// The record's name in the replica store.
    pub fn record_name(&self) -> Result<RecordName, WorkspaceRecordIdError> {
        Ok(RecordName {
            kind: self.kind().name()?,
            key: RecordKey::try_new(self.key().to_owned()).map_err(|_| WorkspaceRecordIdError)?,
        })
    }

    pub fn try_from_record_name(name: &RecordName) -> Result<Self, WorkspaceRecordIdError> {
        let kind = WorkspaceRecordKind::parse(name.kind.as_str()).ok_or(WorkspaceRecordIdError)?;
        Self::try_from_parts(kind, name.key.as_str())
    }
}

impl std::fmt::Display for WorkspaceRecordId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self.key() {
            "" => formatter.write_str(self.kind().as_str()),
            key => write!(formatter, "{} {key}", self.kind().as_str()),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("the record key does not suit its kind")]
pub struct WorkspaceRecordIdError;

/// One version of a record, or its tombstone when it has no value.
#[derive(Clone, Debug, PartialEq)]
pub struct WorkspaceRecord {
    id: WorkspaceRecordId,
    version: ReplicaVersion,
    sync_rev: ReplicaSyncRevision,
    value: Option<WorkspaceRecordValue>,
}

impl WorkspaceRecord {
    pub fn try_new(
        id: WorkspaceRecordId,
        version: ReplicaVersion,
        sync_rev: ReplicaSyncRevision,
        value: Option<WorkspaceRecordValue>,
    ) -> Result<Self, WorkspaceRecordError> {
        if let Some(value) = &value
            && value.kind() != id.kind()
        {
            return Err(WorkspaceRecordError::KindMismatch);
        }
        Ok(Self {
            id,
            version,
            sync_rev,
            value,
        })
    }

    #[must_use]
    pub const fn id(&self) -> &WorkspaceRecordId {
        &self.id
    }

    #[must_use]
    pub const fn version(&self) -> &ReplicaVersion {
        &self.version
    }

    #[must_use]
    pub const fn sync_rev(&self) -> ReplicaSyncRevision {
        self.sync_rev
    }

    #[must_use]
    pub const fn value(&self) -> Option<&WorkspaceRecordValue> {
        self.value.as_ref()
    }

    #[must_use]
    pub fn into_parts(
        self,
    ) -> (
        WorkspaceRecordId,
        ReplicaVersion,
        Option<WorkspaceRecordValue>,
    ) {
        (self.id, self.version, self.value)
    }
}

#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
pub enum WorkspaceRecordError {
    #[error("the record's value is of another kind than its key")]
    KindMismatch,
}

#[derive(Clone, Debug, PartialEq)]
pub enum WorkspaceRecordValue {
    TerminalAction(TerminalActionValue),
    TerminalBuiltInAction(TerminalBuiltInActionValue),
    TerminalWidgetControl(TerminalWidgetControlValue),
    TerminalKeybar(TerminalKeybarValue),
    CmdPaletteMenu(CmdPaletteMenuValue),
    TerminalControls(TerminalControlsValue),
    TerminalLayout(TerminalLayoutValue),
    SystemSettings(SystemSettingsValue),
    TerminalToolLayout(TerminalToolLayoutValue),
    Project(Box<ProjectValue>),
    ProjectTabs(ProjectTabsValue),
    Profile(ProfileValue),
    ProfileOrder(ProfileOrderValue),
    ProfileProjects(ProfileProjectsValue),
    PairedDevice(PairedDeviceValue),
    PairedDevicePasscode(PairedDevicePasscodeValue),
}

impl WorkspaceRecordValue {
    #[must_use]
    pub const fn kind(&self) -> WorkspaceRecordKind {
        match self {
            Self::TerminalAction(_) => WorkspaceRecordKind::TerminalAction,
            Self::TerminalBuiltInAction(_) => WorkspaceRecordKind::TerminalBuiltInAction,
            Self::TerminalWidgetControl(_) => WorkspaceRecordKind::TerminalWidgetControl,
            Self::TerminalKeybar(_) => WorkspaceRecordKind::TerminalKeybar,
            Self::CmdPaletteMenu(_) => WorkspaceRecordKind::CmdPaletteMenu,
            Self::TerminalControls(_) => WorkspaceRecordKind::TerminalControls,
            Self::TerminalLayout(_) => WorkspaceRecordKind::TerminalLayout,
            Self::SystemSettings(_) => WorkspaceRecordKind::SystemSettings,
            Self::TerminalToolLayout(_) => WorkspaceRecordKind::TerminalToolLayout,
            Self::Project(_) => WorkspaceRecordKind::Project,
            Self::ProjectTabs(_) => WorkspaceRecordKind::ProjectTabs,
            Self::Profile(_) => WorkspaceRecordKind::Profile,
            Self::ProfileOrder(_) => WorkspaceRecordKind::ProfileOrder,
            Self::ProfileProjects(_) => WorkspaceRecordKind::ProfileProjects,
            Self::PairedDevice(_) => WorkspaceRecordKind::PairedDevice,
            Self::PairedDevicePasscode(_) => WorkspaceRecordKind::PairedDevicePasscode,
        }
    }
}

/// A terminal action by the identity both boxes give it.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum TerminalActionReference {
    BuiltIn(TerminalBuiltInAction),
    Custom(SharedId),
}

/// A placeable control: a widget, or an action's control.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub enum TerminalControlReference {
    Widget(TerminalControlWidget),
    Action(TerminalActionReference),
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TerminalActionPayloadValue {
    Text {
        text: String,
        submit: bool,
    },
    KeyCombination {
        key: String,
        modifier: Option<String>,
    },
}

/// A custom action with its control's opacity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalActionValue {
    pub display_name: Option<String>,
    pub icon_id: Option<String>,
    pub color_override: Option<String>,
    pub payload: TerminalActionPayloadValue,
    pub control_opacity: Option<String>,
}

/// A built-in action's appearance and its control's opacity; migrations alone create and delete
/// built-in actions.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalBuiltInActionValue {
    pub display_name: Option<String>,
    pub icon_id: Option<String>,
    pub color_override: Option<String>,
    pub control_opacity: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalWidgetControlValue {
    pub opacity: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalKeybarValue {
    pub title: String,
    pub actions: Vec<TerminalActionReference>,
}

/// A command menu graph: its root first, then the submenus its entries open, by position here.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuValue {
    pub menus: Vec<CmdPaletteMenuNodeValue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CmdPaletteMenuNodeValue {
    pub display_name: String,
    pub icon_id: String,
    pub entries: Vec<CmdPaletteMenuEntryValue>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum CmdPaletteMenuEntryValue {
    Action(TerminalActionReference),
    /// The submenu at this position of the graph's menus.
    Submenu(u32),
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalControlsValue {
    pub title: String,
    pub variants: Vec<TerminalControlsVariantValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalControlsVariantValue {
    pub keyboard_shown: bool,
    pub viewport_width: f64,
    pub viewport_height: f64,
    pub screen_width: f64,
    pub screen_height: f64,
    pub placements: Vec<TerminalControlPlacementValue>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TerminalControlPlacementValue {
    pub position: u8,
    pub control: TerminalControlReference,
    pub x: f64,
    pub y: f64,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalLayoutValue {
    pub title: String,
    pub icon_id: String,
    pub color: String,
    pub cmd_palette_menu: SharedId,
    pub keybar: SharedId,
    pub controls: SharedId,
}

/// The settings both boxes share; the terminal lifecycle and autostart stay with each box.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SystemSettingsValue {
    pub file_icon_theme: String,
    pub terminal_tab_title_mode: String,
    pub default_terminal_layout: SharedId,
}

/// The layout a tool shows while it is in front, if it has one.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TerminalToolLayoutValue {
    pub terminal_layout: Option<SharedId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectValue {
    pub display_name: String,
    pub directory: String,
    pub mux_session_name: String,
    pub color: Option<String>,
    pub appearance_icon: String,
    pub appearance_color_override: Option<String>,
    pub created_at: String,
    pub paused_at: Option<String>,
    pub viewable_extensions: String,
    pub file_ignore_mode: String,
    pub upload_directory_kind: String,
    pub upload_directory: String,
    pub push_notifications_enabled: Option<bool>,
    pub terminal_tab_title: String,
    pub quick_read_mode: String,
    pub terminal_layout: Option<SharedId>,
    pub git_remote: Option<String>,
    pub affiliation: String,
    /// The project's groups in name order.
    pub groups: Vec<String>,
    pub include_in_full_export: bool,
    pub build_delivery: String,
    pub paused_by: Option<String>,
    pub unmanaged_at: Option<String>,
}

/// A saved tab by the machine that runs its session.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectTabValue {
    pub machine: MachineName,
    pub session: SessionName,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectTabsValue {
    pub tabs: Vec<ProjectTabValue>,
}

/// A profile without its place among profiles, which the profile order holds, or its projects.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileValue {
    pub name: String,
    pub file_filter: String,
    pub appearance_icon: String,
    pub appearance_color: String,
    pub terminal_layout: Option<SharedId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileOrderValue {
    pub profiles: Vec<SharedId>,
}

/// A profile's projects: those it shows in order, then those it keeps while they are paused.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProjectsValue {
    pub shown: Vec<ProjectId>,
    pub paused: Vec<ProjectId>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PairedDeviceValue {
    pub credential_hash: [u8; 32],
    pub label: String,
    pub origin: String,
    pub created_at: i64,
}

/// A paired device's passcode: its secrets while it is set, and none once it was cleared, which
/// tells a cleared passcode from one a box never received.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct PairedDevicePasscodeValue {
    pub secrets: Option<PairedDevicePasscodeSecretsValue>,
    /// Unix seconds of the latest set or clear.
    pub changed_at: i64,
}

/// What checks a device's passcode and signs its unlock tokens.
#[derive(Clone, Eq, PartialEq)]
pub struct PairedDevicePasscodeSecretsValue {
    pub passcode_salt: [u8; 16],
    pub passcode_hash: [u8; 32],
    pub unlock_key: [u8; 32],
}

impl std::fmt::Debug for PairedDevicePasscodeSecretsValue {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("PairedDevicePasscodeSecretsValue([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use mimux_replica_models::ReplicaHlc;

    use super::*;

    #[test]
    fn record_ids_round_trip_through_their_stored_kind_and_key() {
        let ids = [
            WorkspaceRecordId::TerminalAction(SharedId::from_random_bytes([1; 16])),
            WorkspaceRecordId::TerminalBuiltInAction(TerminalBuiltInAction::Escape),
            WorkspaceRecordId::TerminalWidgetControl(TerminalControlWidget::QuickRead),
            WorkspaceRecordId::SystemSettings,
            WorkspaceRecordId::ProjectTabs(ProjectId::try_new("MUX".to_owned()).unwrap()),
            WorkspaceRecordId::ProfileOrder,
            WorkspaceRecordId::PairedDevice(PairedDeviceId::parse("ab".repeat(16)).unwrap()),
            WorkspaceRecordId::PairedDevicePasscode(
                PairedDeviceId::parse("ab".repeat(16)).unwrap(),
            ),
        ];
        for id in ids {
            let kind = WorkspaceRecordKind::parse(id.kind().as_str()).unwrap();
            assert_eq!(WorkspaceRecordId::try_from_parts(kind, id.key()), Ok(id));
        }
        assert!(WorkspaceRecordId::try_from_parts(WorkspaceRecordKind::ProfileOrder, "x").is_err());
        assert!(WorkspaceRecordId::try_from_parts(WorkspaceRecordKind::Profile, "MUX").is_err());
    }

    #[test]
    fn a_record_value_matches_its_kind() {
        let version = ReplicaVersion {
            hlc: ReplicaHlc::new(1),
            machine: MachineName::try_new("tower".to_owned()).unwrap(),
        };
        let order = WorkspaceRecordValue::ProfileOrder(ProfileOrderValue {
            profiles: Vec::new(),
        });
        assert!(
            WorkspaceRecord::try_new(
                WorkspaceRecordId::ProfileOrder,
                version.clone(),
                ReplicaSyncRevision::new(1),
                Some(order.clone()),
            )
            .is_ok()
        );
        assert_eq!(
            WorkspaceRecord::try_new(
                WorkspaceRecordId::SystemSettings,
                version,
                ReplicaSyncRevision::new(1),
                Some(order),
            ),
            Err(WorkspaceRecordError::KindMismatch)
        );
    }
}
