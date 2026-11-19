use std::error::Error;

use pwf_application::project::add_project::AddProjectError;
use pwf_models::project::{HomeDirectory, Project};
use pwf_wire::project::ProjectFields;
use sqlx::{Connection as _, error::ErrorKind};

use super::{source_record, task_location};
pub(super) async fn execute(
    fields: ProjectFields,
    connection: &mut sqlx::SqliteConnection,
    home: &HomeDirectory,
) -> Result<Project, AddProjectError> {
    let mut transaction = connection
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|error| unexpected("starting project creation transaction", error))?;
    let existing = super::other_task_locations(&mut transaction, &fields.id)
        .await
        .map_err(|error| AddProjectError::Unexpected {
            context: error.context,
            source: error.source,
        })?;
    task_location::reject_collision(&fields.id, fields.tasks.path(), existing, home)?;
    let source_id = match &fields.source {
        Some(source) => Some(
            source_record::get_or_insert(&mut transaction, source)
                .await
                .map_err(|error| unexpected("resolving project source", error))?,
        ),
        None => None,
    };

    let id = fields.id.as_ref();
    let title = fields.title.as_ref();
    let tasks_kind = fields.tasks.kind().to_string();
    let tasks_path = fields.tasks.path().as_ref();
    let obsidian_vault = fields.obsidian_vault.as_ref().map(AsRef::as_ref);
    let snapshot_enabled = fields.snapshot_enabled;
    let inserted_rows = project_returning!(
        r#"
        INSERT INTO tasks_projects (id, project_source_id, title, tasks_kind, tasks_path, obsidian_vault, snapshot_enabled)
        VALUES (?, ?, ?, ?, ?, ?, ?)
        "#,
        id,
        source_id,
        title,
        tasks_kind,
        tasks_path,
        obsidian_vault,
        snapshot_enabled,
    )
    .fetch_all(&mut *transaction)
    .await;
    let mut inserted_rows = match inserted_rows {
        Ok(rows) => rows,
        Err(error) => {
            return Err(project_insertion_error(&mut transaction, &fields, error).await);
        }
    };
    let row = inserted_rows.pop().ok_or_else(|| {
        unexpected(
            "inserting project",
            std::io::Error::other("project insert returned no row"),
        )
    })?;
    let project = super::project_from_row(row)
        .map_err(|error| unexpected("converting created project", error))?;
    transaction
        .commit()
        .await
        .map_err(|error| unexpected("committing project creation", error))?;
    Ok(project)
}

async fn project_insertion_error(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    fields: &ProjectFields,
    error: sqlx::Error,
) -> AddProjectError {
    if !error
        .as_database_error()
        .is_some_and(|database_error| database_error.kind() == ErrorKind::UniqueViolation)
    {
        return unexpected("inserting project", error);
    }

    let id = fields.id.as_ref();
    let title = fields.title.as_ref();
    let conflicts = sqlx::query!(
        r#"
        SELECT
            EXISTS(SELECT 1 FROM tasks_projects WHERE id = ?) AS "id_exists!: bool",
            EXISTS(SELECT 1 FROM tasks_projects WHERE title = ?) AS "title_exists!: bool"
        "#,
        id,
        title,
    )
    .fetch_one(&mut **transaction)
    .await;
    let conflicts = match conflicts {
        Ok(conflicts) => conflicts,
        Err(query_error) => return unexpected("classifying project conflict", query_error),
    };
    if conflicts.id_exists {
        return AddProjectError::DuplicateProjectId {
            id: fields.id.clone(),
        };
    }
    if conflicts.title_exists {
        return AddProjectError::DuplicateProjectTitle {
            title: fields.title.clone(),
        };
    }
    unexpected("inserting project", error)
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
