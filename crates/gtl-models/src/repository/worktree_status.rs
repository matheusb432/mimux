use serde::{
    Serialize,
    ser::{SerializeMap as _, SerializeStruct as _},
};

use crate::{
    diffs::CommitId,
    git::{AheadBehind, BranchName, CommitCount, GitHead, GitRefName, RemoteName},
    paths::RepositoryRoot,
    projects::comparison::ComparisonRef,
    repository::status::StatusChanges,
};

/// What a repository's linked worktrees are compared with to count their own commits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorktreeBase {
    /// The branch checked out in the primary checkout.
    Branch {
        primary: RepositoryRoot,
        branch: BranchName,
    },
    /// The commit the primary checkout's detached `HEAD` points at.
    Detached {
        primary: RepositoryRoot,
        commit: CommitId,
    },
    /// What the comparison branch resolved to, when no primary checkout holds a commit, as in a
    /// bare repository.
    Comparison { reference: ComparisonRef },
    /// Nothing, when no primary checkout holds a commit and the comparison branch resolves to no
    /// branch.
    MissingComparison { branch: BranchName },
}

impl WorktreeBase {
    #[must_use]
    pub const fn primary(&self) -> Option<&RepositoryRoot> {
        match self {
            Self::Branch { primary, .. } | Self::Detached { primary, .. } => Some(primary),
            Self::Comparison { .. } | Self::MissingComparison { .. } => None,
        }
    }

    /// The branch name, or `HEAD` for a detached primary checkout.
    #[must_use]
    pub fn label(&self) -> String {
        match self {
            Self::Branch { branch, .. } | Self::MissingComparison { branch } => branch.to_string(),
            Self::Comparison { reference } => reference.to_string(),
            Self::Detached { .. } => GitHead::Detached.to_string(),
        }
    }
}

impl Serialize for WorktreeBase {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut state = serializer.serialize_map(Some(3))?;
        match self {
            Self::Branch { primary, branch } => {
                state.serialize_entry("Kind", "PrimaryBranch")?;
                state.serialize_entry("Primary", primary)?;
                state.serialize_entry("Branch", branch)?;
            }
            Self::Detached { primary, commit } => {
                state.serialize_entry("Kind", "PrimaryDetached")?;
                state.serialize_entry("Primary", primary)?;
                state.serialize_entry("Commit", commit)?;
            }
            Self::Comparison { reference } => {
                state.serialize_entry("Kind", "Comparison")?;
                state.serialize_entry("Branch", &reference.to_string())?;
            }
            Self::MissingComparison { branch } => {
                state.serialize_entry("Kind", "MissingComparison")?;
                state.serialize_entry("Branch", branch)?;
            }
        }
        state.end()
    }
}

/// A worktree's commits against its base: the primary checkout's branch for linked worktrees,
/// and the project's comparison branch for the primary checkout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BaseDivergence {
    Counted(AheadBehind),
    /// Nothing to count against: the primary checkout of a repository without a registered
    /// project or whose comparison branch resolves to no branch, and every worktree whose base is
    /// [`WorktreeBase::MissingComparison`].
    NoBase,
    Unavailable,
}

impl Serialize for BaseDivergence {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut state = serializer.serialize_map(None)?;
        match self {
            Self::Counted(counts) => {
                state.serialize_entry("State", "Counted")?;
                state.serialize_entry("Ahead", &counts.ahead)?;
                state.serialize_entry("Behind", &counts.behind)?;
            }
            Self::NoBase => state.serialize_entry("State", "NoBase")?,
            Self::Unavailable => state.serialize_entry("State", "Unavailable")?,
        }
        state.end()
    }
}

/// What the primary checkout is compared with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PrimaryComparison {
    /// No registered project owns the repository, so it has no comparison branch.
    Unregistered,
    /// What the project's comparison branch resolved to.
    Branch(ComparisonRef),
    /// The project's comparison branch, which resolves to no branch in the repository.
    Missing(BranchName),
}

impl Serialize for PrimaryComparison {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut state = serializer.serialize_map(None)?;
        match self {
            Self::Unregistered => state.serialize_entry("State", "Unregistered")?,
            Self::Branch(reference) => {
                state.serialize_entry("State", "Branch")?;
                state.serialize_entry("Branch", &reference.to_string())?;
            }
            Self::Missing(branch) => {
                state.serialize_entry("State", "Missing")?;
                state.serialize_entry("Branch", branch)?;
            }
        }
        state.end()
    }
}

