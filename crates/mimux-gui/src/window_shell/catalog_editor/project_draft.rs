//! A project's details while a card edits them, parsed into the model's types when saved.

use mimux_models::{
    Project, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectNameError, ProjectPath, ProjectPathError, ProjectPushNotifications,
    ProjectQuickReadMode, ViewableFileExtensions, ViewableFileExtensionsError,
    project::{
        metadata::ProjectMetadata,
        text_draft::ProjectTextDraft,
        upload_directory::{ProjectUploadDirectory, ProjectUploadDirectoryKind},
    },
    terminal_layout::ProjectTerminalLayout,
};

use super::bounded_text;

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ProjectEdit {
    /// The ID of a new project; an existing one keeps its ID.
    ProjectId(String),
    DisplayName(String),
    /// Also fills what the folder's name suggests for a new project.
    Directory(String),
    SessionName(String),
    QuickReadMode(ProjectQuickReadMode),
    /// What the field that adds an extension holds.
    ExtensionText(String),
    /// Adds the extension the field names, which saving does too.
    AddExtension,
    RemoveExtension(String),
    ClearExtensions,
    UploadDirectoryKind(ProjectUploadDirectoryKind),
    UploadDirectory(String),
    HideGitIgnored(bool),
    PushNotifications(bool),
    TerminalLayout(ProjectTerminalLayout),
}

/// Why each field does not parse into its model type.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ProjectFieldErrors {
    pub project_id: Option<&'static str>,
    pub display_name: Option<&'static str>,
    pub directory: Option<&'static str>,
    pub session_name: Option<&'static str>,
    pub upload_directory: Option<&'static str>,
}

/// The upload folder's text for each kind, so switching the kind keeps the other's.
#[derive(Clone, Debug, Eq, PartialEq)]
struct UploadDirectoryDraft {
    kind: ProjectUploadDirectoryKind,
    relative: String,
    absolute: String,
}

impl UploadDirectoryDraft {
    fn text(&self) -> &str {
        match self.kind {
            ProjectUploadDirectoryKind::Relative => &self.relative,
            ProjectUploadDirectoryKind::Absolute => &self.absolute,
        }
    }

    const fn text_mut(&mut self) -> &mut String {
        match self.kind {
            ProjectUploadDirectoryKind::Relative => &mut self.relative,
            ProjectUploadDirectoryKind::Absolute => &mut self.absolute,
        }
    }

    fn is_for(&self, saved: &ProjectUploadDirectory) -> bool {
        self.kind == saved.kind() && self.text() == saved.as_str()
    }
}

impl From<&ProjectUploadDirectory> for UploadDirectoryDraft {
    fn from(directory: &ProjectUploadDirectory) -> Self {
        let path = directory.as_str().to_owned();
        match directory.kind() {
            ProjectUploadDirectoryKind::Relative => Self {
                kind: ProjectUploadDirectoryKind::Relative,
                relative: path,
                absolute: String::new(),
            },
            ProjectUploadDirectoryKind::Absolute => Self {
                kind: ProjectUploadDirectoryKind::Absolute,
                relative: ProjectUploadDirectory::default().as_str().to_owned(),
                absolute: path,
            },
        }
    }
}

/// What the footer calls each field while it is unsaved.
const FIELD_NAMES: [&str; 10] = [
    "folder",
    "display name",
    "project ID",
    "session name",
    "terminal layout",
    "Git-ignored files",
    "quick read",
    "extensions",
    "upload folder",
    "notifications",
];

#[derive(Clone, Debug)]
pub(super) struct ProjectDraft {
    /// Absent for a project to create.
    saved: Option<ProjectMetadata>,
    text: ProjectTextDraft,
    quick_read_mode: ProjectQuickReadMode,
    extensions: ViewableFileExtensions,
    extension_text: String,
    upload_directory: UploadDirectoryDraft,
    file_ignore_mode: ProjectFileIgnoreMode,
    push_notifications: ProjectPushNotifications,
    terminal_layout: ProjectTerminalLayout,
}

