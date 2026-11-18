use pwf_models::{
    revision::ContentRevision,
    task::{
        BlockedBy, CommitRanges, EffortTier, FoldChoice, PriorityTier, TaskBody, TaskGroupPath,
        TaskId, TaskStatus, TaskTags, TaskTimestamp, TaskTitle,
    },
};

use super::{TaskAttachments, TaskFilePath, claim::TaskClaim};

/// Inspects one task without transferring its complete source.
#[derive(Debug)]
pub struct GetTaskInspection {
    pub id: TaskId,
    pub include_body: bool,
}

/// Task metadata that has passed the same checks as a strict task read.
#[derive(Debug, PartialEq, Eq)]
pub struct TaskInspectionMetadata {
    pub title: TaskTitle,
    pub created_at: Option<TaskTimestamp>,
    pub completed_at: Option<TaskTimestamp>,
    pub commits: Option<CommitRanges>,
    pub tags: Option<TaskTags>,
    pub effort: Option<EffortTier>,
    pub priority: Option<PriorityTier>,
    pub blocked_by: Option<BlockedBy>,
}

/// Invalid semantic metadata leaves the task file available for repair.
#[derive(Debug, PartialEq, Eq)]
pub enum TaskInspectionOutcome {
    Valid(TaskInspectionMetadata),
    Repair {
        title_raw: String,
        diagnostic: String,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub struct TaskInspection {
    pub id: TaskId,
    pub status: TaskStatus,
    pub revision: ContentRevision,
    pub locator: TaskFilePath,
    pub attachments: Option<TaskAttachments>,
    pub group: Option<TaskGroupPath>,
    pub fold_choice: Option<FoldChoice>,
    pub claim: Option<TaskClaim>,
    pub metadata: TaskInspectionOutcome,
    /// `None` means omitted; `Some` preserves even an empty authored body.
    pub body: Option<TaskBody>,
}
