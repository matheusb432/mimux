//! The `history/get_recent_render` vertical slice: reopen one persisted render
//! recipe by its stable row identity.

use gtl_models::viewer::RenderHistoryId;
use sqlx::SqliteConnection;

use crate::history::{RecentRenderRecord, RecentRenderRowError, persistence::RecentRenderRow};

/// Requests one recent render by its stable persisted-row identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetRecentRender {
    pub id: RenderHistoryId,
}

/// Reports an unexpected stable-ID recent-render lookup failure.
#[derive(Debug, thiserror::Error)]
pub enum GetRecentRenderError {
    #[error(transparent)]
    InvalidRow(#[from] RecentRenderRowError),
    #[error(transparent)]
    Unexpected(#[from] anyhow::Error),
}

/// Gets a recent render from the application database connection.
pub async fn execute(
    query: &GetRecentRender,
    connection: &mut SqliteConnection,
) -> Result<Option<RecentRenderRecord>, GetRecentRenderError> {
    get_recent_render(connection, query.id).await
}

async fn get_recent_render(
    connection: &mut SqliteConnection,
    id: RenderHistoryId,
) -> Result<Option<RecentRenderRecord>, GetRecentRenderError> {
    let id = i64::from(id);
    let row = sqlx::query_as!(
        RecentRenderRow,
        r#"SELECT r.id AS "id!", s.kind AS source_kind, s.value AS source_value,
                  o.name AS operation, t.name AS "target?", r.argument,
                  r.pinned_base, r.pinned_head, r.recipe_name,
                  r.repo_name, r.range_label AS "range_label!",
                  r.commit_count, r.merge_branch, r.merge_upstream,
                  r.rendered_at, r.project_id, r.comparison_name
           FROM git_recent_renders r
           JOIN git_render_sources s ON s.id = r.source_id
           JOIN git_render_operations o ON o.id = r.operation_id
           LEFT JOIN git_render_targets t ON t.id = r.target_id
           WHERE r.id = ?1 AND r.render_status = 'success'"#,
        id,
    )
    .fetch_optional(&mut *connection)
    .await
    .map_err(anyhow::Error::from)?;
    row.map(|row| Ok(row.try_into_record()?)).transpose()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        history::{get_recent_render, persistence::seed_recent_render},
        utils::database::git_catalog_connection,
    };

    #[tokio::test]
    async fn recent_render_is_looked_up_by_stable_id() {
        let id = RenderHistoryId::try_new(11).unwrap();
        let mut connection = git_catalog_connection().await;
        seed_recent_render(&mut connection, i64::from(id), "render").await;

        let response = get_recent_render::execute(&GetRecentRender { id }, &mut connection)
            .await
            .unwrap();

        assert_eq!(response.unwrap().id, id);
    }

    #[tokio::test]
    async fn absent_recent_render_is_a_successful_miss() {
        let id = RenderHistoryId::try_new(99).unwrap();

        let mut connection = git_catalog_connection().await;
        let response = get_recent_render::execute(&GetRecentRender { id }, &mut connection)
            .await
            .unwrap();

        assert!(response.is_none());
    }
}