impl Default for ProjectDraft {
    fn default() -> Self {
        Self {
            saved: None,
            text: ProjectTextDraft::default(),
            quick_read_mode: ProjectQuickReadMode::default(),
            extensions: ViewableFileExtensions::default(),
            extension_text: String::new(),
            upload_directory: (&ProjectUploadDirectory::default()).into(),
            file_ignore_mode: ProjectFileIgnoreMode::default(),
            push_notifications: ProjectPushNotifications::default(),
            terminal_layout: ProjectTerminalLayout::default(),
        }
    }
}

impl From<&Project> for ProjectDraft {
    fn from(project: &Project) -> Self {
        Self {
            saved: Some(ProjectMetadata::from(project)),
            text: ProjectTextDraft::from_project(project),
            quick_read_mode: project.quick_read_mode(),
            extensions: project.viewable_extensions().clone(),
            extension_text: String::new(),
            upload_directory: project.upload_directory().into(),
            file_ignore_mode: project.file_ignore_mode(),
            push_notifications: project.push_notifications(),
            terminal_layout: project.terminal_layout(),
        }
    }
}

impl ProjectDraft {
    pub(super) fn edit(&mut self, edit: ProjectEdit) -> Result<(), ViewableFileExtensionsError> {
        match edit {
            ProjectEdit::ProjectId(id) => self.set_project_id(bounded_text(id)),
            ProjectEdit::DisplayName(name) => self.text.display_name = bounded_text(name),
            ProjectEdit::Directory(directory) => {
                self.text = self
                    .text
                    .with_directory(bounded_text(directory), self.saved.is_none());
            }
            ProjectEdit::SessionName(name) => self.text.mux_session_name = bounded_text(name),
            ProjectEdit::QuickReadMode(mode) => self.quick_read_mode = mode,
            ProjectEdit::ExtensionText(text) => self.extension_text = bounded_text(text),
            ProjectEdit::AddExtension => self.add_typed_extension()?,
            ProjectEdit::RemoveExtension(removed) => {
                let mut extensions = self.extension_names();
                extensions.retain(|extension| *extension != removed);
                self.extensions = ViewableFileExtensions::try_new(extensions)?;
            }
            ProjectEdit::ClearExtensions => {
                self.extensions = ViewableFileExtensions::try_new(Vec::new())?;
            }
            ProjectEdit::UploadDirectoryKind(kind) => self.upload_directory.kind = kind,
            ProjectEdit::UploadDirectory(path) => {
                *self.upload_directory.text_mut() = bounded_text(path);
            }
            ProjectEdit::HideGitIgnored(hide) => {
                self.file_ignore_mode = if hide {
                    ProjectFileIgnoreMode::GitIgnore
                } else {
                    ProjectFileIgnoreMode::ShowAll
                };
            }
            ProjectEdit::PushNotifications(enabled) => {
                let saved = self
                    .saved
                    .as_ref()
                    .map_or_default(|saved| saved.push_notifications);
                self.push_notifications = saved.with_enabled(enabled);
            }
            ProjectEdit::TerminalLayout(layout) => self.terminal_layout = layout,
        }
        Ok(())
    }

    /// Adds the extension typed into the shown field, which keeps one that is refused.
    pub(super) fn add_typed_extension(&mut self) -> Result<(), ViewableFileExtensionsError> {
        if !self.holds_typed_extension() {
            return Ok(());
        }
        let extensions = self
            .extension_names()
            .into_iter()
            .chain([self.extension_text.clone()]);
        self.extensions = ViewableFileExtensions::try_new(extensions.collect())?;
        self.extension_text.clear();
        Ok(())
    }

    fn holds_typed_extension(&self) -> bool {
        self.takes_extensions() && !self.extension_text.trim().is_empty()
    }

