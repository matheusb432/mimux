use gtl_models::{projects::catalogue::ProjectId, tags::TagPatternSet};
use gtl_wire::viewer::FieldUpdate;
use sqlx::SqliteConnection;

use super::{catalogue::ProjectCatalogueError, project_settings::encode_tag_patterns};

pub struct UpdateProjectSettings {
    pub project_id: ProjectId,
    /// `Clear` includes the project in push-all again.
    pub excluded_from_push_all: FieldUpdate<bool>,
    /// `Clear` returns the project to the user's default tag patterns.
    pub tag_patterns: FieldUpdate<TagPatternSet>,
}

#[cqrsy::command]
pub async fn execute(
    request: &UpdateProjectSettings,
    connection: &mut SqliteConnection,
) -> Result<(), ProjectCatalogueError> {
    let excluded = match request.excluded_from_push_all {
        FieldUpdate::Update(excluded) => Some(excluded),
        FieldUpdate::Clear => Some(false),
        FieldUpdate::Unchanged => None,
    };
    let (tag_patterns_changed, tag_patterns_json) = match &request.tag_patterns {
        FieldUpdate::Update(patterns) => (true, Some(encode_tag_patterns(patterns))),
        FieldUpdate::Clear => (true, None),
        FieldUpdate::Unchanged => (false, None),
    };
    let changed = sqlx::query!(
        "UPDATE git_project_settings
        SET excluded_from_push_all = coalesce(?2, excluded_from_push_all),
            tag_patterns_json = CASE WHEN ?3 THEN ?4 ELSE tag_patterns_json END
        WHERE project_id = ?1",
        request.project_id.as_ref(),
        excluded,
        tag_patterns_changed,
        tag_patterns_json,
    )
    .execute(&mut *connection)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(ProjectCatalogueError::NotFound);
    }
    Ok(())
}
