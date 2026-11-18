use anyhow::Context as _;
use gtl_models::{
    diffs::DiffTextId,
    failure::{ErrorMeta, RemoteDiffFailure},
};
use sqlx::SqliteConnection;

use super::remote_diff::{GitHubApiRequest, RemoteDiffKey, StoredRemoteDiff};

/// Raw caller input naming a hosted repository and the revisions to compare.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolveRemoteDiff {
    pub origin: String,
    pub range: String,
    /// Fetch again even when a cached copy exists.
    pub refresh: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RemoteDiffResolution {
    Stored(StoredRemoteDiff),
    /// The caller sends this request once and stores GitHub's answer with `store_remote_diff`.
    Fetch(GitHubApiRequest),
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum ResolveRemoteDiffError {
    #[error(transparent)]
    #[meta(failure)]
    Remote(#[from] RemoteDiffFailure),
    #[error(transparent)]
    #[meta(private(Internal))]
    Unexpected(#[from] anyhow::Error),
}

/// Answers with the cached diff, marking it most recently used, or with the GitHub request that
/// fetches it when no copy exists or `refresh` is set.
#[cqrsy::command]
pub async fn execute(
    request: &ResolveRemoteDiff,
    connection: &mut SqliteConnection,
) -> Result<RemoteDiffResolution, ResolveRemoteDiffError> {
    let key = RemoteDiffKey::parse(&request.origin, &request.range)?;
    if !request.refresh
        && let Some(id) = use_cached_text_id(&key, connection).await?
    {
        return Ok(RemoteDiffResolution::Stored(StoredRemoteDiff {
            id,
            label: key.label(),
        }));
    }
    Ok(RemoteDiffResolution::Fetch(key.compare_request()))
}

async fn use_cached_text_id(
    key: &RemoteDiffKey,
    connection: &mut SqliteConnection,
) -> anyhow::Result<Option<DiffTextId>> {
    let repository = key.repository.to_string();
    let base = key.range.base.as_str();
    let head = key.range.head.as_str();
    sqlx::query_scalar!(
        "UPDATE git_github_compare_diffs
         SET used_order = (SELECT max(used_order) + 1 FROM git_github_compare_diffs)
         WHERE repository = ?1 AND base = ?2 AND head = ?3
           AND text_id IN (SELECT text_id FROM git_diff_texts)
         RETURNING text_id",
        repository,
        base,
        head,
    )
    .fetch_optional(&mut *connection)
    .await?
    .map(|text_id| {
        DiffTextId::try_new(text_id).context("cached remote diff has an invalid text ID")
    })
    .transpose()
}
