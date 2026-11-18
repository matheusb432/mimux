use std::collections::HashSet;

use gtl_models::diffs::DiffReviewScope;
use gtl_wire::diff_review::DiffFileReviewReference;
use sqlx::SqliteConnection;

#[cqrsy::query]
pub async fn execute(
    request: &[DiffFileReviewReference],
    connection: &mut SqliteConnection,
) -> anyhow::Result<HashSet<DiffFileReviewReference>> {
    let mut reviewed = HashSet::new();
    for file in request {
        let digest = file.content_id.into_digest();
        let path = file.path.to_str();
        let digest = digest.as_slice();
        let marked = match &file.scope {
            DiffReviewScope::Repository(repository) => {
                let repository = repository.to_str();
                sqlx::query_scalar!(
                    r#"SELECT EXISTS(SELECT 1 FROM git_diff_file_reviews
                     WHERE repository_root = ?1 AND file_path = ?2 AND content_id = ?3) AS "marked!: bool""#,
                    repository,
                    path,
                    digest,
                )
                .fetch_one(&mut *connection)
                .await?
            }
            DiffReviewScope::Text => {
                sqlx::query_scalar!(
                    r#"SELECT EXISTS(SELECT 1 FROM git_diff_text_file_reviews
                     WHERE file_path = ?1 AND content_id = ?2) AS "marked!: bool""#,
                    path,
                    digest,
                )
                .fetch_one(&mut *connection)
                .await?
            }
        };
        if marked {
            reviewed.insert(file.clone());
        }
    }
    Ok(reviewed)
}
