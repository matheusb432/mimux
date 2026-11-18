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
