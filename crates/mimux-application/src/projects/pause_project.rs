use anyhow::Context;
use mimux_models::{ProjectId, ProjectStatus};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    projects::{
        project_selection::{ProjectOutcome, ProjectSelection, ProjectStateOutcome},
        project_store::ProjectWriteStore,
        project_visibility,
    },
};

#[derive(Debug)]
pub struct PauseProject {
    pub selection: ProjectSelection,
}

#[derive(Debug, Error)]
pub enum PauseProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Pauses the selected projects, recording how each was selected, while retaining their unordered
/// profile memberships; reports each selected project's outcome in ID order.
#[cqrsy::command]
pub async fn execute(
    command: PauseProject,
    db: &impl AppDb,
) -> Result<Vec<ProjectOutcome>, PauseProjectError> {
    let mut tx = db.begin_write().await.context("starting project pause")?;
    let selector = command.selection.selector();
    let selected = select(&command.selection, db, &mut tx).await?;
    let mut outcomes = Vec::with_capacity(selected.len());
    for (project_id, status) in selected {
        let Some(paused) = status.paused(selector) else {
            outcomes.push(ProjectOutcome {
                project_id,
                outcome: ProjectStateOutcome::Unchanged,
            });
            continue;
        };
        db.projects()
            .set_status(&project_id, paused, &mut tx)
            .await?;
        if status.is_active() {
            project_visibility::hide(db, &project_id, &mut tx).await?;
        }
        outcomes.push(ProjectOutcome {
            project_id,
            outcome: ProjectStateOutcome::Changed,
        });
    }
    tx.commit().await.context("committing project pause")?;
    Ok(outcomes)
}

/// The selected projects with their statuses: the one named, or each managed project with the
/// affiliation.
pub(crate) async fn select<Db: AppDb>(
    selection: &ProjectSelection,
    db: &Db,
    tx: &mut Db::Transaction,
) -> Result<Vec<(ProjectId, ProjectStatus)>, PauseProjectError> {
    match selection {
        ProjectSelection::Id(project_id) => {
            let status = db.projects().status(project_id, tx).await?.ok_or_else(|| {
                PauseProjectError::NotFound {
                    project_id: project_id.clone(),
                }
            })?;
            Ok(vec![(project_id.clone(), status)])
        }
        ProjectSelection::Affiliation(affiliation) => Ok(db
            .projects()
            .managed_statuses_by_affiliation(*affiliation, tx)
            .await?),
    }
}
