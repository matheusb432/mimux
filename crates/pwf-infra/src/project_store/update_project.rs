use std::error::Error;

use pwf_application::{
    ports::project_catalogue::{CatalogueConflict, ProjectCatalogueError},
    project::update_project::UpdateProjectError,
};
use pwf_models::project::ProjectTasksPath;
use pwf_wire::{patch_field::PatchField, project::UpdateProject, set_field::SetField};

use super::{SqliteProjectStore, settings_rows};

/// Moves the catalogue project's directory to a changed source, or to the task directory when the
/// source is cleared, then writes pwf's settings.
pub(super) async fn execute(
    store: &SqliteProjectStore,
    command: UpdateProject,
    connection: &mut sqlx::SqliteConnection,
) -> Result<(), UpdateProjectError> {
    let row = settings_rows::get(&command.id, connection)
        .await
        .map_err(|error| unexpected("reading project settings", error))?
        .ok_or_else(|| UpdateProjectError::ProjectNotFound {
            id: command.id.clone(),
        })?;
    let source = match &command.source {
        PatchField::NoAction => None,
        PatchField::Clear => Some(None),
        PatchField::Set(source) => Some(Some(source)),
    };
    if let Some(source) = source {
        let tasks = ProjectTasksPath::try_new(row.tasks_path)
            .map_err(|error| unexpected("reading the project's task location", error))?;
        let directory =
            super::catalogue_directory(source, &tasks, &store.home).map_err(|error| {
                UpdateProjectError::Unexpected {
                    context: "resolving the project directory",
                    source: error,
                }
            })?;
        store
            .catalogue
            .project_directory_set(&command.id, directory.clone())
            .await
            .map_err(|error| match error {
                ProjectCatalogueError::ProjectNotFound { id } => {
                    UpdateProjectError::ProjectNotFound { id }
                }
                ProjectCatalogueError::Conflict {
                    field: CatalogueConflict::Directory,
                } => UpdateProjectError::DuplicateProjectDirectory {
                    directory: directory.into_path(),
                },
                error => unexpected("moving the project's directory in the catalogue", error),
            })?;
    }
    let project_id = command.id.as_ref();
    let (update_vault, obsidian_vault) = match &command.obsidian_vault {
        PatchField::NoAction => (false, None),
        PatchField::Clear => (true, None),
        PatchField::Set(value) => (true, Some(value.as_ref())),
    };
    let snapshot_enabled = match command.snapshot_enabled {
        SetField::NoAction => None,
        SetField::Set(value) => Some(value),
    };
    let (update_landing, (landing_mode, landing_command)) = match &command.landing {
        SetField::NoAction => (false, (None, None)),
        SetField::Set(landing) => {
            let (mode, command) = super::landing_columns(landing);
            (true, (Some(mode), command))
        }
    };
    let update = sqlx::query!(
        "UPDATE tasks_project_settings SET obsidian_vault = CASE WHEN ? THEN ? ELSE obsidian_vault END, snapshot_enabled = COALESCE(?, snapshot_enabled), landing_mode = CASE WHEN ? THEN ? ELSE landing_mode END, landing_command = CASE WHEN ? THEN ? ELSE landing_command END WHERE project_id = ?",
        update_vault,
        obsidian_vault,
        snapshot_enabled,
        update_landing,
        landing_mode,
        update_landing,
        landing_command,
        project_id,
    )
    .execute(connection)
    .await
    .map_err(|error| unexpected("updating project", error))?;
    match update.rows_affected() {
        1 => Ok(()),
        0 => Err(UpdateProjectError::ProjectNotFound { id: command.id }),
        count => Err(unexpected(
            "updating project",
            std::io::Error::other(format!(
                "project update changed {count} rows; expected exactly one"
            )),
        )),
    }
}

fn unexpected(
    context: &'static str,
    source: impl Error + Send + Sync + 'static,
) -> UpdateProjectError {
    UpdateProjectError::Unexpected {
        context,
        source: anyhow::Error::new(source),
    }
}
