use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    profiles::profile_project_store::ProfileProjectStore,
    projects::project_store::ProjectWriteStore,
};

#[derive(Debug)]
pub struct DeleteProject {
    pub project_id: ProjectId,
}

#[derive(Debug, Error)]
pub enum DeleteProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Deletes a project and its memberships without mutating multiplexer state.
#[cqrsy::command]
pub async fn execute(command: DeleteProject, db: &impl AppDb) -> Result<(), DeleteProjectError> {
    let mut tx = db.begin_write().await.context("starting project delete")?;
    let memberships = db
        .profiles()
        .project_memberships(&command.project_id, &mut tx)
        .await?;
    if !db.projects().delete(&command.project_id, &mut tx).await? {
        return Err(DeleteProjectError::NotFound {
            project_id: command.project_id,
        });
    }
    for membership in memberships {
        if let Some(position) = membership.position {
            db.profiles()
                .compact_project_positions_after(membership.profile_id, position, &mut tx)
                .await?;
        }
    }
    tx.commit().await.context("committing project delete")?;
    Ok(())
}
