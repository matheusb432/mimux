use anyhow::Context;
use mimux_models::ProjectId;
use thiserror::Error;

use crate::{
    ports::{
        ProjectModuleRows,
        app_db::{AppDb, AppDbTransaction},
    },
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

/// Deletes a project, its memberships, and the module rows `module_rows` drops for it in one write,
/// without mutating multiplexer state. A project only a module still holds counts as found, so
/// its rows can go too.
#[cqrsy::command]
pub async fn execute<Db: AppDb>(
    command: DeleteProject,
    db: &Db,
    module_rows: &impl ProjectModuleRows<Db::Transaction>,
) -> Result<(), DeleteProjectError> {
    let mut tx = db.begin_write().await.context("starting project delete")?;
    let memberships = db
        .profiles()
        .project_memberships(&command.project_id, &mut tx)
        .await?;
    let core_held = db.projects().delete(&command.project_id, &mut tx).await?;
    let module_held = module_rows
        .delete(&command.project_id, &mut tx)
        .await
        .context("deleting the modules' project rows")?;
    if !core_held && !module_held {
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
