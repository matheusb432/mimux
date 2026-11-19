//! Pausing and resuming go through the catalogue, so every module and mimux's own views follow.

use pwf_application::{
    ports::project_catalogue::{CatalogueProjectStatus, ProjectCatalogueError},
    project::{
        pause_project::PauseProjectError, resume_project::ResumeProjectError, task_location,
    },
};
use pwf_models::project::{HomeDirectory, ProjectId, ProjectTasksPath};
use pwf_wire::project::ProjectStateChange;

use super::{SqliteProjectStore, settings_rows};

pub(super) async fn pause(
    store: &SqliteProjectStore,
    project_id: ProjectId,
    connection: &mut sqlx::SqliteConnection,
) -> Result<ProjectStateChange, PauseProjectError> {
    let unexpected =
        |context, source: anyhow::Error| PauseProjectError::Unexpected { context, source };
    let row = settings_rows::get(&project_id, connection)
        .await
        .map_err(|error| unexpected("reading project settings", error.into()))?
        .ok_or_else(|| PauseProjectError::ProjectNotFound {
            id: project_id.clone(),
        })?;
    let before = store
        .catalogue
        .project_get(&project_id)
        .await
        .map_err(|error| unexpected("reading the project catalogue", error.into()))?
        .ok_or_else(|| PauseProjectError::ProjectNotFound {
            id: project_id.clone(),
        })?;
    let changed = before.status == CatalogueProjectStatus::Active;
    let after = if changed {
        store
            .catalogue
            .project_pause(&project_id)
            .await
            .map_err(|error| match error {
                ProjectCatalogueError::ProjectNotFound { id } => {
                    PauseProjectError::ProjectNotFound { id }
                }
                error => unexpected("pausing the project in the catalogue", error.into()),
            })?
    } else {
        before
    };
    let project = super::compose(row, &after, &store.home)
        .map_err(|error| unexpected("converting paused project", error.into()))?;
    if changed {
        store.notify_changed();
    }
    Ok(ProjectStateChange { project, changed })
}

pub(super) async fn resume(
    store: &SqliteProjectStore,
    project_id: ProjectId,
    connection: &mut sqlx::SqliteConnection,
    home: &HomeDirectory,
) -> Result<ProjectStateChange, ResumeProjectError> {
    let unexpected =
        |context, source: anyhow::Error| ResumeProjectError::Unexpected { context, source };
    let row = settings_rows::get(&project_id, connection)
        .await
        .map_err(|error| unexpected("reading project settings", error.into()))?
        .ok_or_else(|| ResumeProjectError::ProjectNotFound {
            id: project_id.clone(),
        })?;
    let candidate_path = ProjectTasksPath::try_new(row.tasks_path.clone())
        .map_err(|error| unexpected("converting resumed project task location", error.into()))?;
    let existing = super::other_task_locations(connection, &project_id)
        .await
        .map_err(|error| ResumeProjectError::Unexpected {
            context: error.context,
            source: error.source,
        })?;
    task_location::reject_collision(&project_id, &candidate_path, existing, home)?;
    let before = store
        .catalogue
        .project_get(&project_id)
        .await
        .map_err(|error| unexpected("reading the project catalogue", error.into()))?
        .ok_or_else(|| ResumeProjectError::ProjectNotFound {
            id: project_id.clone(),
        })?;
    let changed = before.status != CatalogueProjectStatus::Active;
    let after = if changed {
        store
            .catalogue
            .project_resume(&project_id)
            .await
            .map_err(|error| match error {
                ProjectCatalogueError::ProjectNotFound { id } => {
                    ResumeProjectError::ProjectNotFound { id }
                }
                error => unexpected("resuming the project in the catalogue", error.into()),
            })?
    } else {
        before
    };
    let project = super::compose(row, &after, &store.home)
        .map_err(|error| unexpected("converting resumed project", error.into()))?;
    if changed {
        store.notify_changed();
    }
    Ok(ProjectStateChange { project, changed })
}
