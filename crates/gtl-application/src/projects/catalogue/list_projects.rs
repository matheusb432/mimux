use gtl_models::projects::catalogue::{PROJECTS_MAX, Project, ProjectStatusFilter};
use sqlx::SqliteConnection;

use super::{ProjectCatalogueError, ProjectRow, paused_filter, read_project};

#[cqrsy::query]
pub async fn execute(
    filter: ProjectStatusFilter,
    connection: &mut SqliteConnection,
) -> Result<Vec<Project>, ProjectCatalogueError> {
    let paused = paused_filter(filter);
    let projects_max_plus_one = i64::from(PROJECTS_MAX) + 1;
    let rows = sqlx::query_as!(
        ProjectRow,
        r#"SELECT p.id AS "id!", p.title, s.source_kind, s.source_value,
            p.git_remote, p.color, p.paused_at
        FROM git_projects p JOIN git_project_sources s USING (source_id)
        WHERE p.unmanaged_at IS NULL AND (?2 IS NULL OR (p.paused_at IS NOT NULL) = ?2)
        ORDER BY p.id LIMIT ?1"#,
        projects_max_plus_one,
        paused,
    )
    .fetch_all(&mut *connection)
    .await?;
    if rows.len() > usize::from(PROJECTS_MAX) {
        return Err(ProjectCatalogueError::LimitExceeded);
    }
    let mut projects = Vec::with_capacity(rows.len());
    for row in rows {
        projects.push(read_project(row, connection).await?);
    }
    Ok(projects)
}
