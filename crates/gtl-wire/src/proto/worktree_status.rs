use gtl_models::{
    git::{AheadBehind, CommitCount, GitHead},
    paths::RepositoryRoot,
    repository::worktree_status::{WorktreeStatus, WorktreeStatusFilter, WorktreeStatuses},
};

use super::repository_status::{decode_changes, encode_changes};
use crate::v1;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("protobuf message holds an invalid worktree status")]
pub struct WorktreeStatusCodecError;

#[must_use]
pub fn encode_statuses(statuses: &WorktreeStatuses) -> v1::GetWorktreeStatusesResponse {
    v1::GetWorktreeStatusesResponse {
        comparison: statuses.comparison().to_string(),
        worktrees: statuses
            .worktrees()
            .iter()
            .map(|status| v1::WorktreeStatus {
                path: status.path.to_string(),
                head: status.head.as_ref().map(ToString::to_string),
                divergence: status.divergence.map(|counts| v1::WorktreeDivergence {
                    ahead: counts.ahead.into_inner(),
                    behind: counts.behind.into_inner(),
                }),
                changes: Some(encode_changes(status.changes)),
            })
            .collect(),
    }
}

pub fn decode_statuses(
    response: v1::GetWorktreeStatusesResponse,
) -> Result<WorktreeStatuses, WorktreeStatusCodecError> {
    let comparison =
        GitHead::try_from(response.comparison).map_err(|_| WorktreeStatusCodecError)?;
    let worktrees = response
        .worktrees
        .into_iter()
        .map(|status| {
            Ok(WorktreeStatus {
                path: RepositoryRoot::try_new(status.path.into())
                    .map_err(|_| WorktreeStatusCodecError)?,
                head: status
                    .head
                    .map(GitHead::try_from)
                    .transpose()
                    .map_err(|_| WorktreeStatusCodecError)?,
                divergence: status.divergence.map(|counts| AheadBehind {
                    ahead: CommitCount::new(counts.ahead),
                    behind: CommitCount::new(counts.behind),
                }),
                changes: decode_changes(status.changes.ok_or(WorktreeStatusCodecError)?)
                    .map_err(|_| WorktreeStatusCodecError)?,
            })
        })
        .collect::<Result<Vec<_>, WorktreeStatusCodecError>>()?;
    Ok(WorktreeStatuses::new(
        comparison,
        worktrees,
        WorktreeStatusFilter::All,
    ))
}

#[cfg(test)]
mod tests {
    use gtl_models::repository::status::StatusChanges;

    use super::*;

    fn response() -> v1::GetWorktreeStatusesResponse {
        v1::GetWorktreeStatusesResponse {
            comparison: "main".into(),
            worktrees: vec![v1::WorktreeStatus {
                path: "//fixture.invalid/repositories/feature".into(),
                head: Some("feature".into()),
                divergence: Some(v1::WorktreeDivergence {
                    ahead: 2,
                    behind: 1,
                }),
                changes: Some(encode_changes(StatusChanges::Clean)),
            }],
        }
    }

    #[test]
    fn preserves_local_counts_and_explicitly_unavailable_facts() {
        let original = response();
        assert_eq!(
            encode_statuses(&decode_statuses(original.clone()).unwrap()),
            original
        );
        let mut unavailable = original;
        unavailable.worktrees[0].head = None;
        unavailable.worktrees[0].divergence = None;
        unavailable.worktrees[0].changes = Some(encode_changes(StatusChanges::Unavailable));
        assert_eq!(
            encode_statuses(&decode_statuses(unavailable.clone()).unwrap()),
            unavailable
        );
    }

    #[test]
    fn rejects_invalid_paths_heads_and_missing_required_changes() {
        let mut invalid = response();
        invalid.comparison.clear();
        assert!(decode_statuses(invalid).is_err());
        let mut invalid = response();
        invalid.worktrees[0].path = "relative".into();
        assert!(decode_statuses(invalid).is_err());
        let mut invalid = response();
        invalid.worktrees[0].head = Some(String::new());
        assert!(decode_statuses(invalid).is_err());
        let mut invalid = response();
        invalid.worktrees[0].changes = None;
        assert!(decode_statuses(invalid).is_err());
        let mut invalid = response();
        invalid.worktrees[0].changes = Some(v1::RepositoryStatusChanges { state: None });
        assert!(decode_statuses(invalid).is_err());
    }
}