/// A branch's configured upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamBranch {
    /// The remote it belongs to, or `None` for a local branch.
    pub remote: Option<RemoteName>,
    /// Its short name, such as `origin/main`.
    pub name: GitRefName,
}

/// A worktree's commits against its branch's upstream, as the last fetch recorded it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UpstreamDivergence {
    Tracked {
        upstream: UpstreamBranch,
        counts: AheadBehind,
    },
    /// The configured upstream branch no longer exists, so only commits on no remote-tracking
    /// branch count.
    Gone {
        upstream: UpstreamBranch,
        local_only: CommitCount,
    },
    /// No upstream is configured, or the worktree is detached; counts commits on no
    /// remote-tracking branch.
    NoUpstream {
        local_only: CommitCount,
    },
    Unavailable,
}

impl UpstreamDivergence {
    /// Whether it has commits its upstream lacks, or, without one, commits on no remote.
    #[must_use]
    pub fn has_unpushed(&self) -> bool {
        match self {
            Self::Tracked { counts, .. } => counts.ahead != CommitCount::default(),
            Self::Gone { local_only, .. } | Self::NoUpstream { local_only } => {
                *local_only != CommitCount::default()
            }
            Self::Unavailable => false,
        }
    }
}

impl Serialize for UpstreamDivergence {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let mut state = serializer.serialize_map(None)?;
        match self {
            Self::Tracked { upstream, counts } => {
                state.serialize_entry("State", "Tracked")?;
                state.serialize_entry("Name", &upstream.name)?;
                state.serialize_entry("Ahead", &counts.ahead)?;
                state.serialize_entry("Behind", &counts.behind)?;
            }
            Self::Gone {
                upstream,
                local_only,
            } => {
                state.serialize_entry("State", "Gone")?;
                state.serialize_entry("Name", &upstream.name)?;
                state.serialize_entry("LocalOnly", local_only)?;
            }
            Self::NoUpstream { local_only } => {
                state.serialize_entry("State", "NoUpstream")?;
                state.serialize_entry("LocalOnly", local_only)?;
            }
            Self::Unavailable => state.serialize_entry("State", "Unavailable")?,
        }
        state.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeStatus {
    pub path: RepositoryRoot,
    pub head: Option<GitHead>,
    pub base: BaseDivergence,
    pub upstream: UpstreamDivergence,
    pub changes: StatusChanges,
}

impl WorktreeStatus {
    /// Whether it has something to see: uncommitted or unreadable changes, unpushed commits,
    /// commits its base lacks, or commits that could not be compared.
    #[must_use]
    pub fn has_work(&self) -> bool {
        self.changes != StatusChanges::Clean
            || self.upstream.has_unpushed()
            || self.upstream == UpstreamDivergence::Unavailable
            || match self.base {
                BaseDivergence::Counted(counts) => counts.ahead != CommitCount::default(),
                BaseDivergence::NoBase => false,
                BaseDivergence::Unavailable => true,
            }
    }

    #[must_use]
    pub fn branch_label(&self) -> &str {
        match &self.head {
            Some(GitHead::Branch(branch)) => branch.as_ref(),
            Some(GitHead::Detached) => "detached",
            None => "(unknown)",
        }
    }
}

impl Serialize for WorktreeStatus {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let (tracked, untracked) = self.changes.counts();
        let mut state = serializer.serialize_struct("WorktreeStatus", 8)?;
        state.serialize_field("Name", &self.path.project_name())?;
        state.serialize_field("Path", &self.path)?;
        state.serialize_field("Branch", self.branch_label())?;
        state.serialize_field("Base", &self.base)?;
        state.serialize_field("Upstream", &self.upstream)?;
        let available = self.changes != StatusChanges::Unavailable;
        state.serialize_field("Dirty", &available.then(|| self.changes.is_dirty()))?;
        state.serialize_field("DirtyCount", &available.then_some(tracked))?;
        state.serialize_field("UntrackedCount", &available.then_some(untracked))?;
        state.end()
    }
}

/// A repository's worktrees, the primary checkout first, then those with unpushed commits, then
/// the rest, each group alphabetical by worktree name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WorktreeStatuses {
    base: WorktreeBase,
    primary_comparison: PrimaryComparison,
    worktrees: Vec<WorktreeStatus>,
}

