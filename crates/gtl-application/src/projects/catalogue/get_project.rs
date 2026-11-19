use gtl_models::projects::catalogue::{Project, ProjectId};
use sqlx::SqliteConnection;

use super::{ProjectCatalogueError, has_settings};
use crate::ports::ProjectCatalogue;

/// Gets a git project, active or paused.
#[cqrsy::query]
pub async fn execute(
    id: &ProjectId,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<Project, ProjectCatalogueError> {
    let project = catalogue
        .get_catalogue_project(id)
        .await?
        .ok_or(ProjectCatalogueError::NotFound)?;
    if !has_settings(id.as_ref(), connection).await? {
        return Err(ProjectCatalogueError::NotFound);
    }
    Ok(project)
}
