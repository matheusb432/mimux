use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
};

use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, TaskGroupName, TaskId},
};

#[derive(Debug, thiserror::Error)]
#[error("cannot access task groups: {0}")]
pub struct TaskGroupStoreError(#[source] pub anyhow::Error);

/// One stored group, named within its project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskGroupRecord {
    pub name: TaskGroupName,
    pub parent: Option<TaskGroupName>,
}

/// Every group, membership, and fold choice stored for one project, including rows for tasks
/// whose files no longer exist.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProjectGroupingRecords {
    pub groups: Vec<TaskGroupRecord>,
    pub members: Vec<(TaskId, TaskGroupName)>,
    pub fold_choices: Vec<(TaskId, FoldChoice)>,
}

/// Every group in a task's project, with only that task's membership and fold choice.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TaskGroupingRecords {
    pub groups: Vec<TaskGroupRecord>,
    pub group: Option<TaskGroupName>,
    pub fold_choice: Option<FoldChoice>,
}

/// One change to a project's groups, applied in order with the rest of its change set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskGroupChange {
    Create {
        name: TaskGroupName,
        parent: Option<TaskGroupName>,
    },
    Rename {
        name: TaskGroupName,
        new_name: TaskGroupName,
    },
    Reparent {
        name: TaskGroupName,
        parent: Option<TaskGroupName>,
    },
    /// Ungroups the members and moves the subgroups to the removed group's parent.
    Remove { name: TaskGroupName },
    /// Sets or clears the task's group.
    Assign {
        task: TaskId,
        group: Option<TaskGroupName>,
    },
    /// Sets or clears the task's fold choice.
    ChooseFold {
        task: TaskId,
        choice: Option<FoldChoice>,
    },
}

/// Stores per-project task groups, group membership, and fold choices.
/// Callers serialize writes and validate changes against a fresh read first.
pub trait TaskGroupStore: Send + Sync + 'static {
    /// Reads the grouping of each project; projects without rows map to empty records.
    fn read_task_grouping(
        &self,
        projects: &BTreeSet<ProjectId>,
    ) -> impl Future<
        Output = Result<BTreeMap<ProjectId, ProjectGroupingRecords>, TaskGroupStoreError>,
    > + Send;

    /// Reads the complete group tree and the selected task's values from one snapshot.
    fn read_task_grouping_for_task(
        &self,
        task: &TaskId,
    ) -> impl Future<Output = Result<TaskGroupingRecords, TaskGroupStoreError>> + Send;

    /// Applies every change to one project's groups in a single transaction.
    fn apply_task_group_changes(
        &self,
        project: &ProjectId,
        changes: &[TaskGroupChange],
    ) -> impl Future<Output = Result<(), TaskGroupStoreError>> + Send;
}
