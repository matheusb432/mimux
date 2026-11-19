use gtl_models::projects::catalogue::{
    ProjectId, ProjectMutationOutcome, ProjectOperationMode, ProjectStatus,
};
use sqlx::SqliteConnection;

use super::catalogue::{ProjectCatalogueError, get_project};
use crate::ports::{ProjectCatalogue, SetCatalogueProjectStatusError};

pub struct SetProjectStatus {
    pub id: ProjectId,
    pub status: ProjectStatus,
    pub mode: ProjectOperationMode,
}

pub struct SetProjectStatusOk {
    pub target_status: ProjectStatus,
    pub outcome: ProjectMutationOutcome,
}

/// Pauses or resumes a git project in the catalogue, so every module follows; a preview reports
/// whether applying would change it.
#[cqrsy::command]
pub async fn execute(
    request: &SetProjectStatus,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<SetProjectStatusOk, ProjectCatalogueError> {
    let project = get_project::execute(&request.id, catalogue, connection).await?;
    let outcome = match request.mode {
        ProjectOperationMode::Preview => {
            if project.status == request.status {
                ProjectMutationOutcome::Unchanged
            } else {
                ProjectMutationOutcome::Changed
            }
        }
        ProjectOperationMode::Apply => catalogue
            .set_catalogue_project_status(&request.id, request.status)
            .await
            .map_err(|error| match error {
                SetCatalogueProjectStatusError::NotFound => ProjectCatalogueError::NotFound,
                SetCatalogueProjectStatusError::Access(error) => error.into(),
            })?,
    };
    Ok(SetProjectStatusOk {
        target_status: request.status,
        outcome,
    })
}
