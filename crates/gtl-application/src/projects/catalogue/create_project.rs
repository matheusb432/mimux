use gtl_models::projects::catalogue::{PROJECTS_MAX, ProjectId, ProjectMetadata};
use sqlx::{Connection as _, SqliteConnection};

use super::ProjectCatalogueError;
use crate::history::associate_render_projects;

const SQLITE_CONSTRAINT_PRIMARYKEY: &str = "1555";
const SQLITE_CONSTRAINT_UNIQUE: &str = "2067";

pub struct CreateProject {
    pub id: ProjectId,
    pub metadata: ProjectMetadata,
    pub include_in_full_export: bool,
}

#[cqrsy::command]
pub async fn execute(
    request: &CreateProject,
    connection: &mut SqliteConnection,
) -> Result<ProjectId, ProjectCatalogueError> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let count = sqlx::query_scalar!(r#"SELECT count(*) AS "count!: i64" FROM git_projects"#)
        .fetch_one(&mut *transaction)
        .await?;
    if count >= i64::from(PROJECTS_MAX) {
        return Err(ProjectCatalogueError::LimitExceeded);
    }
    let source_id = sqlx::query_scalar!(
        "INSERT INTO git_project_sources (source_kind, source_value) VALUES ('directory', ?1)
         RETURNING source_id",
        request.metadata.source.as_ref(),
    )
    .fetch_one(&mut *transaction)
    .await
    .map_err(create_error)?;
    let git_remote = request
        .metadata
        .git_remote
        .as_ref()
        .map(AsRef::<str>::as_ref);
    let color = request.metadata.color.as_ref().map(AsRef::<str>::as_ref);
    sqlx::query!(
        "INSERT INTO git_projects (id, source_id, title, git_remote, color, export_include_in_all)
        VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        request.id.as_ref(),
        source_id,
        request.metadata.title.as_ref(),
        git_remote,
        color,
        request.include_in_full_export,
    )
    .execute(&mut *transaction)
    .await
    .map_err(create_error)?;
    for group in request.metadata.groups.as_slice() {
        sqlx::query!(
            "INSERT INTO git_project_groups (project_id, group_name) VALUES (?1, ?2)",
            request.id.as_ref(),
            group.as_ref(),
        )
        .execute(&mut *transaction)
        .await?;
    }
    associate_render_projects::execute((), &mut transaction)
        .await
        .map_err(ProjectCatalogueError::InvalidData)?;
    transaction.commit().await?;
    Ok(request.id.clone())
}

fn create_error(error: sqlx::Error) -> ProjectCatalogueError {
    let already_exists = error.as_database_error().is_some_and(|error| {
        error.code().is_some_and(|code| {
            matches!(
                code.as_ref(),
                SQLITE_CONSTRAINT_UNIQUE | SQLITE_CONSTRAINT_PRIMARYKEY
            )
        })
    });
    if already_exists {
        ProjectCatalogueError::AlreadyExists
    } else {
        ProjectCatalogueError::Database(error)
    }
}
