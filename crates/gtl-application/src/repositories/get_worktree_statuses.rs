use std::path::PathBuf;

use gtl_models::{
    diffs::CommitId,
    failure::ErrorMeta,
    git::{BranchName, GitHead, GitRange, GitRevision},
    paths::RepositoryRoot,
    projects::comparison::ComparisonRef,
    repository::{
        status::StatusChanges,
        worktree_status::{
            BaseDivergence, PrimaryComparison, UpstreamBranch, UpstreamDivergence, WorktreeBase,
            WorktreeStatus, WorktreeStatuses,
        },
    },
};

use crate::{
    ports::{
        GitBranchUpstreams, GitClient, GitEffect, GitWorktree, ProjectComparisonReader,
        RemoteTipsFingerprint,
    },
    projects::comparison::{self, ComparisonError, ConfiguredComparison},
    repositories::resolve_repository_root::{self, ResolveRepositoryRootError},
};

pub struct GetWorktreeStatuses {
    pub repository_path: PathBuf,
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
        .map(|worktree| read_status(worktree, git))
        .collect();
    Ok(prepared.finish(worktrees))
}

pub struct PreparedWorktreeStatuses {
    pub base: WorktreeBase,
    pub primary_comparison: PrimaryComparison,
    pub worktrees: Vec<PreparedWorktree>,
}

impl PreparedWorktreeStatuses {
    #[must_use]
    pub fn finish(self, worktrees: Vec<WorktreeStatus>) -> WorktreeStatuses {
        WorktreeStatuses::new(self.base, self.primary_comparison, worktrees)
    }
}

