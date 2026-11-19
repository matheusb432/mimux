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
        "UPDATE git_project_settings SET favorite = coalesce(?2, favorite) WHERE project_id = ?1",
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
