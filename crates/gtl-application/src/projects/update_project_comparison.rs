use gtl_models::{
    failure::{ErrorMeta, Failure},
    projects::{catalogue::ProjectId, comparison::ComparisonBranch},
};
use gtl_wire::viewer::FieldUpdate;
use sqlx::SqliteConnection;

pub struct UpdateProjectComparison {
    pub project_id: ProjectId,
    pub comparison_branch: FieldUpdate<ComparisonBranch>,
    pub expected_comparison_branch: ComparisonBranch,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum UpdateProjectComparisonError {
    #[error("The project changed or is no longer available. Reload Projects and retry.")]
    #[meta(failure = Failure::Changed)]
    Conflict,
    #[error(transparent)]
    #[meta(private(Internal))]
    Database(#[from] sqlx::Error),
}

#[cqrsy::command]
pub async fn execute(
    request: UpdateProjectComparison,
    connection: &mut SqliteConnection,
) -> Result<(), UpdateProjectComparisonError> {
    let branch = match request.comparison_branch {
        FieldUpdate::Update(branch) => branch,
        FieldUpdate::Clear => ComparisonBranch::default(),
        FieldUpdate::Unchanged => return Ok(()),
    };
    let changed = sqlx::query!(
        "UPDATE git_project_settings SET comparison_branch = ?1
         WHERE project_id = ?2 AND comparison_branch = ?3",
        branch.as_ref(),
        request.project_id.as_ref(),
        request.expected_comparison_branch.as_ref(),
    )
    .execute(&mut *connection)
    .await?
    .rows_affected();
    if changed == 0 {
        return Err(UpdateProjectComparisonError::Conflict);
    }
    Ok(())
}
