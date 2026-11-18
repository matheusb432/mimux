use anyhow::Context as _;
use gtl_models::{
    failure::{ErrorMeta, Failure, ProjectFailure, Resource},
    projects::catalogue::{
        Project, ProjectGroups, ProjectId, ProjectMetadata, ProjectStatus, ProjectStatusFilter,
    },
};
use sqlx::SqliteConnection;

pub mod create_project;
pub mod get_project;
pub mod list_projects;
pub mod set_project_membership;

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
}

/// One catalogue row as stored, before its fields become domain values.
struct ProjectRow {
    id: String,
    title: String,
    source_kind: String,
    source_value: String,
    git_remote: Option<String>,
    color: Option<String>,
    paused_at: Option<String>,
}

/// The `paused_at IS NOT NULL` value `filter` selects, or `None` when it selects every status.
pub(super) const fn paused_filter(filter: ProjectStatusFilter) -> Option<bool> {
    match filter {
        ProjectStatusFilter::Active => Some(false),
        ProjectStatusFilter::Paused => Some(true),
        ProjectStatusFilter::All => None,
    }
}

async fn read_project(
    row: ProjectRow,
    connection: &mut SqliteConnection,
) -> Result<Project, ProjectCatalogueError> {
    let raw_groups = sqlx::query_scalar!(
        "SELECT group_name FROM git_project_groups WHERE project_id = ?1 ORDER BY group_name LIMIT 65",
        row.id,
    )
    .fetch_all(&mut *connection)
    .await?;
    let decode = || -> anyhow::Result<Project> {
        let id: ProjectId = row.id.try_into()?;
        anyhow::ensure!(
            row.source_kind == "directory",
            "invalid project source kind"
        );
        let groups = raw_groups
            .into_iter()
            .map(TryInto::try_into)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Project {
            id,
            metadata: ProjectMetadata {
                title: row.title.try_into()?,
                source: row.source_value.try_into()?,
                git_remote: row.git_remote.map(TryInto::try_into).transpose()?,
                color: row.color.map(TryInto::try_into).transpose()?,
                groups: ProjectGroups::try_new(groups).context("invalid project groups")?,
            },
            status: if row.paused_at.is_some() {
                ProjectStatus::Paused
            } else {
                ProjectStatus::Active
            },
        })
    };
    decode().map_err(ProjectCatalogueError::InvalidData)
}
