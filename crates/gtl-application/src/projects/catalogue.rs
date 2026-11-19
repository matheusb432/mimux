use std::collections::HashSet;

use gtl_models::{
    failure::{ErrorMeta, Failure, ProjectFailure, Resource},
    projects::catalogue::{Project, ProjectStatus, ProjectStatusFilter},
};
use sqlx::{QueryBuilder, Sqlite, SqliteConnection};

use crate::ports::{ProjectCatalogue, ProjectCatalogueAccessError};

pub mod create_project;
pub mod get_project;
pub mod list_projects;

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ProjectCatalogueError {
    #[error("project was not found")]
    #[meta(failure = Failure::Gone { resource: Resource::Project })]
    NotFound,
    #[error("project ID, title, or source already exists")]
    #[meta(failure = ProjectFailure::AlreadyExists)]
    AlreadyExists,
    #[error("project catalogue exceeds its limit")]
    #[meta(failure = ProjectFailure::CatalogueFull { projects_max: u32::from(gtl_models::projects::catalogue::PROJECTS_MAX) })]
    LimitExceeded,
    #[error("project catalogue contains invalid data")]
    #[meta(private(DataLoss))]
    InvalidData(#[source] anyhow::Error),
    #[error("project database operation failed")]
    #[meta(private(Internal))]
    Database(#[from] sqlx::Error),
    #[error(transparent)]
    #[meta(transparent)]
    Catalogue(#[from] ProjectCatalogueAccessError),
}

/// The `paused` value `filter` selects, or `None` when it selects every status.
pub(super) const fn paused_filter(filter: ProjectStatusFilter) -> Option<bool> {
    match filter {
        ProjectStatusFilter::Active => Some(false),
        ProjectStatusFilter::Paused => Some(true),
        ProjectStatusFilter::All => None,
    }
}

/// The catalogue's git projects, in project-ID order: those this module keeps settings for.
pub(crate) async fn git_projects(
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> Result<Vec<Project>, ProjectCatalogueError> {
    let projects = catalogue.list_catalogue_projects().await?;
    let settings = settings_ids(connection).await?;
    let mut projects: Vec<Project> = projects
        .into_iter()
        .filter(|project| settings.contains(project.id.as_ref()))
        .collect();
    projects.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(projects)
}

/// Whether the module keeps settings for the project `id`.
pub(crate) async fn has_settings(
    id: &str,
    connection: &mut SqliteConnection,
) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar!(
        r#"SELECT EXISTS(SELECT 1 FROM git_project_settings WHERE project_id = ?1) AS "held!: bool""#,
        id,
    )
    .fetch_one(connection)
    .await
}

async fn settings_ids(connection: &mut SqliteConnection) -> Result<HashSet<String>, sqlx::Error> {
    Ok(
        sqlx::query_scalar!(r#"SELECT project_id AS "project_id!" FROM git_project_settings"#)
            .fetch_all(connection)
            .await?
            .into_iter()
            .collect(),
    )
}

/// Starts a query whose `catalogue (id, title, source_value, paused)` table holds `projects`, so
/// SQL joins the catalogue to the module's settings; a caller continues with another common table
/// expression after a comma, or with its statement.
pub(crate) fn with_catalogue(projects: &[Project]) -> QueryBuilder<Sqlite> {
    let mut builder = QueryBuilder::new(
        "WITH catalogue (id, title, source_value, paused) AS (
            SELECT value ->> '$.id', value ->> '$.title', value ->> '$.source', value ->> '$.paused'
            FROM json_each(",
    );
    builder.push_bind(catalogue_json(projects)).push("))");
    builder
}

fn catalogue_json(projects: &[Project]) -> String {
    serde_json::Value::Array(
        projects
            .iter()
            .map(|project| {
                serde_json::json!({
                    "id": project.id.as_ref(),
                    "title": project.metadata.title.as_ref(),
                    "source": project.metadata.source.as_ref(),
                    "paused": project.status == ProjectStatus::Paused,
                })
            })
            .collect(),
    )
    .to_string()
}
