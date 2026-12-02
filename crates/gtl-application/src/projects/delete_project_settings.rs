use gtl_models::projects::catalogue::ProjectId;
use sqlx::SqliteConnection;

/// Drops the git module's settings for a project, and its status with them, within the caller's
/// write; recent renders keep naming the project. Reports whether the module held settings.
#[cqrsy::command]
pub async fn execute(
    project_id: &ProjectId,
    connection: &mut SqliteConnection,
) -> Result<bool, sqlx::Error> {
    let deleted = sqlx::query!(
        "DELETE FROM git_project_settings WHERE project_id = ?1",
        project_id.as_ref(),
    )
    .execute(&mut *connection)
    .await?;
    Ok(deleted.rows_affected() != 0)
}
