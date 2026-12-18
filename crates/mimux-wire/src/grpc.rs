pub(crate) mod agent_threads;
pub(crate) mod agent_transcripts;
pub(crate) mod agents;
mod apps;
pub(crate) mod claude_usage;
pub mod client_events;
mod client_start;
mod connections;
mod desk_presence;
mod phone_card;
mod profile_update;
mod remote_hosts;
mod resource_monitors;
mod syntax_highlight;
mod task_tracker;
mod terminal_catalog;
mod terminal_controls;
mod unknown_kinds;
mod workspace;

pub use desk_presence::decode_desk_presence;
use mimux_models::{
    CmdPaletteMenu, CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuPlacementOption,
    CmdPaletteMenuTarget, FileIconTheme, HostSession, NewProject, PatchField, Profile,
    ProfileFileFilter, ProfileId, ProfileName, ProfileTerminalTab, ProfileTerminalTabs, Project,
    ProjectAffiliation, ProjectAppearance, ProjectBuildDelivery, ProjectChanges, ProjectColor,
    ProjectFileIgnoreMode, ProjectGitRemote, ProjectGroups, ProjectIcon, ProjectId,
    ProjectMoveDirection, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectPauseSelector,
    ProjectPushNotifications, ProjectQuickReadMode, ProjectStatus, ProjectUpdateWarning,
    ProjectUpdateWarnings, RemoteHost, SessionName, SetField, TerminalAction,
    TerminalActionAppearance, TerminalActionConfiguration, TerminalActionDefinition,
    TerminalActionIcon, TerminalActionId, TerminalActionLabel, TerminalActionPlacement,
    TerminalActionPlacements, TerminalBuiltInAction, TerminalKeyCombinationModifier,
    TerminalKeybarConfiguration, TerminalMultiplexer, TerminalShellLifecycle, TerminalTabTitleMode,
    ViewableFileExtensions, host_path,
    profiles::appearance::ProfileAppearance,
    project::{
        terminal_tab_title::ProjectTerminalTabTitle,
        upload_directory::{ProjectUploadDirectory, ProjectUploadDirectoryKind},
    },
    rgb_color::RgbColor,
    system_settings::{KeepAwake, KeepAwakeSettings, PowerSource},
    terminal_controls::TerminalControlsId,
    terminal_keybar::{TerminalKeybar, TerminalKeybarId, TerminalKeybarTitle},
    terminal_layout::{
        ProjectTerminalLayout, TerminalLayout, TerminalLayoutConfiguration, TerminalLayoutIcon,
        TerminalLayoutId, TerminalLayoutTitle,
    },
};
pub use profile_update::{PROFILE_NAME_PATH, PROFILE_PROJECTS_PATH};
pub use syntax_highlight::{DecodeSyntaxHighlightError, decode_syntax_highlight};
pub use terminal_controls::decode_terminal_control_opacity_behavior;
use thiserror::Error;
pub use workspace::{
    DecodeWorkspaceRecordError, decode_workspace_record, decode_workspace_record_value,
    decode_workspace_records, encode_workspace_record, encode_workspace_record_value,
    presence_response, workspace_records_responses,
};

use crate::pb;

#[derive(Clone, Copy, Debug, Error, Eq, PartialEq)]
pub enum DecodeModelError {
    #[error("missing protobuf field: {0}")]
    MissingField(&'static str),
    #[error("invalid protobuf field: {0}")]
    InvalidField(&'static str),
    #[error("unknown protobuf enum value for field: {0}")]
    UnknownEnum(&'static str),
}

impl DecodeModelError {
    #[must_use]
    pub const fn field(self) -> &'static str {
        match self {
            Self::MissingField(field) | Self::InvalidField(field) | Self::UnknownEnum(field) => {
                field
            }
        }
    }
}

impl From<&ProjectUploadDirectory> for pb::ProjectUploadDirectory {
    fn from(directory: &ProjectUploadDirectory) -> Self {
        use pb::project_upload_directory::Source;
        let path = directory.as_str().to_owned();
        Self {
            source: Some(match directory.kind() {
                ProjectUploadDirectoryKind::Relative => Source::RelativePath(path),
                ProjectUploadDirectoryKind::Absolute => Source::AbsolutePath(path),
            }),
        }
    }
}

impl TryFrom<pb::ProjectUploadDirectory> for ProjectUploadDirectory {
    type Error = DecodeModelError;

    fn try_from(directory: pb::ProjectUploadDirectory) -> Result<Self, Self::Error> {
        use pb::project_upload_directory::Source;
        let (kind, path) = match directory
            .source
            .ok_or(DecodeModelError::MissingField("upload_directory.source"))?
        {
            Source::RelativePath(path) => (ProjectUploadDirectoryKind::Relative, path),
            Source::AbsolutePath(path) => (ProjectUploadDirectoryKind::Absolute, path),
        };
        Self::try_new(kind, path).map_err(|_| DecodeModelError::InvalidField("upload_directory"))
    }
}

impl From<&Project> for pb::Project {
    fn from(project: &Project) -> Self {
        Self {
            upload_directory: Some(project.upload_directory().into()),
            quick_read_mode: Some(i32::from(pb::ProjectQuickReadMode::from(
                project.quick_read_mode(),
            ))),
            id: project.id().to_string(),
            display_name: project.display_name().to_string(),
            directory: host_path::to_text(project.path().as_path()),
            mux_session_name: project.mux_session_name().to_string(),
            color: project.configured_color().map(|color| color.to_string()),
            status: i32::from(pb::ProjectStatus::from(project.status())),
            paused_by: project
                .status()
                .paused_by()
                .map(|selector| i32::from(pb::ProjectPauseSelector::from(selector))),
            git_remote: project.git_remote().map(ToString::to_string),
            affiliation: i32::from(pb::ProjectAffiliation::from(project.affiliation())),
            groups: project.groups().to_strings(),
            include_in_full_export: project.include_in_full_export(),
            build_delivery: i32::from(pb::ProjectBuildDelivery::from(project.build_delivery())),
            appearance: Some(project.appearance().into()),
            viewable_extensions: project
                .viewable_extensions()
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
            file_ignore_mode: i32::from(pb::ProjectFileIgnoreMode::from(
                project.file_ignore_mode(),
            )),
            terminal_layout: Some(project.terminal_layout().into()),
            push_notifications: i32::from(pb::ProjectPushNotifications::from(
                project.push_notifications(),
            )),
        }
    }
}

impl TryFrom<pb::Project> for Project {
    type Error = DecodeModelError;

    fn try_from(project: pb::Project) -> Result<Self, Self::Error> {
        let viewable_extensions = ViewableFileExtensions::try_new(project.viewable_extensions)
            .map_err(|_| DecodeModelError::InvalidField("project.viewable_extensions"))?;
        let file_ignore_mode = decode_project_file_ignore_mode(project.file_ignore_mode)?;
        let upload_directory = project
            .upload_directory
            .ok_or(DecodeModelError::MissingField("project.upload_directory"))?
            .try_into()?;
        Ok(Self::new_with_appearance(
            ProjectId::try_new(project.id)
                .map_err(|_| DecodeModelError::InvalidField("project.id"))?,
            ProjectName::try_new(project.display_name)
                .map_err(|_| DecodeModelError::InvalidField("project.display_name"))?,
            ProjectMuxSessionName::try_new(project.mux_session_name)
                .map_err(|_| DecodeModelError::InvalidField("project.mux_session_name"))?,
            ProjectPath::try_new(project.directory.into())
                .map_err(|_| DecodeModelError::InvalidField("project.directory"))?,
            project
                .color
                .map(|value| ProjectColor::try_new(&value))
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("project.color"))?,
            ProjectAppearance::try_from(
                project
                    .appearance
                    .ok_or(DecodeModelError::MissingField("project.appearance"))?,
            )?,
            decode_project_status(project.status, project.paused_by)?,
        )
        .with_git_remote(decode_git_remote(project.git_remote, "project.git_remote")?)
        .with_affiliation(match project.affiliation {
            // A server that predates affiliations sends none; its projects are personal.
            0 => ProjectAffiliation::Personal,
            value => decode_project_affiliation(value, "project.affiliation")?,
        })
        .with_groups(decode_groups(project.groups, "project.groups")?)
        .with_include_in_full_export(project.include_in_full_export)
        .with_build_delivery(match project.build_delivery {
            0 => ProjectBuildDelivery::On,
            value => decode_project_build_delivery(value, "project.build_delivery")?,
        })
        .with_terminal_layout(
            project
                .terminal_layout
                .ok_or(DecodeModelError::MissingField("project.terminal_layout"))?
                .try_into()?,
        )
        .with_viewable_extensions(viewable_extensions)
        .with_quick_read_mode(
            project
                .quick_read_mode
                .map(decode_project_quick_read_mode)
                .transpose()?
                .unwrap_or_default(),
        )
        .with_file_ignore_mode(file_ignore_mode)
        .with_upload_directory(upload_directory)
        .with_push_notifications(decode_project_push_notifications(
            project.push_notifications,
            "project.push_notifications",
        )?))
    }
}

impl From<&NewProject> for pb::NewProject {
    fn from(project: &NewProject) -> Self {
        Self {
            quick_read_mode: Some(i32::from(pb::ProjectQuickReadMode::from(
                project.quick_read_mode,
            ))),
            id: project.id.to_string(),
            display_name: project.display_name.to_string(),
            directory: host_path::to_text(project.directory.as_path()),
            mux_session_name: project.mux_session_name.to_string(),
            color: project.color.as_ref().map(ToString::to_string),
            viewable_extensions: project
                .viewable_extensions
                .as_slice()
                .iter()
                .map(ToString::to_string)
                .collect(),
            file_ignore_mode: i32::from(pb::ProjectFileIgnoreMode::from(project.file_ignore_mode)),
            upload_directory: Some((&project.upload_directory).into()),
            push_notifications: i32::from(pb::ProjectPushNotifications::from(
                project.push_notifications,
            )),
            terminal_layout: Some(project.terminal_layout.into()),
            git_remote: project.git_remote.as_ref().map(ToString::to_string),
            affiliation: Some(i32::from(pb::ProjectAffiliation::from(project.affiliation))),
            groups: project.groups.to_strings(),
            include_in_full_export: Some(project.include_in_full_export),
            build_delivery: Some(i32::from(pb::ProjectBuildDelivery::from(
                project.build_delivery,
            ))),
        }
    }
}

impl TryFrom<pb::NewProject> for NewProject {
    type Error = DecodeModelError;

