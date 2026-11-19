use anyhow::Context as _;
use gtl_models::projects::{catalogue::ProjectDirectorySource, comparison::ComparisonBranch};
use sqlx::SqliteConnection;

use super::catalogue::git_projects;
use crate::ports::ProjectCatalogue;

/// The comparison branch of the git project whose directory is `source`, if one is.
#[cqrsy::query]
pub async fn execute(
    source: &ProjectDirectorySource,
    catalogue: &dyn ProjectCatalogue,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<ComparisonBranch>> {
    let Some(project) = git_projects(catalogue, connection)
        .await?
        .into_iter()
        .find(|project| project.metadata.source == *source)
    else {
        return Ok(None);
    };
    let raw = sqlx::query_scalar!(
        "SELECT comparison_branch FROM git_project_settings WHERE project_id = ?1",
        project.id.as_ref(),
    )
    .fetch_optional(&mut *connection)
    .await?;
    raw.map(|value| {
        ComparisonBranch::try_new(value)
            .context("invalid project comparison branch in the git settings")
    })
    .transpose()
}
