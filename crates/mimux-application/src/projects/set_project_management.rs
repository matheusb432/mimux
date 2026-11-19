use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    projects::{
        project_selection::ProjectStateOutcome, project_store::ProjectWriteStore,
        project_visibility,
    },
};

/// Brings a project back under management, or takes it out, which hides it wherever a pause does.
#[derive(Debug)]
pub struct SetProjectManagement {
    pub project_id: ProjectId,
    pub managed: bool,
}

#[derive(Debug, Error)]
pub enum SetProjectManagementError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Sets whether a project is managed, keeping its pause; a project that stops being active leaves
/// its profiles' order and closes its saved tabs as pausing does, and one that becomes active
/// again is appended to its profiles as resuming does.
#[cqrsy::command]
pub async fn execute(
    command: SetProjectManagement,
    db: &impl AppDb,
) -> Result<ProjectStateOutcome, SetProjectManagementError> {
    let mut tx = db
        .begin_write()
        .await
        .context("starting project management change")?;
    let status = db
        .projects()
        .status(&command.project_id, &mut tx)
        .await?
        .ok_or_else(|| SetProjectManagementError::NotFound {
            project_id: command.project_id.clone(),
        })?;
    let changed = status.with_managed(command.managed);
    if changed == status {
        return Ok(ProjectStateOutcome::Unchanged);
    }
    db.projects()
        .set_status(&command.project_id, changed, &mut tx)
        .await?;
    match (status.is_active(), changed.is_active()) {
        (true, false) => project_visibility::hide(db, &command.project_id, &mut tx).await?,
        (false, true) => project_visibility::show(db, &command.project_id, &mut tx).await?,
        _ => {}
    }
    tx.commit()
        .await
        .context("committing project management change")?;
    Ok(ProjectStateOutcome::Changed)
}
