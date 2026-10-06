use thiserror::Error;

use super::Profile;
use crate::ProjectId;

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

    fn require_position(&self, project_id: &ProjectId) -> Result<usize, ProfileProjectsDraftError> {
        self.position(project_id)
            .ok_or_else(|| ProfileProjectsDraftError::ProjectNotFound(project_id.clone()))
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
        ProfileFileFilter, ProfileId, ProfileName, profiles::appearance::ProfileAppearance,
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