    fn try_from(project: pb::NewProject) -> Result<Self, Self::Error> {
        Ok(Self {
            quick_read_mode: project
                .quick_read_mode
                .map(decode_project_quick_read_mode)
                .transpose()?
                .unwrap_or_default(),
            id: ProjectId::try_new(project.id)
                .map_err(|_| DecodeModelError::InvalidField("project.id"))?,
            display_name: ProjectName::try_new(project.display_name)
                .map_err(|_| DecodeModelError::InvalidField("project.display_name"))?,
            directory: ProjectPath::try_new(project.directory.into())
                .map_err(|_| DecodeModelError::InvalidField("project.directory"))?,
            mux_session_name: ProjectMuxSessionName::try_new(project.mux_session_name)
                .map_err(|_| DecodeModelError::InvalidField("project.mux_session_name"))?,
            color: project
                .color
                .map(|value| ProjectColor::try_new(&value))
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("project.color"))?,
            viewable_extensions: ViewableFileExtensions::try_new(project.viewable_extensions)
                .map_err(|_| DecodeModelError::InvalidField("project.viewable_extensions"))?,
            file_ignore_mode: decode_project_file_ignore_mode(project.file_ignore_mode)?,
            upload_directory: project
                .upload_directory
                .ok_or(DecodeModelError::MissingField("project.upload_directory"))?
                .try_into()?,
            push_notifications: decode_project_push_notifications(
                project.push_notifications,
                "project.push_notifications",
            )?,
            terminal_layout: project
                .terminal_layout
                .ok_or(DecodeModelError::MissingField("project.terminal_layout"))?
                .try_into()?,
            git_remote: decode_git_remote(project.git_remote, "project.git_remote")?,
            affiliation: project
                .affiliation
                .map(|value| decode_project_affiliation(value, "project.affiliation"))
                .transpose()?
                .unwrap_or_default(),
            groups: decode_groups(project.groups, "project.groups")?,
            include_in_full_export: project.include_in_full_export.unwrap_or(true),
            build_delivery: project
                .build_delivery
                .map(|value| decode_project_build_delivery(value, "project.build_delivery"))
                .transpose()?
                .unwrap_or_default(),
        })
    }
}

impl From<&ProjectChanges> for pb::ProjectChanges {
    fn from(changes: &ProjectChanges) -> Self {
        Self {
            quick_read_mode: changes
                .quick_read_mode
                .map(|mode| i32::from(pb::ProjectQuickReadMode::from(mode)))
                .into_option(),
            terminal_layout: changes.terminal_layout.map(Into::into).into_option(),
            display_name: changes
                .display_name
                .as_ref()
                .map(ToString::to_string)
                .into_option(),
            directory: changes
                .directory
                .as_ref()
                .map(|directory| host_path::to_text(directory.as_path()))
                .into_option(),
            mux_session_name: changes
                .mux_session_name
                .as_ref()
                .map(ToString::to_string)
                .into_option(),
            file_ignore_mode: changes
                .file_ignore_mode
                .map(|mode| i32::from(pb::ProjectFileIgnoreMode::from(mode)))
                .into_option(),
            upload_directory: changes
                .upload_directory
                .as_ref()
                .map(Into::into)
                .into_option(),
            color: encode_string_patch(changes.color.as_ref().map(ToString::to_string)),
            viewable_extensions: changes
                .viewable_extensions
                .as_ref()
                .map(|extensions| pb::ProjectViewableExtensions {
                    extensions: extensions
                        .as_slice()
                        .iter()
                        .map(ToString::to_string)
                        .collect(),
                })
                .into_option(),
            push_notifications: changes
                .push_notifications
                .map(|setting| i32::from(pb::ProjectPushNotifications::from(setting)))
                .into_option(),
            git_remote: encode_string_patch(changes.git_remote.as_ref().map(ToString::to_string)),
            affiliation: changes
                .affiliation
                .map(|affiliation| i32::from(pb::ProjectAffiliation::from(affiliation)))
                .into_option(),
            groups: changes
                .groups
                .as_ref()
                .map(|groups| pb::ProjectGroups {
                    groups: groups.to_strings(),
                })
                .into_option(),
            include_in_full_export: changes.include_in_full_export.into_option(),
            build_delivery: changes
                .build_delivery
                .map(|delivery| i32::from(pb::ProjectBuildDelivery::from(delivery)))
                .into_option(),
        }
    }
}

impl TryFrom<pb::ProjectChanges> for ProjectChanges {
    type Error = DecodeModelError;

    fn try_from(changes: pb::ProjectChanges) -> Result<Self, Self::Error> {
        Ok(Self {
            quick_read_mode: changes
                .quick_read_mode
                .map(decode_project_quick_read_mode)
                .transpose()?
                .into(),
            terminal_layout: changes
                .terminal_layout
                .map(ProjectTerminalLayout::try_from)
                .transpose()?
                .into(),
            display_name: decode_set_field(changes.display_name, "display_name", |value| {
                ProjectName::try_new(value).ok()
            })?,
            directory: decode_set_field(changes.directory, "directory", |value| {
                ProjectPath::try_new(value.into()).ok()
            })?,
            mux_session_name: decode_set_field(
                changes.mux_session_name,
                "mux_session_name",
                |value| ProjectMuxSessionName::try_new(value).ok(),
            )?,
            color: decode_string_patch(changes.color, "color", |value| {
                ProjectColor::try_new(&value).ok()
            })?,
            viewable_extensions: decode_set_field(
                changes.viewable_extensions,
                "viewable_extensions",
                |extensions| ViewableFileExtensions::try_new(extensions.extensions).ok(),
            )?,
            file_ignore_mode: changes
                .file_ignore_mode
                .map(decode_project_file_ignore_mode)
                .transpose()?
                .into(),
            upload_directory: changes
                .upload_directory
                .map(ProjectUploadDirectory::try_from)
                .transpose()?
                .into(),
            push_notifications: changes
                .push_notifications
                .map(|value| decode_project_push_notifications(value, "push_notifications"))
                .transpose()?
                .into(),
            git_remote: decode_string_patch(changes.git_remote, "git_remote", |value| {
                ProjectGitRemote::try_new(value).ok()
            })?,
            affiliation: changes
                .affiliation
                .map(|value| decode_project_affiliation(value, "affiliation"))
                .transpose()?
                .into(),
            groups: decode_set_field(changes.groups, "groups", |groups| {
                ProjectGroups::try_new(groups.groups).ok()
            })?,
            include_in_full_export: changes.include_in_full_export.into(),
            build_delivery: changes
                .build_delivery
                .map(|value| decode_project_build_delivery(value, "build_delivery"))
                .transpose()?
                .into(),
        })
    }
}

impl From<ProjectAffiliation> for pb::ProjectAffiliation {
    fn from(affiliation: ProjectAffiliation) -> Self {
        match affiliation {
            ProjectAffiliation::Personal => Self::Personal,
            ProjectAffiliation::Work => Self::Work,
        }
    }
}

pub fn decode_project_affiliation(
    value: i32,
    field: &'static str,
) -> Result<ProjectAffiliation, DecodeModelError> {
    match pb::ProjectAffiliation::try_from(value) {
        Ok(pb::ProjectAffiliation::Personal) => Ok(ProjectAffiliation::Personal),
        Ok(pb::ProjectAffiliation::Work) => Ok(ProjectAffiliation::Work),
        Ok(pb::ProjectAffiliation::Unspecified) | Err(_) => {
            Err(DecodeModelError::UnknownEnum(field))
        }
    }
}

impl From<ProjectBuildDelivery> for pb::ProjectBuildDelivery {
    fn from(delivery: ProjectBuildDelivery) -> Self {
        match delivery {
            ProjectBuildDelivery::On => Self::On,
            ProjectBuildDelivery::Off => Self::Off,
        }
    }
}

pub fn decode_project_build_delivery(
    value: i32,
    field: &'static str,
) -> Result<ProjectBuildDelivery, DecodeModelError> {
    match pb::ProjectBuildDelivery::try_from(value) {
        Ok(pb::ProjectBuildDelivery::On) => Ok(ProjectBuildDelivery::On),
        Ok(pb::ProjectBuildDelivery::Off) => Ok(ProjectBuildDelivery::Off),
        Ok(pb::ProjectBuildDelivery::Unspecified) | Err(_) => {
            Err(DecodeModelError::UnknownEnum(field))
        }
    }
}

impl From<ProjectPauseSelector> for pb::ProjectPauseSelector {
    fn from(selector: ProjectPauseSelector) -> Self {
        match selector {
            ProjectPauseSelector::Id => Self::Id,
            ProjectPauseSelector::Affiliation => Self::Affiliation,
        }
    }
}

fn decode_git_remote(
    value: Option<String>,
    field: &'static str,
) -> Result<Option<ProjectGitRemote>, DecodeModelError> {
    value
        .map(ProjectGitRemote::try_new)
        .transpose()
        .map_err(|_| DecodeModelError::InvalidField(field))
}

fn decode_groups(
    values: Vec<String>,
    field: &'static str,
) -> Result<ProjectGroups, DecodeModelError> {
    ProjectGroups::try_new(values).map_err(|_| DecodeModelError::InvalidField(field))
}

impl From<ProjectQuickReadMode> for pb::ProjectQuickReadMode {
    fn from(mode: ProjectQuickReadMode) -> Self {
        match mode {
            ProjectQuickReadMode::All => Self::All,
            ProjectQuickReadMode::Include => Self::Include,
            ProjectQuickReadMode::Exclude => Self::Exclude,
            ProjectQuickReadMode::Disabled => Self::Disabled,
        }
    }
}

fn decode_project_quick_read_mode(value: i32) -> Result<ProjectQuickReadMode, DecodeModelError> {
    match pb::ProjectQuickReadMode::try_from(value) {
        Ok(pb::ProjectQuickReadMode::All) => Ok(ProjectQuickReadMode::All),
        Ok(pb::ProjectQuickReadMode::Include) => Ok(ProjectQuickReadMode::Include),
        Ok(pb::ProjectQuickReadMode::Exclude) => Ok(ProjectQuickReadMode::Exclude),
        Ok(pb::ProjectQuickReadMode::Disabled) => Ok(ProjectQuickReadMode::Disabled),
        _ => Err(DecodeModelError::InvalidField("quick_read_mode")),
    }
}

fn decode_set_field<Raw, Value>(
    raw: Option<Raw>,
    field: &'static str,
    parse: impl FnOnce(Raw) -> Option<Value>,
) -> Result<SetField<Value>, DecodeModelError> {
    raw.map(|raw| parse(raw).ok_or(DecodeModelError::InvalidField(field)))
        .transpose()
        .map(SetField::from)
}

fn encode_string_patch(patch: PatchField<String>) -> Option<pb::StringPatchField> {
    use pb::string_patch_field::Operation;
    match patch {
        PatchField::NoAction => None,
        PatchField::Set(value) => Some(pb::StringPatchField {
            operation: Some(Operation::Set(value)),
        }),
        PatchField::Clear => Some(pb::StringPatchField {
            operation: Some(Operation::Clear(pb::ClearField {})),
        }),
    }
}

