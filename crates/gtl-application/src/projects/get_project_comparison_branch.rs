use anyhow::Context as _;
use gtl_models::projects::{catalogue::ProjectDirectorySource, comparison::ComparisonBranch};
use sqlx::SqliteConnection;

#[cqrsy::query]
pub async fn execute(
    source: &ProjectDirectorySource,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<ComparisonBranch>> {
    let raw = sqlx::query_scalar!(
        "SELECT p.comparison_branch FROM git_projects p JOIN git_project_sources s USING (source_id)
         WHERE s.source_kind = 'directory' AND s.source_value = ?1",
        source.as_ref(),
    )
    .fetch_optional(&mut *connection)
    .await?;
    raw.map(|value| {
        ComparisonBranch::try_new(value).context("invalid project comparison branch in gtl.db")
    })
    .transpose()
}
