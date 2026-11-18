use gtl_models::failure::ErrorMeta;
use gtl_wire::viewer::review_comments::DeleteViewerReviewComment;
use sqlx::SqliteConnection;

use crate::viewer::{ViewerState, ViewerStateError};

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum DeleteViewerReviewCommentError {
    #[error(transparent)]
    #[meta(private(Internal))]
    Storage(#[from] sqlx::Error),
    #[error(transparent)]
    #[meta(transparent)]
    State(#[from] ViewerStateError),
}

#[cqrsy::command]
pub async fn execute(
    request: DeleteViewerReviewComment,
    connection: &mut SqliteConnection,
    state: &ViewerState,
) -> Result<(), DeleteViewerReviewCommentError> {
    let id = i64::from(request.id);
    let deleted = sqlx::query!("DELETE FROM git_review_comments WHERE id = ?1", id)
        .execute(&mut *connection)
        .await?
        .rows_affected();
    if deleted > 0 {
        state.mark_shell_changed()?;
    }
    Ok(())
}