fn decode_string_patch<Value>(
    patch: Option<pb::StringPatchField>,
    field: &'static str,
    parse: impl FnOnce(String) -> Option<Value>,
) -> Result<PatchField<Value>, DecodeModelError> {
    use pb::string_patch_field::Operation;
    let Some(patch) = patch else {
        return Ok(PatchField::NoAction);
    };
    match patch
        .operation
        .ok_or(DecodeModelError::MissingField(field))?
    {
        Operation::Set(value) => parse(value)
            .map(PatchField::Set)
            .ok_or(DecodeModelError::InvalidField(field)),
        Operation::Clear(pb::ClearField {}) => Ok(PatchField::Clear),
    }
}

impl From<ProjectStatus> for pb::ProjectStatus {
    fn from(status: ProjectStatus) -> Self {
        match status {
            ProjectStatus::Active => Self::Active,
            ProjectStatus::Paused { .. } => Self::Paused,
            ProjectStatus::Unmanaged { .. } => Self::Unmanaged,
        }
    }
}

impl From<ProjectFileIgnoreMode> for pb::ProjectFileIgnoreMode {
    fn from(mode: ProjectFileIgnoreMode) -> Self {
        match mode {
            ProjectFileIgnoreMode::ShowAll => Self::ShowAll,
            ProjectFileIgnoreMode::GitIgnore => Self::GitIgnore,
        }
    }
}

fn decode_project_file_ignore_mode(value: i32) -> Result<ProjectFileIgnoreMode, DecodeModelError> {
    match pb::ProjectFileIgnoreMode::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("project.file_ignore_mode"))?
    {
        pb::ProjectFileIgnoreMode::Unspecified => {
            Err(DecodeModelError::UnknownEnum("project.file_ignore_mode"))
        }
        pb::ProjectFileIgnoreMode::ShowAll => Ok(ProjectFileIgnoreMode::ShowAll),
        pb::ProjectFileIgnoreMode::GitIgnore => Ok(ProjectFileIgnoreMode::GitIgnore),
    }
}

impl From<ProjectPushNotifications> for pb::ProjectPushNotifications {
    fn from(setting: ProjectPushNotifications) -> Self {
        match setting {
            ProjectPushNotifications::FollowsDevice => Self::FollowsDevice,
            ProjectPushNotifications::Enabled => Self::Enabled,
            ProjectPushNotifications::Disabled => Self::Disabled,
        }
    }
}

fn decode_project_push_notifications(
    value: i32,
    field: &'static str,
) -> Result<ProjectPushNotifications, DecodeModelError> {
    match pb::ProjectPushNotifications::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum(field))?
    {
        pb::ProjectPushNotifications::Unspecified => Err(DecodeModelError::UnknownEnum(field)),
        pb::ProjectPushNotifications::FollowsDevice => Ok(ProjectPushNotifications::FollowsDevice),
        pb::ProjectPushNotifications::Enabled => Ok(ProjectPushNotifications::Enabled),
        pb::ProjectPushNotifications::Disabled => Ok(ProjectPushNotifications::Disabled),
    }
}

impl From<ProjectUpdateWarning> for pb::ProjectUpdateWarning {
    fn from(warning: ProjectUpdateWarning) -> Self {
        match warning {
            ProjectUpdateWarning::MuxSessionRenamed => Self::MuxSessionRenamed,
            ProjectUpdateWarning::DirectoryRenamed => Self::DirectoryRenamed,
        }
    }
}

#[must_use]
pub fn encode_project_update_warnings(warnings: &ProjectUpdateWarnings) -> Vec<i32> {
    warnings
        .as_slice()
        .iter()
        .map(|warning| i32::from(pb::ProjectUpdateWarning::from(*warning)))
        .collect()
}

pub fn decode_project_update_warnings(
    values: &[i32],
    field: &'static str,
) -> Result<ProjectUpdateWarnings, DecodeModelError> {
    values
        .iter()
        .map(|value| decode_project_update_warning(*value, field))
        .collect()
}

fn decode_project_update_warning(
    value: i32,
    field: &'static str,
) -> Result<ProjectUpdateWarning, DecodeModelError> {
    match pb::ProjectUpdateWarning::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum(field))?
    {
        pb::ProjectUpdateWarning::Unspecified => Err(DecodeModelError::UnknownEnum(field)),
        pb::ProjectUpdateWarning::MuxSessionRenamed => Ok(ProjectUpdateWarning::MuxSessionRenamed),
        pb::ProjectUpdateWarning::DirectoryRenamed => Ok(ProjectUpdateWarning::DirectoryRenamed),
    }
}

impl From<TerminalShellLifecycle> for pb::TerminalShellLifecycle {
    fn from(lifecycle: TerminalShellLifecycle) -> Self {
        match lifecycle {
            TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::Tmux) => Self::Tmux,
            TerminalShellLifecycle::Multiplexer(TerminalMultiplexer::HerdrCore) => Self::HerdrCore,
            TerminalShellLifecycle::Shell => Self::Shell,
        }
    }
}

pub fn decode_terminal_shell_lifecycle(
    value: i32,
) -> Result<TerminalShellLifecycle, DecodeModelError> {
    match pb::TerminalShellLifecycle::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("terminal_shell_lifecycle"))?
    {
        pb::TerminalShellLifecycle::Unspecified => {
            Err(DecodeModelError::UnknownEnum("terminal_shell_lifecycle"))
        }
        pb::TerminalShellLifecycle::Tmux => Ok(TerminalShellLifecycle::Multiplexer(
            TerminalMultiplexer::Tmux,
        )),
        pb::TerminalShellLifecycle::HerdrCore => Ok(TerminalShellLifecycle::Multiplexer(
            TerminalMultiplexer::HerdrCore,
        )),
        pb::TerminalShellLifecycle::Shell => Ok(TerminalShellLifecycle::Shell),
    }
}

impl From<FileIconTheme> for pb::FileIconTheme {
    fn from(theme: FileIconTheme) -> Self {
        match theme {
            FileIconTheme::CatppuccinLatte => Self::CatppuccinLatte,
            FileIconTheme::CatppuccinMacchiato => Self::CatppuccinMacchiato,
            FileIconTheme::Material => Self::Material,
        }
    }
}

pub fn decode_file_icon_theme(value: i32) -> Result<FileIconTheme, DecodeModelError> {
    match pb::FileIconTheme::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("file_icon_theme"))?
    {
        pb::FileIconTheme::Unspecified => Err(DecodeModelError::UnknownEnum("file_icon_theme")),
        pb::FileIconTheme::CatppuccinLatte => Ok(FileIconTheme::CatppuccinLatte),
        pb::FileIconTheme::CatppuccinMacchiato => Ok(FileIconTheme::CatppuccinMacchiato),
        pb::FileIconTheme::Material => Ok(FileIconTheme::Material),
    }
}

impl From<KeepAwake> for pb::KeepAwake {
    fn from(mode: KeepAwake) -> Self {
        match mode {
            KeepAwake::AgentsAndTerminals => Self::AgentsAndTerminals,
            KeepAwake::Terminals => Self::Terminals,
            KeepAwake::Off => Self::Off,
        }
    }
}

fn decode_keep_awake(value: i32) -> Result<KeepAwake, DecodeModelError> {
    match pb::KeepAwake::try_from(value) {
        Ok(pb::KeepAwake::AgentsAndTerminals) => Ok(KeepAwake::AgentsAndTerminals),
        Ok(pb::KeepAwake::Terminals) => Ok(KeepAwake::Terminals),
        Ok(pb::KeepAwake::Off) => Ok(KeepAwake::Off),
        Ok(pb::KeepAwake::Unspecified) | Err(_) => Err(DecodeModelError::UnknownEnum("keep_awake")),
    }
}

impl pb::SystemSettings {
    pub fn keep_awake_settings(&self) -> Result<KeepAwakeSettings, DecodeModelError> {
        Ok(KeepAwakeSettings {
            plugged_in: decode_keep_awake(self.keep_awake)?,
            on_battery: decode_keep_awake(self.keep_awake_on_battery)?,
        })
    }
}

impl pb::SetKeepAwakeRequest {
    #[must_use]
    pub fn new(source: PowerSource, mode: KeepAwake) -> Self {
        use pb::set_keep_awake_request::Source;
        let mode = i32::from(pb::KeepAwake::from(mode));
        Self {
            source: Some(match source {
                PowerSource::PluggedIn => Source::KeepAwake(mode),
                PowerSource::Battery => Source::KeepAwakeOnBattery(mode),
            }),
        }
    }

    pub fn decode_setting(self) -> Result<(PowerSource, KeepAwake), DecodeModelError> {
        use pb::set_keep_awake_request::Source;
        match self.source {
            Some(Source::KeepAwake(value)) => {
                Ok((PowerSource::PluggedIn, decode_keep_awake(value)?))
            }
            Some(Source::KeepAwakeOnBattery(value)) => {
                Ok((PowerSource::Battery, decode_keep_awake(value)?))
            }
            None => Err(DecodeModelError::MissingField("source")),
        }
    }
}

impl From<TerminalTabTitleMode> for pb::TerminalTabTitleMode {
    fn from(mode: TerminalTabTitleMode) -> Self {
        match mode {
            TerminalTabTitleMode::Name => Self::Name,
            TerminalTabTitleMode::Terminal => Self::Terminal,
            TerminalTabTitleMode::NameAndTerminal => Self::NameAndTerminal,
        }
    }
}

pub fn decode_terminal_tab_title_mode(
    value: i32,
) -> Result<TerminalTabTitleMode, DecodeModelError> {
    match pb::TerminalTabTitleMode::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("terminal_tab_title_mode"))?
    {
        pb::TerminalTabTitleMode::Unspecified => {
            Err(DecodeModelError::UnknownEnum("terminal_tab_title_mode"))
        }
        pb::TerminalTabTitleMode::Name => Ok(TerminalTabTitleMode::Name),
        pb::TerminalTabTitleMode::Terminal => Ok(TerminalTabTitleMode::Terminal),
        pb::TerminalTabTitleMode::NameAndTerminal => Ok(TerminalTabTitleMode::NameAndTerminal),
    }
}

fn decode_project_status(
    value: i32,
    paused_by: Option<i32>,
) -> Result<ProjectStatus, DecodeModelError> {
    let paused_by = paused_by
        .map(|value| match pb::ProjectPauseSelector::try_from(value) {
            Ok(pb::ProjectPauseSelector::Id) => Ok(ProjectPauseSelector::Id),
            Ok(pb::ProjectPauseSelector::Affiliation) => Ok(ProjectPauseSelector::Affiliation),
            Ok(pb::ProjectPauseSelector::Unspecified) | Err(_) => {
                Err(DecodeModelError::UnknownEnum("project.paused_by"))
            }
        })
        .transpose()?;
    match pb::ProjectStatus::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("project.status"))?
    {
        pb::ProjectStatus::Unspecified => Err(DecodeModelError::UnknownEnum("project.status")),
        pb::ProjectStatus::Active if paused_by.is_some() => {
            Err(DecodeModelError::InvalidField("project.paused_by"))
        }
        pb::ProjectStatus::Active => Ok(ProjectStatus::Active),
        // A server that predates pause selectors paused every project by its ID.
        pb::ProjectStatus::Paused => Ok(ProjectStatus::Paused {
            by: paused_by.unwrap_or(ProjectPauseSelector::Id),
        }),
        pb::ProjectStatus::Unmanaged => Ok(ProjectStatus::Unmanaged { paused: paused_by }),
    }
}

