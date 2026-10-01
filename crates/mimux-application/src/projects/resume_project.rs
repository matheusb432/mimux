use anyhow::Context;
use mimux_models::{ProjectId, ProjectStatus};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    profiles::profile_project_store::ProfileProjectStore,
    projects::project_store::ProjectWriteStore,
};

#[derive(Debug)]
pub struct ResumeProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum ResumeProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error("project is already active: {project_id}")]
    AlreadyActive { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Resumes a project and appends each retained profile membership.
#[cqrsy::command]
pub async fn execute(command: ResumeProject, db: &impl AppDb) -> Result<(), ResumeProjectError> {
    let mut tx = db.begin_write().await.context("starting project resume")?;
    let status = db
        .projects()
        .status(&command.project_id, &mut tx)
        .await?
        .ok_or_else(|| ResumeProjectError::NotFound {
            project_id: command.project_id.clone(),
        })?;
    if status.is_active() {
        return Err(ResumeProjectError::AlreadyActive {
            project_id: command.project_id,
        });
    }
    db.projects()
        .set_status(&command.project_id, ProjectStatus::Active, &mut tx)
        .await?;
    db.profiles()
        .append_project_positions(&command.project_id, &mut tx)
        .await?;
    tx.commit().await.context("committing project resume")?;
    Ok(())
}
