use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    profiles::profile_project_store::ProfileProjectStore,
    projects::project_store::ProjectWriteStore,
};

#[derive(Debug)]
pub struct EnableProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum EnableProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error("project is already enabled: {project_id}")]
    AlreadyEnabled { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Enables a project and appends each retained profile membership.
#[cqrsy::command]
pub async fn execute(command: EnableProject, db: &impl AppDb) -> Result<(), EnableProjectError> {
    let mut tx = db.begin_write().await.context("starting project enable")?;
    let status = db
        .projects()
        .status(&command.project_id, &mut tx)
        .await?
        .ok_or_else(|| EnableProjectError::NotFound {
            project_id: command.project_id.clone(),
        })?;
    if status.is_enabled() {
        return Err(EnableProjectError::AlreadyEnabled {
            project_id: command.project_id,
        });
    }
    db.projects()
        .set_disabled(&command.project_id, false, &mut tx)
        .await?;
    db.profiles()
        .append_project_positions(&command.project_id, &mut tx)
        .await?;
    tx.commit().await.context("committing project enable")?;
    Ok(())
}