impl From<ProfileFileFilter> for pb::ProfileFileFilter {
    fn from(filter: ProfileFileFilter) -> Self {
        match filter {
            ProfileFileFilter::ProfileProjects => Self::ProfileProjects,
            ProfileFileFilter::AllFiles => Self::AllFiles,
        }
    }
}

pub fn decode_profile_file_filter(value: i32) -> Result<ProfileFileFilter, DecodeModelError> {
    match pb::ProfileFileFilter::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("profile_file_filter"))?
    {
        pb::ProfileFileFilter::Unspecified => {
            Err(DecodeModelError::UnknownEnum("profile_file_filter"))
        }
        pb::ProfileFileFilter::ProfileProjects => Ok(ProfileFileFilter::ProfileProjects),
        pb::ProfileFileFilter::AllFiles => Ok(ProfileFileFilter::AllFiles),
    }
}

impl From<ProjectMoveDirection> for pb::ProjectMoveDirection {
    fn from(direction: ProjectMoveDirection) -> Self {
        match direction {
            ProjectMoveDirection::Up => Self::Up,
            ProjectMoveDirection::Down => Self::Down,
        }
    }
}

pub fn decode_project_move_direction(value: i32) -> Result<ProjectMoveDirection, DecodeModelError> {
    match pb::ProjectMoveDirection::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("project_move_direction"))?
    {
        pb::ProjectMoveDirection::Unspecified => {
            Err(DecodeModelError::UnknownEnum("project_move_direction"))
        }
        pb::ProjectMoveDirection::Up => Ok(ProjectMoveDirection::Up),
        pb::ProjectMoveDirection::Down => Ok(ProjectMoveDirection::Down),
    }
}

impl From<ProjectTerminalTabTitle> for pb::ProjectTerminalTabTitle {
    fn from(title: ProjectTerminalTabTitle) -> Self {
        match title {
            ProjectTerminalTabTitle::IconSessionName => Self::IconSessionName,
            ProjectTerminalTabTitle::IconProjectName => Self::IconProjectName,
            ProjectTerminalTabTitle::SessionName => Self::SessionName,
            ProjectTerminalTabTitle::ProjectName => Self::ProjectName,
            ProjectTerminalTabTitle::Icon => Self::Icon,
        }
    }
}

pub fn decode_project_terminal_tab_title(
    value: i32,
) -> Result<ProjectTerminalTabTitle, DecodeModelError> {
    match pb::ProjectTerminalTabTitle::try_from(value) {
        Ok(pb::ProjectTerminalTabTitle::IconSessionName) => {
            Ok(ProjectTerminalTabTitle::IconSessionName)
        }
        Ok(pb::ProjectTerminalTabTitle::IconProjectName) => {
            Ok(ProjectTerminalTabTitle::IconProjectName)
        }
        Ok(pb::ProjectTerminalTabTitle::SessionName) => Ok(ProjectTerminalTabTitle::SessionName),
        Ok(pb::ProjectTerminalTabTitle::ProjectName) => Ok(ProjectTerminalTabTitle::ProjectName),
        Ok(pb::ProjectTerminalTabTitle::Icon) => Ok(ProjectTerminalTabTitle::Icon),
        _ => Err(DecodeModelError::UnknownEnum("project_terminal_tab_title")),
    }
}

impl From<&ProjectAppearance> for pb::ProjectAppearance {
    fn from(appearance: &ProjectAppearance) -> Self {
        Self {
            icon: appearance.icon().as_str().to_owned(),
            terminal_tab_title: pb::ProjectTerminalTabTitle::from(appearance.terminal_tab_title())
                as i32,
            color: appearance.color().to_string(),
            color_override: appearance.color_override().map(|color| color.to_string()),
        }
    }
}

impl TryFrom<pb::ProjectAppearance> for ProjectAppearance {
    type Error = DecodeModelError;

    fn try_from(appearance: pb::ProjectAppearance) -> Result<Self, Self::Error> {
        let icon = ProjectIcon::try_new(appearance.icon)
            .map_err(|_| DecodeModelError::InvalidField("project_appearance.icon"))?;
        let color = ProjectColor::try_new(&appearance.color)
            .map_err(|_| DecodeModelError::InvalidField("project_appearance.color"))?;
        let color_override = appearance
            .color_override
            .map(|value| ProjectColor::try_new(&value))
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("project_appearance.color_override"))?;
        Ok(match color_override {
            Some(color) => Self::with_color_override(icon, color),
            None => Self::with_inherited_color(icon, color),
        }
        .with_terminal_tab_title(decode_project_terminal_tab_title(
            appearance.terminal_tab_title,
        )?))
    }
}

impl From<&Profile> for pb::Profile {
    fn from(profile: &Profile) -> Self {
        Self {
            profile_id: *profile.id().as_ref(),
            name: profile.name().as_str().to_owned(),
            project_count: Some(profile.project_count() as u64),
            projects: profile
                .projects()
                .iter()
                .map(|project| pb::ProfileProject {
                    project_id: project.id().to_string(),
                })
                .collect(),
            file_filter: pb::ProfileFileFilter::from(profile.file_filter()).into(),
            appearance: Some(profile.appearance().into()),
            terminal_layout_id: profile.terminal_layout().map(|id| *id.as_ref()),
            shared_id: profile.shared_id().map(ToString::to_string),
        }
    }
}

impl TryFrom<pb::Profile> for Profile {
    type Error = DecodeModelError;

    fn try_from(profile: pb::Profile) -> Result<Self, Self::Error> {
        let terminal_layout = profile
            .terminal_layout_id
            .map(TerminalLayoutId::try_new)
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("profile.terminal_layout_id"))?;
        let shared_id = profile
            .shared_id
            .map(mimux_models::workspace::ProfileSharedId::try_new)
            .transpose()
            .map_err(|_| DecodeModelError::InvalidField("profile.shared_id"))?;
        let projects = profile
            .projects
            .into_iter()
            .map(|project| {
                ProjectId::try_new(project.project_id)
                    .map_err(|_| DecodeModelError::InvalidField("profile.projects.project_id"))
            })
            .collect::<Result<Vec<_>, DecodeModelError>>()?;
        let decoded = Self::try_new(
            ProfileId::try_new(profile.profile_id)
                .map_err(|_| DecodeModelError::InvalidField("profile.profile_id"))?,
            ProfileName::try_new(profile.name)
                .map_err(|_| DecodeModelError::InvalidField("profile.name"))?,
            projects,
            decode_profile_file_filter(profile.file_filter)?,
            profile
                .appearance
                .ok_or(DecodeModelError::MissingField("profile.appearance"))?
                .try_into()?,
        )
        .map_err(|_| DecodeModelError::InvalidField("profile.projects"))?
        .with_terminal_layout(terminal_layout)
        .with_shared_id(shared_id);
        let Some(count) = profile.project_count else {
            return Ok(decoded);
        };
        let count = usize::try_from(count)
            .map_err(|_| DecodeModelError::InvalidField("profile.project_count"))?;
        decoded
            .try_with_project_count(count)
            .map_err(|_| DecodeModelError::InvalidField("profile.project_count"))
    }
}

impl From<ProfileAppearance> for pb::ProfileAppearance {
    fn from(appearance: ProfileAppearance) -> Self {
        Self {
            icon: appearance.icon().as_str().to_owned(),
            color: appearance.color().rgb().to_string(),
        }
    }
}

impl TryFrom<pb::ProfileAppearance> for ProfileAppearance {
    type Error = DecodeModelError;

    fn try_from(appearance: pb::ProfileAppearance) -> Result<Self, Self::Error> {
        Self::try_new(&appearance.icon, &appearance.color)
            .map_err(|_| DecodeModelError::InvalidField("profile.appearance"))
    }
}

/// Decodes a session name and the optional host that runs it, naming `field` on failure.
pub fn decode_host_session(
    host: Option<String>,
    session_name: String,
    field: &'static str,
) -> Result<HostSession, DecodeModelError> {
    let name =
        SessionName::try_new(session_name).map_err(|_| DecodeModelError::InvalidField(field))?;
    Ok(match host {
        Some(host) => HostSession::remote(
            RemoteHost::try_new(host).map_err(|_| DecodeModelError::InvalidField(field))?,
            name,
        ),
        None => HostSession::local(name),
    })
}

impl From<&HostSession> for pb::HostSessionName {
    fn from(session: &HostSession) -> Self {
        Self {
            host: session.host().map(ToString::to_string),
            session_name: session.name().to_string(),
        }
    }
}

impl TryFrom<pb::HostSessionName> for HostSession {
    type Error = DecodeModelError;

    fn try_from(session: pb::HostSessionName) -> Result<Self, Self::Error> {
        decode_host_session(session.host, session.session_name, "host_session_name")
    }
}

impl From<&ProfileTerminalTab> for pb::ProfileTerminalTab {
    fn from(tab: &ProfileTerminalTab) -> Self {
        Self {
            project_id: tab.project_id().to_string(),
            session_name: tab.session().name().to_string(),
            host: tab.session().host().map(ToString::to_string),
        }
    }
}

impl TryFrom<pb::ProfileTerminalTab> for ProfileTerminalTab {
    type Error = DecodeModelError;

    fn try_from(tab: pb::ProfileTerminalTab) -> Result<Self, Self::Error> {
        let project_id = ProjectId::try_new(tab.project_id)
            .map_err(|_| DecodeModelError::InvalidField("profile_terminal_tab.project_id"))?;
        let session =
            decode_host_session(tab.host, tab.session_name, "profile_terminal_tab.session")?;
        Ok(Self::new(project_id, session))
    }
}

impl From<&ProfileTerminalTabs> for pb::ProfileTerminalTabs {
    fn from(tabs: &ProfileTerminalTabs) -> Self {
        Self {
            profile_id: *tabs.profile_id().as_ref(),
            tabs: tabs
                .tabs()
                .iter()
                .map(pb::ProfileTerminalTab::from)
                .collect(),
        }
    }
}

impl TryFrom<pb::ProfileTerminalTabs> for ProfileTerminalTabs {
    type Error = DecodeModelError;

