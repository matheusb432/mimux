use mimux_models::Project;
use thiserror::Error;

use super::persistence::{self, ProjectPersistenceError};
use crate::ports::AppDbStore;

#[derive(Debug)]
pub struct ListProjects;

#[derive(Debug, Error)]
pub enum ListProjectsError {
    #[error(transparent)]
    Unexpected(#[from] ProjectPersistenceError),
}

/// Returns the complete project catalog in project-ID order.
#[cqrsy::query]
pub async fn execute(
    _query: ListProjects,
    database: &impl AppDbStore,
) -> Result<Vec<Project>, ListProjectsError> {
    Ok(persistence::list_projects(database).await?)
}
