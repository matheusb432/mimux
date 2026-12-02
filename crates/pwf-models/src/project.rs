use std::{
    fmt,
    path::{Path, PathBuf},
};

use nutype::nutype;
use thiserror::Error;

/// Maximum Unicode scalar count accepted for one managed-project name.
pub const PROJECT_NAME_CHARACTER_LIMIT: usize = 200;

/// Identifies the host home directory used to resolve managed-project paths.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeDirectory(PathBuf);

impl HomeDirectory {
    #[must_use]
    pub fn new(path: PathBuf) -> Self {
        Self(path)
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

/// Reports why a managed-project name is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ProjectNameError {
    #[error("project name cannot be blank")]
    Blank,
    #[error("project name 'project' is reserved")]
    Reserved,
    #[error("project name cannot exceed {PROJECT_NAME_CHARACTER_LIMIT} characters")]
    TooLong,
    #[error("project name cannot contain path separators or control characters")]
    UnsafeCharacter,
}

/// Names a managed project with a bounded value safe to use as one path component.
#[nutype(
    sanitize(trim),
    validate(with = validate_project_name, error = ProjectNameError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,)
)]
pub struct ProjectName(String);

/// Reports a project-creation value that is not a UTC timestamp.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("project creation timestamp must be an RFC 3339 UTC value")]
pub struct ProjectCreatedAtError;

/// Stores one persisted UTC project-creation timestamp.
#[nutype(
    validate(with = validate_utc_timestamp, error = ProjectCreatedAtError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr,)
)]
pub struct ProjectCreatedAt(String);

/// Identifies a managed project in task identifiers.
#[nutype(
    sanitize(trim, uppercase),
    validate(predicate = is_project_id),
    derive(
        Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr,
    )
)]
pub struct ProjectId(String);

impl From<&ProjectId> for ProjectId {
    fn from(id: &ProjectId) -> Self {
        id.clone()
    }
}

/// Selects a managed project by its ID or, when no ID matches, its title ignoring ASCII case.
///
/// Titles are unique ignoring ASCII case, so a selector matches at most one project of each kind.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProjectSelector {
    /// Text shaped like a project ID; a title equal to it ignoring case also matches.
    Id(ProjectId),
    /// Text that can only be a project title.
    Title(ProjectName),
}

impl ProjectSelector {
    /// The ID this selector names, when it is shaped like one.
    #[must_use]
    pub fn id(&self) -> Option<&ProjectId> {
        match self {
            Self::Id(id) => Some(id),
            Self::Title(_) => None,
        }
    }

    /// Whether a project with this title matches the selector's text ignoring ASCII case.
    #[must_use]
    pub fn matches_title(&self, title: &ProjectName) -> bool {
        self.as_str().eq_ignore_ascii_case(title.as_ref())
    }

    #[must_use]
    pub fn as_str(&self) -> &str {
        match self {
            Self::Id(id) => id.as_ref(),
            Self::Title(title) => title.as_ref(),
        }
    }
}

impl From<ProjectId> for ProjectSelector {
    fn from(id: ProjectId) -> Self {
        Self::Id(id)
    }
}

impl std::str::FromStr for ProjectSelector {
    type Err = ProjectSelectorError;

    fn from_str(raw: &str) -> Result<Self, Self::Err> {
        if let Ok(id) = ProjectId::try_new(raw) {
            return Ok(Self::Id(id));
        }
        ProjectName::try_new(raw)
            .map(Self::Title)
            .map_err(ProjectSelectorError)
    }
}

impl fmt::Display for ProjectSelector {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// Reports text that is neither a project ID nor a possible project title.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("expected a project ID or name: {0}")]
pub struct ProjectSelectorError(#[source] ProjectNameError);

/// Reports a project-ID set that is empty, repeats an ID, or exceeds its size limit.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProjectIdSetError {
    #[error("must name at least one project")]
    Empty,
    #[error("names project {0} more than once")]
    Duplicate(ProjectId),
    #[error("names more than {} projects", ProjectIdSet::LEN_MAX)]
    TooMany,
}

/// A non-empty set of distinct project IDs in caller order, such as a box's default scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectIdSet(Vec<ProjectId>);

impl ProjectIdSet {
    pub const LEN_MAX: usize = 1024;