    fn try_from(tabs: pb::ProfileTerminalTabs) -> Result<Self, Self::Error> {
        let profile_id = ProfileId::try_new(tabs.profile_id)
            .map_err(|_| DecodeModelError::InvalidField("profile_terminal_tabs.profile_id"))?;
        let tabs = tabs
            .tabs
            .into_iter()
            .map(ProfileTerminalTab::try_from)
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(profile_id, tabs)
            .map_err(|_| DecodeModelError::InvalidField("profile_terminal_tabs"))
    }
}

impl From<&[Profile]> for pb::ListProfilesResponse {
    fn from(profiles: &[Profile]) -> Self {
        Self {
            profiles: profiles.iter().map(pb::Profile::from).collect(),
        }
    }
}

impl TryFrom<pb::ListProfilesResponse> for Vec<Profile> {
    type Error = DecodeModelError;

    fn try_from(profiles: pb::ListProfilesResponse) -> Result<Self, Self::Error> {
        profiles
            .profiles
            .into_iter()
            .map(Profile::try_from)
            .collect()
    }
}

impl From<TerminalKeyCombinationModifier> for pb::TerminalKeyCombinationModifier {
    fn from(modifier: TerminalKeyCombinationModifier) -> Self {
        match modifier {
            TerminalKeyCombinationModifier::Control => Self::Control,
            TerminalKeyCombinationModifier::Alt => Self::Alt,
        }
    }
}

fn decode_keypress_modifier(
    value: i32,
) -> Result<TerminalKeyCombinationModifier, DecodeModelError> {
    match pb::TerminalKeyCombinationModifier::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum("terminal_key_combination.modifier"))?
    {
        pb::TerminalKeyCombinationModifier::Unspecified => Err(DecodeModelError::UnknownEnum(
            "terminal_key_combination.modifier",
        )),
        pb::TerminalKeyCombinationModifier::Control => Ok(TerminalKeyCombinationModifier::Control),
        pb::TerminalKeyCombinationModifier::Alt => Ok(TerminalKeyCombinationModifier::Alt),
    }
}

fn encode_keypress_modifier(modifier: TerminalKeyCombinationModifier) -> i32 {
    i32::from(pb::TerminalKeyCombinationModifier::from(modifier))
}

impl From<&TerminalActionDefinition> for pb::TerminalActionDefinition {
    fn from(definition: &TerminalActionDefinition) -> Self {
        use pb::terminal_action_definition::Value;
        let value = match definition {
            TerminalActionDefinition::KeyCombination(keys) => {
                Value::KeyCombination(pb::TerminalKeyCombination {
                    key: keys.key().to_string(),
                    modifier: keys.modifier().map(encode_keypress_modifier),
                })
            }
            TerminalActionDefinition::Text(text) => Value::Text(pb::TerminalTextAction {
                text: text.text().to_string(),
                submit: text.submit(),
            }),
            TerminalActionDefinition::BuiltIn(action) => {
                Value::BuiltIn(i32::from(pb::TerminalBuiltInAction::from(*action)))
            }
        };
        Self { value: Some(value) }
    }
}

impl TryFrom<pb::TerminalActionDefinition> for TerminalActionDefinition {
    type Error = DecodeModelError;
    fn try_from(definition: pb::TerminalActionDefinition) -> Result<Self, Self::Error> {
        unknown_kinds::read_terminal_action_definition(definition)?.known()
    }
}

impl From<&TerminalActionConfiguration> for pb::TerminalActionConfiguration {
    fn from(configuration: &TerminalActionConfiguration) -> Self {
        Self {
            appearance: configuration.appearance().map(Into::into),
            definition: Some(configuration.definition().into()),
        }
    }
}

impl TryFrom<pb::TerminalActionConfiguration> for TerminalActionConfiguration {
    type Error = DecodeModelError;
    fn try_from(configuration: pb::TerminalActionConfiguration) -> Result<Self, Self::Error> {
        let definition = configuration
            .definition
            .ok_or(DecodeModelError::MissingField("terminal_action.definition"))?
            .try_into()?;
        let appearance = configuration
            .appearance
            .map(TryInto::try_into)
            .transpose()?;
        Ok(Self::with_default_appearance(definition).with_appearance(appearance))
    }
}

impl From<&TerminalAction> for pb::TerminalAction {
    fn from(action: &TerminalAction) -> Self {
        Self {
            terminal_action_id: *action.id().as_ref(),
            configuration: Some(action.configuration().into()),
        }
    }
}

impl TryFrom<pb::TerminalAction> for TerminalAction {
    type Error = DecodeModelError;

    fn try_from(action: pb::TerminalAction) -> Result<Self, Self::Error> {
        Ok(Self::new(
            decode_action_id(
                action.terminal_action_id,
                "terminal_action.terminal_action_id",
            )?,
            action
                .configuration
                .ok_or(DecodeModelError::MissingField(
                    "terminal_action.configuration",
                ))?
                .try_into()?,
        ))
    }
}

impl From<&CmdPaletteMenuPlacementOption> for pb::CommandPaletteMenuPlacementOption {
    fn from(option: &CmdPaletteMenuPlacementOption) -> Self {
        Self {
            command_palette_menu_id: *option.menu_id().as_ref(),
            label: option.label().to_string(),
            root: option.root(),
        }
    }
}

impl TryFrom<pb::CommandPaletteMenuPlacementOption> for CmdPaletteMenuPlacementOption {
    type Error = DecodeModelError;

    fn try_from(option: pb::CommandPaletteMenuPlacementOption) -> Result<Self, Self::Error> {
        Ok(Self::new(
            CmdPaletteMenuId::try_new(option.command_palette_menu_id).map_err(|_| {
                DecodeModelError::InvalidField(
                    "command_palette_menu_placement_option.command_palette_menu_id",
                )
            })?,
            TerminalActionLabel::try_new(option.label).map_err(|_| {
                DecodeModelError::InvalidField("command_palette_menu_placement_option.label")
            })?,
            option.root,
        ))
    }
}

impl From<&TerminalActionPlacement> for pb::TerminalActionPlacement {
    fn from(placement: &TerminalActionPlacement) -> Self {
        Self {
            command_palette_menu_ids: placement
                .command_palette_menu_ids()
                .iter()
                .map(|menu_id| *menu_id.as_ref())
                .collect(),
            terminal_keybar_ids: placement
                .keybar_ids()
                .iter()
                .map(|id| *id.as_ref())
                .collect(),
        }
    }
}

fn decode_action_placement_menu_id(menu_id: i64) -> Result<CmdPaletteMenuId, DecodeModelError> {
    CmdPaletteMenuId::try_new(menu_id).map_err(|_| {
        DecodeModelError::InvalidField("terminal_action_placement.command_palette_menu_ids")
    })
}

impl TryFrom<pb::TerminalActionPlacement> for TerminalActionPlacement {
    type Error = DecodeModelError;

    fn try_from(placement: pb::TerminalActionPlacement) -> Result<Self, Self::Error> {
        let menu_ids = placement
            .command_palette_menu_ids
            .into_iter()
            .map(decode_action_placement_menu_id)
            .collect::<Result<Vec<_>, _>>()?;
        let keybar_ids = placement
            .terminal_keybar_ids
            .into_iter()
            .map(|id| {
                TerminalKeybarId::try_new(id)
                    .map_err(|_| DecodeModelError::InvalidField("terminal_keybar_id"))
            })
            .collect::<Result<Vec<_>, _>>()?;
        Self::try_new(menu_ids, keybar_ids)
            .map_err(|_| DecodeModelError::InvalidField("terminal_action_placement"))
    }
}

impl From<&TerminalActionPlacements> for pb::TerminalActionPlacements {
    fn from(profile: &TerminalActionPlacements) -> Self {
        Self {
            keybars: profile.keybar_options().iter().map(Into::into).collect(),
            command_palette_menus: profile.menu_options().iter().map(Into::into).collect(),
            placement: Some(profile.placement().into()),
        }
    }
}

impl TryFrom<pb::TerminalActionPlacements> for TerminalActionPlacements {
    type Error = DecodeModelError;

    fn try_from(profile: pb::TerminalActionPlacements) -> Result<Self, Self::Error> {
        let keybar_options = profile
            .keybars
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?;
        let menu_options = profile
            .command_palette_menus
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?;
        let placement = profile
            .placement
            .ok_or(DecodeModelError::MissingField(
                "terminal_action_profile_placement.placement",
            ))?
            .try_into()?;
        Self::try_new(menu_options, keybar_options, placement)
            .map_err(|_| DecodeModelError::InvalidField("terminal_action_profile_placement"))
    }
}

fn decode_action_id(value: i64, field: &'static str) -> Result<TerminalActionId, DecodeModelError> {
    TerminalActionId::try_new(value).map_err(|_| DecodeModelError::InvalidField(field))
}

impl From<TerminalBuiltInAction> for pb::TerminalBuiltInAction {
    fn from(action: TerminalBuiltInAction) -> Self {
        match action {
            TerminalBuiltInAction::Escape => Self::Escape,
            TerminalBuiltInAction::Tab => Self::Tab,
            TerminalBuiltInAction::Control => Self::Control,
            TerminalBuiltInAction::Alt => Self::Alt,
            TerminalBuiltInAction::Interrupt => Self::Interrupt,
            TerminalBuiltInAction::Backspace => Self::Backspace,
            TerminalBuiltInAction::Left => Self::Left,
            TerminalBuiltInAction::Up => Self::Up,
            TerminalBuiltInAction::Down => Self::Down,
            TerminalBuiltInAction::Right => Self::Right,
            TerminalBuiltInAction::Home => Self::Home,
            TerminalBuiltInAction::End => Self::End,
            TerminalBuiltInAction::OpenTerminalPicker => Self::OpenTerminalPicker,
            TerminalBuiltInAction::PasteClipboard => Self::PasteClipboard,
            TerminalBuiltInAction::BeginSelection => Self::BeginSelection,
            TerminalBuiltInAction::OpenSettings => Self::OpenSettings,
            TerminalBuiltInAction::CycleTheme => Self::CycleTheme,
            TerminalBuiltInAction::PreviousSession => Self::PreviousSession,
            TerminalBuiltInAction::NextSession => Self::NextSession,
            TerminalBuiltInAction::QuickUpload => Self::QuickUpload,
            TerminalBuiltInAction::ToggleTasks => Self::ToggleTasks,
            TerminalBuiltInAction::TogglePwf => Self::TogglePwf,
            TerminalBuiltInAction::ToggleGtl => Self::ToggleGtl,
        }
    }
}