    /// Whether quick read goes by extensions, so the page shows them.
    pub(super) const fn takes_extensions(&self) -> bool {
        matches!(
            self.quick_read_mode,
            ProjectQuickReadMode::Include | ProjectQuickReadMode::Exclude
        )
    }

    /// The session name follows the ID until the folder or the user gives it another one.
    fn set_project_id(&mut self, id: String) {
        if self.saved.is_some() {
            return;
        }
        let session = |id: &str| id.trim().to_ascii_lowercase();
        if self.text.mux_session_name == session(&self.text.project_id) {
            self.text.mux_session_name = session(&id);
        }
        self.text.project_id = id;
    }

    /// Follows the server's details with the fields left unedited.
    pub(super) fn follow(&mut self, project: &Project) {
        let next = Self::from(project);
        let Some(saved) = &self.saved else {
            return;
        };
        let display_name = self.display_name().ok();
        follow_text(
            &mut self.text.display_name,
            display_name.as_ref(),
            [&saved.display_name, project.display_name()],
        );
        let directory = self.directory().ok();
        follow_text(
            &mut self.text.directory,
            directory.as_ref(),
            [&saved.directory, project.path()],
        );
        follow(
            &mut self.text.mux_session_name,
            &saved.mux_session_name.to_string(),
            next.text.mux_session_name,
        );
        follow(
            &mut self.quick_read_mode,
            &saved.quick_read_mode,
            next.quick_read_mode,
        );
        follow(
            &mut self.extensions,
            &saved.viewable_extensions,
            next.extensions,
        );
        if self.upload_directory.is_for(&saved.upload_directory) {
            self.upload_directory = next.upload_directory;
        }
        follow(
            &mut self.file_ignore_mode,
            &saved.file_ignore_mode,
            next.file_ignore_mode,
        );
        follow(
            &mut self.push_notifications,
            &saved.push_notifications,
            next.push_notifications,
        );
        follow(
            &mut self.terminal_layout,
            &saved.terminal_layout,
            next.terminal_layout,
        );
        self.saved = next.saved;
    }

