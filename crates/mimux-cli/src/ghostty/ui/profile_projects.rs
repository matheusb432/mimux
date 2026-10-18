use mimux_client::{MimuxClient, request};
use mimux_models::{
    Profile, ProfileId, ProfileProjectsDraft, ProfileProjectsDraftError, Project, ProjectColor,
    ProjectId,
};
use mimux_wire::pb;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Membership {
    InProfile,
    Available,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ProjectEntry {
    pub project_id: ProjectId,
    pub display_name: String,
    /// Absent when a member project is missing from the project list.
    pub path: Option<String>,
    pub color: Option<ProjectColor>,
    pub membership: Membership,
    /// The member's place in the whole draft, which the filter does not renumber.
    pub position: Option<usize>,
}

/// One profile's membership draft, compared against the membership it was loaded with.
#[derive(Clone)]
pub(super) struct ProfileProjectsEditor {
    profile: Profile,
    projects: Vec<Project>,
    saved: ProfileProjectsDraft,
    draft: ProfileProjectsDraft,
    filter: String,
    selected_row: usize,
    pub(super) scroll_offset: usize,
}

impl ProfileProjectsEditor {
    pub(super) fn new(profile: Profile, projects: Vec<Project>) -> Self {
        let saved = ProfileProjectsDraft::from_profile(&profile);
        Self {
            draft: saved.clone(),
            saved,
            profile,
            projects,
            filter: String::new(),
            selected_row: 0,
            scroll_offset: 0,
        }
    }

    pub(super) async fn load(client: &MimuxClient, profile_id: ProfileId) -> anyhow::Result<Self> {
        let (profile, projects) = read(client, profile_id).await?;
        Ok(Self::new(profile, projects))
    }

    /// Follows the server's membership; a dirty draft keeps its changes and saves over it.
    pub(super) async fn reload(&mut self, client: &MimuxClient) -> anyhow::Result<()> {
        let (profile, projects) = read(client, self.profile.id()).await?;
        let saved = ProfileProjectsDraft::from_profile(&profile);
        if !self.dirty() {
            self.draft = saved.clone();
        }
        self.saved = saved;
        self.profile = profile;
        self.projects = projects;
        self.select_row(self.selected_row);
        Ok(())
    }

    /// Sends the draft with the membership it replaces; true when there was a change to save.
    pub(super) async fn save(&mut self, client: &MimuxClient) -> anyhow::Result<bool> {
        let Some(update) = self.update_request() else {
            return Ok(false);
        };
        client
            .profiles()
            .update_profile(request(update))
            .await
            .map_err(|status| crate::rpc::error(&status))?;
        self.saved = self.draft.clone();
        Ok(true)
    }

    pub(super) fn reconcile(&mut self, updated: Self) {
        self.profile = updated.profile;
        self.projects = updated.projects;
        self.saved = updated.saved;
        self.draft = updated.draft;
        self.select_row(self.selected_row);
    }

    pub(super) const fn profile(&self) -> &Profile {
        &self.profile
    }

    pub(super) fn dirty(&self) -> bool {
        self.draft != self.saved
    }

    pub(super) fn member_count(&self) -> usize {
        self.draft.project_ids().len()
    }

    pub(super) fn filter(&self) -> &str {
        &self.filter
    }

    /// Selects the first match, or keeps the selected project when the filter is cleared.
    pub(super) fn set_filter(&mut self, filter: String) {
        let kept = filter.is_empty().then(|| self.selected_entry()).flatten();
        self.filter = filter;
        self.selected_row = 0;
        self.scroll_offset = 0;
        if let Some(entry) = kept {
            self.follow(&entry.project_id);
        }
    }

    /// The draft's members in order, then active projects outside it, both narrowed by the filter.
    pub(super) fn entries(&self) -> Vec<ProjectEntry> {
        project_entries(&self.projects, self.draft.project_ids(), &self.filter)
    }

    pub(super) fn entry_count_unfiltered(&self) -> usize {
        project_entries(&self.projects, self.draft.project_ids(), "").len()
    }

    pub(super) const fn selected_row(&self) -> usize {
        self.selected_row
    }

    pub(super) fn selected_entry(&self) -> Option<ProjectEntry> {
        self.entries().into_iter().nth(self.selected_row)
    }

    pub(super) fn select_row(&mut self, row: usize) {
        let last = self.entries().len().saturating_sub(1);
        self.selected_row = row.min(last);
    }

    /// Adds the selected project or removes it, keeping it selected in its new list.
    pub(super) fn toggle_selected(&mut self) -> Result<(), ProfileProjectsDraftError> {
        let Some(entry) = self.selected_entry() else {
            return Ok(());
        };
        match entry.membership {
            Membership::InProfile => self.draft.remove(&entry.project_id)?,
            Membership::Available => self.draft.add(entry.project_id.clone())?,
        }
        self.follow(&entry.project_id);
        Ok(())
    }

    /// Moves the selected member one place; other rows and the ends of the draft stay put.
    pub(super) fn move_selected(&mut self, toward_start: bool) {
        let Some(entry) = self.selected_entry() else {
            return;
        };
        let Some(position) = entry.position else {
            return;
        };
        let destination = if toward_start {
            position.checked_sub(1)
        } else {
            position.checked_add(1)
        };
        if let Some(destination) = destination
            && self.draft.move_to(&entry.project_id, destination).is_ok()
        {
            self.follow(&entry.project_id);
        }
    }

    fn follow(&mut self, project_id: &ProjectId) {
        if let Some(row) = self
            .entries()
            .iter()
            .position(|entry| &entry.project_id == project_id)
        {
            self.selected_row = row;
        } else {
            self.select_row(self.selected_row);
        }
    }

    fn update_request(&self) -> Option<pb::UpdateProfileRequest> {
        if !self.dirty() {
            return None;
        }
        let ids = |draft: &ProfileProjectsDraft| pb::ProfileProjectIds {
            project_ids: draft
                .project_ids()
                .iter()
                .map(ToString::to_string)
                .collect(),
        };
        let mut update = pb::UpdateProfileRequest {
            profile_id: *self.profile.id().as_ref(),
            changes: Some(pb::ProfileChanges {
                projects: Some(ids(&self.draft)),
            }),
            preconditions: Some(pb::ProfilePreconditions {
                projects: Some(ids(&self.saved)),
            }),
            ..pb::UpdateProfileRequest::default()
        };
        update
            .update_mask
            .get_or_insert_default()
            .paths
            .push("projects".to_owned());
        Some(update)
    }
}

async fn read(
    client: &MimuxClient,
    profile_id: ProfileId,
) -> anyhow::Result<(Profile, Vec<Project>)> {
    let mut profiles_client = client.profiles();
    let mut projects_client = client.projects();
    let (profile, projects) = tokio::try_join!(
        profiles_client.get_profile(request(pb::GetProfileRequest {
            profile_id: *profile_id.as_ref(),
        })),
        projects_client.list_projects(request(pb::ListProjectsRequest {})),
    )
    .map_err(|status| crate::rpc::error(&status))?;
    let profile = profile
        .into_inner()
        .profile
        .ok_or_else(|| anyhow::anyhow!("profile {profile_id} no longer exists"))?;
    let projects = projects
        .into_inner()
        .projects
        .into_iter()
        .map(Project::try_from)
        .collect::<Result<_, _>>()?;
    Ok((Profile::try_from(profile)?, projects))
}

fn project_entries(
    projects: &[Project],
    member_ids: &[ProjectId],
    filter: &str,
) -> Vec<ProjectEntry> {
    let filter = filter.trim().to_lowercase();
    let members = member_ids.iter().enumerate().map(|(position, project_id)| {
        projects
            .iter()
            .find(|project| project.id() == project_id)
            .map_or_else(
                || ProjectEntry {
                    project_id: project_id.clone(),
                    display_name: project_id.to_string(),
                    path: None,
                    color: None,
                    membership: Membership::InProfile,
                    position: Some(position),
                },
                |project| entry(project, Membership::InProfile, Some(position)),
            )
    });
    let available = projects
        .iter()
        .filter(|project| project.is_active() && !member_ids.contains(project.id()))
        .map(|project| entry(project, Membership::Available, None));
    members
        .chain(available)
        .filter(|entry| matches_filter(entry, &filter))
        .collect()
}

fn entry(project: &Project, membership: Membership, position: Option<usize>) -> ProjectEntry {
    ProjectEntry {
        project_id: project.id().clone(),
        display_name: project.display_name().to_string(),
        path: Some(project.path().to_string()),
        color: Some(project.appearance().color()),
        membership,
        position,
    }
}

fn matches_filter(entry: &ProjectEntry, filter_lowercase: &str) -> bool {
    filter_lowercase.is_empty()
        || entry.display_name.to_lowercase().contains(filter_lowercase)
        || entry
            .project_id
            .as_ref()
            .to_lowercase()
            .contains(filter_lowercase)
        || entry
            .path
            .as_ref()
            .is_some_and(|path| path.to_lowercase().contains(filter_lowercase))
}

#[cfg(test)]
pub(super) mod tests {
    use mimux_models::{
        ProfileFileFilter, ProfileName, ProjectMuxSessionName, ProjectName, ProjectPath,
        ProjectStatus, profiles::appearance::ProfileAppearance,
    };

    use super::*;

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    fn project(id: &str, name: &str, status: ProjectStatus) -> Project {
        Project::new(
            project_id(id),
            ProjectName::try_new(name.to_owned()).unwrap(),
            ProjectMuxSessionName::try_new(id.to_lowercase()).unwrap(),
            ProjectPath::try_new(format!("/work/{}", id.to_lowercase()).into()).unwrap(),
            Some(ProjectColor::default()),
            status,
        )
    }

    pub(in crate::ghostty::ui) fn editor() -> ProfileProjectsEditor {
        let profile = Profile::try_new(
            ProfileId::try_new(1).unwrap(),
            ProfileName::try_new("Work".to_owned()).unwrap(),
            [project_id("NTS"), project_id("GTW"), project_id("OLD")],
            ProfileFileFilter::ProfileProjects,
            ProfileAppearance::try_new("folder-git-2", "#f47700").unwrap(),
        )
        .unwrap();
        ProfileProjectsEditor::new(
            profile,
            vec![
                project("GTW", "Gateway", ProjectStatus::Active),
                project("NTS", "Notes", ProjectStatus::Active),
                project("WEB", "Website", ProjectStatus::Active),
                project("OFF", "Archive", ProjectStatus::Paused),
            ],
        )
    }

    fn rows(editor: &ProfileProjectsEditor) -> Vec<(&'static str, String)> {
        editor
            .entries()
            .into_iter()
            .map(|entry| {
                let membership = match entry.membership {
                    Membership::InProfile => "in",
                    Membership::Available => "available",
                };
                (membership, entry.project_id.to_string())
            })
            .collect()
    }

    fn position(editor: &ProfileProjectsEditor, id: &str) -> Option<usize> {
        editor
            .entries()
            .into_iter()
            .find(|entry| entry.project_id.as_ref() == id)
            .and_then(|entry| entry.position)
    }

    #[test]
    fn members_keep_profile_order_before_active_projects_outside_it() {
        let editor = editor();

        assert_eq!(
            rows(&editor),
            [
                ("in", "NTS".to_owned()),
                ("in", "GTW".to_owned()),
                ("in", "OLD".to_owned()),
                ("available", "WEB".to_owned()),
            ]
        );
        assert_eq!(editor.entries()[2].display_name, "OLD");
        assert_eq!(editor.entries()[2].path, None);
    }

    #[test]
    fn the_filter_matches_names_identifiers_and_paths_without_case() {
        let mut editor = editor();
        for (filter, expected) in [("gate", "GTW"), ("web", "WEB"), ("WORK/NT", "NTS")] {
            editor.set_filter(filter.to_owned());
            assert_eq!(
                rows(&editor),
                [(
                    if expected == "WEB" { "available" } else { "in" },
                    expected.to_owned()
                )]
            );
        }
        editor.set_filter("nothing".to_owned());
        assert_eq!(editor.entries(), Vec::<ProjectEntry>::new());
    }

    #[test]
    fn toggling_and_moving_keep_the_project_selected() {
        let mut editor = editor();
        editor.select_row(3);
        editor.toggle_selected().unwrap();
        assert_eq!(
            editor.selected_entry().unwrap().project_id,
            project_id("WEB")
        );
        assert_eq!(
            editor.selected_entry().unwrap().membership,
            Membership::InProfile
        );

        editor.move_selected(true);
        editor.move_selected(true);
        assert_eq!(position(&editor, "WEB"), Some(1));
        assert_eq!(editor.selected_row(), 1);

        editor.select_row(0);
        editor.move_selected(true);
        assert_eq!(position(&editor, "NTS"), Some(0));

        editor.select_row(2);
        editor.toggle_selected().unwrap();
        assert_eq!(
            editor.selected_entry().unwrap().project_id,
            project_id("GTW")
        );
        assert_eq!(
            editor.selected_entry().unwrap().membership,
            Membership::Available
        );
        editor.move_selected(true);
        assert_eq!(
            editor.selected_entry().unwrap().project_id,
            project_id("GTW")
        );
    }

    #[test]
    fn the_update_replaces_membership_against_the_loaded_order() {
        let mut editor = editor();
        assert_eq!(editor.update_request(), None);

        editor.select_row(1);
        editor.move_selected(true);
        assert!(editor.dirty());
        let update = editor.update_request().unwrap();

        assert_eq!(update.profile_id, 1);
        assert_eq!(update.update_mask.unwrap().paths, ["projects"]);
        assert_eq!(
            update.changes.unwrap().projects.unwrap().project_ids,
            ["GTW", "NTS", "OLD"]
        );
        assert_eq!(
            update.preconditions.unwrap().projects.unwrap().project_ids,
            ["NTS", "GTW", "OLD"]
        );
    }
}
