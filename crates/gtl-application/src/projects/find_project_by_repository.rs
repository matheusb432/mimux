use gtl_models::{
    paths::{ProjectName, RepositoryRoot},
    projects::catalogue::ProjectId,
};
use sqlx::SqliteConnection;

pub struct FindProjectByRepository<'a> {
    pub path: &'a RepositoryRoot,
}

#[cqrsy::query]
pub async fn execute(
    request: &FindProjectByRepository<'_>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<ProjectId>> {
    let Some(source) = request.path.as_ref().to_str() else {
        return Ok(None);
    };
    let id = sqlx::query_scalar!(
        r#"SELECT p.id AS "id!" FROM git_projects p JOIN git_project_sources s USING (source_id)
        WHERE s.source_kind = 'directory' AND s.source_value = ?1"#,
        source,
    )
    .fetch_optional(&mut *connection)
    .await?;
    id.map(ProjectId::try_new).transpose().map_err(Into::into)
}

pub async fn project_name(
    path: &RepositoryRoot,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<ProjectName>> {
    let Some(source) = path.as_ref().to_str() else {
        return Ok(None);
    };
    let title = sqlx::query_scalar!(
        "SELECT p.title FROM git_projects p JOIN git_project_sources s USING (source_id)
         WHERE s.source_kind = 'directory' AND s.source_value = ?1 AND p.unmanaged_at IS NULL",
        source,
    )
    .fetch_optional(&mut *connection)
    .await?;
    title
        .map(ProjectName::try_new)
        .transpose()
        .map_err(Into::into)
}
