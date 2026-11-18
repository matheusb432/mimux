use serde::{Serialize, ser::SerializeStruct as _};

use crate::{
    git::{AheadBehind, CommitCount, GitHead},
    paths::RepositoryRoot,
    repository::status::StatusChanges,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorktreeStatusFilter {
    Active,
    All,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorktreeStatus {
    pub path: RepositoryRoot,
    pub head: Option<GitHead>,
    pub divergence: Option<AheadBehind>,
    pub changes: StatusChanges,
}

impl WorktreeStatus {
    fn has_commits_ahead(&self) -> bool {
        self.divergence
            .is_some_and(|counts| counts.ahead != CommitCount::default())
    }

    fn is_inactive(&self) -> bool {
        self.changes == StatusChanges::Clean
            && self.divergence.is_some_and(|counts| {
                counts.ahead == CommitCount::default() && counts.behind != CommitCount::default()
            })
    }

    #[must_use]
    pub fn branch_label(&self) -> &str {
        match &self.head {
            Some(GitHead::Branch(branch)) => branch.as_ref(),
            Some(GitHead::Detached) => "detached",
            None => "(unknown)",
        }
    }

    #[must_use]
    pub fn detail(&self) -> String {
        let mut parts = Vec::new();
        if let Some(counts) = self.divergence {
            if counts.ahead != CommitCount::default() {
                parts.push(format!("⇡{}", counts.ahead));
            }
            if counts.behind != CommitCount::default() {
                parts.push(format!("⇣{}", counts.behind));
            }
        } else {
            parts.push("comparison-unavailable".into());
        }
        match self.changes {
            StatusChanges::Changed { .. } => parts.push(self.changes.symbols().into()),
            StatusChanges::Unavailable => parts.push("status-unavailable".into()),
            StatusChanges::Clean => {}
        }
        if parts.is_empty() {
            "✓".into()
        } else {
            parts.join(" ")
        }
    }
}

impl Serialize for WorktreeStatus {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        let (tracked, untracked) = self.changes.counts();
        let mut state = serializer.serialize_struct("WorktreeStatus", 9)?;
        state.serialize_field("Name", &self.path.project_name())?;
        state.serialize_field("Path", &self.path)?;
        state.serialize_field("Branch", self.branch_label())?;
        state.serialize_field("Ahead", &self.divergence.map(|counts| counts.ahead))?;
        state.serialize_field("Behind", &self.divergence.map(|counts| counts.behind))?;
        let available = self.changes != StatusChanges::Unavailable;
        state.serialize_field("Dirty", &available.then(|| self.changes.is_dirty()))?;
        state.serialize_field("DirtyCount", &available.then_some(tracked))?;
        state.serialize_field("UntrackedCount", &available.then_some(untracked))?;
        state.serialize_field("Detail", &self.detail())?;
        state.end()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "PascalCase")]
pub struct WorktreeStatuses {
    comparison: GitHead,
    worktrees: Vec<WorktreeStatus>,
}

impl WorktreeStatuses {
    #[must_use]
    pub fn new(
        comparison: GitHead,
        mut worktrees: Vec<WorktreeStatus>,
        filter: WorktreeStatusFilter,
    ) -> Self {
        if filter == WorktreeStatusFilter::Active {
            worktrees.retain(|worktree| !worktree.is_inactive());
        }
        worktrees.sort_by(|left, right| {
            right
                .has_commits_ahead()
                .cmp(&left.has_commits_ahead())
                .then_with(|| left.path.file_name().cmp(&right.path.file_name()))
                .then_with(|| left.path.cmp(&right.path))
        });
        Self {
            comparison,
            worktrees,
        }
    }

    #[must_use]
    pub const fn comparison(&self) -> &GitHead {
        &self.comparison
    }

    #[must_use]
    pub fn worktrees(&self) -> &[WorktreeStatus] {
        &self.worktrees
    }

    #[must_use]
    pub fn into_worktrees(self) -> Vec<WorktreeStatus> {
        self.worktrees
    }
}
