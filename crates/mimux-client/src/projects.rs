//! Project reads and edits, with validated values in and out.

use mimux_models::{
    NewProject, ProfileId, Project, ProjectAppearance, ProjectChanges, ProjectId,
    ProjectUpdateWarnings,
};
use mimux_wire::{
    decode_project_update_warnings, encode_project_update_warnings,
    pb::{self, ErrorDetail, ErrorReason},
};

use crate::{MimuxClient, RpcError, request};

impl MimuxClient {
    /// One project with every field an editor changes.
    pub async fn get_project(&self, project_id: &ProjectId) -> Result<Project, RpcError> {
        self.projects()
            .get_project(request(pb::GetProjectRequest {
                project_id: project_id.to_string(),
            }))
            .await?
            .into_inner()
            .project
            .ok_or_else(RpcError::invalid_response)?
            .try_into()
            .map_err(|_| RpcError::invalid_response())
    }

    /// Creates a project, and appends it to a profile when one is named.
    pub async fn create_project(
        &self,
        project: &NewProject,
        profile_id: Option<ProfileId>,
    ) -> Result<(), RpcError> {
        self.projects()
            .create_project(request(pb::CreateProjectRequest {
                project: Some(project.into()),
                profile_id: profile_id.map(|profile_id| *profile_id.as_ref()),
            }))
            .await?;
        Ok(())
    }

    /// Applies the selected changes, which the server refuses until their warnings are
    /// acknowledged; [`unacknowledged_project_warnings`] reads them from the refusal.
    pub async fn update_project(
        &self,
        project_id: &ProjectId,
        changes: &ProjectChanges,
        acknowledged_warnings: &ProjectUpdateWarnings,
    ) -> Result<(), RpcError> {
        self.projects()
            .update_project(request(pb::UpdateProjectRequest {
                project_id: project_id.to_string(),
                changes: Some(changes.into()),
                acknowledged_warnings: encode_project_update_warnings(acknowledged_warnings),
            }))
            .await?;
        Ok(())
    }

    pub async fn delete_project(&self, project_id: &ProjectId) -> Result<(), RpcError> {
        self.projects()
            .delete_project(request(pb::DeleteProjectRequest {
                project_id: project_id.to_string(),
            }))
            .await?;
        Ok(())
    }

    pub async fn pause_project(&self, project_id: &ProjectId) -> Result<(), RpcError> {
        self.projects()
            .pause_project(request(pb::PauseProjectRequest {
                selection: Some(pb::pause_project_request::Selection::ProjectId(
                    project_id.to_string(),
                )),
            }))
            .await?;
        Ok(())
    }

    pub async fn resume_project(&self, project_id: &ProjectId) -> Result<(), RpcError> {
        self.projects()
            .resume_project(request(pb::ResumeProjectRequest {
                selection: Some(pb::resume_project_request::Selection::ProjectId(
                    project_id.to_string(),
                )),
            }))
            .await?;
        Ok(())
    }

    /// Replaces a project's icon, color override, and tab title together.
    pub async fn set_project_appearance(
        &self,
        project_id: &ProjectId,
        appearance: &ProjectAppearance,
    ) -> Result<(), RpcError> {
        self.projects()
            .set_project_appearance(request(pb::SetProjectAppearanceRequest {
                project_id: project_id.to_string(),
                icon: appearance.icon().as_str().to_owned(),
                terminal_tab_title: pb::ProjectTerminalTabTitle::from(
                    appearance.terminal_tab_title(),
                )
                .into(),
                color_override: appearance.color_override().map(|color| color.to_string()),
            }))
            .await?;
        Ok(())
    }
}

/// The warnings an update must acknowledge, when that is why the server refused it.
#[must_use]
pub fn unacknowledged_project_warnings(detail: &ErrorDetail) -> Option<ProjectUpdateWarnings> {
    if detail.reason() != ErrorReason::ProjectUpdateWarningsUnacknowledged {
        return None;
    }
    decode_project_update_warnings(&detail.project_update_warnings, "project_update_warnings")
        .ok()
        .filter(|warnings| !warnings.is_empty())
}

#[cfg(test)]
mod tests {
    use mimux_models::ProjectUpdateWarning;

    use super::*;

    #[test]
    fn warnings_are_decoded_only_for_the_precondition_reason() {
        let refused = |reason: ErrorReason| ErrorDetail {
            reason: reason.into(),
            project_update_warnings: vec![pb::ProjectUpdateWarning::DirectoryRenamed.into()],
            ..ErrorDetail::default()
        };

        assert_eq!(
            unacknowledged_project_warnings(&refused(
                ErrorReason::ProjectUpdateWarningsUnacknowledged
            ))
            .unwrap()
            .as_slice(),
            [ProjectUpdateWarning::DirectoryRenamed]
        );
        assert_eq!(
            unacknowledged_project_warnings(&refused(ErrorReason::ProjectMetadataConflict)),
            None
        );
    }
}
