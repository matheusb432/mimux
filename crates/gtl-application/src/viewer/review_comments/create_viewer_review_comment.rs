use gtl_models::{
    diffs::{
        DiffReviewContentId, ReviewCommentAnchor, ReviewCommentExcerpt, ReviewCommentId,
        ReviewCommentText,
    },
    failure::{ErrorMeta, Failure, Resource, ViewerFailure},
    paths::RepositoryRelativePath,
    viewer::DiffDensity,
};
use gtl_wire::viewer::review_comments::CreateViewerReviewComment;
use sqlx::{Connection as _, SqliteConnection};

use super::{REVIEW_COMMENTS_PER_COMPARISON_MAX, ReviewComparison, anchor};
use crate::{
    diffs::FullContextDiffState,
    ports::{UserSettingsLoadError, UserSettingsReader},
    viewer::{
        ViewerState, ViewerStateError,
        diff_view::{file_by_id, selected_lines},
        shell,
    },
};

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum CreateViewerReviewCommentError {
    #[error(transparent)]
    #[meta(transparent)]
    Settings(#[from] UserSettingsLoadError),
    #[error(transparent)]
    #[meta(transparent)]
    State(#[from] ViewerStateError),
    #[error("the viewer identity changed")]
    #[meta(failure = Failure::Changed)]
    Changed,
    #[error("the diff source is still being prepared")]
    #[meta(failure = ViewerFailure::SourcePreparing)]
    Preparing,
    #[error("the file is not present in the current diff")]
    #[meta(failure = Failure::Gone { resource: Resource::DiffFile })]
    MissingFile,
    #[error("the comment's lines are not one run on one side of a single hunk")]
    #[meta(failure = ViewerFailure::ReviewCommentAnchorInvalid)]
    AnchorInvalid,
    #[error("the tab's comparison cannot be encoded as a review key")]
    #[meta(private(Internal))]
    ComparisonUnavailable,
    #[error("the comparison holds the most review comments it can keep")]
    #[meta(failure = ViewerFailure::ReviewCommentsFull { comments_max: REVIEW_COMMENTS_PER_COMPARISON_MAX })]
    Full,
    #[error(transparent)]
    #[meta(private(Internal))]
    Storage(#[from] sqlx::Error),
    #[error(transparent)]
    #[meta(private(Internal))]
    Encode(#[from] serde_json::Error),
    #[error("SQLite assigned the invalid review comment ID {id}")]
    #[meta(private(Internal))]
    InvalidId { id: i64 },
}

#[cqrsy::command]
pub async fn execute(
    request: &CreateViewerReviewComment,
    connection: &mut SqliteConnection,
    state: &ViewerState,
    settings: &impl UserSettingsReader,
) -> Result<ReviewCommentId, CreateViewerReviewCommentError> {
    let options = settings.load()?.viewer_render_options();
    let (snapshot, recipe) = state
        .inspect(|session| {
            let current = session.active_content_identity()?;
            if !shell::identity_matches(request.identity, current, options) {
                return None;
            }
            let recipe = session.tab(current.tab_id())?.recipe.clone();
            Some((session.active_content_snapshot()?, recipe))
        })?
        .ok_or(CreateViewerReviewCommentError::Changed)?;
    let view = snapshot.view();
    if options.density() == DiffDensity::Full
        && matches!(view.full_context, FullContextDiffState::Deferred(_))
    {
        return Err(CreateViewerReviewCommentError::Preparing);
    }
    let file =
        file_by_id(view, &request.file).ok_or(CreateViewerReviewCommentError::MissingFile)?;
    let lines = selected_lines(file, request.identity.render_options.density);
    let rows = anchor::SideLineRows::new(lines.index(), request.anchor.side)
        .locate(lines.index(), request.anchor)
        .ok_or(CreateViewerReviewCommentError::AnchorInvalid)?;
    let comparison = ReviewComparison::for_recipe(&recipe)
        .ok_or(CreateViewerReviewCommentError::ComparisonUnavailable)?;
    let content_id = crate::diffs::review::file_review(&view.origin.review_scope(), file)
        .reference
        .content_id;
    let id = insert(
        connection,
        &StoredComment {
            comparison: &comparison,
            path: &file.path,
            content_id,
            anchor: request.anchor,
            excerpt: &anchor::excerpt(lines, rows),
            text: &request.text,
        },
    )
    .await?;
    state.mark_shell_changed()?;
    Ok(id)
}

struct StoredComment<'comment> {
    comparison: &'comment ReviewComparison,
    path: &'comment RepositoryRelativePath,
    content_id: DiffReviewContentId,
    anchor: ReviewCommentAnchor,
    excerpt: &'comment ReviewCommentExcerpt,
    text: &'comment ReviewCommentText,
}

async fn insert(
    connection: &mut SqliteConnection,
    comment: &StoredComment<'_>,
) -> Result<ReviewCommentId, CreateViewerReviewCommentError> {
    let comparison = comment.comparison.as_str();
    let path = comment.path.to_str();
    let content_id = comment.content_id.into_digest();
    let content_id = content_id.as_slice();
    let side = comment.anchor.side.as_str();
    let first_line = comment.anchor.lines.first().get();
    let last_line = comment.anchor.lines.last().get();
    let excerpt_json = serde_json::to_string(comment.excerpt)?;
    let body = comment.text.as_str();
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    let count = sqlx::query_scalar!(
        r#"SELECT count(*) AS "count!: i64" FROM git_review_comments WHERE comparison = ?1"#,
        comparison,
    )
    .fetch_one(&mut *transaction)
    .await?;
    if count >= i64::from(REVIEW_COMMENTS_PER_COMPARISON_MAX) {
        return Err(CreateViewerReviewCommentError::Full);
    }
    let id = sqlx::query!(
        "INSERT INTO git_review_comments
         (comparison, file_path, content_id, side, first_line, last_line, excerpt_json, body)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        comparison,
        path,
        content_id,
        side,
        first_line,
        last_line,
        excerpt_json,
        body,
    )
    .execute(&mut *transaction)
    .await?
    .last_insert_rowid();
    transaction.commit().await?;
    ReviewCommentId::try_new(id).map_err(|_| CreateViewerReviewCommentError::InvalidId { id })
}
