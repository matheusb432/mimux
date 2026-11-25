//! The Profiles page and a profile's project editor, which saves the members it edits against the
//! members it read, with the palette commands that open, edit, and save it.

use mimux_models::{
    PROFILE_PROJECTS_MAX, Profile, ProfileId, Project, ProjectId,
    profiles::{ProfileProjectMembership, ProfileProjectsDraft, ProfileProjectsDraftError},
};

use super::{
    Highlighted, Notice, Page, Palette, PaletteContext, PaletteEffect, PalettePage,
    PaletteRequestKind, PaletteRow, PaletteSection, ProfileProjects, ProfileProjectsUpdate,
    RowAction, RowIcon, RowKey,
    requests::PendingKind,
    session_rows::{command_row, command_title},
};
use crate::window_shell::{catalog_editor::CatalogEditorTarget, profile_selector::count_label};

pub(super) const NEW_PROFILE_TITLE: &str = "New profile…";
pub(super) const NEW_PROJECT_TITLE: &str = "New project…";

pub(super) struct ProjectsPage {
    pub profile_id: ProfileId,
    /// Absent until the profile and projects load.
    pub editor: Option<ProjectsEditor>,
}

/// One profile's membership draft, compared against the membership it was loaded with.
pub(super) struct ProjectsEditor {
    profile: Profile,
    projects: Vec<Project>,
    saved: ProfileProjectsDraft,
    draft: ProfileProjectsDraft,
}

impl ProjectsEditor {
    pub(super) fn new(loaded: ProfileProjects) -> Self {
        let saved = ProfileProjectsDraft::from_profile(&loaded.profile);
        Self {
            draft: saved.clone(),
            saved,
            profile: loaded.profile,
            projects: loaded.projects,
        }
    }

    /// Follows the server's membership; a changed draft keeps its changes and saves over it.
    pub(super) fn reload(&mut self, loaded: ProfileProjects) {
        let saved = ProfileProjectsDraft::from_profile(&loaded.profile);
        if !self.dirty() {
            self.draft = saved.clone();
        }
        self.saved = saved;
        self.profile = loaded.profile;
        self.projects = loaded.projects;
    }

    pub(super) fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    pub(super) const fn profile(&self) -> &Profile {
        &self.profile
    }

    /// Adds the project to the members or removes it.
    pub(super) fn toggle(
        &mut self,
        project_id: &ProjectId,
    ) -> Result<(), ProfileProjectsDraftError> {
        if self.draft.position(project_id).is_some() {
            self.draft.remove(project_id)
        } else {
            self.draft.add(project_id.clone())
        }
    }

    /// Moves a member one place; the ends of the members stay put.
    pub(super) fn move_member(&mut self, project_id: &ProjectId, toward_start: bool) {
        let Some(position) = self.draft.position(project_id) else {
            return;
        };
        let destination = if toward_start {
            position.checked_sub(1)
        } else {
            position.checked_add(1)
        };
        if let Some(destination) = destination {
            // A destination past the last member leaves the members as they are.
            let _ = self.draft.move_to(project_id, destination);
        }
    }

    /// The change to save; `None` when the draft matches the members it read.
    pub(super) fn update(&self) -> Option<ProfileProjectsUpdate> {
        self.dirty().then(|| ProfileProjectsUpdate {
            profile_id: self.profile.id(),
            project_ids: self.draft.project_ids().to_vec(),
            observed: self.saved.project_ids().to_vec(),
        })
    }

    /// The members in order, then active projects outside the profile, narrowed by `filter`.
    pub(super) fn rows(&self, filter: &str) -> Vec<PaletteRow> {
        self.draft
            .choices(&self.projects, filter)
            .into_iter()
            .map(|choice| {
                let member = matches!(choice.membership, ProfileProjectMembership::Member { .. });
                PaletteRow {
                    key: RowKey::Project(choice.project_id.clone()),
                    section: if member {
                        PaletteSection::Members
                    } else {
                        PaletteSection::Available
                    },
                    icon: choice.project.map_or(RowIcon::MissingProject, |project| {
                        RowIcon::Project {
                            icon: project.appearance().icon().clone(),
                            color: project.appearance().color(),
                        }
                    }),
                    title: Highlighted::plain(choice.project.map_or_else(
                        || choice.project_id.to_string(),
                        |project| project.display_name().to_string(),
                    )),
                    program: None,
                    detail: Highlighted::plain(choice.project.map_or_else(
                        || "Missing from the project list".to_owned(),
                        |project| format!("{} · {}", choice.project_id, project.path()),
                    )),
                    host: None,
                    verb: if member { "Remove" } else { "Add" }.to_owned(),
                    dimmed: !member,
                    tab: None,
                    action: RowAction::ToggleProject(choice.project_id.clone()),
                    project: None,
                    killable: false,
                    offer_hosts: Vec::new(),
                }
            })
            .collect()
    }
}

