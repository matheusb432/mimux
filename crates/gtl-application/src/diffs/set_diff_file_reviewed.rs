use gtl_models::{diffs::DiffReviewScope, failure::ErrorMeta};
use gtl_wire::diff_review::SetDiffFileReviewed;
use sqlx::{Connection as _, SqliteConnection};

const REVIEW_VERSIONS_PER_FILE_MAX: i64 = 16;

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum SetDiffFileReviewedError {
    #[error(transparent)]
    #[meta(private(Internal))]
    Persistence(#[from] sqlx::Error),
    #[error(transparent)]
    #[meta(transparent)]
    State(#[from] crate::viewer::ViewerStateError),
}

#[cqrsy::command]
pub async fn execute(
    request: &SetDiffFileReviewed,
    connection: &mut SqliteConnection,
    state: &crate::viewer::ViewerState,
) -> Result<(), SetDiffFileReviewedError> {
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let digest = request.file.content_id.into_digest();
    let digest = digest.as_slice();
    let path = request.file.path.to_str();
    match (&request.file.scope, request.reviewed) {
        (DiffReviewScope::Repository(repository), true) => {
            let repository = repository.to_str();
            sqlx::query!(
                "INSERT INTO git_diff_file_reviews (repository_root, file_path, content_id)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(repository_root, file_path, content_id) DO NOTHING",
                repository,
                path,
                digest,
            )
            .execute(&mut *transaction)
            .await?;
            sqlx::query!(
                "DELETE FROM git_diff_file_reviews
                 WHERE repository_root = ?1 AND file_path = ?2 AND id NOT IN
                 (SELECT id FROM git_diff_file_reviews WHERE repository_root = ?1 AND file_path = ?2
                  ORDER BY id DESC LIMIT ?3)",
                repository,
                path,
                REVIEW_VERSIONS_PER_FILE_MAX,
            )
            .execute(&mut *transaction)
            .await?;
        }
        (DiffReviewScope::Repository(repository), false) => {
            let repository = repository.to_str();
            sqlx::query!(
                "DELETE FROM git_diff_file_reviews
                 WHERE repository_root = ?1 AND file_path = ?2 AND content_id = ?3",
                repository,
                path,
                digest,
            )
            .execute(&mut *transaction)
            .await?;
        }
        (DiffReviewScope::Text, true) => {
            sqlx::query!(
                "INSERT INTO git_diff_text_file_reviews (file_path, content_id) VALUES (?1, ?2)
                 ON CONFLICT(file_path, content_id) DO NOTHING",
                path,
                digest,
            )
            .execute(&mut *transaction)
            .await?;
            sqlx::query!(
                "DELETE FROM git_diff_text_file_reviews
                 WHERE file_path = ?1 AND id NOT IN
                 (SELECT id FROM git_diff_text_file_reviews WHERE file_path = ?1
                  ORDER BY id DESC LIMIT ?2)",
                path,
                REVIEW_VERSIONS_PER_FILE_MAX,
            )
            .execute(&mut *transaction)
            .await?;
        }
        (DiffReviewScope::Text, false) => {
            sqlx::query!(
                "DELETE FROM git_diff_text_file_reviews WHERE file_path = ?1 AND content_id = ?2",
                path,
                digest,
            )
            .execute(&mut *transaction)
            .await?;
        }
    }
    transaction.commit().await?;
    state.mark_shell_changed()?;
    Ok(())
}
