use anyhow::Context;
use mimux_models::{ProjectId, ProjectStatus};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore,
    profiles::profile_project_store::ProfileProjectStore,
    projects::project_store::ProjectWriteStore,
};

#[derive(Debug)]
pub struct PauseProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum PauseProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error("project is already paused: {project_id}")]
    AlreadyPaused { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Pauses a project while retaining unordered profile memberships.
#[cqrsy::command]
pub async fn execute(command: PauseProject, db: &impl AppDb) -> Result<(), PauseProjectError> {
    let mut tx = db.begin_write().await.context("starting project pause")?;
    let status = db
        .projects()
        .status(&command.project_id, &mut tx)
        .await?
        .ok_or_else(|| PauseProjectError::NotFound {
            project_id: command.project_id.clone(),
        })?;
    if !status.is_active() {
        return Err(PauseProjectError::AlreadyPaused {
            project_id: command.project_id,
        });
    }
    let memberships = db
        .profiles()
        .project_memberships(&command.project_id, &mut tx)
        .await?;
    db.projects()
        .set_status(&command.project_id, ProjectStatus::Paused, &mut tx)
        .await?;
    db.profiles()
        .clear_project_positions(&command.project_id, &mut tx)
        .await?;
    db.terminal_tabs()
        .close_for_project(&command.project_id, &mut tx)
        .await?;
    for membership in memberships {
        if let Some(position) = membership.position {
            db.profiles()
                .compact_project_positions_after(membership.profile_id, position, &mut tx)
                .await?;
        }
    }
    tx.commit().await.context("committing project pause")?;
    Ok(())
}
