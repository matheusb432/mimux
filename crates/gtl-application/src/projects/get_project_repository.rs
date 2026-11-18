use gtl_models::{paths::RepositoryRoot, projects::catalogue::ProjectId};
use sqlx::SqliteConnection;

use super::catalogue::{ProjectCatalogueError, get_project};

pub struct GetProjectRepository {
    pub id: ProjectId,
}

#[cqrsy::query]
pub async fn execute(
    request: &GetProjectRepository,
    connection: &mut SqliteConnection,
) -> Result<RepositoryRoot, ProjectCatalogueError> {
    let project = get_project::execute(&request.id, connection).await?;
    project
        .metadata
        .source
        .resolve()
        .map_err(|error| ProjectCatalogueError::InvalidData(error.into()))
}