impl WorktreeStatuses {
    #[must_use]
    pub fn new(
        base: WorktreeBase,
        primary_comparison: PrimaryComparison,
        mut worktrees: Vec<WorktreeStatus>,
    ) -> Self {
        let primary = base.primary().cloned();
        worktrees.sort_by(|left, right| {
            let is_primary = |status: &WorktreeStatus| primary.as_ref() == Some(&status.path);
            is_primary(right)
                .cmp(&is_primary(left))
                .then_with(|| {
                    right
                        .upstream
                        .has_unpushed()
                        .cmp(&left.upstream.has_unpushed())
                })
                .then_with(|| left.path.file_name().cmp(&right.path.file_name()))
                .then_with(|| left.path.cmp(&right.path))
        });
        Self {
            base,
            primary_comparison,
            worktrees,
        }
    }

    #[must_use]
    pub const fn base(&self) -> &WorktreeBase {
        &self.base
    }

    #[must_use]
    pub const fn primary_comparison(&self) -> &PrimaryComparison {
        &self.primary_comparison
    }

    #[must_use]
    pub fn worktrees(&self) -> &[WorktreeStatus] {
        &self.worktrees
    }

    #[must_use]
    pub fn into_parts(self) -> (WorktreeBase, Vec<WorktreeStatus>) {
        (self.base, self.worktrees)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::repository::PathCount;

    fn root(name: &str) -> RepositoryRoot {
        RepositoryRoot::try_new(format!("//fixture.invalid/{name}").into()).unwrap()
    }

    fn counts(ahead: u64, behind: u64) -> AheadBehind {
        AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        }
    }

    fn status(name: &str, base: BaseDivergence, upstream: UpstreamDivergence) -> WorktreeStatus {
        WorktreeStatus {
            path: root(name),
            head: Some(GitHead::Branch(BranchName::try_new(name).unwrap())),
            base,
            upstream,
            changes: StatusChanges::Clean,
        }
    }

    fn no_upstream(local_only: u64) -> UpstreamDivergence {
        UpstreamDivergence::NoUpstream {
            local_only: CommitCount::new(local_only),
        }
    }

    #[test]
    fn orders_the_primary_then_unpushed_worktrees_then_the_rest_alphabetically() {
        let base = WorktreeBase::Branch {
            primary: root("zeta"),
            branch: BranchName::try_new("zeta").unwrap(),
        };
        let statuses = WorktreeStatuses::new(
            base,
            PrimaryComparison::Unregistered,
            vec![
                status(
                    "bravo",
                    BaseDivergence::Counted(counts(2, 0)),
                    no_upstream(0),
                ),
                status(
                    "delta",
                    BaseDivergence::Counted(counts(0, 0)),
                    no_upstream(1),
                ),
                status("zeta", BaseDivergence::NoBase, no_upstream(0)),
                status(
                    "alpha",
                    BaseDivergence::Unavailable,
                    UpstreamDivergence::Unavailable,
                ),
                status(
                    "charlie",
                    BaseDivergence::Counted(counts(0, 3)),
                    no_upstream(4),
                ),
            ],
        );
        let names = statuses
            .worktrees()
            .iter()
            .map(|status| status.path.project_name().to_string())
            .collect::<Vec<_>>();
        assert_eq!(names, ["zeta", "charlie", "delta", "alpha", "bravo"]);
    }

    #[test]
    fn work_is_changes_unpushed_commits_commits_ahead_of_the_base_or_unreadable_counts() {
        let quiet = status(
            "quiet",
            BaseDivergence::Counted(counts(0, 5)),
            no_upstream(0),
        );
        assert!(!quiet.has_work());
        assert!(!status("primary", BaseDivergence::NoBase, no_upstream(0)).has_work());
        let level = UpstreamDivergence::Tracked {
            upstream: UpstreamBranch {
                remote: Some(RemoteName::origin()),
                name: GitRefName::try_new("origin/quiet").unwrap(),
            },
            counts: counts(0, 2),
        };
        assert!(!status("tracked", BaseDivergence::Counted(counts(0, 0)), level).has_work());
        for working in [
            status(
                "ahead",
                BaseDivergence::Counted(counts(1, 0)),
                no_upstream(0),
            ),
            status(
                "local",
                BaseDivergence::Counted(counts(0, 0)),
                no_upstream(1),
            ),
            status("base", BaseDivergence::Unavailable, no_upstream(0)),
            status(
                "upstream",
                BaseDivergence::Counted(counts(0, 0)),
                UpstreamDivergence::Unavailable,
            ),
            WorktreeStatus {
                changes: StatusChanges::from_counts(PathCount::new(1), PathCount::new(0)),
                ..quiet.clone()
            },
        ] {
            assert!(working.has_work(), "{working:?}");
        }
    }
}
