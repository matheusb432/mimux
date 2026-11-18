use gtl_models::{
    diffs::DiffText,
    failure::{DiffTextFailure, ErrorMeta},
};
use sqlx::{Connection as _, SqliteConnection};

/// Unreferenced texts stay available to recent terminal and artifact renders up to this count.
const UNREFERENCED_DIFF_TEXTS_MAX: i64 = 16;

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum StoreDiffTextError {
    #[error(transparent)]
    #[meta(failure)]
    Invalid(#[from] DiffTextFailure),
    #[error(transparent)]
    #[meta(private(Internal))]
    Persistence(#[from] sqlx::Error),
}

/// Validates and stores `text`, then prunes the oldest unreferenced texts.
#[cqrsy::command]
pub async fn execute(
    text: &DiffText,
    connection: &mut SqliteConnection,
) -> Result<(), StoreDiffTextError> {
    super::text_diff::parse_files(text)?;
    let mut transaction = connection.begin_with("BEGIN IMMEDIATE").await?;
    insert_and_prune(text, &mut transaction).await?;
    transaction.commit().await?;
    Ok(())
}

/// Inserts `text`, then prunes the oldest texts no history entry, tab, or cached remote diff
/// references.
pub(super) async fn insert_and_prune(
    text: &DiffText,
    connection: &mut SqliteConnection,
) -> sqlx::Result<()> {
    let text_id = text.id().as_ref();
    let content = text.as_str();
    sqlx::query!(
        "INSERT OR REPLACE INTO git_diff_texts (text_id, content) VALUES (?1, ?2)",
        text_id,
        content,
    )
    .execute(&mut *connection)
    .await?;
    sqlx::query!(
        "DELETE FROM git_diff_texts WHERE id IN (
             SELECT id FROM git_diff_texts
             WHERE text_id NOT IN (
                 SELECT git_render_sources.value FROM git_render_sources
                 JOIN git_recent_renders ON git_recent_renders.source_id = git_render_sources.id
                 WHERE git_render_sources.kind = 'text')
               AND text_id NOT IN (
                 SELECT json_extract(recipe_json, '$.source.value.id') FROM git_viewer_tabs
                 WHERE json_extract(recipe_json, '$.source.kind') = 'text')
               AND text_id NOT IN (SELECT text_id FROM git_github_compare_diffs)
             ORDER BY id DESC
             LIMIT -1 OFFSET ?1)",
        UNREFERENCED_DIFF_TEXTS_MAX,
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}
