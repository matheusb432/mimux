use std::num::NonZeroUsize;

use pwf_wire::change::{ChangeSeq, TaskChange, TaskChangeBounds};

use crate::ports::task_change_log::{TaskChangeLog, TaskChangeLogError};

#[derive(Debug, Clone, Copy)]
pub struct ReadTaskChanges {
    /// Omission starts at the current head.
    pub after: Option<ChangeSeq>,
    pub limit: NonZeroUsize,
}

#[derive(Debug)]
pub struct TaskChangePage {
    /// The cursor these changes follow.
    pub after: ChangeSeq,
    /// Up to `limit` changes after the cursor, in sequence order.
    pub changes: Vec<TaskChange>,
}

#[derive(Debug, thiserror::Error)]
pub enum ReadTaskChangesError {
    #[error(
        "change cursor {after} is outside the retained history ({bounds}); reload current state and watch from the head"
    )]
    OutOfRange {
        after: ChangeSeq,
        bounds: TaskChangeBounds,
    },
    #[error(transparent)]
    Log(#[from] TaskChangeLogError),
}

/// Reads changes after a cursor, rejecting cursors whose successors were pruned or that are
/// ahead of this log.
#[cqrsy::query]
pub async fn execute(
    query: &ReadTaskChanges,
    log: &impl TaskChangeLog,
) -> Result<TaskChangePage, ReadTaskChangesError> {
    let snapshot = log.read_page(query.after, query.limit).await?;
    let bounds = snapshot.bounds;
    let after = query.after.unwrap_or(bounds.head);
    if !bounds.retains_after(after) {
        return Err(ReadTaskChangesError::OutOfRange { after, bounds });
    }
    Ok(TaskChangePage {
        after,
        changes: snapshot.changes,
    })
}
