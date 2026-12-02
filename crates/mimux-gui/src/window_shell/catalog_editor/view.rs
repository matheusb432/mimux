//! What the card shows.

use mimux_models::{
    ProfileFileFilter, ProfileId, ProjectColor, ProjectIcon, ProjectQuickReadMode, ProjectStatus,
    ProjectUpdateWarning, ProjectUpdateWarnings,
    profiles::appearance::{ProfileAppearance, ProfileIcon},
    project::{
        terminal_tab_title::ProjectTerminalTabTitle, upload_directory::ProjectUploadDirectoryKind,
    },
    rgb_color::preset_color::PresetColor,
    terminal_layout::{ProjectTerminalLayout, TerminalLayoutId},
};

use super::{
    CatalogEditor, CatalogEditorContext, CatalogEditorPage, CatalogEditorTarget,
    ProjectFieldErrors, TerminalLayoutChoice,
    card::{Card, CardBody, Confirmation, NewProfileCard, ProfileCard, ProjectCard},
    look::LookSaves,
    profile_draft::validated_name,
    project_draft::ProjectDraft,
};
use crate::window_shell::{
    palette::{FooterHint, Notice},
    profile_selector::count_label,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEditorView {
    pub target: CatalogEditorTarget,
    pub title: String,
    pub page: CatalogEditorPage,
    /// Why the project or profile was not read.
    pub load_failure: Option<String>,
    /// Present for a loaded project or profile.
    pub look: Option<LookView>,
    pub project: Option<ProjectDetailsView>,
    pub profile: Option<ProfileDetailsView>,
    pub new_profile: Option<NewProfileView>,
    pub notice: Option<Notice>,
    pub confirmation: Option<CatalogEditorConfirmation>,
    /// The names of the details that hold unsaved changes.
    pub unsaved: Vec<&'static str>,
    /// A request other than a look's save runs.
    pub pending: bool,
    /// The keys that act, for the footer.
    pub hints: Vec<FooterHint>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LookView {
    pub icon: ProjectIcon,
    pub color: ProjectColor,
    pub choices: LookChoices,
    pub can_undo: bool,
    pub saving: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LookChoices {
    Project {
        /// The project's own color; it shows the inherited one without.
        color_override: Option<ProjectColor>,
        inherited_color: ProjectColor,
        tab_title: ProjectTerminalTabTitle,
        tab_titles: Vec<TabTitleChoice>,
    },
    Profile {
        appearance: ProfileAppearance,
        /// The icons other profiles use in the shown color, and those profiles' names.
        taken_icons: Vec<(ProfileIcon, String)>,
        /// The colors other profiles give the shown icon, and those profiles' names.
        taken_colors: Vec<(PresetColor, String)>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct TabTitleChoice {
    pub title: ProjectTerminalTabTitle,
    pub label: &'static str,
}

const TAB_TITLES: [TabTitleChoice; 5] = [
    TabTitleChoice {
        title: ProjectTerminalTabTitle::IconSessionName,
        label: "Icon and session name",
    },
    TabTitleChoice {
        title: ProjectTerminalTabTitle::IconProjectName,
        label: "Icon and project name",
    },
    TabTitleChoice {
        title: ProjectTerminalTabTitle::SessionName,
        label: "Session name",
    },
    TabTitleChoice {
        title: ProjectTerminalTabTitle::ProjectName,
        label: "Project name",
    },
    TabTitleChoice {
        title: ProjectTerminalTabTitle::Icon,
        label: "Icon",
    },
];

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct TextFieldView {
    pub text: String,
    pub error: Option<String>,
}

impl TextFieldView {
    fn new(text: &str, error: Option<&'static str>) -> Self {
        Self {
            text: text.to_owned(),
            error: error.map(str::to_owned),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProjectDetailsView {
    pub project_id: TextFieldView,
    pub display_name: TextFieldView,
    pub directory: TextFieldView,
    pub session_name: TextFieldView,
    pub quick_read_mode: ProjectQuickReadMode,
    /// Absent while quick read does not go by extensions.
    pub extensions: Option<ExtensionsView>,
    pub upload_directory_kind: ProjectUploadDirectoryKind,
    pub upload_directory: TextFieldView,
    pub hides_git_ignored: bool,
    pub push_notifications: bool,
    pub terminal_layout: ProjectTerminalLayout,
    pub layouts: Vec<TerminalLayoutChoice>,
    /// Absent for a project to create.
    pub availability: Option<ProjectAvailability>,
    /// The profile a project to create joins.
    pub joins_profile: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExtensionsView {
    pub names: Vec<String>,
    /// What the field that adds one holds.
    pub text: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProjectAvailability {
    Active,
    Paused,
    /// Hidden as a paused project is; only the CLI brings it back.
    Unmanaged,
}

impl From<ProjectStatus> for ProjectAvailability {
    fn from(status: ProjectStatus) -> Self {
        match status {
            ProjectStatus::Active => Self::Active,
            ProjectStatus::Paused { .. } => Self::Paused,
            ProjectStatus::Unmanaged { .. } => Self::Unmanaged,
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileDetailsView {
    pub name: TextFieldView,
    pub file_filter: ProfileFileFilter,
    pub terminal_layout: Option<TerminalLayoutId>,
    pub layouts: Vec<TerminalLayoutChoice>,
    /// Such as `4 projects`.
    pub members: String,
    /// The window shows this profile.
    pub in_use: bool,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NewProfileView {
    pub name: TextFieldView,
}

/// What the card asks over its pages.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct CatalogEditorConfirmation {
    pub title: String,
    pub messages: Vec<String>,
    /// What confirming does, for its button.
    pub verb: String,
    /// Confirming loses something.
    pub destructive: bool,
}

impl CatalogEditor {
    /// What the card shows; `None` while it is hidden.
    pub(super) fn view(&self, context: &CatalogEditorContext<'_>) -> Option<CatalogEditorView> {
        self.card.as_ref().map(|card| card.view(context))
    }
}

impl Card {
    fn view(&self, context: &CatalogEditorContext<'_>) -> CatalogEditorView {
        let mut view = CatalogEditorView {
            target: self.target().clone(),
            title: self.title(),
            page: self.page,
            load_failure: None,
            look: None,
            project: None,
            profile: None,
            new_profile: None,
            notice: self.notice.clone(),
            confirmation: self
                .confirmation
                .as_ref()
                .and_then(|confirmation| self.confirmation_view(confirmation, context)),
            unsaved: self.unsaved(),
            pending: self.is_pending(),
            hints: self.hints(),
        };
        match &self.body {
            CardBody::Unloaded { failure } => view.load_failure.clone_from(failure),
            CardBody::Project(card) => {
                view.look = Some(card.look_view());
                let mut details = project_details(&card.draft, &card.layouts, true);
                details.availability = Some(card.project.status().into());
                view.project = Some(details);
            }
            CardBody::Profile(card) => {
                view.look = Some(card.look_view(context));
                view.profile = Some(card.details_view(context));
            }
            CardBody::NewProject(card) => {
                let mut details = project_details(&card.draft, &card.layouts, card.attempted);
                details.joins_profile = profile_name(context, context.profile_id);
                view.project = Some(details);
            }
            CardBody::NewProfile(card) => view.new_profile = Some(card.view(context)),
        }
        view
    }

    fn hints(&self) -> Vec<FooterHint> {
        let hint = |keys, label: &str| FooterHint {
            keys,
            label: label.to_owned(),
        };
        let pages = || hint("Ctrl 1 2", "pages");
        let mut hints = match (&self.body, self.page) {
            (CardBody::Unloaded { .. }, _) => Vec::new(),
            (CardBody::NewProject(_), _) => vec![hint("Ctrl S", "create project")],
            (CardBody::NewProfile(_), _) => vec![hint("Ctrl S", "create profile")],
            (_, CatalogEditorPage::Look) => vec![hint("Ctrl Z", "undo"), pages()],
            (_, CatalogEditorPage::Details) => vec![hint("Ctrl S", "save"), pages()],
        };
        hints.push(hint("Esc", "close"));
        hints
    }

    fn title(&self) -> String {
        match (&self.body, self.target()) {
            (CardBody::Project(card), _) => card.project.display_name().to_string(),
            (CardBody::Profile(card), _) => card.profile.name().to_string(),
            (_, CatalogEditorTarget::Project(id)) => id.to_string(),
            (_, CatalogEditorTarget::Profile(_)) => "Profile".to_owned(),
            (_, CatalogEditorTarget::NewProject) => "New project".to_owned(),
            (_, CatalogEditorTarget::NewProfile) => "New profile".to_owned(),
        }
    }

    fn confirmation_view(
        &self,
        confirmation: &Confirmation,
        context: &CatalogEditorContext<'_>,
    ) -> Option<CatalogEditorConfirmation> {
        let title = self.title();
        Some(match (confirmation, &self.body) {
            (Confirmation::Discard(_), _) => CatalogEditorConfirmation {
                title: "Discard unsaved changes?".to_owned(),
                messages: vec![format!("The details of {title} are not saved.")],
                verb: "Discard".to_owned(),
                destructive: true,
            },
            (Confirmation::Delete, CardBody::Profile(card)) => CatalogEditorConfirmation {
                title: format!("Delete {title}?"),
                messages: card.deletion_messages(context),
                verb: "Delete profile".to_owned(),
                destructive: true,
            },
            (Confirmation::Delete, _) => CatalogEditorConfirmation {
                title: format!("Delete {title}?"),
                messages: vec![
                    "It leaves every profile, and its folder stays. Its sessions keep running; \
                     their tabs in profiles close. pwf's and gtl's settings for it go, while \
                     its task files stay."
                        .to_owned(),
                ],
                verb: "Delete project".to_owned(),
                destructive: true,
            },
            (Confirmation::UpdateWarnings { changes, warnings }, _) => {
                let (current, updated) = self.updated_metadata(changes)?;
                CatalogEditorConfirmation {
                    title: format!("Save changes to {title}?"),
                    messages: warning_messages(
                        warnings,
                        [
                            current.mux_session_name.as_ref(),
                            updated.mux_session_name.as_ref(),
                        ],
                        [
                            &current.directory.to_string(),
                            &updated.directory.to_string(),
                        ],
                    ),
                    verb: "Save changes".to_owned(),
                    destructive: false,
                }
            }
        })
    }
}

/// What an update leaves behind, with the session and directory before and after it.
fn warning_messages(
    warnings: &ProjectUpdateWarnings,
    [session, session_updated]: [&str; 2],
    [directory, directory_updated]: [&str; 2],
) -> Vec<String> {
    warnings
        .as_slice()
        .iter()
        .map(|warning| match warning {
            ProjectUpdateWarning::MuxSessionRenamed => format!(
                "Session {session} keeps running and its open tabs close. New terminals of this \
                 project use {session_updated}."
            ),
            ProjectUpdateWarning::DirectoryRenamed => format!(
                "Running sessions stay in {directory}. New terminals of this project start in \
                 {directory_updated}."
            ),
        })
        .collect()
}

impl ProjectCard {
    fn look_view(&self) -> LookView {
        let look = self.look.shown();
        let color = look.color_override.unwrap_or(self.inherited_color);
        look_view(
            look.icon.clone(),
            color,
            &self.look,
            LookChoices::Project {
                color_override: look.color_override,
                inherited_color: self.inherited_color,
                tab_title: look.tab_title,
                tab_titles: TAB_TITLES.to_vec(),
            },
        )
    }
}

fn look_view<L: super::Look>(
    icon: ProjectIcon,
    color: ProjectColor,
    saves: &LookSaves<L>,
    choices: LookChoices,
) -> LookView {
    LookView {
        icon,
        color,
        choices,
        can_undo: saves.undone().is_some(),
        saving: saves.saving(),
    }
}

impl ProfileCard {
    fn look_view(&self, context: &CatalogEditorContext<'_>) -> LookView {
        let look = *self.look.shown();
        let taken: Vec<_> = self.taken_looks(context).collect();
        let icon = ProjectIcon::try_new(look.icon().as_str().to_owned()).unwrap_or_default();
        look_view(
            icon,
            look.color().rgb().into(),
            &self.look,
            LookChoices::Profile {
                appearance: look,
                taken_icons: taken
                    .iter()
                    .filter(|taken| taken.look.color() == look.color())
                    .map(|taken| (taken.look.icon(), taken.profile_name.clone()))
                    .collect(),
                taken_colors: taken
                    .iter()
                    .filter(|taken| taken.look.icon() == look.icon())
                    .map(|taken| (taken.look.color(), taken.profile_name.clone()))
                    .collect(),
            },
        )
    }

    fn details_view(&self, context: &CatalogEditorContext<'_>) -> ProfileDetailsView {
        ProfileDetailsView {
            name: TextFieldView {
                text: self.draft.name.clone(),
                error: self.draft.changes(&self.profile, context.profiles).err(),
            },
            file_filter: self.draft.file_filter,
            terminal_layout: self.draft.terminal_layout,
            layouts: self.layouts.clone(),
            members: count_label(self.profile.projects().len(), "project"),
            in_use: context.profile_id == Some(self.profile.id()),
        }
    }

    fn deletion_messages(&self, context: &CatalogEditorContext<'_>) -> Vec<String> {
        let members = self.profile.projects().len();
        let mut messages = vec![match members {
            0 => "It holds no projects.".to_owned(),
            1 => "Its project, with the project's sessions and tabs, stays.".to_owned(),
            members => format!("Its {members} projects, with their sessions and tabs, stay."),
        }];
        let last = !context
            .profiles
            .iter()
            .any(|profile| profile.id() != self.profile.id());
        if last {
            messages.push(
                "It is the last profile, so a new one named Default takes its place with the \
                 active projects."
                    .to_owned(),
            );
        } else if context.profile_id == Some(self.profile.id()) {
            messages.push("This window moves to another profile.".to_owned());
        }
        messages
    }
}

impl NewProfileCard {
    fn view(&self, context: &CatalogEditorContext<'_>) -> NewProfileView {
        NewProfileView {
            name: TextFieldView {
                text: self.name.clone(),
                error: (self.attempted || !self.name.is_empty())
                    .then(|| validated_name(&self.name, None, context.profiles).err())
                    .flatten(),
            },
        }
    }
}

/// The details' fields, with their errors once `errors_shown`.
fn project_details(
    draft: &ProjectDraft,
    layouts: &[TerminalLayoutChoice],
    errors_shown: bool,
) -> ProjectDetailsView {
    let errors = if errors_shown {
        draft.validated().err().unwrap_or_default()
    } else {
        ProjectFieldErrors::default()
    };
    let text = draft.text();
    ProjectDetailsView {
        project_id: TextFieldView::new(&text.project_id, errors.project_id),
        display_name: TextFieldView::new(&text.display_name, errors.display_name),
        directory: TextFieldView::new(&text.directory, errors.directory),
        session_name: TextFieldView::new(&text.mux_session_name, errors.session_name),
        quick_read_mode: draft.quick_read_mode(),
        extensions: draft.takes_extensions().then(|| ExtensionsView {
            names: draft.extension_names(),
            text: draft.extension_text().to_owned(),
        }),
        upload_directory_kind: draft.upload_directory_kind(),
        upload_directory: TextFieldView::new(
            draft.upload_directory_text(),
            errors.upload_directory,
        ),
        hides_git_ignored: draft.hides_git_ignored(),
        push_notifications: draft.push_notifications_enabled(),
        terminal_layout: draft.terminal_layout(),
        layouts: layouts.to_vec(),
        availability: None,
        joins_profile: None,
    }
}

fn profile_name(
    context: &CatalogEditorContext<'_>,
    profile_id: Option<ProfileId>,
) -> Option<String> {
    context
        .profiles
        .iter()
        .find(|profile| Some(profile.id()) == profile_id)
        .map(|profile| profile.name().to_string())
}