fn decode_built_in_action(
    value: i32,
    field: &'static str,
) -> Result<TerminalBuiltInAction, DecodeModelError> {
    match pb::TerminalBuiltInAction::try_from(value)
        .map_err(|_| DecodeModelError::UnknownEnum(field))?
    {
        pb::TerminalBuiltInAction::Unspecified => Err(DecodeModelError::UnknownEnum(field)),
        pb::TerminalBuiltInAction::Escape => Ok(TerminalBuiltInAction::Escape),
        pb::TerminalBuiltInAction::Tab => Ok(TerminalBuiltInAction::Tab),
        pb::TerminalBuiltInAction::Control => Ok(TerminalBuiltInAction::Control),
        pb::TerminalBuiltInAction::Alt => Ok(TerminalBuiltInAction::Alt),
        pb::TerminalBuiltInAction::Interrupt => Ok(TerminalBuiltInAction::Interrupt),
        pb::TerminalBuiltInAction::Backspace => Ok(TerminalBuiltInAction::Backspace),
        pb::TerminalBuiltInAction::Left => Ok(TerminalBuiltInAction::Left),
        pb::TerminalBuiltInAction::Up => Ok(TerminalBuiltInAction::Up),
        pb::TerminalBuiltInAction::Down => Ok(TerminalBuiltInAction::Down),
        pb::TerminalBuiltInAction::Right => Ok(TerminalBuiltInAction::Right),
        pb::TerminalBuiltInAction::Home => Ok(TerminalBuiltInAction::Home),
        pb::TerminalBuiltInAction::End => Ok(TerminalBuiltInAction::End),
        pb::TerminalBuiltInAction::OpenTerminalPicker => {
            Ok(TerminalBuiltInAction::OpenTerminalPicker)
        }
        pb::TerminalBuiltInAction::PasteClipboard => Ok(TerminalBuiltInAction::PasteClipboard),
        pb::TerminalBuiltInAction::BeginSelection => Ok(TerminalBuiltInAction::BeginSelection),
        pb::TerminalBuiltInAction::OpenSettings => Ok(TerminalBuiltInAction::OpenSettings),
        pb::TerminalBuiltInAction::CycleTheme => Ok(TerminalBuiltInAction::CycleTheme),
        pb::TerminalBuiltInAction::PreviousSession => Ok(TerminalBuiltInAction::PreviousSession),
        pb::TerminalBuiltInAction::NextSession => Ok(TerminalBuiltInAction::NextSession),
        pb::TerminalBuiltInAction::QuickUpload => Ok(TerminalBuiltInAction::QuickUpload),
        pb::TerminalBuiltInAction::ToggleTasks => Ok(TerminalBuiltInAction::ToggleTasks),
        pb::TerminalBuiltInAction::TogglePwf => Ok(TerminalBuiltInAction::TogglePwf),
        pb::TerminalBuiltInAction::ToggleGtl => Ok(TerminalBuiltInAction::ToggleGtl),
    }
}

#[allow(clippy::missing_errors_doc)]
pub fn decode_terminal_keybar_configuration(
    actions: Vec<i64>,
) -> Result<TerminalKeybarConfiguration, DecodeModelError> {
    let placements = actions
        .into_iter()
        .map(|id| decode_action_id(id, "terminal_keybar.actions"))
        .collect::<Result<Vec<_>, _>>()?;
    TerminalKeybarConfiguration::try_new(placements)
        .map_err(|_| DecodeModelError::InvalidField("terminal_keybar.actions"))
}

impl From<&CmdPaletteMenuTarget> for pb::CommandPaletteMenuTarget {
    fn from(target: &CmdPaletteMenuTarget) -> Self {
        use pb::command_palette_menu_target::Value;

        let value = match target {
            CmdPaletteMenuTarget::Action(action_id) => Value::TerminalActionId(*action_id.as_ref()),
            CmdPaletteMenuTarget::Menu(menu_id) => Value::CommandPaletteMenuId(*menu_id.as_ref()),
        };
        Self { value: Some(value) }
    }
}

impl TryFrom<pb::CommandPaletteMenuTarget> for CmdPaletteMenuTarget {
    type Error = DecodeModelError;

    fn try_from(target: pb::CommandPaletteMenuTarget) -> Result<Self, Self::Error> {
        unknown_kinds::read_command_palette_menu_target(target)?.known()
    }
}

impl From<&CmdPaletteMenu> for pb::CommandPaletteMenu {
    fn from(menu: &CmdPaletteMenu) -> Self {
        Self {
            command_palette_menu_id: *menu.id().as_ref(),
            label: menu.label().to_string(),
            icon: menu.icon().to_string(),
            entries: menu.entries().iter().map(Self::entry_from).collect(),
        }
    }
}

impl pb::CommandPaletteMenu {
    fn entry_from(target: &CmdPaletteMenuTarget) -> pb::CommandPaletteMenuTarget {
        target.into()
    }
}

impl TryFrom<pb::CommandPaletteMenu> for CmdPaletteMenu {
    type Error = DecodeModelError;

    fn try_from(menu: pb::CommandPaletteMenu) -> Result<Self, Self::Error> {
        Self::try_new(
            CmdPaletteMenuId::try_new(menu.command_palette_menu_id).map_err(|_| {
                DecodeModelError::InvalidField("command_palette_menu.command_palette_menu_id")
            })?,
            TerminalActionLabel::try_new(menu.label)
                .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.label"))?,
            TerminalActionIcon::try_new(menu.icon)
                .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.icon"))?,
            menu.entries
                .into_iter()
                .map(CmdPaletteMenuTarget::try_from)
                .collect::<Result<Vec<_>, _>>()?,
        )
        .map_err(|_| DecodeModelError::InvalidField("command_palette_menu.entries"))
    }
}

#[allow(clippy::missing_errors_doc)]
pub fn decode_command_palette_graph(
    root_menu_id: i64,
    menus: Vec<pb::CommandPaletteMenu>,
) -> Result<CmdPaletteMenuGraph, DecodeModelError> {
    let root_menu_id = CmdPaletteMenuId::try_new(root_menu_id).map_err(|_| {
        DecodeModelError::InvalidField("profile_command_palette.root_command_palette_menu_id")
    })?;
    let menus = menus
        .into_iter()
        .map(CmdPaletteMenu::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    CmdPaletteMenuGraph::try_new(root_menu_id, menus)
        .map_err(|_| DecodeModelError::InvalidField("profile_command_palette.menus"))
}

impl From<&CmdPaletteMenuGraph> for pb::CommandPaletteMenuGraph {
    fn from(graph: &CmdPaletteMenuGraph) -> Self {
        Self {
            root_command_palette_menu_id: *graph.root_menu_id().as_ref(),
            menus: graph
                .menus()
                .iter()
                .map(pb::CommandPaletteMenu::from)
                .collect(),
        }
    }
}

impl TryFrom<pb::CommandPaletteMenuGraph> for CmdPaletteMenuGraph {
    type Error = DecodeModelError;

    fn try_from(graph: pb::CommandPaletteMenuGraph) -> Result<Self, Self::Error> {
        decode_command_palette_graph(graph.root_command_palette_menu_id, graph.menus)
    }
}

impl From<&TerminalKeybarConfiguration> for pb::TerminalKeybarConfiguration {
    fn from(configuration: &TerminalKeybarConfiguration) -> Self {
        Self {
            actions: configuration
                .placements()
                .iter()
                .map(|id| *id.as_ref())
                .collect(),
        }
    }
}

impl TryFrom<pb::TerminalKeybarConfiguration> for TerminalKeybarConfiguration {
    type Error = DecodeModelError;

    fn try_from(configuration: pb::TerminalKeybarConfiguration) -> Result<Self, Self::Error> {
        decode_terminal_keybar_configuration(configuration.actions)
    }
}

impl From<&TerminalActionAppearance> for pb::TerminalActionAppearance {
    fn from(value: &TerminalActionAppearance) -> Self {
        Self {
            label: value.label().map(ToString::to_string),
            icon: value.icon().to_string(),
            color: value.color().map(|color| color.to_string()),
        }
    }
}

impl TryFrom<pb::TerminalActionAppearance> for TerminalActionAppearance {
    type Error = DecodeModelError;

    fn try_from(value: pb::TerminalActionAppearance) -> Result<Self, Self::Error> {
        Ok(Self::new(
            value
                .label
                .map(TerminalActionLabel::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("appearance.label"))?,
            TerminalActionIcon::try_new(value.icon)
                .map_err(|_| DecodeModelError::InvalidField("appearance.icon"))?,
            value
                .color
                .map(|value| RgbColor::try_new(&value))
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("appearance.color"))?,
        ))
    }
}

impl From<ProjectTerminalLayout> for pb::ProjectTerminalLayout {
    fn from(layout: ProjectTerminalLayout) -> Self {
        Self {
            terminal_layout_id: layout.selection().map(|id| *id.as_ref()),
        }
    }
}
impl TryFrom<pb::ProjectTerminalLayout> for ProjectTerminalLayout {
    type Error = DecodeModelError;
    fn try_from(layout: pb::ProjectTerminalLayout) -> Result<Self, Self::Error> {
        layout
            .terminal_layout_id
            .map(|id| {
                TerminalLayoutId::try_new(id)
                    .map(ProjectTerminalLayout::selected)
                    .map_err(|_| DecodeModelError::InvalidField("terminal_layout_id"))
            })
            .transpose()
            .map(Option::unwrap_or_default)
    }
}
impl From<&TerminalKeybar> for pb::TerminalKeybar {
    fn from(keybar: &TerminalKeybar) -> Self {
        Self {
            terminal_keybar_id: *keybar.id().as_ref(),
            title: keybar.title().to_string(),
        }
    }
}
impl TryFrom<pb::TerminalKeybar> for TerminalKeybar {
    type Error = DecodeModelError;
    fn try_from(keybar: pb::TerminalKeybar) -> Result<Self, Self::Error> {
        Ok(Self::new(
            TerminalKeybarId::try_new(keybar.terminal_keybar_id)
                .map_err(|_| DecodeModelError::InvalidField("terminal_keybar_id"))?,
            TerminalKeybarTitle::try_new(keybar.title)
                .map_err(|_| DecodeModelError::InvalidField("title"))?,
        ))
    }
}
impl From<&TerminalLayoutConfiguration> for pb::TerminalLayoutConfiguration {
    fn from(configuration: &TerminalLayoutConfiguration) -> Self {
        Self {
            title: configuration.title().to_string(),
            icon: configuration.icon().to_string(),
            color: configuration.color().to_string(),
            cmd_palette_menu_id: *configuration.menu_id().as_ref(),
            terminal_keybar_id: *configuration.keybar_id().as_ref(),
            terminal_controls_id: *configuration.controls_id().as_ref(),
        }
    }
}
impl TryFrom<pb::TerminalLayoutConfiguration> for TerminalLayoutConfiguration {
    type Error = DecodeModelError;
    fn try_from(configuration: pb::TerminalLayoutConfiguration) -> Result<Self, Self::Error> {
        Ok(Self::new(
            TerminalLayoutTitle::try_new(configuration.title)
                .map_err(|_| DecodeModelError::InvalidField("title"))?,
            TerminalLayoutIcon::try_new(configuration.icon)
                .map_err(|_| DecodeModelError::InvalidField("icon"))?,
            RgbColor::try_new(&configuration.color)
                .map_err(|_| DecodeModelError::InvalidField("color"))?,
            CmdPaletteMenuId::try_new(configuration.cmd_palette_menu_id)
                .map_err(|_| DecodeModelError::InvalidField("cmd_palette_menu_id"))?,
            TerminalKeybarId::try_new(configuration.terminal_keybar_id)
                .map_err(|_| DecodeModelError::InvalidField("terminal_keybar_id"))?,
            TerminalControlsId::try_new(configuration.terminal_controls_id)
                .map_err(|_| DecodeModelError::InvalidField("terminal_controls_id"))?,
        ))
    }
}
impl From<&TerminalLayout> for pb::TerminalLayout {
    fn from(layout: &TerminalLayout) -> Self {
        Self {
            terminal_layout_id: *layout.id().as_ref(),
            configuration: Some(layout.configuration().into()),
        }
    }
}
impl TryFrom<pb::TerminalLayout> for TerminalLayout {
    type Error = DecodeModelError;
    fn try_from(layout: pb::TerminalLayout) -> Result<Self, Self::Error> {
        Ok(Self::new(
            TerminalLayoutId::try_new(layout.terminal_layout_id)
                .map_err(|_| DecodeModelError::InvalidField("terminal_layout_id"))?,
            layout
                .configuration
                .ok_or(DecodeModelError::MissingField("configuration"))?
                .try_into()?,
        ))
    }
}

