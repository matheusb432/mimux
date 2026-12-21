use crate::terminal_layout::ProjectTerminalLayout;
pub mod catalogue;
pub mod changes;
pub mod checkout;
pub mod metadata;
pub mod new_project;
pub mod quick_read;
pub mod reference;
pub mod session_index;
pub mod session_selection;
pub mod terminal_tab_title;
pub mod text_draft;
pub mod update_warnings;
pub mod upload_directory;

use std::{
    collections::HashSet,
    fmt::{self, Display, Formatter},
    path::{Path, PathBuf},
};

use catalogue::{
    ProjectAffiliation, ProjectBuildDelivery, ProjectGitRemote, ProjectGroups, ProjectPauseSelector,
};
use quick_read::ProjectQuickReadMode;
use thiserror::Error;
use upload_directory::ProjectUploadDirectory;

use crate::rgb_color::{RgbColor, RgbColorError};

/// Maximum number of file extensions that one project may make available for quick reads.
pub const VIEWABLE_FILE_EXTENSIONS_MAX: usize = 32;

const VIEWABLE_FILE_EXTENSION_BYTES_MAX: usize = 32;
const PROJECT_MUX_SESSION_NAME_BYTES_MAX: usize = 64;

/// Names one normalized file extension that terminal output may identify.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ViewableFileExtension(String);

