use gtl_models::{
    diffs::{
        DiffReviewContentId, ReviewCommentAnchor, ReviewCommentId, ReviewCommentLines,
        ReviewCommentSide, ReviewCommentText,
    },
    paths::RepositoryRelativePath,
};
use sqlx::SqliteConnection;

use super::{ReviewComment, ReviewComparison};

pub struct ListReviewComments<'request> {
    pub comparison: &'request ReviewComparison,
    pub paths: &'request [RepositoryRelativePath],
}

#[derive(Debug, thiserror::Error)]
pub enum ListReviewCommentsError {
    #[error(transparent)]
    Storage(#[from] sqlx::Error),
    #[error("stored review comment {id} has an invalid {field}")]
    InvalidRow { id: i64, field: &'static str },
}

#[cqrsy::query]
pub async fn execute(
    request: &ListReviewComments<'_>,
    connection: &mut SqliteConnection,
) -> Result<Vec<ReviewComment>, ListReviewCommentsError> {
    let comparison = request.comparison.as_str();
    let mut comments = Vec::new();
    for path in request.paths {
        let file_path = path.to_str();
        let rows = sqlx::query_as!(
            StoredRow,
            r#"SELECT id AS "id!", content_id, side, first_line AS "first_line: u32",
                      last_line AS "last_line: u32", excerpt_json, body
             FROM git_review_comments WHERE comparison = ?1 AND file_path = ?2 ORDER BY id"#,
            comparison,
            file_path,
        )
        .fetch_all(&mut *connection)
        .await?;
        for row in rows {
            comments.push(row.decode(path)?);
        }
    }
    Ok(comments)
}

struct StoredRow {
    id: i64,
    content_id: Vec<u8>,
    side: String,
    first_line: u32,
    last_line: u32,
    excerpt_json: String,
    body: String,
}

impl StoredRow {
    fn decode(
        self,
        path: &RepositoryRelativePath,
    ) -> Result<ReviewComment, ListReviewCommentsError> {
        let id = self.id;
        let invalid = |field| ListReviewCommentsError::InvalidRow { id, field };
        Ok(ReviewComment {
            id: ReviewCommentId::try_new(id).map_err(|_| invalid("id"))?,
            path: path.clone(),
            content_id: DiffReviewContentId::from_digest(
                self.content_id
                    .try_into()
                    .map_err(|_| invalid("content_id"))?,
            ),
            anchor: ReviewCommentAnchor {
                side: match self.side.as_str() {
                    "old" => ReviewCommentSide::Old,
                    "new" => ReviewCommentSide::New,
                    _ => return Err(invalid("side")),
                },
                lines: ReviewCommentLines::try_new(self.first_line, self.last_line)
                    .map_err(|_| invalid("lines"))?,
            },
            excerpt: serde_json::from_str(&self.excerpt_json).map_err(|_| invalid("excerpt"))?,
            text: ReviewCommentText::try_new(self.body).map_err(|_| invalid("body"))?,
        })
    }
}