/// Every profile whose name contains `filter`, marking the one in use.
pub(super) fn profile_rows(context: &PaletteContext<'_>, filter: &str) -> Vec<PaletteRow> {
    let Some(catalog) = context.catalog else {
        return Vec::new();
    };
    let filter = filter.trim().to_lowercase();
    catalog
        .profiles
        .iter()
        .filter(|profile| profile.name().as_str().to_lowercase().contains(&filter))
        .map(|profile| {
            let current = Some(profile.id()) == context.profile_id;
            PaletteRow {
                key: RowKey::Profile(profile.id()),
                section: PaletteSection::Profiles,
                icon: RowIcon::Profile(profile.appearance()),
                title: Highlighted::plain(profile.name().to_string()),
                program: None,
                detail: Highlighted::plain(format!(
                    "{}{}",
                    count_label(profile.projects().len(), "project"),
                    if current { ", in use" } else { "" }
                )),
                host: None,
                verb: if current { "In use" } else { "Use profile" }.to_owned(),
                dimmed: false,
                tab: None,
                project: None,
                action: if current {
                    RowAction::CurrentProfile
                } else {
                    RowAction::UseProfile(profile.id())
                },
                killable: false,
                offer_hosts: Vec::new(),
            }
        })
        .collect()
}

/// The row that creates a profile, which follows `listed` as the Settings row follows sessions.
pub(super) fn new_profile_row(filter: &str, listed: &[PaletteRow]) -> Option<PaletteRow> {
    Some(command_row(
        RowKey::NewProfile,
        RowIcon::Create,
        command_title(NEW_PROFILE_TITLE, filter, listed)?,
        "Groups the projects you use together",
        "Create",
        RowAction::Create(CatalogEditorTarget::NewProfile),
    ))
}

/// The row that creates a project in the profile the window shows, which follows `listed` as the
/// Settings row follows sessions.
pub(super) fn new_project_row(filter: &str, listed: &[PaletteRow]) -> Option<PaletteRow> {
    Some(command_row(
        RowKey::NewProject,
        RowIcon::Create,
        command_title(NEW_PROJECT_TITLE, filter, listed)?,
        "Adds a folder to this profile",
        "Create",
        RowAction::Create(CatalogEditorTarget::NewProject),
    ))
}

pub(super) fn profile_name(context: &PaletteContext<'_>, profile_id: ProfileId) -> Option<String> {
    context
        .catalog?
        .profiles
        .iter()
        .find(|profile| profile.id() == profile_id)
        .map(|profile| profile.name().to_string())
}

impl Palette {
    pub(super) fn edit_projects(&mut self, rows: &[PaletteRow]) -> Option<PaletteEffect> {
        let row = self
            .selected_index(rows)
            .and_then(|index| rows.get(index))?;
        let RowKey::Profile(profile_id) = row.key else {
            return None;
        };
        self.show_page(PalettePage::Projects(profile_id))
    }

    /// Opens the card for the selected row's profile or project.
    pub(super) fn edit_row(&mut self, rows: &[PaletteRow]) -> Option<PaletteEffect> {
        let target = self
            .selected_index(rows)
            .and_then(|index| rows.get(index))?
            .edit_target()?;
        self.edit_catalog(target)
    }

    /// Opens the card for `target` in the palette's place, unless project changes wait to be
    /// saved.
    pub(super) fn edit_catalog(&mut self, target: CatalogEditorTarget) -> Option<PaletteEffect> {
        (!self.refuse_unsaved_projects()).then_some(PaletteEffect::EditCatalog(target))
    }

    /// Whether the project editor holds unsaved changes, which the notice then asks to settle.
    pub(in crate::window_shell) fn refuse_unsaved_projects(&mut self) -> bool {
        let unsaved = self.editor_mut().is_some_and(|editor| editor.dirty());
        if unsaved {
            self.notice = Some(Notice::Hint(
                "Save the project changes with Ctrl+S, or press Esc to discard them.".to_owned(),
            ));
        }
        unsaved
    }

    fn editor_mut(&mut self) -> Option<&mut ProjectsEditor> {
        match &mut self.page {
            Page::Projects(page) => page.editor.as_mut(),
            Page::Sessions | Page::Profiles | Page::Hosts => None,
        }
    }

    pub(super) fn toggle_project(&mut self, project_id: &ProjectId) {
        let Some(editor) = self.editor_mut() else {
            return;
        };
        match editor.toggle(project_id) {
            Ok(()) => {}
            Err(ProfileProjectsDraftError::CapacityReached) => {
                self.notice = Some(Notice::Hint(format!(
                    "A profile holds at most {PROFILE_PROJECTS_MAX} projects."
                )));
            }
            Err(error) => self.notice = Some(Notice::Failure(error.to_string())),
        }
    }

    pub(super) fn move_project(&mut self, toward_start: bool) {
        let Some(RowKey::Project(project_id)) = self.selected.clone() else {
            return;
        };
        if let Some(editor) = self.editor_mut() {
            editor.move_member(&project_id, toward_start);
        }
    }

    pub(super) fn save_projects(&mut self) -> Option<PaletteEffect> {
        let editor = self.editor_mut()?;
        let Some(update) = editor.update() else {
            self.notice = Some(Notice::Hint("No project changes to save.".to_owned()));
            return None;
        };
        let subject = editor.profile().name().to_string();
        self.request(
            PendingKind::SaveProjects,
            subject,
            PaletteRequestKind::SaveProfileProjects(update),
        )
    }
}
