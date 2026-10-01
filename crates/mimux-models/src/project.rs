use crate::terminal_layout::ProjectTerminalLayout;
pub mod changes;
pub mod new_project;
pub mod terminal_tab_title;
pub mod update_warnings;
pub mod upload_directory;

use std::{
    collections::HashSet,
    fmt::{self, Display, Formatter},
    path::{Path, PathBuf},
};

use nutype::nutype;
use thiserror::Error;
use upload_directory::ProjectUploadDirectory;

use crate::rgb_color::{RgbColor, RgbColorError};

/// Maximum number of file extensions that one project may make available for quick reads.
pub const VIEWABLE_FILE_EXTENSIONS_MAX: usize = 32;

const VIEWABLE_FILE_EXTENSION_BYTES_MAX: usize = 32;

/// Names one normalized file extension that terminal output may identify.
#[derive(Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct ViewableFileExtension(String);

impl ViewableFileExtension {
    pub fn try_new(value: impl Into<String>) -> Result<Self, ViewableFileExtensionError> {
        let value = value.into();
        let trimmed = value.trim();
        let extension = trimmed.strip_prefix('.').unwrap_or(trimmed);
        let normalized = extension.to_ascii_lowercase();
        let valid = !normalized.is_empty()
            && normalized.len() <= VIEWABLE_FILE_EXTENSION_BYTES_MAX
            && !normalized.starts_with('.')
            && !normalized.ends_with('.')
            && !normalized.contains("..")
            && normalized.bytes().all(|byte| {
                byte.is_ascii_lowercase()
                    || byte.is_ascii_digit()
                    || matches!(byte, b'.' | b'+' | b'-' | b'_')
            });
        if !valid {
            return Err(ViewableFileExtensionError { value });
        }
        Ok(Self(normalized))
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
    pub fn try_new<I, S>(values: I) -> Result<Self, ViewableFileExtensionsError>
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let mut extensions = values
            .into_iter()
            .map(ViewableFileExtension::try_new)
            .collect::<Result<Vec<_>, _>>()?;
        let mut unique = HashSet::with_capacity(extensions.len());
        extensions.retain(|extension| unique.insert(extension.clone()));
        if extensions.len() > VIEWABLE_FILE_EXTENSIONS_MAX {
            return Err(ViewableFileExtensionsError::TooMany {
                maximum: VIEWABLE_FILE_EXTENSIONS_MAX,
            });
        }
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
        let file_name = file_name.to_ascii_lowercase();
        self.0.iter().any(|extension| {
            file_name
                .strip_suffix(extension.as_str())
                .is_some_and(|stem| stem.ends_with('.'))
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
#[nutype(
    sanitize(trim),
    validate(predicate = is_project_name),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display),
)]
pub struct ProjectName(String);

/// Identifies a managed project.
#[nutype(
    sanitize(trim, uppercase),
    validate(predicate = is_project_id),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr),
)]
pub struct ProjectId(String);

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

    pub fn try_new(value: impl Into<String>) -> Result<Self, ProjectIconError> {
        let value = value.into();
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
#[nutype(
    validate(predicate = is_project_mux_session_name),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display),
)]
pub struct ProjectMuxSessionName(String);

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum ProjectStatus {
    Active,
    Paused,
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
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }

    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
        }
    }
}

/// Maximum number of multiplexer sessions represented by one managed project tab.
pub const PROJECT_TMUX_SESSIONS_MAX: usize = 3;

impl ProjectMuxSessionName {
    /// Returns the canonical session followed by its two project-local slots.
    #[must_use]
    pub fn allowed_session_names(&self) -> [crate::SessionName; PROJECT_TMUX_SESSIONS_MAX] {
        let canonical = crate::SessionName::from(self.clone());
        let first = crate::SessionName::from_project_suffix(self, 1);
        let second = crate::SessionName::from_project_suffix(self, 2);
        [canonical, first, second]
    }

    /// Returns the two optional project-local slots after the canonical session.
    #[must_use]
    pub fn additional_session_names(&self) -> [crate::SessionName; 2] {
        let [_, first, second] = self.allowed_session_names();
        [first, second]
    }
}

/// Identifies an absolute managed-project filesystem path.
#[derive(Clone, Debug, Eq, Hash, PartialEq)]
pub struct ProjectPath(PathBuf);

