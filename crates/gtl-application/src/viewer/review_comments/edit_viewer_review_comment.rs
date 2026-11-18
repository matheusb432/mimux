use gtl_models::failure::{ErrorMeta, Failure, Resource};
use gtl_wire::viewer::review_comments::EditViewerReviewComment;
use sqlx::SqliteConnection;

use crate::viewer::{ViewerState, ViewerStateError};

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum EditViewerReviewCommentError {
    #[error("the review comment no longer exists")]
    #[meta(failure = Failure::Gone { resource: Resource::ReviewComment })]
    Missing,
    #[error(transparent)]
    #[meta(private(Internal))]
    Storage(#[from] sqlx::Error),
    #[error(transparent)]
    #[meta(transparent)]
    State(#[from] ViewerStateError),
}

#[cqrsy::command]
pub async fn execute(
    request: &EditViewerReviewComment,
    connection: &mut SqliteConnection,
    state: &ViewerState,
) -> Result<(), EditViewerReviewCommentError> {
    let id = i64::from(request.id);
    let body = request.text.as_str();
    let updated = sqlx::query!(
        "UPDATE git_review_comments SET body = ?2 WHERE id = ?1",
        id,
        body,
    )
    .execute(&mut *connection)
    .await?
    .rows_affected();
    if updated == 0 {
        return Err(EditViewerReviewCommentError::Missing);
    }
    state.mark_shell_changed()?;
    Ok(())
}
