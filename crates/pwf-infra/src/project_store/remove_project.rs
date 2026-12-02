//! Removal goes through the catalogue, which drops the project with the tasks and git modules'
//! settings for it in one write, so mimux's own views and the git module follow.

use pwf_application::{
    ports::project_catalogue::ProjectCatalogueError, project::remove_project::RemoveProjectError,
};
use pwf_models::project::ProjectId;

use super::{SqliteProjectStore, settings_rows};

pub(super) async fn execute(
    store: &SqliteProjectStore,
    project_id: ProjectId,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), RemoveProjectError> {
    let unexpected =
        |context, source: anyhow::Error| RemoveProjectError::Unexpected { context, source };
    if settings_rows::get(&project_id, connection)
        .await
        .map_err(|error| unexpected("reading project settings", error.into()))?
        .is_none()
    {
        return Err(RemoveProjectError::ProjectNotFound { id: project_id });
    }
    store
        .catalogue
        .project_remove(&project_id)
        .await
        .map_err(|error| match error {
            ProjectCatalogueError::ProjectNotFound { id } => {
                RemoveProjectError::ProjectNotFound { id }
            }
            error => unexpected("removing the project from the catalogue", error.into()),
        })
}
