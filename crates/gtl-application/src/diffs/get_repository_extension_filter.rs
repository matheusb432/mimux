//! Reads the extension filter saved for one repository root in the git module's database.

use anyhow::Context as _;
use gtl_models::{
    diffs::{ExtensionFilter, FileExtensions},
    paths::RepositoryRoot,
};
use sqlx::SqliteConnection;

#[cqrsy::query]
pub async fn execute(
    repository: &RepositoryRoot,
    connection: &mut SqliteConnection,
) -> anyhow::Result<ExtensionFilter> {
    // Saving rejects non-UTF-8 roots, so none can have a saved filter.
    let Some(repository_root) = repository.to_str() else {
        return Ok(ExtensionFilter::default());
    };
    let saved = sqlx::query!(
        "SELECT mode, extensions_json FROM git_repository_extension_filters WHERE repository_root = ?1",
        repository_root,
    )
    .fetch_optional(&mut *connection)
    .await?;
    let Some(saved) = saved else {
        return Ok(ExtensionFilter::default());
    };
    let mode = saved
        .mode
        .parse()
        .context("invalid saved extension filter mode")?;
    let extensions = serde_json::from_str::<Vec<String>>(&saved.extensions_json)
        .context("invalid saved extension filter extensions")?;
    Ok(ExtensionFilter::new(mode, FileExtensions::new(extensions)))
}
