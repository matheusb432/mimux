use std::{
    collections::{BTreeMap, BTreeSet},
    future::Future,
    num::NonZeroUsize,
};

use pwf_models::task::TaskId;
use pwf_wire::{
    change::{
        ChangeSeq, NewTaskChange, RecordedTaskRequest, RequestId, TaskChange, TaskChangeBounds,
        TaskRequest,
    },
    task::TaskMutationSummary,
};

#[derive(Debug, thiserror::Error)]
#[error("cannot access the task change log: {0}")]
pub struct TaskChangeLogError(#[source] pub anyhow::Error);

/// Stores the result of an idempotent request with the change it caused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTaskRequest {
    pub request: TaskRequest,
    pub task: TaskMutationSummary,
}

/// Retained history bounds and one page read from the same snapshot.
#[derive(Debug)]
pub struct TaskChangeSnapshot {
    pub bounds: TaskChangeBounds,
    pub changes: Vec<TaskChange>,
}

/// Durable, ordered history of task changes and the request results that caused them.
/// Callers serialize appends so that sequence order matches commit order.
pub trait TaskChangeLog: Send + Sync + 'static {
    fn find_request(
        &self,
        id: &RequestId,
    ) -> impl Future<Output = Result<Option<RecordedTaskRequest>, TaskChangeLogError>> + Send;

    /// Appends the change and any request result in one transaction, pruning expired history.
    fn record(
        &self,
        change: NewTaskChange,
        request: Option<NewTaskRequest>,
    ) -> impl Future<Output = Result<TaskChange, TaskChangeLogError>> + Send;

    fn latest_change(
        &self,
        id: &TaskId,
    ) -> impl Future<Output = Result<Option<TaskChange>, TaskChangeLogError>> + Send;

    /// Returns at most one latest retained change for each requested task ID.
    fn latest_changes(
        &self,
        ids: &BTreeSet<TaskId>,
    ) -> impl Future<Output = Result<BTreeMap<TaskId, TaskChange>, TaskChangeLogError>> + Send;

    /// Reads bounds and retained changes from one snapshot, in sequence order.
    /// Omitting `after` selects the snapshot's head and returns no changes.
    fn read_page(
        &self,
        after: Option<ChangeSeq>,
        limit: NonZeroUsize,
    ) -> impl Future<Output = Result<TaskChangeSnapshot, TaskChangeLogError>> + Send;
}