impl ProjectPath {
    pub fn try_new(path: impl Into<PathBuf>) -> Result<Self, ProjectPathError> {
        let path = path.into();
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

    pub fn try_new(value: impl Into<String>) -> Result<Self, RgbColorError> {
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
        Self::try_new(value)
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
    file_ignore_mode: ProjectFileIgnoreMode,
    upload_directory: ProjectUploadDirectory,
    push_notifications: ProjectPushNotifications,
    terminal_layout: ProjectTerminalLayout,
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
        appearance: ProjectAppearance,
        status: ProjectStatus,
    ) -> Self {
        let appearance = if appearance.color_override().is_some() {
            appearance
        } else {
            ProjectAppearance::with_inherited_color(
                appearance.icon().clone(),
                configured_color.unwrap_or_default(),
            )
            .with_terminal_tab_title(appearance.terminal_tab_title())
        };
        Self {
            id,
            display_name,
            mux_session_name,
            path,
            configured_color,
            appearance,
            viewable_extensions: ViewableFileExtensions::default(),
            file_ignore_mode: ProjectFileIgnoreMode::default(),
            upload_directory: ProjectUploadDirectory::default(),
            push_notifications: ProjectPushNotifications::default(),
            terminal_layout: ProjectTerminalLayout::default(),
            status,
        }
    }

    #[must_use]
    pub fn with_viewable_extensions(mut self, viewable_extensions: ViewableFileExtensions) -> Self {
        self.viewable_extensions = viewable_extensions;
        self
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

fn is_project_id(raw: &str) -> bool {
    (2..=4).contains(&raw.len()) && raw.chars().all(|character| character.is_ascii_uppercase())
}

fn is_project_mux_session_name(value: &str) -> bool {
    (1..=64).contains(&value.len())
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
    use std::path::PathBuf;

    use super::{
        Project, ProjectAppearance, ProjectColor, ProjectFileIgnoreMode, ProjectIcon,
        ProjectIconError, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
        ProjectPushNotifications, ProjectStatus, VIEWABLE_FILE_EXTENSIONS_MAX,
        ViewableFileExtension, ViewableFileExtensions, ViewableFileExtensionsError,
    };

    fn session_name(value: &str) -> crate::SessionName {
        crate::SessionName::try_new(value).unwrap()
    }

    #[test]
    fn constructs_a_project_from_validated_identity_and_metadata() {
        let project = Project::new(
            ProjectId::try_new(" mux ").unwrap(),
            ProjectName::try_new(" mimux ").unwrap(),
            ProjectMuxSessionName::try_new("mimux-work").unwrap(),
            ProjectPath::try_new("/home/user/projects/mimux").unwrap(),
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
        let extensions = ViewableFileExtensions::try_new([" .MD ", "rs", "md", "d.ts"]).unwrap();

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
    }

    #[test]
    fn viewable_extensions_reject_invalid_values_and_bound_the_collection() {
        for invalid in ["", ".", "two words", "/md", "md.", "d..ts"] {
            assert!(ViewableFileExtensions::try_new([invalid]).is_err());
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
        assert!(ProjectPath::try_new("projects/mimux").is_err());
    }

    #[test]
    fn project_mux_session_name_enforces_the_loom_contract() {
        assert_eq!(
            ProjectMuxSessionName::try_new("mimux-work_2")
                .unwrap()
                .as_ref(),
            "mimux-work_2"
        );
        for invalid in ["", "Mimux", "-mimux", "mimux.work", "scratch-mimux"] {
            assert!(ProjectMuxSessionName::try_new(invalid).is_err());
        }
        assert!(ProjectMuxSessionName::try_new("m".repeat(65)).is_err());
    }

    #[test]
    fn project_name_preserves_the_shared_managed_project_contract() {
        assert_eq!(ProjectName::try_new(" loom ").unwrap().as_ref(), "loom");
        assert!(ProjectName::try_new("project").is_err());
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
            ProjectIcon::try_new("folder-git-2").unwrap().as_str(),
            "folder-git-2"
        );
        assert_eq!(ProjectIcon::try_new("heart").unwrap().as_str(), "heart");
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
                ProjectIcon::try_new(invalid_icon),
                Err(ProjectIconError::InvalidId { value }) if value == invalid_icon
            ));
        }
        let too_long_icon = "a".repeat(65);
        assert!(matches!(
            ProjectIcon::try_new(&too_long_icon),
            Err(ProjectIconError::InvalidId { value }) if value == too_long_icon
        ));
    }

    #[test]
    fn project_appearance_distinguishes_inherited_colors_from_overrides() {
        let icon = ProjectIcon::try_new("database").unwrap();
        let inherited_color = ProjectColor::try_new("#112233").unwrap();
        let override_color = ProjectColor::try_new("#445566").unwrap();

        let inherited = ProjectAppearance::with_inherited_color(icon.clone(), inherited_color);
        assert_eq!(inherited.color(), inherited_color);
        assert_eq!(inherited.color_override(), None);

        let overridden = ProjectAppearance::with_color_override(icon, override_color);
        assert_eq!(overridden.color(), override_color);
        assert_eq!(overridden.color_override(), Some(override_color));
    }

    #[test]
    fn project_mux_session_name_derives_its_allowed_slots() {
        let canonical = ProjectMuxSessionName::try_new("mux").unwrap();
        assert_eq!(
            canonical.allowed_session_names(),
            [
                session_name("mux"),
                session_name("mux-1"),
                session_name("mux-2")
            ]
        );
        assert_eq!(
            canonical.additional_session_names(),
            [session_name("mux-1"), session_name("mux-2")]
        );
    }
}
