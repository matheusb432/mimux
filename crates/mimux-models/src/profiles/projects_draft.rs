use thiserror::Error;

use super::Profile;
use crate::{Project, ProjectId};

pub const PROFILE_PROJECTS_MAX: usize = 30;

/// An unsaved, ordered profile membership whose projects stay distinct and within the limit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ProfileProjectsDraft {
    project_ids: Vec<ProjectId>,
}

impl ProfileProjectsDraft {
    #[must_use]
    pub fn from_profile(profile: &Profile) -> Self {
        Self {
            project_ids: profile
                .projects()
                .iter()
                .map(|project| project.id().clone())
                .collect(),
        }
    }

    #[must_use]
    pub fn project_ids(&self) -> &[ProjectId] {
        &self.project_ids
    }

    #[must_use]
    pub fn position(&self, project_id: &ProjectId) -> Option<usize> {
        self.project_ids
            .iter()
            .position(|candidate| candidate == project_id)
    }

    #[must_use]
    pub fn can_add(&self) -> bool {
        self.project_ids.len() < PROFILE_PROJECTS_MAX
    }

    pub fn add(&mut self, project_id: ProjectId) -> Result<(), ProfileProjectsDraftError> {
        if self.project_ids.contains(&project_id) {
            return Err(ProfileProjectsDraftError::DuplicateProject(project_id));
        }
        if !self.can_add() {
            return Err(ProfileProjectsDraftError::CapacityReached);
        }
        self.project_ids.push(project_id);
        Ok(())
    }

    pub fn remove(&mut self, project_id: &ProjectId) -> Result<(), ProfileProjectsDraftError> {
        let position = self.require_position(project_id)?;
        self.project_ids.remove(position);
        Ok(())
    }

    pub fn move_to_start(
        &mut self,
        project_id: &ProjectId,
    ) -> Result<(), ProfileProjectsDraftError> {
        self.move_to(project_id, 0)
    }

    pub fn move_to_end(&mut self, project_id: &ProjectId) -> Result<(), ProfileProjectsDraftError> {
        let destination = self.project_ids.len().saturating_sub(1);
        self.move_to(project_id, destination)
    }

    pub fn move_to(
        &mut self,
        project_id: &ProjectId,
        destination: usize,
    ) -> Result<(), ProfileProjectsDraftError> {
        let source = self.require_position(project_id)?;
        if destination >= self.project_ids.len() {
            return Err(ProfileProjectsDraftError::CollectionBoundary);
        }
        if source == destination {
            return Ok(());
        }
        let project_id = self.project_ids.remove(source);
        self.project_ids.insert(destination, project_id);
        Ok(())
    }

    /// Lists the draft's members in order, then active projects outside it, narrowed by `filter`,
    /// which matches project names, IDs, and paths regardless of case.
    #[must_use]
    pub fn choices<'a>(
        &'a self,
        projects: &'a [Project],
        filter: &str,
    ) -> Vec<ProfileProjectChoice<'a>> {
        let filter = filter.trim().to_lowercase();
        let members = self
            .project_ids
            .iter()
            .enumerate()
            .map(|(position, project_id)| ProfileProjectChoice {
                project_id,
                project: projects.iter().find(|project| project.id() == project_id),
                membership: ProfileProjectMembership::Member { position },
            });
        let available = projects
            .iter()
            .filter(|project| project.is_active() && !self.project_ids.contains(project.id()))
            .map(|project| ProfileProjectChoice {
                project_id: project.id(),
                project: Some(project),
                membership: ProfileProjectMembership::Available,
            });
        members
            .chain(available)
            .filter(|choice| choice.matches(&filter))
            .collect()
    }

    fn require_position(&self, project_id: &ProjectId) -> Result<usize, ProfileProjectsDraftError> {
        self.position(project_id)
            .ok_or_else(|| ProfileProjectsDraftError::ProjectNotFound(project_id.clone()))
    }
}

/// Whether a listed project belongs to the draft.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ProfileProjectMembership {
    /// A member at `position` in the whole draft, which a filter does not renumber.
    Member {
        position: usize,
    },
    Available,
}

/// A project the membership editor lists.
#[derive(Clone, Copy, Debug)]
pub struct ProfileProjectChoice<'a> {
    pub project_id: &'a ProjectId,
    /// Absent when a member project is missing from the project list.
    pub project: Option<&'a Project>,
    pub membership: ProfileProjectMembership,
}

impl ProfileProjectChoice<'_> {
    fn matches(&self, filter_lowercase: &str) -> bool {
        filter_lowercase.is_empty()
            || self
                .project_id
                .as_ref()
                .to_lowercase()
                .contains(filter_lowercase)
            || self.project.is_some_and(|project| {
                project
                    .display_name()
                    .as_ref()
                    .to_lowercase()
                    .contains(filter_lowercase)
                    || project
                        .path()
                        .to_string()
                        .to_lowercase()
                        .contains(filter_lowercase)
            })
    }
}

