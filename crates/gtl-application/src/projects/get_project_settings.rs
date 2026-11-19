use gtl_models::{projects::catalogue::ProjectId, tags::TagPatternSet};
use sqlx::SqliteConnection;

use super::{catalogue::ProjectCatalogueError, project_settings::decode_tag_patterns};

/// A git project's push-all exclusion and tag patterns.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProjectSettings {
    pub excluded_from_push_all: bool,
    /// `None` when the project uses the user's default tag patterns.
    pub tag_patterns: Option<TagPatternSet>,
}

#[cqrsy::query]
pub async fn execute(
    project_id: &ProjectId,
    connection: &mut SqliteConnection,
) -> Result<ProjectSettings, ProjectCatalogueError> {
    let row = sqlx::query!(
        r#"SELECT excluded_from_push_all AS "excluded_from_push_all!: bool", tag_patterns_json
        FROM git_project_settings WHERE project_id = ?1"#,
        project_id.as_ref(),
    )
    .fetch_optional(&mut *connection)
    .await?
    .ok_or(ProjectCatalogueError::NotFound)?;
    let tag_patterns = row
        .tag_patterns_json
        .as_deref()
        .map(decode_tag_patterns)
        .transpose()
        .map_err(ProjectCatalogueError::InvalidData)?;
    Ok(ProjectSettings {
        excluded_from_push_all: row.excluded_from_push_all,
        tag_patterns,
    })
}