impl ViewableFileExtension {
    pub fn try_new(mut value: String) -> Result<Self, ViewableFileExtensionError> {
        let normalized = value.trim();
        let normalized = normalized.trim_prefix('.');
        let valid = !normalized.is_empty()
            && normalized.len() <= VIEWABLE_FILE_EXTENSION_BYTES_MAX
            && !normalized.starts_with('.')
            && !normalized.ends_with('.')
            && !normalized.contains("..")
            && normalized.bytes().all(|byte| {
                byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'+' | b'-' | b'_')
            });
        if !valid {
            return Err(ViewableFileExtensionError { value });
        }
        crate::text::trim(&mut value);
        if value.starts_with('.') {
            value.remove(0);
        }
        value.make_ascii_lowercase();
        Ok(Self(value))
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl Display for ViewableFileExtension {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

/// Ordered, duplicate-free file extensions configured for one project.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ViewableFileExtensions(Vec<ViewableFileExtension>);

impl ViewableFileExtensions {
    pub fn try_new(values: Vec<String>) -> Result<Self, ViewableFileExtensionsError> {
        let mut extensions = values
            .into_iter()
            .map(ViewableFileExtension::try_new)
            .collect::<Result<Vec<_>, _>>()?;
        let mut indices = [0; VIEWABLE_FILE_EXTENSIONS_MAX];
        let mut unique = HashSet::with_capacity(extensions.len().min(VIEWABLE_FILE_EXTENSIONS_MAX));
        for (index, extension) in extensions.iter().enumerate() {
            if !unique.insert(extension) {
                continue;
            }
            if unique.len() > VIEWABLE_FILE_EXTENSIONS_MAX {
                return Err(ViewableFileExtensionsError::TooMany {
                    maximum: VIEWABLE_FILE_EXTENSIONS_MAX,
                });
            }
            indices[unique.len() - 1] = index;
        }
        let count = unique.len();
        drop(unique);
        let mut retained = indices[..count].iter().copied().peekable();
        let mut index = 0;
        extensions.retain(|_| {
            let keep = retained.peek() == Some(&index);
            if keep {
                retained.next();
            }
            index += 1;
            keep
        });
        Ok(Self(extensions))
    }

    #[must_use]
    pub fn as_slice(&self) -> &[ViewableFileExtension] {
        &self.0
    }

    #[must_use]
    pub fn matches_path(&self, path: &Path) -> bool {
        let Some(file_name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        let file_name = file_name.as_bytes();
        self.0.iter().any(|extension| {
            let suffix = extension.as_str().as_bytes();
            let Some(start) = file_name.len().checked_sub(suffix.len()) else {
                return false;
            };
            start > 0
                && file_name[start - 1] == b'.'
                && file_name[start..].eq_ignore_ascii_case(suffix)
        })
    }
}

impl Default for ViewableFileExtensions {
    fn default() -> Self {
        Self(vec![ViewableFileExtension("md".to_owned())])
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("invalid viewable file extension: {value}")]
pub struct ViewableFileExtensionError {
    value: String,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ViewableFileExtensionsError {
    #[error(transparent)]
    Invalid(#[from] ViewableFileExtensionError),
    #[error("a project may configure at most {maximum} viewable file extensions")]
    TooMany { maximum: usize },
}

/// Names a managed project.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectName(String);

impl ProjectName {
    pub fn try_new(mut value: String) -> Result<Self, ProjectNameError> {
        crate::text::trim(&mut value);
        if !is_project_name(&value) {
            return Err(ProjectNameError::PredicateViolated);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for ProjectName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProjectName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProjectNameError {
    #[error("invalid ProjectName")]
    PredicateViolated,
}

/// Identifies a managed project.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ProjectId(String);

impl ProjectId {
    pub fn try_new(mut value: String) -> Result<Self, ProjectIdError> {
        crate::text::trim(&mut value);
        // Unicode case mappings that form a valid ID fit in this stack buffer.
        let mut uppercase = ['\0'; 4];
        let mut count = 0;
        for character in value.chars().flat_map(char::to_uppercase) {
            if !character.is_ascii_uppercase() || count == uppercase.len() {
                return Err(ProjectIdError::PredicateViolated);
            }
            uppercase[count] = character;
            count += 1;
        }
        if count < 2 {
            return Err(ProjectIdError::PredicateViolated);
        }
        value.clear();
        value.extend(uppercase[..count].iter().copied());
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for ProjectId {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProjectId {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProjectIdError {
    #[error("invalid ProjectId")]
    PredicateViolated,
}

impl std::str::FromStr for ProjectId {
    type Err = ProjectIdError;
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_new(value.to_owned())
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectIcon(String);

impl Default for ProjectIcon {
    fn default() -> Self {
        Self("folder-git-2".to_string())
    }
}

impl ProjectIcon {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn try_new(value: String) -> Result<Self, ProjectIconError> {
        if is_lucide_icon_id(&value) {
            Ok(Self(value))
        } else {
            Err(ProjectIconError::InvalidId { value })
        }
    }
}

impl TryFrom<String> for ProjectIcon {
    type Error = ProjectIconError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(value)
    }
}

impl From<ProjectIcon> for String {
    fn from(value: ProjectIcon) -> Self {
        value.0
    }
}

fn is_lucide_icon_id(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        && !value.starts_with('-')
        && !value.ends_with('-')
        && !value.contains("--")
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum ProjectAppearanceColor {
    Inherited(ProjectColor),
    Override(ProjectColor),
}

impl ProjectAppearanceColor {
    const fn effective(self) -> ProjectColor {
        match self {
            Self::Inherited(color) | Self::Override(color) => color,
        }
    }

    const fn override_color(self) -> Option<ProjectColor> {
        match self {
            Self::Inherited(_) => None,
            Self::Override(color) => Some(color),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectAppearance {
    icon: ProjectIcon,
    color: ProjectAppearanceColor,
    terminal_tab_title: terminal_tab_title::ProjectTerminalTabTitle,
}

impl Default for ProjectAppearance {
    fn default() -> Self {
        Self::with_inherited_color(ProjectIcon::default(), ProjectColor::default())
    }
}

impl ProjectAppearance {
    #[must_use]
    pub const fn with_inherited_color(icon: ProjectIcon, color: ProjectColor) -> Self {
        Self {
            icon,
            color: ProjectAppearanceColor::Inherited(color),
            terminal_tab_title: terminal_tab_title::ProjectTerminalTabTitle::IconSessionName,
        }
    }

    #[must_use]
    pub const fn with_color_override(icon: ProjectIcon, color: ProjectColor) -> Self {
        Self {
            icon,
            color: ProjectAppearanceColor::Override(color),
            terminal_tab_title: terminal_tab_title::ProjectTerminalTabTitle::IconSessionName,
        }
    }

    #[must_use]
    pub fn icon(&self) -> &ProjectIcon {
        &self.icon
    }

    #[must_use]
    pub const fn color(&self) -> ProjectColor {
        self.color.effective()
    }

    #[must_use]
    pub const fn color_override(&self) -> Option<ProjectColor> {
        self.color.override_color()
    }

    #[must_use]
    pub fn with_icon(mut self, icon: ProjectIcon) -> Self {
        self.icon = icon;
        self
    }

    #[must_use]
    pub const fn terminal_tab_title(&self) -> terminal_tab_title::ProjectTerminalTabTitle {
        self.terminal_tab_title
    }

    #[must_use]
    pub const fn with_terminal_tab_title(
        mut self,
        title: terminal_tab_title::ProjectTerminalTabTitle,
    ) -> Self {
        self.terminal_tab_title = title;
        self
    }

    #[must_use]
    pub fn into_parts(self) -> (ProjectIcon, ProjectColor) {
        (self.icon, self.color.effective())
    }
}

/// Identifies a managed project's canonical multiplexer session.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProjectMuxSessionName(String);

impl ProjectMuxSessionName {
    pub fn try_new(value: String) -> Result<Self, ProjectMuxSessionNameError> {
        if !is_project_mux_session_name(&value) {
            return Err(ProjectMuxSessionNameError::PredicateViolated);
        }
        Ok(Self(value))
    }

    #[must_use]
    pub fn into_inner(self) -> String {
        self.0
    }
}

impl AsRef<str> for ProjectMuxSessionName {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProjectMuxSessionName {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(&self.0)
    }
}

#[derive(Debug, thiserror::Error, PartialEq, Eq)]
pub enum ProjectMuxSessionNameError {
    #[error("invalid ProjectMuxSessionName")]
    PredicateViolated,
}

/// Whether a project is active, paused, or out of management. Pause and management are
/// independent in storage; an unmanaged project shows as unmanaged whatever its pause.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ProjectStatus {
    Active,
    Paused {
        by: ProjectPauseSelector,
    },
    Unmanaged {
        paused: Option<ProjectPauseSelector>,
    },
}

#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ProjectFileIgnoreMode {
    ShowAll,
    #[default]
    GitIgnore,
}

impl ProjectFileIgnoreMode {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::ShowAll => "show_all",
            Self::GitIgnore => "gitignore",
        }
    }
}

impl TryFrom<&str> for ProjectFileIgnoreMode {
    type Error = ProjectFileIgnoreModeError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "show_all" => Ok(Self::ShowAll),
            "gitignore" => Ok(Self::GitIgnore),
            _ => Err(ProjectFileIgnoreModeError {
                value: value.to_owned(),
            }),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("invalid project file ignore mode: {value}")]
pub struct ProjectFileIgnoreModeError {
    value: String,
}

/// Selects whether a project's sessions may push attention notifications to subscribed devices.
#[derive(Clone, Copy, Debug, Default, Eq, Hash, PartialEq)]
pub enum ProjectPushNotifications {
    /// Pushes whenever a device has enabled push notifications.
    #[default]
    FollowsDevice,
    Enabled,
    Disabled,
}

impl ProjectPushNotifications {
    #[must_use]
    pub const fn is_enabled(self) -> bool {
        !matches!(self, Self::Disabled)
    }

    /// Returns the setting after an enabled or disabled choice, keeping this value when it already
    /// agrees.
    #[must_use]
    pub const fn with_enabled(self, enabled: bool) -> Self {
        match (self, enabled) {
            (Self::FollowsDevice | Self::Enabled, true) | (Self::Disabled, false) => self,
            (_, true) => Self::Enabled,
            (_, false) => Self::Disabled,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::FollowsDevice => "follows_device",
            Self::Enabled => "enabled",
            Self::Disabled => "disabled",
        }
    }
}

impl TryFrom<&str> for ProjectPushNotifications {
    type Error = ProjectPushNotificationsError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "follows_device" => Ok(Self::FollowsDevice),
            "enabled" => Ok(Self::Enabled),
            "disabled" => Ok(Self::Disabled),
            _ => Err(ProjectPushNotificationsError {
                value: value.to_owned(),
            }),
        }
    }
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("invalid project push notification setting: {value}")]
pub struct ProjectPushNotificationsError {
    value: String,
}

/// Decodes the stored flag: `NULL` follows the device, `1` enables, and `0` disables.
impl From<Option<bool>> for ProjectPushNotifications {
    fn from(stored: Option<bool>) -> Self {
        match stored {
            None => Self::FollowsDevice,
            Some(true) => Self::Enabled,
            Some(false) => Self::Disabled,
        }
    }
}

impl From<ProjectPushNotifications> for Option<bool> {
    fn from(setting: ProjectPushNotifications) -> Self {
        match setting {
            ProjectPushNotifications::FollowsDevice => None,
            ProjectPushNotifications::Enabled => Some(true),
            ProjectPushNotifications::Disabled => Some(false),
        }
    }
}

impl ProjectStatus {
    /// A project paused by its ID, as pausing one project leaves it.
    pub const PAUSED: Self = Self::Paused {
        by: ProjectPauseSelector::Id,
    };

    /// Combines the stored pause and management states.
    #[must_use]
    pub const fn from_parts(paused: Option<ProjectPauseSelector>, unmanaged: bool) -> Self {
        match (paused, unmanaged) {
            (_, true) => Self::Unmanaged { paused },
            (Some(by), false) => Self::Paused { by },
            (None, false) => Self::Active,
        }
    }

    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }

    #[must_use]
    pub const fn is_managed(self) -> bool {
        !matches!(self, Self::Unmanaged { .. })
    }

    /// How the project was paused, whether or not it is managed.
    #[must_use]
    pub const fn paused_by(self) -> Option<ProjectPauseSelector> {
        match self {
            Self::Active => None,
            Self::Paused { by } => Some(by),
            Self::Unmanaged { paused } => paused,
        }
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused { .. } => "paused",
            Self::Unmanaged { .. } => "unmanaged",
        }
    }

    /// The status after a pause that selected the project `by`, or `None` when it stays as it
    /// is: a pause by ID takes over a pause by affiliation, which only a resume by ID then ends.
    #[must_use]
    pub const fn paused(self, by: ProjectPauseSelector) -> Option<Self> {
        match (self.paused_by(), by) {
            (None, _) | (Some(ProjectPauseSelector::Affiliation), ProjectPauseSelector::Id) => {
                Some(Self::from_parts(Some(by), !self.is_managed()))
            }
            (Some(_), _) => None,
        }
    }

    /// What a resume that selected the project `by` does to it.
    #[must_use]
    pub const fn resumed(self, by: ProjectPauseSelector) -> ProjectResume {
        match (self.paused_by(), by) {
            (None, _) => ProjectResume::Unchanged,
            (Some(ProjectPauseSelector::Id), ProjectPauseSelector::Affiliation) => {
                ProjectResume::Held
            }
            (Some(_), _) => ProjectResume::Resumed(Self::from_parts(None, !self.is_managed())),
        }
    }

    /// The status with management set, keeping the pause.
    #[must_use]
    pub const fn with_managed(self, managed: bool) -> Self {
        Self::from_parts(self.paused_by(), !managed)
    }
}

/// What resuming a project does to it.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectResume {
    /// The project's pause ends, leaving this status.
    Resumed(ProjectStatus),
    /// The project was not paused.
    Unchanged,
    /// The project was paused by its ID, which a resume by affiliation leaves paused.
    Held,
}

/// Identifies an absolute managed-project filesystem path.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectPath(PathBuf);

impl ProjectPath {
    pub fn try_new(path: PathBuf) -> Result<Self, ProjectPathError> {
        if !crate::host_path::is_absolute(&path) {
            return Err(ProjectPathError { path });
        }

        Ok(Self(path))
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for ProjectPath {
    fn as_ref(&self) -> &Path {
        self.as_path()
    }
}

impl Display for ProjectPath {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}", self.0.display())
    }
}

impl TryFrom<PathBuf> for ProjectPath {
    type Error = ProjectPathError;

    fn try_from(path: PathBuf) -> Result<Self, Self::Error> {
        Self::try_new(path)
    }
}

impl From<ProjectPath> for PathBuf {
    fn from(path: ProjectPath) -> Self {
        path.0
    }
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub struct ProjectColor(RgbColor);

impl ProjectColor {
    #[must_use]
    pub const fn from_rgb(red: u8, green: u8, blue: u8) -> Self {
        Self(RgbColor::from_rgb(red, green, blue))
    }

    pub fn try_new(value: &str) -> Result<Self, RgbColorError> {
        RgbColor::try_new(value).map(Self)
    }

    #[must_use]
    pub fn resolve(override_color: Option<Self>, project_color: Option<Self>) -> Self {
        override_color.or(project_color).unwrap_or_default()
    }
}

impl Default for ProjectColor {
    fn default() -> Self {
        Self::from_rgb(0xf4, 0x77, 0x00)
    }
}

impl Display for ProjectColor {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl TryFrom<String> for ProjectColor {
    type Error = RgbColorError;

    fn try_from(value: String) -> Result<Self, Self::Error> {
        Self::try_new(&value)
    }
}

impl From<ProjectColor> for String {
    fn from(value: ProjectColor) -> Self {
        value.to_string()
    }
}

impl From<ProjectColor> for RgbColor {
    fn from(value: ProjectColor) -> Self {
        value.0
    }
}

impl From<RgbColor> for ProjectColor {
    fn from(value: RgbColor) -> Self {
        Self(value)
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Project {
    id: ProjectId,
    display_name: ProjectName,
    mux_session_name: ProjectMuxSessionName,
    path: ProjectPath,
    configured_color: Option<ProjectColor>,
    appearance: ProjectAppearance,
    viewable_extensions: ViewableFileExtensions,
    quick_read_mode: ProjectQuickReadMode,
    file_ignore_mode: ProjectFileIgnoreMode,
    upload_directory: ProjectUploadDirectory,
    push_notifications: ProjectPushNotifications,
    terminal_layout: ProjectTerminalLayout,
    git_remote: Option<ProjectGitRemote>,
    affiliation: ProjectAffiliation,
    groups: ProjectGroups,
    include_in_full_export: bool,
    build_delivery: ProjectBuildDelivery,
    status: ProjectStatus,
}

impl Project {
    #[must_use]
    pub fn new(
        id: ProjectId,
        display_name: ProjectName,
        mux_session_name: ProjectMuxSessionName,
        path: ProjectPath,
        configured_color: Option<ProjectColor>,
        status: ProjectStatus,
    ) -> Self {
        let inherited_color = configured_color.unwrap_or_default();
        Self::new_with_appearance(
            id,
            display_name,
            mux_session_name,
            path,
            configured_color,
            ProjectAppearance::with_inherited_color(ProjectIcon::default(), inherited_color),
            status,
        )
    }

    #[must_use]
    pub fn new_with_appearance(
        id: ProjectId,
        display_name: ProjectName,
        mux_session_name: ProjectMuxSessionName,
        path: ProjectPath,
        configured_color: Option<ProjectColor>,
        mut appearance: ProjectAppearance,
        status: ProjectStatus,
    ) -> Self {
        if appearance.color_override().is_none() {
            appearance.color =
                ProjectAppearanceColor::Inherited(configured_color.unwrap_or_default());
        }
        Self {
            id,
            display_name,
            mux_session_name,
            path,
            configured_color,
            appearance,
            viewable_extensions: ViewableFileExtensions::default(),
            quick_read_mode: ProjectQuickReadMode::default(),
            file_ignore_mode: ProjectFileIgnoreMode::default(),
            upload_directory: ProjectUploadDirectory::default(),
            push_notifications: ProjectPushNotifications::default(),
            terminal_layout: ProjectTerminalLayout::default(),
            git_remote: None,
            affiliation: ProjectAffiliation::default(),
            groups: ProjectGroups::default(),
            include_in_full_export: true,
            build_delivery: ProjectBuildDelivery::default(),
            status,
        }
    }

    #[must_use]
    pub fn with_git_remote(mut self, git_remote: Option<ProjectGitRemote>) -> Self {
        self.git_remote = git_remote;
        self
    }

    #[must_use]
    pub const fn with_affiliation(mut self, affiliation: ProjectAffiliation) -> Self {
        self.affiliation = affiliation;
        self
    }

    #[must_use]
    pub fn with_groups(mut self, groups: ProjectGroups) -> Self {
        self.groups = groups;
        self
    }

    #[must_use]
    pub const fn with_include_in_full_export(mut self, include: bool) -> Self {
        self.include_in_full_export = include;
        self
    }

    #[must_use]
    pub const fn with_build_delivery(mut self, build_delivery: ProjectBuildDelivery) -> Self {
        self.build_delivery = build_delivery;
        self
    }

    #[must_use]
    pub const fn git_remote(&self) -> Option<&ProjectGitRemote> {
        self.git_remote.as_ref()
    }

    #[must_use]
    pub const fn affiliation(&self) -> ProjectAffiliation {
        self.affiliation
    }

    #[must_use]
    pub const fn groups(&self) -> &ProjectGroups {
        &self.groups
    }

    /// Whether a full export of every project includes this one.
    #[must_use]
    pub const fn include_in_full_export(&self) -> bool {
        self.include_in_full_export
    }

    #[must_use]
    pub const fn build_delivery(&self) -> ProjectBuildDelivery {
        self.build_delivery
    }

    #[must_use]
    pub fn with_viewable_extensions(mut self, viewable_extensions: ViewableFileExtensions) -> Self {
        self.viewable_extensions = viewable_extensions;
        self
    }

    #[must_use]
    pub const fn with_quick_read_mode(mut self, mode: ProjectQuickReadMode) -> Self {
        self.quick_read_mode = mode;
        self
    }

    #[must_use]
    pub const fn quick_read_mode(&self) -> ProjectQuickReadMode {
        self.quick_read_mode
    }

    #[must_use]
    pub const fn with_file_ignore_mode(mut self, file_ignore_mode: ProjectFileIgnoreMode) -> Self {
        self.file_ignore_mode = file_ignore_mode;
        self
    }

    #[must_use]
    pub fn with_upload_directory(mut self, upload_directory: ProjectUploadDirectory) -> Self {
        self.upload_directory = upload_directory;
        self
    }

    #[must_use]
    pub const fn with_terminal_layout(mut self, layout: ProjectTerminalLayout) -> Self {
        self.terminal_layout = layout;
        self
    }
    #[must_use]
    pub const fn terminal_layout(&self) -> ProjectTerminalLayout {
        self.terminal_layout
    }

    #[must_use]
    pub const fn with_push_notifications(
        mut self,
        push_notifications: ProjectPushNotifications,
    ) -> Self {
        self.push_notifications = push_notifications;
        self
    }

    #[must_use]
    pub const fn upload_directory(&self) -> &ProjectUploadDirectory {
        &self.upload_directory
    }

    #[must_use]
    pub const fn push_notifications(&self) -> ProjectPushNotifications {
        self.push_notifications
    }

    #[must_use]
    pub fn id(&self) -> &ProjectId {
        &self.id
    }

    #[must_use]
    pub fn display_name(&self) -> &ProjectName {
        &self.display_name
    }

    #[must_use]
    pub fn mux_session_name(&self) -> &ProjectMuxSessionName {
        &self.mux_session_name
    }

    #[must_use]
    pub fn path(&self) -> &ProjectPath {
        &self.path
    }

    #[must_use]
    pub const fn configured_color(&self) -> Option<ProjectColor> {
        self.configured_color
    }

    #[must_use]
    pub fn color(&self) -> ProjectColor {
        self.configured_color.unwrap_or_default()
    }

    #[must_use]
    pub const fn appearance(&self) -> &ProjectAppearance {
        &self.appearance
    }

    #[must_use]
    pub const fn viewable_extensions(&self) -> &ViewableFileExtensions {
        &self.viewable_extensions
    }

    #[must_use]
    pub const fn file_ignore_mode(&self) -> ProjectFileIgnoreMode {
        self.file_ignore_mode
    }

    #[must_use]
    pub const fn status(&self) -> ProjectStatus {
        self.status
    }

    #[must_use]
    pub const fn is_active(&self) -> bool {
        self.status.is_active()
    }
}

#[derive(Debug, Error)]
#[error("project path must be absolute: {}", path.display())]
pub struct ProjectPathError {
    path: PathBuf,
}

#[derive(Debug, Error)]
pub enum ProjectIconError {
    #[error("invalid project icon ID: {value}")]
    InvalidId { value: String },
}

fn is_project_name(raw: &str) -> bool {
    !raw.is_empty() && !raw.eq_ignore_ascii_case("project")
}

fn is_project_mux_session_name(value: &str) -> bool {
    (1..=PROJECT_MUX_SESSION_NAME_BYTES_MAX).contains(&value.len())
        && !value.starts_with("scratch-")
        && value
            .bytes()
            .next()
            .is_some_and(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        && value.bytes().all(|byte| {
            byte.is_ascii_lowercase() || byte.is_ascii_digit() || matches!(byte, b'_' | b'-')
        })
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use super::{
        Project, ProjectAppearance, ProjectColor, ProjectFileIgnoreMode, ProjectIcon,
        ProjectIconError, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
        ProjectPushNotifications, ProjectStatus, VIEWABLE_FILE_EXTENSIONS_MAX,
        ViewableFileExtension, ViewableFileExtensions, ViewableFileExtensionsError,
    };

    #[test]
    fn constructs_a_project_from_validated_identity_and_metadata() {
        let project = Project::new(
            ProjectId::try_new(" mux ".to_owned()).unwrap(),
            ProjectName::try_new(" mimux ".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("mimux-work".to_owned()).unwrap(),
            ProjectPath::try_new("/home/user/projects/mimux".into()).unwrap(),
            Some(ProjectColor::try_new("#EF5E54").unwrap()),
            ProjectStatus::Active,
        );

        assert_eq!(project.id().as_ref(), "MUX");
        assert_eq!(project.display_name().as_ref(), "mimux");
        assert_eq!(project.mux_session_name().as_ref(), "mimux-work");
        assert_eq!(
            project.path().as_path(),
            PathBuf::from("/home/user/projects/mimux")
        );
        assert_eq!(project.color().to_string(), "#ef5e54");
        assert_eq!(
            project.configured_color(),
            Some(ProjectColor::try_new("#ef5e54").unwrap())
        );
        assert_eq!(project.appearance().icon().as_str(), "folder-git-2");
        assert_eq!(project.appearance().color().to_string(), "#ef5e54");
        assert_eq!(project.appearance().color_override(), None);
        assert_eq!(project.viewable_extensions().as_slice()[0].as_str(), "md");
        assert_eq!(project.file_ignore_mode(), ProjectFileIgnoreMode::GitIgnore);
        assert_eq!(project.status(), ProjectStatus::Active);
    }

    #[test]
    fn pause_by_id_takes_over_a_pause_by_affiliation_and_resume_by_affiliation_holds_it() {
        use super::{
            ProjectResume,
            catalogue::ProjectPauseSelector::{Affiliation, Id},
        };
        let by_id = ProjectStatus::Paused { by: Id };
        let by_affiliation = ProjectStatus::Paused { by: Affiliation };
        assert_eq!(
            ProjectStatus::Active.paused(Affiliation),
            Some(by_affiliation)
        );
        assert_eq!(by_affiliation.paused(Id), Some(by_id));
        assert_eq!(by_id.paused(Affiliation), None);
        assert_eq!(by_id.paused(Id), None);
        assert_eq!(by_id.resumed(Affiliation), ProjectResume::Held);
        assert_eq!(
            by_id.resumed(Id),
            ProjectResume::Resumed(ProjectStatus::Active)
        );
        assert_eq!(
            by_affiliation.resumed(Affiliation),
            ProjectResume::Resumed(ProjectStatus::Active)
        );
        assert_eq!(ProjectStatus::Active.resumed(Id), ProjectResume::Unchanged);
    }

    #[test]
    fn an_unmanaged_project_keeps_its_pause_independently() {
        use super::catalogue::ProjectPauseSelector::Id;
        let unmanaged = ProjectStatus::Active.with_managed(false);
        assert_eq!(unmanaged, ProjectStatus::Unmanaged { paused: None });
        assert!(!unmanaged.is_active());
        assert_eq!(unmanaged.as_str(), "unmanaged");
        let paused = unmanaged.paused(Id).unwrap();
        assert_eq!(paused, ProjectStatus::Unmanaged { paused: Some(Id) });
        assert_eq!(paused.with_managed(true), ProjectStatus::Paused { by: Id });
    }

    #[test]
    fn push_notifications_follow_the_device_unless_disabled() {
        assert!(ProjectPushNotifications::FollowsDevice.is_enabled());
        assert!(ProjectPushNotifications::Enabled.is_enabled());
        assert!(!ProjectPushNotifications::Disabled.is_enabled());
        assert_eq!(
            ProjectPushNotifications::from(None),
            ProjectPushNotifications::FollowsDevice
        );
        assert_eq!(
            Option::<bool>::from(ProjectPushNotifications::Disabled),
            Some(false)
        );
        assert_eq!(
            ProjectPushNotifications::FollowsDevice.with_enabled(true),
            ProjectPushNotifications::FollowsDevice
        );
        assert_eq!(
            ProjectPushNotifications::FollowsDevice.with_enabled(false),
            ProjectPushNotifications::Disabled
        );
        assert_eq!(
            ProjectPushNotifications::Disabled.with_enabled(true),
            ProjectPushNotifications::Enabled
        );
        assert_eq!(
            ProjectPushNotifications::Enabled.with_enabled(false),
            ProjectPushNotifications::Disabled
        );
    }

    #[test]
    fn project_file_ignore_modes_have_stable_storage_values() {
        assert_eq!(ProjectFileIgnoreMode::GitIgnore.as_str(), "gitignore");
        assert_eq!(ProjectFileIgnoreMode::ShowAll.as_str(), "show_all");
        assert_eq!(
            ProjectFileIgnoreMode::try_from("gitignore"),
            Ok(ProjectFileIgnoreMode::GitIgnore)
        );
        assert_eq!(
            ProjectFileIgnoreMode::try_from("show_all"),
            Ok(ProjectFileIgnoreMode::ShowAll)
        );
        assert!(ProjectFileIgnoreMode::try_from("unknown").is_err());
    }

    #[test]
    fn project_push_notification_settings_round_trip_their_names() {
        for setting in [
            ProjectPushNotifications::FollowsDevice,
            ProjectPushNotifications::Enabled,
            ProjectPushNotifications::Disabled,
        ] {
            assert_eq!(
                ProjectPushNotifications::try_from(setting.as_str()),
                Ok(setting)
            );
        }
        assert!(ProjectPushNotifications::try_from("Enabled").is_err());
    }

    #[test]
    fn viewable_extensions_normalize_deduplicate_and_match_suffixes() {
        let extensions = ViewableFileExtensions::try_new(
            [" .MD ", "rs", "md", "d.ts"].map(str::to_owned).to_vec(),
        )
        .unwrap();

        assert_eq!(
            extensions
                .as_slice()
                .iter()
                .map(ViewableFileExtension::as_str)
                .collect::<Vec<_>>(),
            ["md", "rs", "d.ts"]
        );
        assert!(extensions.matches_path(PathBuf::from("/tmp/README.MD").as_path()));
        assert!(extensions.matches_path(PathBuf::from("/tmp/index.d.ts").as_path()));
        assert!(!extensions.matches_path(PathBuf::from("/tmp/md").as_path()));
        assert!(!extensions.matches_path(PathBuf::from("/tmp/readme.mdx").as_path()));
        assert!(extensions.matches_path(Path::new("/tmp/écrits.MD")));
        assert!(!extensions.matches_path(Path::new("/tmp/مد")));
    }

    #[test]
    fn viewable_extensions_reject_invalid_values_and_bound_the_collection() {
        for invalid in ["", ".", "two words", "/md", "md.", "d..ts"] {
            assert!(ViewableFileExtensions::try_new(vec![invalid.to_owned()]).is_err());
        }
        let too_many = (0..=VIEWABLE_FILE_EXTENSIONS_MAX)
            .map(|index| format!("x{index}"))
            .collect::<Vec<_>>();
        assert_eq!(
            ViewableFileExtensions::try_new(too_many),
            Err(ViewableFileExtensionsError::TooMany {
                maximum: VIEWABLE_FILE_EXTENSIONS_MAX,
            })
        );
    }

    #[test]
    fn rejects_relative_path() {
        assert!(ProjectPath::try_new("projects/mimux".into()).is_err());
    }

    #[test]
    fn project_mux_session_name_enforces_the_shared_managed_project_contract() {
        assert_eq!(
            ProjectMuxSessionName::try_new("mimux-work_2".to_owned())
                .unwrap()
                .as_ref(),
            "mimux-work_2"
        );
        for invalid in ["", "Mimux", "-mimux", "mimux.work", "scratch-mimux"] {
            assert!(ProjectMuxSessionName::try_new(invalid.to_owned()).is_err());
        }
        assert!(ProjectMuxSessionName::try_new("m".repeat(65)).is_err());
    }

    #[test]
    fn project_name_preserves_the_shared_managed_project_contract() {
        assert_eq!(
            ProjectName::try_new(" loom ".to_owned()).unwrap().as_ref(),
            "loom"
        );
        assert!(ProjectName::try_new("project".to_owned()).is_err());
    }

    #[test]
    fn project_color_accepts_any_rgb_and_normalizes_hex() {
        assert_eq!(
            ProjectColor::try_new(" #A0dD72 ").unwrap().to_string(),
            "#a0dd72"
        );
        assert!(ProjectColor::try_new("orange").is_err());
        assert!(ProjectColor::try_new("#abcd").is_err());
        assert!(ProjectColor::try_new("#gg0000").is_err());
    }

    #[test]
    fn project_color_resolves_override_then_project_then_mimux_default() {
        let override_color = ProjectColor::try_new("#123abc").unwrap();
        let project_color = ProjectColor::try_new("#ef5e54").unwrap();

        assert_eq!(
            ProjectColor::resolve(Some(override_color), Some(project_color)),
            override_color
        );
        assert_eq!(
            ProjectColor::resolve(None, Some(project_color)),
            project_color
        );
        assert_eq!(ProjectColor::resolve(None, None), ProjectColor::default());
        assert_eq!(ProjectColor::default().to_string(), "#f47700");
    }

    #[test]
    fn project_icon_accepts_lucide_ids() {
        assert_eq!(ProjectIcon::default().as_str(), "folder-git-2");
        assert_eq!(
            ProjectIcon::try_new("folder-git-2".to_owned())
                .unwrap()
                .as_str(),
            "folder-git-2"
        );
        assert_eq!(
            ProjectIcon::try_new("heart".to_owned()).unwrap().as_str(),
            "heart"
        );
    }

    #[test]
    fn project_icon_rejects_invalid_lucide_ids() {
        for invalid_icon in [
            "",
            "Not-Lucide",
            "not_a_lucide_icon",
            "-heart",
            "heart-",
            "heart--pulse",
            "not a lucide icon",
        ] {
            assert!(matches!(
                ProjectIcon::try_new(invalid_icon.to_owned()),
                Err(ProjectIconError::InvalidId { value }) if value == invalid_icon
            ));
        }
        let too_long_icon = "a".repeat(65);
        assert!(matches!(
            ProjectIcon::try_new(too_long_icon.clone()),
            Err(ProjectIconError::InvalidId { value }) if value == too_long_icon
        ));
    }

    #[test]
    fn project_appearance_distinguishes_inherited_colors_from_overrides() {
        let icon = ProjectIcon::try_new("database".to_owned()).unwrap();
        let inherited_color = ProjectColor::try_new("#112233").unwrap();
        let override_color = ProjectColor::try_new("#445566").unwrap();

        let inherited = ProjectAppearance::with_inherited_color(icon.clone(), inherited_color);
        assert_eq!(inherited.color(), inherited_color);
        assert_eq!(inherited.color_override(), None);

        let overridden = ProjectAppearance::with_color_override(icon, override_color);
        assert_eq!(overridden.color(), override_color);
        assert_eq!(overridden.color_override(), Some(override_color));
    }
}
