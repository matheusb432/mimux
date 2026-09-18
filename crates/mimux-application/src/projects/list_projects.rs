use std::sync::Arc;

use mimux_models::Project;
use thiserror::Error;

use crate::{ports::app_db::AppDb, projects::project_store::ProjectReadStore};
#[derive(Debug)]
pub struct ListProjects;

#[derive(Debug, Error)]
pub enum ListProjectsError {
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Returns the complete project catalog in project-ID order.
#[cqrsy::query]
pub async fn execute(
    _query: ListProjects,
    db: &impl AppDb,
) -> Result<Arc<[Project]>, ListProjectsError> {
    Ok(db.projects().list(db).await?)
}