#[derive(Debug, Error)]
pub enum ProfileProjectsDraftError {
    #[error("duplicate project in profile draft: {0}")]
    DuplicateProject(ProjectId),
    #[error("project not found in profile draft: {0}")]
    ProjectNotFound(ProjectId),
    #[error("project is outside the profile project collection")]
    CollectionBoundary,
    #[error("profile project capacity reached")]
    CapacityReached,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        ProfileFileFilter, ProfileId, ProfileName, ProjectColor, ProjectMuxSessionName,
        ProjectName, ProjectPath, ProjectStatus, profiles::appearance::ProfileAppearance,
    };

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value.to_owned()).unwrap()
    }

    fn draft() -> ProfileProjectsDraft {
        let profile = Profile::try_new(
            ProfileId::try_new(1).unwrap(),
            ProfileName::try_new("work".to_owned()).unwrap(),
            [project_id("ONE"), project_id("TWO"), project_id("TRI")],
            ProfileFileFilter::ProfileProjects,
            ProfileAppearance::try_new("folder-git-2", "#f47700").unwrap(),
        )
        .unwrap();
        ProfileProjectsDraft::from_profile(&profile)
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

    #[test]
    fn choices_list_members_in_order_then_active_projects_outside_the_draft() {
        let draft = draft();
        let projects = [
            project("TWO", "Second", ProjectStatus::Active),
            project("ONE", "First", ProjectStatus::Active),
            project("WEB", "Website", ProjectStatus::Active),
            project("OFF", "Archive", ProjectStatus::Paused),
        ];
        let listed = |filter: &str| {
            draft
                .choices(&projects, filter)
                .into_iter()
                .map(|choice| {
                    (
                        choice.project_id.to_string(),
                        choice.project.is_some(),
                        choice.membership,
                    )
                })
                .collect::<Vec<_>>()
        };
        let member = |position| ProfileProjectMembership::Member { position };

        assert_eq!(
            listed(""),
            [
                ("ONE".to_owned(), true, member(0)),
                ("TWO".to_owned(), true, member(1)),
                ("TRI".to_owned(), false, member(2)),
                ("WEB".to_owned(), true, ProfileProjectMembership::Available),
            ]
        );
        assert_eq!(listed("SEC"), [("TWO".to_owned(), true, member(1))]);
        assert_eq!(
            listed("work/w"),
            [("WEB".to_owned(), true, ProfileProjectMembership::Available)]
        );
        assert_eq!(listed("tri"), [("TRI".to_owned(), false, member(2))]);
        assert_eq!(listed("archive"), []);
    }

    #[test]
    fn project_changes_remain_in_the_ordered_draft() {
        let mut draft = draft();

        draft.move_to_start(&project_id("TRI")).unwrap();
        draft.move_to_end(&project_id("ONE")).unwrap();
        draft.remove(&project_id("TWO")).unwrap();

        assert_eq!(draft.project_ids(), [project_id("TRI"), project_id("ONE")]);
    }

    #[test]
    fn drag_destinations_move_to_the_requested_final_index() {
        let mut draft = draft();

        draft.move_to(&project_id("ONE"), 2).unwrap();
        assert_eq!(
            draft.project_ids(),
            [project_id("TWO"), project_id("TRI"), project_id("ONE")]
        );

        draft.move_to(&project_id("ONE"), 1).unwrap();
        assert_eq!(
            draft.project_ids(),
            [project_id("TWO"), project_id("ONE"), project_id("TRI")]
        );
    }

    #[test]
    fn duplicate_additions_leave_the_draft_unchanged() {
        let mut draft = draft();
        let before = draft.clone();

        assert!(matches!(
            draft.add(project_id("ONE")),
            Err(ProfileProjectsDraftError::DuplicateProject(project_id))
                if project_id.as_ref() == "ONE"
        ));
        assert_eq!(draft, before);
    }

    #[test]
    fn additions_stop_at_capacity_without_blocking_removal() {
        let mut draft = draft();
        for index in draft.project_ids().len()..PROFILE_PROJECTS_MAX {
            let index = u8::try_from(index).unwrap();
            let first = char::from(b'A' + index / 26);
            let second = char::from(b'A' + index % 26);
            draft.add(project_id(&format!("P{first}{second}"))).unwrap();
        }

        assert!(!draft.can_add());
        assert!(matches!(
            draft.add(project_id("OVER")),
            Err(ProfileProjectsDraftError::CapacityReached)
        ));
        draft.remove(&project_id("ONE")).unwrap();
        draft.add(project_id("OVER")).unwrap();
        assert_eq!(draft.project_ids().len(), PROFILE_PROJECTS_MAX);
    }
}
