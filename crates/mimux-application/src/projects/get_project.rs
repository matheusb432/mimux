use mimux_models::{Project, ProjectId};
use thiserror::Error;

use super::persistence::{self, ProjectPersistenceError};
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct GetProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum GetProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] ProjectPersistenceError),
}

/// Returns one project from the complete management catalog.
#[cqrsy::query]
pub async fn execute(
    query: GetProject,
    database: &impl AppDbStore,
) -> Result<Project, GetProjectError> {
    persistence::get_project(&query.project_id, database)
        .await?
        .ok_or(GetProjectError::NotFound {
            project_id: query.project_id,
        })
}
