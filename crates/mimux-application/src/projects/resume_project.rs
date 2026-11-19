use anyhow::Context;
use mimux_models::{ProjectId, ProjectResume};
use thiserror::Error;

use crate::{
    ports::app_db::{AppDb, AppDbTransaction},
    projects::{
        pause_project::{self, PauseProjectError},
        project_selection::{ProjectOutcome, ProjectSelection, ProjectStateOutcome},
        project_store::ProjectWriteStore,
        project_visibility,
    },
};

#[derive(Debug)]
pub struct ResumeProject {
    pub selection: ProjectSelection,
}

#[derive(Debug, Error)]
pub enum ResumeProjectError {
    #[error("project not found: {project_id}")]
    NotFound { project_id: ProjectId },
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Resumes the selected projects, appending each retained profile membership of those that become
/// active; a resume by affiliation holds projects paused by their ID. Reports each selected
/// project's outcome in ID order.
#[cqrsy::command]
pub async fn execute(
    command: ResumeProject,
    db: &impl AppDb,
) -> Result<Vec<ProjectOutcome>, ResumeProjectError> {
    let mut tx = db.begin_write().await.context("starting project resume")?;
    let selector = command.selection.selector();
    let selected = pause_project::select(&command.selection, db, &mut tx)
        .await
        .map_err(|error| match error {
            PauseProjectError::NotFound { project_id } => {
                ResumeProjectError::NotFound { project_id }
            }
            PauseProjectError::Unexpected(error) => ResumeProjectError::Unexpected(error),
        })?;
    let mut outcomes = Vec::with_capacity(selected.len());
    for (project_id, status) in selected {
        let outcome = match status.resumed(selector) {
            ProjectResume::Unchanged => ProjectStateOutcome::Unchanged,
            ProjectResume::Held => ProjectStateOutcome::Held,
            ProjectResume::Resumed(resumed) => {
                db.projects()
                    .set_status(&project_id, resumed, &mut tx)
                    .await?;
                if resumed.is_active() {
                    project_visibility::show(db, &project_id, &mut tx).await?;
                }
                ProjectStateOutcome::Changed
            }
        };
        outcomes.push(ProjectOutcome {
            project_id,
            outcome,
        });
    }
    tx.commit().await.context("committing project resume")?;
    Ok(outcomes)
}
