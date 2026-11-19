use std::error::Error;

use pwf_application::{
    ports::project_catalogue::{
        CatalogueConflict, CatalogueProject, CatalogueProjectRegistration, ProjectCatalogueError,
    },
    project::{add_project::AddProjectError, task_location},
};
use pwf_models::project::{HomeDirectory, Project};
use pwf_wire::project::ProjectFields;
use sqlx::error::ErrorKind;

use super::{SqliteProjectStore, settings_rows};

/// Registers the project in the catalogue unless it holds one with this ID and title, which pwf
/// adopts, then records pwf's settings for it.
pub(super) async fn execute(
    store: &SqliteProjectStore,
    fields: ProjectFields,
    connection: &mut sqlx::SqliteConnection,
    home: &HomeDirectory,
) -> Result<Project, AddProjectError> {
    if settings_rows::get(&fields.id, connection)
        .await
        .map_err(|error| unexpected("reading project settings", error))?
        .is_some()
    {
        return Err(AddProjectError::DuplicateProjectId {
            id: fields.id.clone(),
        });
    }
    let existing = super::other_task_locations(connection, &fields.id)
        .await
        .map_err(|error| AddProjectError::Unexpected {
            context: error.context,
            source: error.source,
        })?;
    task_location::reject_collision(&fields.id, fields.tasks.path(), existing, home)?;
    let catalogue_project = catalogue_project(store, &fields, home).await?;
    let id = fields.id.as_ref();
    let tasks_kind = fields.tasks.kind().to_string();
    let tasks_path = fields.tasks.path().as_ref();
    let obsidian_vault = fields.obsidian_vault.as_ref().map(AsRef::as_ref);
    let snapshot_enabled = fields.snapshot_enabled;
    let inserted = sqlx::query!(
        r#"
        INSERT INTO tasks_project_settings (project_id, tasks_kind, tasks_path, obsidian_vault, snapshot_enabled)
        VALUES (?, ?, ?, ?, ?)
        "#,
        id,
        tasks_kind,
        tasks_path,
        obsidian_vault,
        snapshot_enabled,
    )
    .execute(&mut *connection)
    .await;
    if let Err(error) = inserted {
        if error
            .as_database_error()
            .is_some_and(|database_error| database_error.kind() == ErrorKind::UniqueViolation)
        {
            return Err(AddProjectError::DuplicateProjectId {
                id: fields.id.clone(),
            });
        }
        return Err(unexpected("inserting project settings", error));
    }
    let row = settings_rows::get(&fields.id, connection)
        .await
        .map_err(|error| unexpected("reading created project settings", error))?
        .ok_or_else(|| {
            unexpected(
                "reading created project settings",
                std::io::Error::other("project settings insert left no row"),
            )
        })?;
    super::compose(row, &catalogue_project, &store.home)
        .map_err(|error| unexpected("converting created project", error))
}

async fn catalogue_project(
    store: &SqliteProjectStore,
    fields: &ProjectFields,
    home: &HomeDirectory,
) -> Result<CatalogueProject, AddProjectError> {
    let held = store
        .catalogue
        .project_get(&fields.id)
        .await
        .map_err(|error| unexpected("reading the project catalogue", error))?;
    match held {
        Some(project)
            if project
                .title
                .as_ref()
                .eq_ignore_ascii_case(fields.title.as_ref()) =>
        {
            Ok(project)
        }
        Some(project) => Err(AddProjectError::CatalogueTitleDiffers {
            id: project.id,
            title: project.title,
        }),
        None => {
            let directory =
                super::catalogue_directory(fields.source.as_ref(), fields.tasks.path(), home)
                    .map_err(|error| AddProjectError::Unexpected {
                        context: "resolving the project directory",
                        source: error,
                    })?;
            store
                .catalogue
                .project_register(CatalogueProjectRegistration {
                    id: fields.id.clone(),
                    title: fields.title.clone(),
                    directory: directory.clone(),
                })
                .await
                .map_err(|error| match error {
                    ProjectCatalogueError::Conflict {
                        field: CatalogueConflict::Id,
                    } => AddProjectError::DuplicateProjectId {
                        id: fields.id.clone(),
                    },
                    ProjectCatalogueError::Conflict {
                        field: CatalogueConflict::Title,
                    } => AddProjectError::DuplicateProjectTitle {
                        title: fields.title.clone(),
                    },
                    ProjectCatalogueError::Conflict {
                        field: CatalogueConflict::Directory,
                    } => AddProjectError::DuplicateProjectDirectory {
                        directory: directory.into_path(),
                    },
                    error => unexpected("registering the project in the catalogue", error),
                })
        }
    }
}

fn unexpected(
    context: &'static str,
    source: impl Error + Send + Sync + 'static,
) -> AddProjectError {
    AddProjectError::Unexpected {
        context,
        source: anyhow::Error::new(source),
    }
}
