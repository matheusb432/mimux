//! Each project's branch state: its checkout's branch, uncommitted changes, divergence from the
//! remotes it is compared with, and its linked worktrees.

use crate::{
    git::{AheadBehind, BranchName, RemoteName},
    paths::ProjectName,
    projects::catalogue::ProjectId,
    repository::{status::StatusChanges, worktree_status::WorktreeStatus},
};

/// A branch's place relative to one remote's copy of it, as that remote's last fetch recorded it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RemoteDivergence {
    /// The remote held no branch of this name when it was last fetched.
    Missing,
    Counted(AheadBehind),
    Unavailable,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemoteBranch {
    pub remote: RemoteName,
    pub divergence: RemoteDivergence,
}

impl RemoteBranch {
    /// Whether the comparison says something to see, rather than that both copies match.
    #[must_use]
    pub fn needs_look(&self) -> bool {
        !matches!(
            self.divergence,
            RemoteDivergence::Counted(AheadBehind { ahead, behind })
                if ahead.into_inner() == 0 && behind.into_inner() == 0
        )
    }
}

/// What a checkout has checked out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CheckoutHead {
    Unavailable,
    Detached,
    Branch {
        name: BranchName,
        /// One per configured remote among those compared, in comparison order.
        remotes: Vec<RemoteBranch>,
    },
}

impl CheckoutHead {
    /// Whether pushing the branch to `origin` sends commits without forcing: `origin` lacks
    /// commits the branch has and has none it lacks, or lacks the branch.
    #[must_use]
    pub fn pushable_to_origin(&self) -> bool {
        let Self::Branch { remotes, .. } = self else {
            return false;
        };
        remotes.iter().any(|remote| {
            remote.remote == RemoteName::origin()
                && match remote.divergence {
                    RemoteDivergence::Counted(AheadBehind { ahead, behind }) => {
                        ahead.into_inner() > 0 && behind.into_inner() == 0
                    }
                    RemoteDivergence::Missing => true,
                    RemoteDivergence::Unavailable => false,
                }
        })
    }
}

/// The linked worktrees with work in them, compared with the project's comparison branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LinkedWorktrees {
    pub comparison: BranchName,
    pub worktrees: Vec<WorktreeStatus>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProjectCheckout {
    /// The project's directory holds no repository on this machine.
    Absent,
    Present {
        head: CheckoutHead,
        changes: StatusChanges,
        /// Absent while the project has no linked worktree with work in it, or when they could
        /// not be read.
        linked: Option<LinkedWorktrees>,
    },
}

impl ProjectCheckout {
    /// Whether the checkout has something to see: uncommitted or unreadable changes, a head that
    /// is not a branch, a branch that differs from a remote's copy, or a linked worktree with
    /// work in it. An absent checkout has nothing to see on this machine.
    #[must_use]
    pub fn needs_look(&self) -> bool {
        let Self::Present {
            head,
            changes,
            linked,
        } = self
        else {
            return false;
        };
        let head_needs_look = match head {
            CheckoutHead::Branch { remotes, .. } => remotes.iter().any(RemoteBranch::needs_look),
            CheckoutHead::Detached | CheckoutHead::Unavailable => true,
        };
        *changes != StatusChanges::Clean
            || head_needs_look
            || linked
                .as_ref()
                .is_some_and(|linked| !linked.worktrees.is_empty())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectBranches {
    pub id: ProjectId,
    pub name: ProjectName,
    pub checkout: ProjectCheckout,
}

/// Every followed project's branch state, ordered by project ID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectBranchesSnapshot(Vec<ProjectBranches>);

impl ProjectBranchesSnapshot {
    #[must_use]
    pub fn new(mut projects: Vec<ProjectBranches>) -> Self {
        projects.sort_by(|left, right| left.id.cmp(&right.id));
        projects.dedup_by(|right, left| left.id == right.id);
        Self(projects)
    }

    #[must_use]
    pub fn projects(&self) -> &[ProjectBranches] {
        &self.0
    }

    #[must_use]
    pub fn into_projects(self) -> Vec<ProjectBranches> {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::CommitCount;

    fn remote(name: &str, divergence: RemoteDivergence) -> RemoteBranch {
        RemoteBranch {
            remote: RemoteName::try_new(name).unwrap(),
            divergence,
        }
    }

    fn counted(ahead: u64, behind: u64) -> RemoteDivergence {
        RemoteDivergence::Counted(AheadBehind {
            ahead: CommitCount::new(ahead),
            behind: CommitCount::new(behind),
        })
    }

    fn on_branch(remotes: Vec<RemoteBranch>) -> ProjectCheckout {
        ProjectCheckout::Present {
            head: CheckoutHead::Branch {
                name: BranchName::try_new("main").unwrap(),
                remotes,
            },
            changes: StatusChanges::Clean,
            linked: None,
        }
    }

    #[test]
    fn a_clean_branch_matching_its_remotes_needs_no_look() {
        let checkout = on_branch(vec![
            remote("origin", counted(0, 0)),
            remote("gus", counted(0, 0)),
        ]);
        assert!(!checkout.needs_look());
        assert!(!ProjectCheckout::Absent.needs_look());
    }

    #[test]
    fn divergence_from_any_remote_or_a_head_off_a_branch_needs_a_look() {
        assert!(
            on_branch(vec![
                remote("origin", counted(0, 0)),
                remote("gus", counted(0, 2))
            ])
            .needs_look()
        );
        assert!(on_branch(vec![remote("origin", RemoteDivergence::Missing)]).needs_look());
        assert!(
            ProjectCheckout::Present {
                head: CheckoutHead::Detached,
                changes: StatusChanges::Clean,
                linked: None,
            }
            .needs_look()
        );
    }

    #[test]
    fn push_is_offered_only_when_origin_lacks_commits_and_has_none_the_branch_lacks() {
        let head = |divergence| CheckoutHead::Branch {
            name: BranchName::try_new("main").unwrap(),
            remotes: vec![remote("origin", divergence)],
        };
        assert!(head(counted(2, 0)).pushable_to_origin());
        assert!(head(RemoteDivergence::Missing).pushable_to_origin());
        assert!(!head(counted(2, 1)).pushable_to_origin());
        assert!(!head(counted(0, 0)).pushable_to_origin());
        assert!(!head(RemoteDivergence::Unavailable).pushable_to_origin());
        assert!(!CheckoutHead::Detached.pushable_to_origin());
    }
}
