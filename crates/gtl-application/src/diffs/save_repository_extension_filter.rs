//! Replaces the extension filter saved for one repository root in the git module's database.

use anyhow::Context as _;
use gtl_models::{diffs::ExtensionFilter, paths::RepositoryRoot};
use sqlx::SqliteConnection;

pub struct SaveRepositoryExtensionFilter<'a> {
    pub repository: &'a RepositoryRoot,
    /// An inactive filter deletes the saved row.
    pub filter: &'a ExtensionFilter,
}

#[cqrsy::command]
pub async fn execute(
    request: &SaveRepositoryExtensionFilter<'_>,
    connection: &mut SqliteConnection,
) -> anyhow::Result<()> {
    let repository_root = request
        .repository
        .to_str()
        .context("cannot save an extension filter for a non-UTF-8 repository path")?;
    if !request.filter.is_active() {
        sqlx::query!(
            "DELETE FROM git_repository_extension_filters WHERE repository_root = ?1",
            repository_root,
        )
        .execute(&mut *connection)
        .await?;
        return Ok(());
    }
    let extensions_json = serde_json::to_string(request.filter.extensions())?;
    let mode = request.filter.mode().as_str();
    sqlx::query!(
        "INSERT INTO git_repository_extension_filters (repository_root, mode, extensions_json) VALUES (?1, ?2, ?3)
         ON CONFLICT (repository_root) DO UPDATE SET mode = excluded.mode, extensions_json = excluded.extensions_json",
        repository_root,
        mode,
        extensions_json,
    )
    .execute(&mut *connection)
    .await?;
    Ok(())
}
