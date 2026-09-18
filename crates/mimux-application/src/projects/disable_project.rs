use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    profile_terminal_tabs::project_terminal_tab_store::ProjectTerminalTabStore,
    profiles::profile_project_store::ProfileProjectStore,
    projects::project_store::ProjectWriteStore,
};

#[derive(Debug)]
pub struct DisableProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum DisableProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error("project is already disabled: {project_id}")]
    AlreadyDisabled { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Disables a project while retaining unordered profile memberships.
#[cqrsy::command]
pub async fn execute(command: DisableProject, db: &impl AppDb) -> Result<(), DisableProjectError> {
    let mut tx = db.begin_write().await.context("starting project disable")?;
    let status = db
        .projects()
        .status(&command.project_id, &mut tx)
        .await?
        .ok_or_else(|| DisableProjectError::NotFound {
            project_id: command.project_id.clone(),
        })?;
    if !status.is_enabled() {
        return Err(DisableProjectError::AlreadyDisabled {
            project_id: command.project_id,
        });
    }
    let memberships = db
        .profiles()
        .project_memberships(&command.project_id, &mut tx)
        .await?;
    db.projects()
        .set_disabled(&command.project_id, true, &mut tx)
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
    tx.commit().await.context("committing project disable")?;
    Ok(())
}