    pub fn try_new(ids: impl IntoIterator<Item = ProjectId>) -> Result<Self, ProjectIdSetError> {
        let mut distinct: Vec<ProjectId> = Vec::new();
        for id in ids {
            if distinct.len() == Self::LEN_MAX {
                return Err(ProjectIdSetError::TooMany);
            }
            if distinct.contains(&id) {
                return Err(ProjectIdSetError::Duplicate(id));
            }
            distinct.push(id);
        }
        if distinct.is_empty() {
            return Err(ProjectIdSetError::Empty);
        }
        Ok(Self(distinct))
    }

    #[must_use]
    pub fn contains(&self, id: &ProjectId) -> bool {
        self.0.contains(id)
    }

    pub fn iter(&self) -> impl ExactSizeIterator<Item = &ProjectId> {
        self.0.iter()
    }
}

impl fmt::Display for ProjectIdSet {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, id) in self.0.iter().enumerate() {
            if index > 0 {
                formatter.write_str(", ")?;
            }
            fmt::Display::fmt(id, formatter)?;
        }
        Ok(())
    }
}

/// Pairs a project's ID and title for renaming its files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectIdentity {
    id: ProjectId,
    title: ProjectName,
}

impl ProjectIdentity {
    /// Creates a project identity.
    #[must_use]
    pub fn new(id: ProjectId, title: ProjectName) -> Self {
        Self { id, title }
    }

    /// Returns the uppercase project ID.
    #[must_use]
    pub fn id(&self) -> &ProjectId {
        &self.id
    }

    /// Returns the configured project name.
    #[must_use]
    pub fn title(&self) -> &ProjectName {
        &self.title
    }
}

/// Identifies the supported project source location kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProjectSourceKind {
    /// A local directory.
    Directory,
}

impl fmt::Display for ProjectSourceKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("directory")
    }
}

impl TryFrom<&str> for ProjectSourceKind {
    type Error = ProjectSourceKindError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "directory" => Ok(Self::Directory),
            _ => Err(ProjectSourceKindError),
        }
    }
}

/// Reports an unsupported project source location kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("project source kind must be directory")]
pub struct ProjectSourceKindError;

/// Stores a non-empty project source location.
#[nutype(
    validate(predicate = is_not_blank),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,)
)]
pub struct ProjectSourceValue(String);

#[nutype(
    validate(with = validate_tasks_relative_path, error = ProjectTasksRelativePathError),
    derive(Debug, Clone, PartialEq, Eq, AsRef, Display, FromStr)
)]
pub struct ProjectTasksRelativePath(String);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("tasks path must be a nonempty relative folder path without `.` or `..` components")]
pub struct ProjectTasksRelativePathError;

fn validate_tasks_relative_path(raw: &str) -> Result<(), ProjectTasksRelativePathError> {
    if !raw.trim().is_empty()
        && raw
            .split(['/', '\\'])
            .all(|part| !part.is_empty() && !matches!(part, "." | ".."))
        && std::path::Path::new(raw)
            .components()
            .all(|part| matches!(part, std::path::Component::Normal(_)))
    {
        Ok(())
    } else {
        Err(ProjectTasksRelativePathError)
    }
}

/// Locates a managed project's source.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProjectSource {
    kind: ProjectSourceKind,
    value: ProjectSourceValue,
}

impl ProjectSource {
    /// Creates a project source location.
    #[must_use]
    pub fn new(kind: ProjectSourceKind, value: ProjectSourceValue) -> Self {
        Self { kind, value }
    }

    /// Returns the source location kind.
    #[must_use]
    pub fn kind(&self) -> ProjectSourceKind {
        self.kind
    }

    /// Returns the source location value.
    #[must_use]
    pub fn value(&self) -> &ProjectSourceValue {
        &self.value
    }
}

/// Identifies the supported project tasks location kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProjectTasksKind {
    /// A local directory.
    Directory,
}

impl fmt::Display for ProjectTasksKind {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("directory")
    }
}

