use std::collections::BTreeMap;

use gtl_models::projects::catalogue::ProjectId;
use sqlx::SqliteConnection;

use super::catalogue::ProjectCatalogueError;

/// This box's explicit choices. Projects absent from the map inherit its global setting.
pub async fn overrides(
    connection: &mut SqliteConnection,
) -> Result<BTreeMap<ProjectId, bool>, ProjectCatalogueError> {
    let rows = sqlx::query!(
        r#"SELECT project_id AS "project_id!", enabled AS "enabled!: bool"
        FROM git_project_box_sync"#
    )
    .fetch_all(connection)
    .await?;
    rows.into_iter()
        .map(|row| {
            let id = ProjectId::try_new(row.project_id)
                .map_err(|error| ProjectCatalogueError::InvalidData(error.into()))?;
            Ok((id, row.enabled))
        })
        .collect()
}
