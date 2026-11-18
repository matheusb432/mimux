use std::path::PathBuf;

use gtl_models::{
    diffs::CommitId,
    failure::ErrorMeta,
    git::{AheadBehind, BranchName, GitHead, GitRange, GitRevision},
    paths::RepositoryRoot,
    repository::{
        PathCount,
        status::StatusChanges,
        worktree_status::{WorktreeStatus, WorktreeStatusFilter, WorktreeStatuses},
    },
};

use crate::{
    ports::{GitClient, GitEffect, GitWorktree, ProjectComparisonReader},
    projects::comparison::{self, ComparisonError},
    repositories::resolve_repository_root::{self, ResolveRepositoryRootError},
};

pub struct GetWorktreeStatuses {
    pub repository_path: PathBuf,
    pub filter: WorktreeStatusFilter,
}

#[derive(Debug, thiserror::Error, ErrorMeta)]
pub enum GetWorktreeStatusesError {
    #[error(transparent)]
    #[meta(transparent)]
    Repository(#[from] ResolveRepositoryRootError),
    #[error(transparent)]
    #[meta(transparent)]
    Comparison(#[from] ComparisonError),
    #[error(transparent)]
    #[meta(private(Internal))]
    Unexpected(#[from] anyhow::Error),
}

#[cqrsy::query]
pub fn execute(
    request: GetWorktreeStatuses,
    git: &impl GitClient,
    comparisons: &impl ProjectComparisonReader,
) -> Result<WorktreeStatuses, GetWorktreeStatusesError> {
    let prepared = prepare(request, git, comparisons)?;
    let worktrees = prepared
        .worktrees
        .iter()
        .cloned()
        .map(|worktree| read_status(worktree, &prepared.comparison_tip, git))
        .collect();
    Ok(prepared.finish(worktrees))
}

pub struct PreparedWorktreeStatuses {
    pub comparison: GitHead,
    pub comparison_tip: CommitId,
    pub worktrees: Vec<GitWorktree>,
    pub filter: WorktreeStatusFilter,
}

impl PreparedWorktreeStatuses {
    #[must_use]
    pub fn finish(self, worktrees: Vec<WorktreeStatus>) -> WorktreeStatuses {
        WorktreeStatuses::new(self.comparison, worktrees, self.filter)
    }
}

pub fn prepare(
    request: GetWorktreeStatuses,
    git: &impl GitClient,
    comparisons: &impl ProjectComparisonReader,
) -> Result<PreparedWorktreeStatuses, GetWorktreeStatusesError> {
    let root = resolve_repository_root::execute(request.repository_path, git)?;
    let (comparison, tip) = comparison_tip(&root, git, comparisons)?;
    let worktrees = git.list_worktree_facts(&root)?;
    Ok(PreparedWorktreeStatuses {
        comparison,
        comparison_tip: tip,
        worktrees,
        filter: request.filter,
    })
}

fn comparison_tip(
    root: &RepositoryRoot,
    git: &impl GitClient,
    comparisons: &impl ProjectComparisonReader,
) -> Result<(GitHead, CommitId), ComparisonError> {
    let setting = comparison::configured_comparison(root, git, comparisons)?;
    let (head, revision) = if setting.project.is_some() {
        let revision = setting.branch.revision();
        if !git.revision_exists(root, &revision)? {
            return Err(ComparisonError::MissingBranch {
                path: root.clone(),
                branch: setting.branch,
                project: setting.project,
            });
        }
        let branch =
            BranchName::try_new(setting.branch.to_string()).map_err(anyhow::Error::from)?;
        (GitHead::Branch(branch), revision)
    } else {
        let head = git.current_branch(root)?;
        let revision = head
            .branch()
            .map_or_else(GitRevision::head, GitRevision::local_branch);
        if !git.revision_exists(root, &revision)? {
            return Err(ComparisonError::Unborn { path: root.clone() });
        }
        (head, revision)
    };
    Ok((head, git.resolve_commit_id(root, &revision)?))
}

pub fn read_status(worktree: GitWorktree, tip: &CommitId, git: &impl GitClient) -> WorktreeStatus {
    let divergence = read_divergence(&worktree, tip, git);
    let changes = read_changes(&worktree.path, git);
    WorktreeStatus {
        path: worktree.path,
        head: worktree.head,
        divergence,
        changes,
    }
}

pub fn read_divergence(
    worktree: &GitWorktree,
    tip: &CommitId,
    git: &impl GitClient,
) -> Option<AheadBehind> {
    worktree.commit.as_ref().and_then(|commit| {
        git.ahead_behind(
            &worktree.path,
            &GitRange::three_dot(&GitRevision::from(tip), &GitRevision::from(commit)),
        )
        .ok()
        .flatten()
    })
}

pub fn read_changes(path: &RepositoryRoot, git: &impl GitClient) -> StatusChanges {
    match git.working_tree(path) {
        Ok(GitEffect::Applied(tree)) => {
            let untracked = tree.files.iter().filter(|file| file.is_untracked()).count();
            StatusChanges::from_counts(
                PathCount::from_len(tree.files.len() - untracked),
                PathCount::from_len(untracked),
            )
        }
        Ok(GitEffect::Rejected(_)) | Err(_) => StatusChanges::Unavailable,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::utils::{ScriptedGitClient, branch_name, repository_root};

    #[test]
    fn unavailable_worktree_remains_visible_without_graph_reads() {
        let git = ScriptedGitClient::new(vec![ScriptedGitClient::rejected("missing")]);
        let tip = CommitId::try_new("1234567890123456789012345678901234567890").unwrap();
        let status = read_status(
            GitWorktree {
                path: repository_root("//fixture.invalid/repositories/missing"),
                head: None,
                commit: None,
            },
            &tip,
            &git,
        );
        assert_eq!(status.divergence, None);
        assert_eq!(status.changes, StatusChanges::Unavailable);
        let prepared = PreparedWorktreeStatuses {
            comparison: GitHead::Branch(branch_name("main")),
            comparison_tip: tip,
            worktrees: Vec::new(),
            filter: WorktreeStatusFilter::Active,
        };
        assert_eq!(prepared.finish(vec![status]).worktrees().len(), 1);
    }
}
