use mimux_models::{Project, ProjectId};
use thiserror::Error;

use crate::{ports::app_db::AppDb, projects::project_store::ProjectReadStore};
#[derive(Debug)]
pub struct GetProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum GetProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns one project from the complete management catalog.
#[cqrsy::query]
pub async fn execute(query: GetProject, db: &impl AppDb) -> Result<Project, GetProjectError> {
    db.projects()
        .get(&query.project_id, db)
        .await?
        .ok_or(GetProjectError::NotFound {
            project_id: query.project_id,
        })
}