/// A worktree with the commits its counts compare against, which also identifies those counts
/// for reuse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedWorktree {
    pub worktree: GitWorktree,
    /// Absent when the worktree has nothing to count against, as
    /// [`BaseDivergence::NoBase`] describes.
    pub base_tip: Option<CommitId>,
    pub upstream: PreparedUpstream,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PreparedUpstream {
    Tracked {
        branch: UpstreamBranch,
        tip: CommitId,
    },
    Gone {
        branch: UpstreamBranch,
        remote_tips: RemoteTipsFingerprint,
    },
    NoUpstream {
        remote_tips: RemoteTipsFingerprint,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeCommits {
    pub base: BaseDivergence,
    pub upstream: UpstreamDivergence,
}

impl WorktreeCommits {
    /// Whether every count was read, so the counts can be reused while their inputs hold.
    #[must_use]
    pub fn is_complete(&self) -> bool {
        self.base != BaseDivergence::Unavailable && self.upstream != UpstreamDivergence::Unavailable
    }
}

impl PreparedWorktree {
    #[must_use]
    pub const fn path(&self) -> &RepositoryRoot {
        &self.worktree.path
    }

    #[must_use]
    pub fn status(&self, commits: WorktreeCommits, changes: StatusChanges) -> WorktreeStatus {
        WorktreeStatus {
            path: self.worktree.path.clone(),
            head: self.worktree.head.clone(),
            base: commits.base,
            upstream: commits.upstream,
            changes,
        }
    }

    /// Its status when nothing about it could be read.
    #[must_use]
    pub fn unavailable(&self) -> WorktreeStatus {
        self.status(
            WorktreeCommits {
                base: BaseDivergence::Unavailable,
                upstream: UpstreamDivergence::Unavailable,
            },
            StatusChanges::Unavailable,
        )
    }
}

pub fn prepare(
    request: GetWorktreeStatuses,
    git: &impl GitClient,
    comparisons: &impl ProjectComparisonReader,
) -> Result<PreparedWorktreeStatuses, GetWorktreeStatusesError> {
    let root = resolve_repository_root::execute(request.repository_path, git)?;
    let facts = git.list_worktree_facts(&root)?;
    let primary = facts.iter().find(|worktree| worktree.is_primary);
    let setting = comparison::configured_comparison(
        primary.map_or(&root, |primary| &primary.path),
        git,
        comparisons,
    )?;
    let primary_comparison = setting
        .project
        .is_some()
        .then(|| comparison_tip(&root, &setting, git))
        .transpose()?;
    let (base, base_tip) = match primary {
        Some(primary) => primary_base(primary)?,
        None => comparison_base(&root, &setting, primary_comparison.as_ref(), git)?,
    };
    let upstreams = git.branch_upstreams(&root)?;
    let worktrees = facts
        .into_iter()
        .map(|worktree| PreparedWorktree {
            base_tip: if worktree.is_primary {
                primary_comparison.as_ref().and_then(ComparisonTip::tip)
            } else {
                base_tip.clone()
            },
            upstream: prepared_upstream(&upstreams, worktree.head.as_ref()),
            worktree,
        })
        .collect();
    Ok(PreparedWorktreeStatuses {
        base,
        primary_comparison: primary_comparison.map_or(
            PrimaryComparison::Unregistered,
            ComparisonTip::into_primary_comparison,
        ),
        worktrees,
    })
}

/// The comparison branch setting, with what it resolved to and that branch's tip.
#[derive(Clone)]
struct ComparisonTip {
    branch: BranchName,
    resolved: Option<(ComparisonRef, CommitId)>,
}

impl ComparisonTip {
    fn tip(&self) -> Option<CommitId> {
        self.resolved.as_ref().map(|(_, tip)| tip.clone())
    }

    fn into_primary_comparison(self) -> PrimaryComparison {
        match self.resolved {
            Some((reference, _)) => PrimaryComparison::Branch(reference),
            None => PrimaryComparison::Missing(self.branch),
        }
    }
}

/// The primary checkout's branch, or its commit when detached.
fn primary_base(
    primary: &GitWorktree,
) -> Result<(WorktreeBase, Option<CommitId>), ComparisonError> {
    let commit = primary
        .commit
        .clone()
        .ok_or_else(|| ComparisonError::Unborn {
            path: primary.path.clone(),
        })?;
    let base = match &primary.head {
        Some(GitHead::Branch(branch)) => WorktreeBase::Branch {
            primary: primary.path.clone(),
            branch: branch.clone(),
        },
        Some(GitHead::Detached) | None => WorktreeBase::Detached {
            primary: primary.path.clone(),
            commit: commit.clone(),
        },
    };
    Ok((base, Some(commit)))
}

/// The comparison branch, for a repository with no primary checkout.
fn comparison_base(
    root: &RepositoryRoot,
    setting: &ConfiguredComparison,
    primary_comparison: Option<&ComparisonTip>,
    git: &impl GitClient,
) -> anyhow::Result<(WorktreeBase, Option<CommitId>)> {
    let comparison = match primary_comparison {
        Some(comparison) => comparison.clone(),
        None => comparison_tip(root, setting, git)?,
    };
    Ok(match comparison.resolved {
        Some((reference, tip)) => (WorktreeBase::Comparison { reference }, Some(tip)),
        None => (
            WorktreeBase::MissingComparison {
                branch: comparison.branch,
            },
            None,
        ),
    })
}

fn comparison_tip(
    root: &RepositoryRoot,
    setting: &ConfiguredComparison,
    git: &impl GitClient,
) -> anyhow::Result<ComparisonTip> {
    let resolved = match comparison::resolve_comparison_ref(root, &setting.branch, git)? {
        Some(reference) => {
            let tip = git.resolve_commit_id(root, &reference.revision())?;
            Some((reference, tip))
        }
        None => None,
    };
    Ok(ComparisonTip {
        branch: setting.branch.branch_name(),
        resolved,
    })
}

fn prepared_upstream(upstreams: &GitBranchUpstreams, head: Option<&GitHead>) -> PreparedUpstream {
    let remote_tips = upstreams.remote_tips;
    let target = head
        .and_then(GitHead::branch)
        .and_then(|branch| upstreams.upstreams.get(branch));
    match target {
        Some(target) => match &target.tip {
            Some(tip) => PreparedUpstream::Tracked {
                branch: target.branch.clone(),
                tip: tip.clone(),
            },
            None => PreparedUpstream::Gone {
                branch: target.branch.clone(),
                remote_tips,
            },
        },
        None => PreparedUpstream::NoUpstream { remote_tips },
    }
}

pub fn read_status(worktree: &PreparedWorktree, git: &impl GitClient) -> WorktreeStatus {
    let commits = read_commits(worktree, git);
    let changes = read_changes(&worktree.worktree.path, git);
    worktree.status(commits, changes)
}

pub fn read_commits(worktree: &PreparedWorktree, git: &impl GitClient) -> WorktreeCommits {
    let path = &worktree.worktree.path;
    let Some(commit) = &worktree.worktree.commit else {
        return WorktreeCommits {
            base: match worktree.base_tip {
                Some(_) => BaseDivergence::Unavailable,
                None => BaseDivergence::NoBase,
            },
            upstream: UpstreamDivergence::Unavailable,
        };
    };
    let divergence = |tip: &CommitId| {
        git.ahead_behind(
            path,
            &GitRange::three_dot(&GitRevision::from(tip), &GitRevision::from(commit)),
        )
        .ok()
        .flatten()
    };
    let local_only = || git.local_only_commit_count(path, commit).ok();
    let base = match &worktree.base_tip {
        Some(tip) => divergence(tip).map_or(BaseDivergence::Unavailable, BaseDivergence::Counted),
        None => BaseDivergence::NoBase,
    };
    let upstream = match &worktree.upstream {
        PreparedUpstream::Tracked { branch, tip } => {
            divergence(tip).map_or(UpstreamDivergence::Unavailable, |counts| {
                UpstreamDivergence::Tracked {
                    upstream: branch.clone(),
                    counts,
                }
            })
        }
        PreparedUpstream::Gone { branch, .. } => {
            local_only().map_or(UpstreamDivergence::Unavailable, |local_only| {
                UpstreamDivergence::Gone {
                    upstream: branch.clone(),
                    local_only,
                }
            })
        }
        PreparedUpstream::NoUpstream { .. } => local_only()
            .map_or(UpstreamDivergence::Unavailable, |local_only| {
                UpstreamDivergence::NoUpstream { local_only }
            }),
    };
    WorktreeCommits { base, upstream }
}

pub fn read_changes(path: &RepositoryRoot, git: &impl GitClient) -> StatusChanges {
    match git.working_tree(path) {
        Ok(GitEffect::Applied(tree)) => StatusChanges::from_files(&tree.files),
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
        let worktree = PreparedWorktree {
            worktree: GitWorktree {
                path: repository_root("//fixture.invalid/repositories/missing"),
                is_primary: false,
                head: None,
                commit: None,
            },
            base_tip: Some(tip),
            upstream: PreparedUpstream::NoUpstream {
                remote_tips: RemoteTipsFingerprint::default(),
            },
        };
        let status = read_status(&worktree, &git);
        assert_eq!(status, worktree.unavailable());
        let prepared = PreparedWorktreeStatuses {
            base: WorktreeBase::Comparison {
                reference: ComparisonRef::Local(branch_name("main")),
            },
            primary_comparison: PrimaryComparison::Unregistered,
            worktrees: Vec::new(),
        };
        assert_eq!(prepared.finish(vec![status]).worktrees().len(), 1);
    }
}