impl From<&mimux_models::terminal_layout::TerminalLayoutChanges> for pb::TerminalLayoutChanges {
    fn from(changes: &mimux_models::terminal_layout::TerminalLayoutChanges) -> Self {
        Self {
            title: changes
                .title
                .as_ref()
                .map(ToString::to_string)
                .into_option(),
            icon: changes.icon.as_ref().map(ToString::to_string).into_option(),
            color: changes.color.map(|value| value.to_string()).into_option(),
            cmd_palette_menu_id: changes.menu_id.map(|id| *id.as_ref()).into_option(),
            terminal_keybar_id: changes.keybar_id.map(|id| *id.as_ref()).into_option(),
            terminal_controls_id: changes.controls_id.map(|id| *id.as_ref()).into_option(),
        }
    }
}
impl TryFrom<pb::TerminalLayoutChanges> for mimux_models::terminal_layout::TerminalLayoutChanges {
    type Error = DecodeModelError;
    fn try_from(changes: pb::TerminalLayoutChanges) -> Result<Self, Self::Error> {
        Ok(Self {
            title: changes
                .title
                .map(TerminalLayoutTitle::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("title"))?
                .into(),
            icon: changes
                .icon
                .map(TerminalLayoutIcon::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("icon"))?
                .into(),
            color: changes
                .color
                .map(|value| RgbColor::try_new(&value))
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("color"))?
                .into(),
            menu_id: changes
                .cmd_palette_menu_id
                .map(CmdPaletteMenuId::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("cmd_palette_menu_id"))?
                .into(),
            controls_id: changes
                .terminal_controls_id
                .map(TerminalControlsId::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("terminal_controls_id"))?
                .into(),
            keybar_id: changes
                .terminal_keybar_id
                .map(TerminalKeybarId::try_new)
                .transpose()
                .map_err(|_| DecodeModelError::InvalidField("terminal_keybar_id"))?
                .into(),
        })
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{TerminalActionText, TerminalTextAction};

    use super::*;

    #[test]
    fn quick_read_wire_defaults_and_patch_presence_preserve_project_intent() {
        let new = NewProject::new(
            ProjectId::try_new("MUX".to_owned()).unwrap(),
            ProjectName::try_new("Mimux".to_owned()).unwrap(),
            ProjectPath::try_new("/projects/mimux".into()).unwrap(),
            ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
        );
        let legacy = pb::NewProject {
            quick_read_mode: None,
            ..pb::NewProject::from(&new)
        };
        assert_eq!(
            NewProject::try_from(legacy).unwrap().quick_read_mode,
            ProjectQuickReadMode::All
        );
        for mode in [
            ProjectQuickReadMode::All,
            ProjectQuickReadMode::Include,
            ProjectQuickReadMode::Exclude,
            ProjectQuickReadMode::Disabled,
        ] {
            let selected = NewProject {
                quick_read_mode: mode,
                ..new.clone()
            };
            assert_eq!(
                NewProject::try_from(pb::NewProject::from(&selected)),
                Ok(selected)
            );
            let changes = ProjectChanges {
                quick_read_mode: SetField::Set(mode),
                ..ProjectChanges::default()
            };
            assert_eq!(
                ProjectChanges::try_from(pb::ProjectChanges::from(&changes)),
                Ok(changes)
            );
        }
        for invalid in [0, -1, 999] {
            let raw = pb::ProjectChanges {
                quick_read_mode: Some(invalid),
                ..pb::ProjectChanges::default()
            };
            assert_eq!(
                ProjectChanges::try_from(raw),
                Err(DecodeModelError::InvalidField("quick_read_mode"))
            );
            assert!(
                NewProject::try_from(pb::NewProject {
                    quick_read_mode: Some(invalid),
                    ..pb::NewProject::from(&new)
                })
                .is_err()
            );
        }
    }

