use gtl_models::projects::catalogue::{Project, ProjectId};
use sqlx::SqliteConnection;

use super::{ProjectCatalogueError, ProjectRow, read_project};

#[cqrsy::query]
pub async fn execute(
    id: &ProjectId,
    connection: &mut SqliteConnection,
) -> Result<Project, ProjectCatalogueError> {
    let row = sqlx::query_as!(
        ProjectRow,
        r#"SELECT p.id AS "id!", p.title, s.source_kind, s.source_value,
            p.git_remote, p.color, p.paused_at
        FROM git_projects p JOIN git_project_sources s USING (source_id)
        WHERE p.id = ?1 AND p.unmanaged_at IS NULL"#,
        id.as_ref(),
    )
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(ProjectCatalogueError::NotFound)?;
    read_project(row, connection).await
}