impl TryFrom<&str> for ProjectTasksKind {
    type Error = ProjectTasksKindError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "directory" => Ok(Self::Directory),
            _ => Err(ProjectTasksKindError),
        }
    }
}

/// Reports an unsupported project tasks location kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("project tasks kind must be directory")]
pub struct ProjectTasksKindError;

/// Stores a non-empty project tasks path.
#[nutype(
    validate(predicate = is_not_blank),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display,)
)]
pub struct ProjectTasksPath(String);

/// Locates a managed project's task files.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ProjectTasks {
    kind: ProjectTasksKind,
    path: ProjectTasksPath,
}

impl ProjectTasks {
    /// Creates a project tasks location.
    #[must_use]
    pub fn new(kind: ProjectTasksKind, path: ProjectTasksPath) -> Self {
        Self { kind, path }
    }

    /// Returns the tasks location kind.
    #[must_use]
    pub fn kind(&self) -> ProjectTasksKind {
        self.kind
    }

    /// Returns the tasks location path.
    #[must_use]
    pub fn path(&self) -> &ProjectTasksPath {
        &self.path
    }
}

/// Registered Obsidian vault root, resolved against the server home directory.
#[nutype(
    sanitize(trim),
    validate(predicate = is_not_blank),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, AsRef, Display, FromStr)
)]
pub struct ObsidianVault(String);

/// Maximum Unicode scalar count accepted for one project landing command.
pub const PROJECT_LANDING_COMMAND_CHARACTER_LIMIT: usize = 1024;

/// Reports why a project landing command is invalid.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum ProjectLandingCommandError {
    #[error("landing command cannot be blank")]
    Blank,
    #[error("landing command cannot exceed {PROJECT_LANDING_COMMAND_CHARACTER_LIMIT} characters")]
    TooLong,
    #[error("landing command must be one line without control characters")]
    ControlCharacter,
}

/// One shell command line that lands a task's worktree, such as `just land`.
#[nutype(
    sanitize(trim),
    validate(with = validate_landing_command, error = ProjectLandingCommandError),
    derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, AsRef, Display, FromStr)
)]
pub struct ProjectLandingCommand(String);

/// How `pwf task land` finishes a task's worktree in a project.
#[derive(Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProjectLanding {
    /// Landing is refused, as for projects whose work merges through pull requests.
    #[default]
    Off,
    /// pwf fast-forwards main, synchronizes the peer boxes' main, and removes the worktree.
    Builtin,
    /// The project's own command, run in the worktree, does all of that instead.
    Command(ProjectLandingCommand),
}

impl ProjectLanding {
    /// Names the mode as `off`, `builtin`, or `command`.
    #[must_use]
    pub fn mode_name(&self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Builtin => "builtin",
            Self::Command(_) => "command",
        }
    }

    #[must_use]
    pub fn command(&self) -> Option<&ProjectLandingCommand> {
        match self {
            Self::Command(command) => Some(command),
            Self::Off | Self::Builtin => None,
        }
    }

    #[must_use]
    pub fn is_on(&self) -> bool {
        !matches!(self, Self::Off)
    }
}

/// Writes `off`, `builtin`, or ``command `just land` ``.
impl fmt::Display for ProjectLanding {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Command(command) => write!(formatter, "command `{command}`"),
            Self::Off | Self::Builtin => formatter.write_str(self.mode_name()),
        }
    }
}

/// Where mimux's project list keeps a project: an active project takes task and note changes,
/// while pwf reads a paused or unmanaged one's tasks but refuses changes to its tasks and notes,
/// though not to its task groups.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectStatus {
    Active,
    Paused,
    /// Registered without mimux managing it, whether or not it is also paused.
    Unmanaged,
}

impl ProjectStatus {
    #[must_use]
    pub const fn is_active(self) -> bool {
        matches!(self, Self::Active)
    }

    /// `active`, `paused`, or `unmanaged`.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Active => "active",
            Self::Paused => "paused",
            Self::Unmanaged => "unmanaged",
        }
    }
}

impl fmt::Display for ProjectStatus {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.name())
    }
}