    #[test]
    fn project_response_round_trip_revalidates_the_model() {
        let project = Project::new_with_appearance(
            ProjectId::try_new("MUX".to_owned()).unwrap(),
            ProjectName::try_new("mimux".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            ProjectPath::try_new("/srv/mimux".into()).unwrap(),
            Some(ProjectColor::try_new("#f47700").unwrap()),
            ProjectAppearance::with_color_override(
                ProjectIcon::try_new("gamepad-2".to_owned()).unwrap(),
                ProjectColor::try_new("#39a89f").unwrap(),
            ),
            ProjectStatus::Active,
        )
        .with_file_ignore_mode(ProjectFileIgnoreMode::ShowAll)
        .with_push_notifications(ProjectPushNotifications::Enabled)
        .with_git_remote(Some(
            ProjectGitRemote::try_new("git@example.com:me/mimux.git".to_owned()).unwrap(),
        ))
        .with_affiliation(ProjectAffiliation::Work)
        .with_groups(ProjectGroups::try_new(vec!["rust".to_owned()]).unwrap())
        .with_include_in_full_export(false)
        .with_build_delivery(ProjectBuildDelivery::Off);

        for status in [
            ProjectStatus::Active,
            ProjectStatus::Paused {
                by: ProjectPauseSelector::Affiliation,
            },
            ProjectStatus::Unmanaged { paused: None },
            ProjectStatus::Unmanaged {
                paused: Some(ProjectPauseSelector::Id),
            },
        ] {
            let project = Project::new_with_appearance(
                project.id().clone(),
                project.display_name().clone(),
                project.mux_session_name().clone(),
                project.path().clone(),
                project.configured_color(),
                project.appearance().clone(),
                status,
            )
            .with_file_ignore_mode(project.file_ignore_mode())
            .with_push_notifications(project.push_notifications())
            .with_git_remote(project.git_remote().cloned())
            .with_affiliation(project.affiliation())
            .with_groups(project.groups().clone())
            .with_include_in_full_export(project.include_in_full_export())
            .with_build_delivery(project.build_delivery());
            let decoded = Project::try_from(pb::Project::from(&project)).unwrap();
            assert_eq!(decoded, project);
        }
    }

    #[test]
    fn a_project_from_an_older_server_is_personal_delivers_builds_and_is_paused_by_its_id() {
        let project = Project::new(
            ProjectId::try_new("MUX".to_owned()).unwrap(),
            ProjectName::try_new("mimux".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            ProjectPath::try_new("/srv/mimux".into()).unwrap(),
            None,
            ProjectStatus::PAUSED,
        )
        .with_build_delivery(ProjectBuildDelivery::Off);
        let older = pb::Project {
            affiliation: 0,
            paused_by: None,
            build_delivery: 0,
            ..pb::Project::from(&project)
        };
        let decoded = Project::try_from(older).unwrap();
        assert_eq!(decoded.affiliation(), ProjectAffiliation::Personal);
        assert_eq!(decoded.build_delivery(), ProjectBuildDelivery::On);
        assert_eq!(decoded.status(), ProjectStatus::PAUSED);
    }

    #[test]
    fn new_project_round_trip_requires_every_setting() {
        let project = NewProject {
            color: Some(ProjectColor::try_new("#f47700").unwrap()),
            viewable_extensions: ViewableFileExtensions::try_new(Vec::<String>::new()).unwrap(),
            file_ignore_mode: ProjectFileIgnoreMode::ShowAll,
            upload_directory: ProjectUploadDirectory::try_new(
                ProjectUploadDirectoryKind::Absolute,
                "/srv/uploads".to_owned(),
            )
            .unwrap(),
            terminal_layout: ProjectTerminalLayout::selected(TerminalLayoutId::try_new(3).unwrap()),
            push_notifications: ProjectPushNotifications::Disabled,
            ..NewProject::new(
                ProjectId::try_new("MUX".to_owned()).unwrap(),
                ProjectName::try_new("Mimux".to_owned()).unwrap(),
                ProjectPath::try_new("/srv/mimux".into()).unwrap(),
                ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            )
        };
        let encoded = pb::NewProject::from(&project);
        assert_eq!(NewProject::try_from(encoded.clone()), Ok(project));

        for (incomplete, error) in [
            (
                pb::NewProject {
                    upload_directory: None,
                    ..encoded.clone()
                },
                DecodeModelError::MissingField("project.upload_directory"),
            ),
            (
                pb::NewProject {
                    terminal_layout: None,
                    ..encoded.clone()
                },
                DecodeModelError::MissingField("project.terminal_layout"),
            ),
            (
                pb::NewProject {
                    push_notifications: pb::ProjectPushNotifications::Unspecified.into(),
                    ..encoded
                },
                DecodeModelError::UnknownEnum("project.push_notifications"),
            ),
        ] {
            assert_eq!(NewProject::try_from(incomplete), Err(error));
        }
    }

    #[test]
    fn profile_response_rejects_an_unspecified_file_filter() {
        let profile = pb::Profile {
            terminal_layout_id: None,
            appearance: Some(pb::ProfileAppearance {
                icon: "folder-git-2".to_owned(),
                color: "#f47700".to_owned(),
            }),
            profile_id: 1,
            name: "work".to_owned(),
            projects: Vec::new(),
            project_count: None,
            file_filter: pb::ProfileFileFilter::Unspecified.into(),
            shared_id: None,
        };

        assert_eq!(
            Profile::try_from(profile),
            Err(DecodeModelError::UnknownEnum("profile_file_filter"))
        );
    }

    #[test]
    fn profile_count_includes_hidden_members_and_defaults_to_visible_on_older_servers() {
        let mut response = pb::Profile {
            profile_id: 1,
            name: "work".to_owned(),
            appearance: Some(pb::ProfileAppearance {
                icon: "folder-git-2".to_owned(),
                color: "#f47700".to_owned(),
            }),
            projects: vec![pb::ProfileProject {
                project_id: "ONE".to_owned(),
            }],
            file_filter: pb::ProfileFileFilter::ProfileProjects.into(),
            ..pb::Profile::default()
        };
        let older = Profile::try_from(response.clone()).unwrap();
        assert_eq!(older.project_count(), 1);

        response.project_count = Some(3);
        let decoded = Profile::try_from(response.clone()).unwrap();
        assert_eq!(decoded.project_count(), 3);
        assert_eq!(decoded.projects(), older.projects());
        assert_eq!(pb::Profile::from(&decoded), response);

        response.project_count = Some(0);
        assert_eq!(
            Profile::try_from(response),
            Err(DecodeModelError::InvalidField("profile.project_count"))
        );
    }

    #[test]
    fn a_profile_carries_its_shared_id_and_one_from_an_older_server_has_none() {
        let profile = pb::Profile {
            terminal_layout_id: None,
            appearance: Some(pb::ProfileAppearance {
                icon: "folder-git-2".to_owned(),
                color: "#f47700".to_owned(),
            }),
            profile_id: 1,
            name: "work".to_owned(),
            projects: Vec::new(),
            project_count: Some(0),
            file_filter: pb::ProfileFileFilter::ProfileProjects.into(),
            shared_id: Some("ab".repeat(16)),
        };
        let decoded = Profile::try_from(profile.clone()).unwrap();
        assert_eq!(
            decoded.shared_id().map(ToString::to_string),
            Some("ab".repeat(16))
        );
        assert_eq!(pb::Profile::from(&decoded), profile);
        let older = Profile::try_from(pb::Profile {
            shared_id: None,
            ..profile.clone()
        })
        .unwrap();
        assert_eq!(older.shared_id(), None);
        assert_eq!(
            Profile::try_from(pb::Profile {
                shared_id: Some("NOT-HEX".to_owned()),
                ..profile
            }),
            Err(DecodeModelError::InvalidField("profile.shared_id"))
        );
    }

    #[test]
    fn profile_terminal_tabs_round_trip_preserves_tab_ownership() {
        let tabs = ProfileTerminalTabs::try_new(
            ProfileId::try_new(9).unwrap(),
            vec![
                ProfileTerminalTab::new(
                    ProjectId::try_new("MUX".to_owned()).unwrap(),
                    HostSession::local(SessionName::try_new("mimux".to_owned()).unwrap()),
                ),
                ProfileTerminalTab::new(
                    ProjectId::try_new("MUX".to_owned()).unwrap(),
                    HostSession::remote(
                        RemoteHost::try_new("notebook".to_owned()).unwrap(),
                        SessionName::try_new("mimux-1".to_owned()).unwrap(),
                    ),
                ),
            ],
        )
        .unwrap();

        let decoded = ProfileTerminalTabs::try_from(pb::ProfileTerminalTabs::from(&tabs)).unwrap();

        assert_eq!(decoded, tabs);
    }

    #[test]
    fn terminal_shell_lifecycle_round_trips_and_rejects_unspecified() {
        for lifecycle in TerminalShellLifecycle::ALL {
            let encoded = i32::from(pb::TerminalShellLifecycle::from(lifecycle));
            assert_eq!(decode_terminal_shell_lifecycle(encoded).unwrap(), lifecycle);
        }
        assert_eq!(
            decode_terminal_shell_lifecycle(pb::TerminalShellLifecycle::Unspecified.into()),
            Err(DecodeModelError::UnknownEnum("terminal_shell_lifecycle"))
        );
    }

    #[test]
    fn file_icon_theme_round_trips_and_rejects_unspecified() {
        for theme in FileIconTheme::ALL {
            let encoded = i32::from(pb::FileIconTheme::from(theme));
            assert_eq!(decode_file_icon_theme(encoded).unwrap(), theme);
        }
        assert_eq!(
            decode_file_icon_theme(pb::FileIconTheme::Unspecified.into()),
            Err(DecodeModelError::UnknownEnum("file_icon_theme"))
        );
    }

    #[test]
    fn terminal_action_rejects_a_missing_definition() {
        let action = pb::TerminalAction {
            terminal_action_id: 1,
            configuration: Some(pb::TerminalActionConfiguration {
                appearance: Some(pb::TerminalActionAppearance {
                    label: Some("Search".to_owned()),
                    icon: "search".to_owned(),
                    color: None,
                }),
                definition: None,
            }),
        };

        assert_eq!(
            TerminalAction::try_from(action),
            Err(DecodeModelError::MissingField("terminal_action.definition"))
        );
    }

    #[test]
    fn command_palette_text_action_round_trip_retains_submit() {
        let definition = TerminalActionDefinition::Text(TerminalTextAction::new(
            TerminalActionText::try_new("git status --short".to_owned()).unwrap(),
            true,
        ));

        let encoded = pb::TerminalActionDefinition::from(&definition);
        let decoded = TerminalActionDefinition::try_from(encoded).unwrap();

        assert_eq!(decoded, definition);
    }

    #[test]
    fn terminal_action_round_trip_retains_an_absent_label() {
        let configuration = TerminalActionConfiguration::new(
            None,
            TerminalActionIcon::try_new("terminal".to_owned()).unwrap(),
            TerminalActionDefinition::Text(TerminalTextAction::new(
                TerminalActionText::try_new("hx".to_owned()).unwrap(),
                true,
            )),
        );

        let encoded = pb::TerminalActionConfiguration::from(&configuration);
        assert_eq!(encoded.appearance.as_ref().unwrap().label, None);
        assert_eq!(
            TerminalActionConfiguration::try_from(encoded).unwrap(),
            configuration
        );
    }

    #[test]
    fn terminal_action_placements_round_trip_keeps_independent_destinations() {
        let menu_id = CmdPaletteMenuId::try_new(8).unwrap();
        let keybar_id = TerminalKeybarId::try_new(4).unwrap();
        let placement = TerminalActionPlacement::try_new(vec![menu_id], vec![keybar_id]).unwrap();
        let expected = TerminalActionPlacements::try_new(
            vec![CmdPaletteMenuPlacementOption::new(
                menu_id,
                TerminalActionLabel::try_new("personal".to_owned()).unwrap(),
                true,
            )],
            vec![TerminalKeybar::new(
                keybar_id,
                TerminalKeybarTitle::try_new("work".to_owned()).unwrap(),
            )],
            placement,
        )
        .unwrap();
        assert_eq!(
            TerminalActionPlacements::try_from(pb::TerminalActionPlacements::from(&expected))
                .unwrap(),
            expected
        );
        assert!(
            TerminalActionPlacement::try_from(pb::TerminalActionPlacement {
                command_palette_menu_ids: vec![8, 8],
                terminal_keybar_ids: Vec::new()
            })
            .is_err()
        );
    }

    #[test]
    fn project_layout_wire_distinguishes_inheritance_from_an_explicit_default() {
        let id = TerminalLayoutId::try_new(1).unwrap();
        for expected in [
            ProjectTerminalLayout::default(),
            ProjectTerminalLayout::selected(id),
        ] {
            assert_eq!(
                ProjectTerminalLayout::try_from(pb::ProjectTerminalLayout::from(expected)).unwrap(),
                expected
            );
        }
        assert!(
            ProjectTerminalLayout::try_from(pb::ProjectTerminalLayout {
                terminal_layout_id: Some(0)
            })
            .is_err()
        );
        assert!(
            ProjectChanges::try_from(pb::ProjectChanges {
                terminal_layout: Some(pb::ProjectTerminalLayout {
                    terminal_layout_id: Some(-1)
                }),
                ..Default::default()
            })
            .is_err()
        );
    }

    #[test]
    fn project_changes_round_trip_preserves_every_selected_operation() {
        let changes = ProjectChanges {
            quick_read_mode: SetField::Set(ProjectQuickReadMode::Exclude),
            terminal_layout: SetField::NoAction,
            display_name: SetField::Set(ProjectName::try_new("Mimux".to_owned()).unwrap()),
            directory: SetField::Set(ProjectPath::try_new("/srv/mimux".into()).unwrap()),
            mux_session_name: SetField::Set(
                ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            ),
            color: PatchField::Set(ProjectColor::try_new("#abcdef").unwrap()),
            viewable_extensions: SetField::Set(
                ViewableFileExtensions::try_new(["md", "rs"].map(str::to_owned).to_vec()).unwrap(),
            ),
            file_ignore_mode: SetField::Set(ProjectFileIgnoreMode::ShowAll),
            upload_directory: SetField::Set(ProjectUploadDirectory::default()),
            push_notifications: SetField::Set(ProjectPushNotifications::Disabled),
            git_remote: PatchField::Set(
                ProjectGitRemote::try_new("git@example.com:me/mimux.git".to_owned()).unwrap(),
            ),
            affiliation: SetField::Set(ProjectAffiliation::Work),
            groups: SetField::Set(
                ProjectGroups::try_new(["rust", "apps"].map(str::to_owned).to_vec()).unwrap(),
            ),
            include_in_full_export: SetField::Set(false),
            build_delivery: SetField::Set(ProjectBuildDelivery::Off),
        };
        let cleared = ProjectChanges {
            color: PatchField::Clear,
            git_remote: PatchField::Clear,
            groups: SetField::Set(ProjectGroups::default()),
            ..ProjectChanges::default()
        };

        for expected in [changes, cleared, ProjectChanges::default()] {
            let decoded = ProjectChanges::try_from(pb::ProjectChanges::from(&expected)).unwrap();
            assert_eq!(decoded, expected);
        }
    }

    #[test]
    fn project_changes_reject_invalid_values_and_empty_patch_operations() {
        assert_eq!(
            ProjectChanges::try_from(pb::ProjectChanges {
                display_name: Some(String::new()),
                ..pb::ProjectChanges::default()
            }),
            Err(DecodeModelError::InvalidField("display_name"))
        );
        assert_eq!(
            ProjectChanges::try_from(pb::ProjectChanges {
                color: Some(pb::StringPatchField { operation: None }),
                ..pb::ProjectChanges::default()
            }),
            Err(DecodeModelError::MissingField("color"))
        );
        assert_eq!(
            ProjectChanges::try_from(pb::ProjectChanges {
                push_notifications: Some(pb::ProjectPushNotifications::Unspecified.into()),
                ..pb::ProjectChanges::default()
            }),
            Err(DecodeModelError::UnknownEnum("push_notifications"))
        );
    }

    #[test]
    fn terminal_action_rejects_unknown_built_in_behavior() {
        let definition = pb::TerminalActionDefinition {
            value: Some(pb::terminal_action_definition::Value::BuiltIn(999)),
        };
        assert_eq!(
            TerminalActionDefinition::try_from(definition),
            Err(DecodeModelError::UnknownEnum(
                "terminal_action_definition.built_in"
            ))
        );
    }
}