    /// The names of the fields that hold unsaved changes.
    pub(super) fn unsaved(&self) -> Vec<&'static str> {
        let changed = self.saved.as_ref().map_or_else(
            || self.changed_from_untouched(),
            |saved| self.changed_from(saved),
        );
        FIELD_NAMES
            .into_iter()
            .zip(changed)
            .filter_map(|(name, changed)| changed.then_some(name))
            .collect()
    }

    /// Whether each field [`Self::unsaved`] names differs from `saved`.
    fn changed_from(&self, saved: &ProjectMetadata) -> [bool; FIELD_NAMES.len()] {
        [
            self.directory().ok().as_ref() != Some(&saved.directory),
            self.display_name().ok().as_ref() != Some(&saved.display_name),
            false,
            self.text.mux_session_name != saved.mux_session_name.as_ref(),
            self.terminal_layout != saved.terminal_layout,
            self.file_ignore_mode != saved.file_ignore_mode,
            self.quick_read_mode != saved.quick_read_mode,
            self.extensions != saved.viewable_extensions || self.holds_typed_extension(),
            !self.upload_directory.is_for(&saved.upload_directory),
            self.push_notifications != saved.push_notifications,
        ]
    }

    /// Whether each field [`Self::unsaved`] names differs from a new project's.
    fn changed_from_untouched(&self) -> [bool; FIELD_NAMES.len()] {
        let untouched = Self::default();
        [
            self.text.directory != untouched.text.directory,
            self.text.display_name != untouched.text.display_name,
            self.text.project_id != untouched.text.project_id,
            self.text.mux_session_name != untouched.text.mux_session_name,
            self.terminal_layout != untouched.terminal_layout,
            self.file_ignore_mode != untouched.file_ignore_mode,
            self.quick_read_mode != untouched.quick_read_mode,
            self.extensions != untouched.extensions || self.holds_typed_extension(),
            self.upload_directory != untouched.upload_directory,
            self.push_notifications != untouched.push_notifications,
        ]
    }

    /// The details as the server takes them, or why each field that does not parse is refused.
    pub(super) fn validated(&self) -> Result<(ProjectId, ProjectMetadata), ProjectFieldErrors> {
        let project_id = ProjectId::try_new(self.text.project_id.clone());
        let display_name = self.display_name();
        let directory = self.directory();
        let mux_session_name = ProjectMuxSessionName::try_new(self.text.mux_session_name.clone());
        let upload_directory = ProjectUploadDirectory::try_new(
            self.upload_directory.kind,
            self.upload_directory.text().to_owned(),
        );
        let errors = ProjectFieldErrors {
            project_id: project_id
                .is_err()
                .then_some("Use 2–4 letters for the project ID."),
            display_name: display_name
                .is_err()
                .then_some("Enter a display name other than Project."),
            directory: directory
                .is_err()
                .then_some("Enter an absolute directory path."),
            session_name: mux_session_name.is_err().then_some(
                "Start with a lowercase letter or number and use only lowercase letters, numbers, \
                 hyphens, or underscores.",
            ),
            upload_directory: upload_directory
                .is_err()
                .then_some("Use a path of the selected kind without . or .. components."),
        };
        match (
            project_id,
            display_name,
            directory,
            mux_session_name,
            upload_directory,
        ) {
            (
                Ok(project_id),
                Ok(display_name),
                Ok(directory),
                Ok(mux_session_name),
                Ok(upload_directory),
            ) => Ok((
                project_id,
                ProjectMetadata {
                    display_name,
                    directory,
                    mux_session_name,
                    viewable_extensions: self.extensions.clone(),
                    quick_read_mode: self.quick_read_mode,
                    file_ignore_mode: self.file_ignore_mode,
                    upload_directory,
                    terminal_layout: self.terminal_layout,
                    push_notifications: self.push_notifications,
                },
            )),
            _ => Err(errors),
        }
    }

    fn display_name(&self) -> Result<ProjectName, ProjectNameError> {
        ProjectName::try_new(self.text.display_name.clone())
    }

    fn directory(&self) -> Result<ProjectPath, ProjectPathError> {
        ProjectPath::try_new(self.text.directory.trim().into())
    }

    pub(super) const fn text(&self) -> &ProjectTextDraft {
        &self.text
    }

    pub(super) const fn quick_read_mode(&self) -> ProjectQuickReadMode {
        self.quick_read_mode
    }

    pub(super) fn extension_names(&self) -> Vec<String> {
        self.extensions
            .as_slice()
            .iter()
            .map(ToString::to_string)
            .collect()
    }

    pub(super) fn extension_text(&self) -> &str {
        &self.extension_text
    }

    pub(super) const fn upload_directory_kind(&self) -> ProjectUploadDirectoryKind {
        self.upload_directory.kind
    }

    pub(super) fn upload_directory_text(&self) -> &str {
        self.upload_directory.text()
    }

    pub(super) fn hides_git_ignored(&self) -> bool {
        self.file_ignore_mode == ProjectFileIgnoreMode::GitIgnore
    }

    pub(super) const fn push_notifications_enabled(&self) -> bool {
        self.push_notifications.is_enabled()
    }

    pub(super) const fn terminal_layout(&self) -> ProjectTerminalLayout {
        self.terminal_layout
    }
}

/// Takes `next` while the field still holds what the server last sent.
pub(super) fn follow<T: PartialEq>(field: &mut T, saved: &T, next: T) {
    if field == saved {
        *field = next;
    }
}

/// Takes the server's changed value while the text names what the server last sent, or names the
/// new value in other words, such as with spaces around it.
pub(super) fn follow_text<T: PartialEq + ToString>(
    text: &mut String,
    named: Option<&T>,
    [saved, next]: [&T; 2],
) {
    if saved != next && named.is_some_and(|named| named == saved || named == next) {
        *text = next.to_string();
    }
}
