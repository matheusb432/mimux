use gtl_wire::viewer::{FieldUpdate, projects::UpdateProjectFavorite};
use sqlx::SqliteConnection;

use super::catalogue::ProjectCatalogueError;

#[cqrsy::command]
pub async fn execute(
    request: &UpdateProjectFavorite,
    connection: &mut SqliteConnection,
) -> Result<(), ProjectCatalogueError> {
    let favorite = match request.favorite {
        FieldUpdate::Update(value) => Some(value),
        FieldUpdate::Clear => Some(false),
        FieldUpdate::Unchanged => None,
    };
    let changed = sqlx::query!(
        "UPDATE git_projects SET favorite = coalesce(?2, favorite)
         WHERE id = ?1 AND unmanaged_at IS NULL",
        request.project_id.as_ref(),
        favorite,
    )
    .execute(&mut *connection)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(ProjectCatalogueError::NotFound);
    }
    Ok(())
}
