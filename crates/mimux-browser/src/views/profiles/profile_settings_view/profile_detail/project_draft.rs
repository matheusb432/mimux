use mimux_models::{Profile, ProjectId, ProjectMoveDirection};
use thiserror::Error;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(super) struct ProfileProjectsDraft {
    project_ids: Vec<ProjectId>,
}

impl ProfileProjectsDraft {
    pub(super) fn from_profile(profile: &Profile) -> Self {
        Self {
            project_ids: profile
                .projects()
                .iter()
                .map(|project| project.id().clone())
                .collect(),
        }
    }

    pub(super) fn project_ids(&self) -> &[ProjectId] {
        &self.project_ids
    }

    pub(super) fn add(
        &mut self,
        project_ids: Vec<ProjectId>,
    ) -> Result<(), ProfileProjectsDraftError> {
        let mut replacement = self.project_ids.clone();
        for project_id in project_ids {
            append_unique(&mut replacement, project_id)?;
        }
        self.project_ids = replacement;
        Ok(())
    }

    pub(super) fn remove(
        &mut self,
        project_id: &ProjectId,
    ) -> Result<(), ProfileProjectsDraftError> {
        let position = self
            .project_ids
            .iter()
            .position(|candidate| candidate == project_id)
            .ok_or_else(|| ProfileProjectsDraftError::ProjectNotFound(project_id.clone()))?;
        self.project_ids.remove(position);
        Ok(())
    }

    pub(super) fn move_project(
        &mut self,
        project_id: &ProjectId,
        direction: ProjectMoveDirection,
    ) -> Result<(), ProfileProjectsDraftError> {
        let position = self
            .project_ids
            .iter()
            .position(|candidate| candidate == project_id)
            .ok_or_else(|| ProfileProjectsDraftError::ProjectNotFound(project_id.clone()))?;
        let destination = match direction {
            ProjectMoveDirection::Up => position.checked_sub(1),
            ProjectMoveDirection::Down => position
                .checked_add(1)
                .filter(|destination| *destination < self.project_ids.len()),
        }
        .ok_or(ProfileProjectsDraftError::CollectionBoundary)?;
        self.project_ids.swap(position, destination);
        Ok(())
    }
}

fn append_unique(
    project_ids: &mut Vec<ProjectId>,
    project_id: ProjectId,
) -> Result<(), ProfileProjectsDraftError> {
    if project_ids.contains(&project_id) {
        return Err(ProfileProjectsDraftError::DuplicateProject(project_id));
    }
    project_ids.push(project_id);
    Ok(())
}

#[derive(Debug, Error)]
pub(super) enum ProfileProjectsDraftError {
    #[error("profile projects are not loaded")]
    NotLoaded,
    #[error("duplicate project in profile draft: {0}")]
    DuplicateProject(ProjectId),
    #[error("project not found in profile draft: {0}")]
    ProjectNotFound(ProjectId),
    #[error("project is already at the collection boundary")]
    CollectionBoundary,
}

#[cfg(test)]
mod tests {
    use mimux_models::{ProfileFileFilter, ProfileId, ProfileName};

    use super::*;

    fn project_id(value: &str) -> ProjectId {
        ProjectId::try_new(value).unwrap()
    }

    fn draft() -> ProfileProjectsDraft {
        let profile = Profile::try_new(
            ProfileId::try_new(1).unwrap(),
            ProfileName::try_new("work").unwrap(),
            [project_id("ONE"), project_id("TWO")],
            ProfileFileFilter::ProfileProjects,
            mimux_models::profiles::appearance::ProfileAppearance::try_new(
                "folder-git-2",
                "#f47700",
            )
            .unwrap(),
        )
        .unwrap();
        ProfileProjectsDraft::from_profile(&profile)
    }

    #[test]
    fn project_changes_remain_in_the_ordered_draft() {
        let mut draft = draft();

        draft.add(vec![project_id("TRI")]).unwrap();
        draft
            .move_project(&project_id("TRI"), ProjectMoveDirection::Up)
            .unwrap();
        draft.remove(&project_id("ONE")).unwrap();

        assert_eq!(draft.project_ids(), [project_id("TRI"), project_id("TWO")]);
    }

    #[test]
    fn duplicate_additions_leave_the_draft_unchanged() {
        let mut draft = draft();
        let before = draft.clone();

        assert!(matches!(
            draft.add(vec![project_id("TRI"), project_id("ONE")]),
            Err(ProfileProjectsDraftError::DuplicateProject(project_id))
                if project_id.as_ref() == "ONE"
        ));
        assert_eq!(draft, before);
    }
}
