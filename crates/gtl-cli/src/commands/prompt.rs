//! Prints the current repository's status as a compact shell-prompt segment.

use std::{fmt::Write as _, time::Duration};

use anyhow::Context as _;
use gtl_models::{
    git::CommitCount,
    repository::status::{RepositoryStatus, StatusChanges, StatusHead, StatusUpstream},
};
use gtl_wire::v1;

use crate::{
    ExitCode,
    commands::{canonical_working_directory, managed::StatusResult},
    failure::CommandFailure,
    server_client::ServerClient,
};

/// Prints the segment for the working directory's repository, and nothing on failure.
#[must_use]
pub fn run(deadline: Duration) -> ExitCode {
    match read_status(deadline) {
        Ok(Some(result)) => {
            let segment = format_segment(&result);
            if !segment.is_empty() {
                println!("{segment}");
            }
            ExitCode::Ok
        }
        Ok(None) => ExitCode::Unavailable,
        Err(error) => CommandFailure::from_error(&error).exit(),
    }
}

/// Returns `None` when gtl-server does not answer before `deadline`.
fn read_status(deadline: Duration) -> anyhow::Result<Option<StatusResult>> {
    let directory = canonical_working_directory()?;
    let request = v1::GetRepositoryStatusRequest {
        repository_path: directory.to_string_lossy().into_owned(),
    };
    let Some(response) = ServerClient::get_repository_status_within(request, deadline)? else {
        return Ok(None);
    };
    let result = response
        .results
        .into_iter()
        .next()
        .context("the git module returned no repository status")?;
    crate::commands::managed::status_result_from_grpc(result).map(Some)
}

/// `!` for tracked changes, `?` for untracked files, then `⇡N` for commits ahead of upstream.
fn format_segment(result: &StatusResult) -> String {
    let RepositoryStatus::Present { head, changes } = result.repository() else {
        return String::new();
    };
    let mut segment = match changes {
        StatusChanges::Changed { .. } => changes.symbols().to_owned(),
        StatusChanges::Clean | StatusChanges::Unavailable => String::new(),
    };
    if let StatusHead::Branch {
        upstream: StatusUpstream::Tracking { ahead, .. },
        ..
    } = head
        && *ahead != CommitCount::default()
    {
        let _ = write!(segment, "⇡{ahead}");
    }
    segment
}

#[cfg(test)]
mod tests {
    use gtl_models::{
        git::{BranchName, GitRefName},
        paths::ProjectName,
        repository::PathCount,
    };

    use super::*;

    fn branch(ahead: u64) -> StatusHead {
        StatusHead::Branch {
            name: BranchName::try_new("main").unwrap(),
            upstream: StatusUpstream::Tracking {
                reference: GitRefName::try_new("origin/main").unwrap(),
                ahead: CommitCount::new(ahead),
            },
        }
    }

    fn changed(tracked: u64, untracked: u64) -> StatusChanges {
        StatusChanges::from_counts(PathCount::new(tracked), PathCount::new(untracked))
    }

    fn segment(head: StatusHead, changes: StatusChanges) -> String {
        format_segment(&StatusResult::present(
            ProjectName::try_new("repo").unwrap(),
            head,
            changes,
        ))
    }

    #[test]
    fn a_clean_repository_level_with_upstream_prints_nothing() {
        assert_eq!(segment(branch(0), StatusChanges::Clean), "");
    }

    #[test]
    fn changes_precede_the_ahead_count() {
        assert_eq!(segment(branch(2), changed(3, 0)), "!⇡2");
        assert_eq!(segment(branch(0), changed(0, 1)), "?");
        assert_eq!(segment(branch(1), changed(1, 1)), "!?⇡1");
    }

    #[test]
    fn heads_without_an_upstream_and_unavailable_reads_add_nothing() {
        assert_eq!(segment(StatusHead::Detached, changed(1, 0)), "!");
        assert_eq!(
            segment(
                StatusHead::Branch {
                    name: BranchName::try_new("main").unwrap(),
                    upstream: StatusUpstream::Missing,
                },
                StatusChanges::Clean,
            ),
            ""
        );
        assert_eq!(
            segment(StatusHead::Unavailable, StatusChanges::Unavailable),
            ""
        );
    }

    #[test]
    fn an_absent_repository_prints_nothing() {
        assert_eq!(
            format_segment(&StatusResult::absent(ProjectName::try_new("repo").unwrap())),
            ""
        );
    }
}