/// A paused or unmanaged project, whose tasks pwf reads but whose tasks and notes it does not
/// change.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub struct InactiveProject {
    id: ProjectId,
    status: ProjectStatus,
}

impl InactiveProject {
    /// Returns `None` for an active project.
    #[must_use]
    pub fn new(id: ProjectId, status: ProjectStatus) -> Option<Self> {
        (!status.is_active()).then_some(Self { id, status })
    }

    #[must_use]
    pub const fn id(&self) -> &ProjectId {
        &self.id
    }

    #[must_use]
    pub const fn status(&self) -> ProjectStatus {
        self.status
    }
}

/// Names the command that makes the project active again.
impl fmt::Display for InactiveProject {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { id, status } = self;
        write!(
            formatter,
            "project {id} is {status}, and pwf changes its tasks and notes only after "
        )?;
        match status {
            ProjectStatus::Unmanaged => {
                write!(
                    formatter,
                    "`mimux project manage {id}` brings it back under management"
                )
            }
            ProjectStatus::Active | ProjectStatus::Paused => {
                write!(formatter, "`pwf project resume {id}` makes it active again")
            }
        }
    }
}

/// Describes one managed project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Project {
    /// Project ID.
    pub id: ProjectId,
    /// Project title.
    pub title: ProjectName,
    /// Project source location.
    pub source: Option<ProjectSource>,
    /// Task location.
    pub tasks: ProjectTasks,
    pub obsidian_vault: Option<ObsidianVault>,
    pub snapshot_enabled: bool,
    pub landing: ProjectLanding,
    /// RFC 3339 UTC creation timestamp.
    pub created_at: ProjectCreatedAt,
    pub status: ProjectStatus,
}

fn validate_project_name(raw: &str) -> Result<(), ProjectNameError> {
    if raw.is_empty() {
        return Err(ProjectNameError::Blank);
    }
    if raw.eq_ignore_ascii_case("project") {
        return Err(ProjectNameError::Reserved);
    }
    if raw.chars().count() > PROJECT_NAME_CHARACTER_LIMIT {
        return Err(ProjectNameError::TooLong);
    }
    if raw
        .chars()
        .any(|character| character.is_control() || matches!(character, '/' | '\\'))
    {
        return Err(ProjectNameError::UnsafeCharacter);
    }
    Ok(())
}

fn validate_landing_command(raw: &str) -> Result<(), ProjectLandingCommandError> {
    if raw.is_empty() {
        return Err(ProjectLandingCommandError::Blank);
    }
    if raw.chars().count() > PROJECT_LANDING_COMMAND_CHARACTER_LIMIT {
        return Err(ProjectLandingCommandError::TooLong);
    }
    if raw.chars().any(char::is_control) {
        return Err(ProjectLandingCommandError::ControlCharacter);
    }
    Ok(())
}

fn validate_utc_timestamp(raw: &str) -> Result<(), ProjectCreatedAtError> {
    if raw.ends_with('Z') && raw.parse::<jiff::Timestamp>().is_ok() {
        Ok(())
    } else {
        Err(ProjectCreatedAtError)
    }
}

fn is_project_id(raw: &str) -> bool {
    (2..=4).contains(&raw.len()) && raw.chars().all(|ch| ch.is_ascii_uppercase())
}

