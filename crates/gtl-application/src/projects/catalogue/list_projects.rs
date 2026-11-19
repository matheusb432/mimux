use gtl_models::projects::catalogue::{PROJECTS_MAX, Project, ProjectStatusFilter};
use sqlx::SqliteConnection;

use super::{ProjectCatalogueError, git_projects};
use crate::ports::ProjectCatalogue;

/// Lists the git projects `filter` selects, in project-ID order.
#[cqrsy::query]
pub async fn execute(
    filter: ProjectStatusFilter,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<Vec<Project>, ProjectCatalogueError> {
    let mut projects = git_projects(catalogue, connection).await?;
    if projects.len() > usize::from(PROJECTS_MAX) {
        return Err(ProjectCatalogueError::LimitExceeded);
    }
    projects.retain(|project| filter.includes(project.status));
    Ok(projects)
}
