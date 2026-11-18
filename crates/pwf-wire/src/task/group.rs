//! Operation contracts for task groups and the grouping categorizer.

use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, TaskGroupName, TaskGroupPath, TaskId},
};

use crate::{patch_field::PatchField, set_field::SetField};

/// One group of a project's group tree.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedTaskGroup {
    pub path: TaskGroupPath,
    /// Active and backlogged tasks directly in this group.
    pub open_member_count: usize,
}

/// Renames or moves one group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdateTaskGroup {
    pub project_id: ProjectId,
    pub name: TaskGroupName,
    pub new_name: SetField<TaskGroupName>,
    /// `Clear` makes the group a root group.
    pub parent: PatchField<TaskGroupName>,
}

impl UpdateTaskGroup {
    /// Creates a group edit that changes at least one field.
    ///
    /// # Errors
    ///
    /// Returns [`EmptyTaskGroupUpdate`] when neither the name nor the parent changes.
    pub fn try_new(
        project_id: ProjectId,
        name: TaskGroupName,
        new_name: SetField<TaskGroupName>,
        parent: PatchField<TaskGroupName>,
    ) -> Result<Self, EmptyTaskGroupUpdate> {
        if new_name.is_unchanged() && parent.is_unchanged() {
            return Err(EmptyTaskGroupUpdate);
        }
        Ok(Self {
            project_id,
            name,
            new_name,
            parent,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("nothing to edit; pass a new name or parent.")]
pub struct EmptyTaskGroupUpdate;

/// Removes one group, ungrouping its members and lifting its subgroups to its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeleteTaskGroup {
    pub project_id: ProjectId,
    pub name: TaskGroupName,
}

/// One-line explanation the categorizer gives for a proposal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposalReason(String);

impl ProposalReason {
    pub const LEN_MAX: usize = 300;

    /// Keeps the first line, trimmed and cut to [`Self::LEN_MAX`] characters.
    #[must_use]
    pub fn new(raw: &str) -> Self {
        let line = raw.lines().next().unwrap_or_default().trim();
        Self(line.chars().take(Self::LEN_MAX).collect())
    }
}

impl AsRef<str> for ProposalReason {
    fn as_ref(&self) -> &str {
        &self.0
    }
}

/// Classifies one blocked, ungrouped, unclassified task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FoldProposal {
    pub task_id: TaskId,
    pub choice: FoldChoice,
    pub reason: ProposalReason,
}

/// Puts ungrouped tasks into a new or existing group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupProposal {
    pub name: TaskGroupName,
    /// Applies only when the group is created.
    pub parent: Option<TaskGroupName>,
    pub existing: bool,
    pub members: Vec<TaskId>,
    pub reason: ProposalReason,
}

/// Validated categorizer suggestions; proposing changes nothing.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskGroupingProposals {
    pub folds: Vec<FoldProposal>,
    pub groups: Vec<GroupProposal>,
}

/// One accepted fold classification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedFold {
    pub task_id: TaskId,
    pub choice: FoldChoice,
}

/// One accepted group; a missing group is created under `parent`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AcceptedGroup {
    pub name: TaskGroupName,
    pub parent: Option<TaskGroupName>,
    pub members: Vec<TaskId>,
}

/// Applies the accepted subset of a project's proposals at once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApplyTaskGrouping {
    pub project_id: ProjectId,
    pub folds: Vec<AcceptedFold>,
    pub groups: Vec<AcceptedGroup>,
}
