//! Which of core's projects the git module manages, for the host's own operations.

use gtl_application::projects::{catalogue::ProjectCatalogueError, get_project_settings};
use gtl_infra::app_state::SqliteAppState;
use gtl_models::projects::catalogue::ProjectId;

/// Answers whether the module manages a project: core's projects with the module's settings row.
#[derive(Clone)]
pub struct GitProjectMembership {
    database: SqliteAppState,
}

impl GitProjectMembership {
    pub(crate) const fn new(database: SqliteAppState) -> Self {
        Self { database }
    }

    /// Whether the module manages the project `id`, paused or not.
    ///
    /// # Errors
    ///
    /// Returns an error when the module's database does not answer or holds an unreadable row.
    pub async fn contains(&self, id: &ProjectId) -> anyhow::Result<bool> {
        let mut connection = self.database.connection().await?;
        match get_project_settings::execute(id, &mut connection).await {
            Ok(_) => Ok(true),
            Err(ProjectCatalogueError::NotFound) => Ok(false),
            Err(error) => Err(error.into()),
        }
    }
}
