use std::error::Error;

use pwf_application::{
    ports::project_catalogue::{CatalogueConflict, ProjectCatalogueError},
    project::{rename_project::RenameProjectError, task_location},
};
use pwf_models::project::{HomeDirectory, Project};
use pwf_wire::project::RenameProject;

use super::{SqliteProjectStore, settings_rows};

/// Replaces a project's title and directory in the catalogue and its task location and vault in
/// pwf's settings. Project IDs are the catalogue's and stay as they are.
pub(super) async fn execute(
    store: &SqliteProjectStore,
    command: RenameProject,
    expected_current: &Project,
    connection: &mut sqlx::SqliteConnection,
    home: &HomeDirectory,
) -> Result<Project, RenameProjectError> {
    if command.fields.id != command.current_id {
        return Err(RenameProjectError::ProjectIdFixed {
            id: command.current_id,
        });
    }
    let id = &command.current_id;
    let not_found = || RenameProjectError::SourceProjectNotFound { id: id.clone() };
    let row = settings_rows::get(id, connection)
        .await
        .map_err(|error| unexpected("reading source project settings", error))?
        .ok_or_else(not_found)?;
    let catalogue_current = store
        .catalogue
        .project_get(id)
        .await
        .map_err(|error| unexpected("reading the project catalogue", error))?
        .ok_or_else(not_found)?;
    let current = super::compose(row, &catalogue_current, &store.home)
        .map_err(|error| unexpected("converting source project", error))?;
    if current != *expected_current {
        return Err(RenameProjectError::SourceProjectChanged { id: id.clone() });
    }
    let existing = super::other_task_locations(connection, id)
        .await
        .map_err(|error| RenameProjectError::Unexpected {
            context: error.context,
            source: error.source,
        })?;
    task_location::reject_collision(id, command.fields.tasks.path(), existing, home)?;
    let directory = super::catalogue_directory(
        command.fields.source.as_ref(),
        command.fields.tasks.path(),
        &store.home,
    )
    .map_err(|error| RenameProjectError::Unexpected {
        context: "resolving the project directory",
        source: error,
    })?;
    let mut catalogue_next = catalogue_current.clone();
    if command.fields.title != catalogue_current.title {
        catalogue_next = store
            .catalogue
            .project_title_set(id, command.fields.title.clone())
            .await
            .map_err(|error| match error {
                ProjectCatalogueError::Conflict { .. } => {
                    RenameProjectError::DestinationProjectTitleExists {
                        title: command.fields.title.clone(),
                    }
                }
                ProjectCatalogueError::ProjectNotFound { .. } => not_found(),
                error @ ProjectCatalogueError::Unexpected(_) => {
                    unexpected("renaming the project in the catalogue", error)
                }
            })?;
    }
    if directory != catalogue_current.directory {
        catalogue_next = store
            .catalogue
            .project_directory_set(id, directory.clone())
            .await
            .map_err(|error| match error {
                ProjectCatalogueError::Conflict {
                    field: CatalogueConflict::Directory,
                } => RenameProjectError::DestinationDirectoryExists {
                    directory: directory.clone().into_path(),
                },
                ProjectCatalogueError::ProjectNotFound { .. } => not_found(),
                error => unexpected("moving the project's directory in the catalogue", error),
            })?;
    }
    let project_id = id.as_ref();
    let tasks_kind = command.fields.tasks.kind().to_string();
    let tasks_path = command.fields.tasks.path().as_ref();
    let obsidian_vault = command.fields.obsidian_vault.as_ref().map(AsRef::as_ref);
    sqlx::query!(
        "UPDATE tasks_project_settings SET tasks_kind = ?, tasks_path = ?, obsidian_vault = ? WHERE project_id = ?",
        tasks_kind,
        tasks_path,
        obsidian_vault,
        project_id,
    )
    .execute(&mut *connection)
    .await
    .map_err(|error| unexpected("updating project settings", error))?;
    let row = settings_rows::get(id, connection)
        .await
        .map_err(|error| unexpected("reading renamed project settings", error))?
        .ok_or_else(not_found)?;
    super::compose(row, &catalogue_next, &store.home)
        .map_err(|error| unexpected("converting renamed project", error))
}

fn unexpected(
    context: &'static str,
    source: impl Error + Send + Sync + 'static,
) -> RenameProjectError {
    RenameProjectError::Unexpected {
        context,
        source: anyhow::Error::new(source),
    }
}