fn is_not_blank(raw: &str) -> bool {
    !raw.trim().is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_selectors_read_id_shaped_text_as_ids_and_other_text_as_titles() {
        let selector = |raw: &str| raw.parse::<ProjectSelector>();
        let id = selector(" pwf ").unwrap();
        assert_eq!(id.id().map(AsRef::as_ref), Some("PWF"));
        assert!(id.matches_title(&ProjectName::try_new("Pwf").unwrap()));
        let title = selector("nova-go").unwrap();
        assert_eq!(title.id(), None);
        assert!(title.matches_title(&ProjectName::try_new("NoVA-go").unwrap()));
        assert!(!title.matches_title(&ProjectName::try_new("nova go").unwrap()));
        for raw in ["", "  ", "a/b", "project"] {
            assert!(selector(raw).is_err(), "{raw:?}");
        }
    }

    #[test]
    fn landing_commands_are_one_trimmed_line() {
        let command = ProjectLandingCommand::try_new("  just land ").unwrap();
        assert_eq!(command.as_ref(), "just land");
        assert_eq!(
            ProjectLanding::Command(command).to_string(),
            "command `just land`"
        );
        assert_eq!(
            ProjectLandingCommand::try_new(" \t "),
            Err(ProjectLandingCommandError::Blank)
        );
        assert_eq!(
            ProjectLandingCommand::try_new("just check\njust land"),
            Err(ProjectLandingCommandError::ControlCharacter)
        );
        assert_eq!(
            ProjectLandingCommand::try_new("x".repeat(PROJECT_LANDING_COMMAND_CHARACTER_LIMIT + 1)),
            Err(ProjectLandingCommandError::TooLong)
        );
        assert_eq!(ProjectLanding::default().to_string(), "off");
    }

    #[test]
    fn project_id_sets_keep_order_and_reject_empty_or_repeated_ids() {
        let id = |raw: &str| ProjectId::try_new(raw).unwrap();
        let set = ProjectIdSet::try_new([id("BET"), id("ALP")]).unwrap();
        assert_eq!(set.to_string(), "BET, ALP");
        assert!(set.contains(&id("ALP")));
        assert!(!set.contains(&id("PWF")));
        assert_eq!(ProjectIdSet::try_new([]), Err(ProjectIdSetError::Empty));
        assert_eq!(
            ProjectIdSet::try_new([id("BET"), id("BET")]),
            Err(ProjectIdSetError::Duplicate(id("BET")))
        );
        let too_many = (0..=ProjectIdSet::LEN_MAX).map(|number| {
            let letters: String = [number / 676, number / 26 % 26, number % 26]
                .into_iter()
                .map(|digit| char::from(b'A' + u8::try_from(digit).unwrap()))
                .collect();
            id(&letters)
        });
        assert_eq!(
            ProjectIdSet::try_new(too_many),
            Err(ProjectIdSetError::TooMany)
        );
    }

    #[test]
    fn tasks_relative_path_rejects_roots_and_traversal() {
        for path in [
            "",
            "/tasks",
            "..",
            "../tasks",
            "tasks/../other",
            "./tasks",
            "tasks/./other",
            "tasks//other",
        ] {
            assert!(ProjectTasksRelativePath::try_new(path).is_err(), "{path}");
        }
        assert!(ProjectTasksRelativePath::try_new("some/path/foo").is_ok());
    }

    #[test]
    fn project_id_parses_two_to_four_ascii_letters() {
        for (raw, expected) in [(" pw ", "PW"), (" foo ", "FOO"), (" tool ", "TOOL")] {
            assert_eq!(raw.parse::<ProjectId>().unwrap().as_ref(), expected);
        }
        for raw in ["P", "TOOLS", "P1", "P_E"] {
            assert!(raw.parse::<ProjectId>().is_err(), "accepted {raw:?}");
        }
    }

    #[test]
    fn project_name_rejects_the_reserved_command_name() {
        for value in ["project", " Project ", "PROJECT"] {
            assert!(ProjectName::try_new(value).is_err());
        }
        assert_eq!(ProjectName::try_new("foo").unwrap().as_ref(), "foo");
    }

    #[test]
    fn project_name_trims_and_rejects_blank() {
        assert_eq!(
            ProjectName::try_new("  foo-bar  ").unwrap().as_ref(),
            "foo-bar"
        );
        assert!(ProjectName::try_new(" \t ").is_err());
    }

    #[test]
    fn source_and_task_locations_reject_blank_values() {
        assert!(ProjectSourceValue::try_new(" \t ").is_err());
        assert!(ProjectTasksPath::try_new(" \t ").is_err());
    }

    #[test]
    fn kinds_accept_only_directory() {
        assert_eq!(
            ProjectSourceKind::try_from("directory").unwrap(),
            ProjectSourceKind::Directory
        );
        assert_eq!(
            ProjectTasksKind::try_from("directory").unwrap(),
            ProjectTasksKind::Directory
        );
        assert!(ProjectSourceKind::try_from("remote").is_err());
        assert!(ProjectTasksKind::try_from("remote").is_err());
    }
}
