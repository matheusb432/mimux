use gtl_models::failure::{ErrorMeta, Failure, Resource};
use gtl_wire::viewer::projects::UpdateViewerProject;
use sqlx::SqliteConnection;

use super::{
    catalogue::{ProjectCatalogueError, git_projects},
    update_project_comparison::{self, UpdateProjectComparison, UpdateProjectComparisonError},
};
use crate::ports::ProjectCatalogue;

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum UpdateViewerProjectError {
    #[error("project is no longer available")]
    #[meta(failure = Failure::Gone { resource: Resource::Project })]
    NotFound,
    #[error(transparent)]
    #[meta(transparent)]
    Catalogue(#[from] ProjectCatalogueError),
    #[error(transparent)]
    #[meta(transparent)]
    Comparison(#[from] UpdateProjectComparisonError),
}

#[cqrsy::command]
pub async fn execute(
    request: UpdateViewerProject,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<(), UpdateViewerProjectError> {
    let project = git_projects(catalogue, connection)
        .await?
        .into_iter()
        .find(|project| {
            project
                .metadata
                .source
                .resolve()
                .is_ok_and(|path| path == request.path)
        })
        .ok_or(UpdateViewerProjectError::NotFound)?;
    update_project_comparison::execute(
        UpdateProjectComparison {
            project_id: project.id,
            comparison_branch: request.comparison_branch,
            expected_comparison_branch: request.expected_comparison_branch,
        },
        connection,
    )
    .await?;
    Ok(())
}
