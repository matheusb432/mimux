use gtl_models::{
    paths::{ProjectName, RepositoryRoot},
    projects::catalogue::{Project, ProjectId},
};
use sqlx::SqliteConnection;

use super::catalogue::{ProjectCatalogueError, git_projects};
use crate::ports::ProjectCatalogue;

pub struct FindProjectByRepository<'a> {
    pub path: &'a RepositoryRoot,
}

/// The git project whose directory is `path`, active or paused.
#[cqrsy::query]
pub async fn execute(
    request: &FindProjectByRepository<'_>,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<Option<ProjectId>, ProjectCatalogueError> {
    Ok(project_at(request.path, catalogue, connection)
        .await?
        .map(|project| project.id))
}

pub async fn project_name(
    path: &RepositoryRoot,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<ProjectName>> {
    project_at(path, catalogue, connection)
        .await?
        .map(|project| ProjectName::try_new(project.metadata.title.to_string()))
        .transpose()
        .map_err(Into::into)
}

async fn project_at(
    path: &RepositoryRoot,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<Option<Project>, ProjectCatalogueError> {
    let Some(source) = path.as_ref().to_str() else {
        return Ok(None);
    };
    Ok(git_projects(catalogue, connection)
        .await?
        .into_iter()
        .find(|project| project.metadata.source.as_ref() == source))
}
