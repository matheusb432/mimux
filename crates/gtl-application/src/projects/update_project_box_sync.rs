use gtl_models::projects::catalogue::ProjectId;
use sqlx::{Connection as _, SqliteConnection};

use super::catalogue::{ProjectCatalogueError, has_settings};

pub struct UpdateProjectBoxSync {
    pub project_id: ProjectId,
    /// `None` clears this box's override, restoring its global setting.
    pub enabled: Option<bool>,
}

#[cqrsy::command]
pub async fn execute(
    request: &UpdateProjectBoxSync,
    connection: &mut SqliteConnection,
) -> Result<(), ProjectCatalogueError> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    if !has_settings(request.project_id.as_ref(), &mut transaction).await? {
        return Err(ProjectCatalogueError::NotFound);
    }
    if let Some(enabled) = request.enabled {
        sqlx::query!(
            "INSERT INTO git_project_box_sync (project_id, enabled) VALUES (?1, ?2)
             ON CONFLICT (project_id) DO UPDATE SET enabled = excluded.enabled",
            request.project_id.as_ref(),
            enabled,
        )
        .execute(&mut *transaction)
        .await?;
    } else {
        sqlx::query!(
            "DELETE FROM git_project_box_sync WHERE project_id = ?1",
            request.project_id.as_ref(),
        )
        .execute(&mut *transaction)
        .await?;
    }
    transaction.commit().await?;
    Ok(())
}
