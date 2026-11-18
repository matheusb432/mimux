//! Attribution and change-log values shared by task mutations and change streams.

use std::fmt;

pub use pwf_models::change::{
    AttributionValueError, BoxName, ChangeRecordedAt, ChangeRecordedAtError, ChangeSeq,
    RequestFingerprint, RequestFingerprintError, RequestId,
};
use pwf_models::{
    revision::ContentRevision,
    task::{TaskId, TaskStatus},
};

use crate::task::TaskMutationSummary;

/// Request metadata naming the sending box; servers record it with each change.
pub const BOX_NAME_METADATA_KEY: &str = "pwf-box-name";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TaskChangeKind {
    Created,
    Updated,
    Deleted,
}

impl TaskChangeKind {
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Updated => "updated",
            Self::Deleted => "deleted",
        }
    }
}

impl TryFrom<&str> for TaskChangeKind {
    type Error = UnknownChangeValue;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "created" => Ok(Self::Created),
            "updated" => Ok(Self::Updated),
            "deleted" => Ok(Self::Deleted),
            other => Err(UnknownChangeValue(other.to_string())),
        }
    }
}

/// Reports a stored change kind or origin this release does not recognize.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("unknown change value {0:?}")]
pub struct UnknownChangeValue(pub String);

/// Identifies what caused a change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskChangeOrigin {
    /// A server request, attributed when its client sent a box name or request ID.
    Request {
        box_name: Option<BoxName>,
        request_id: Option<RequestId>,
    },
    /// A task-file edit that the server detected on disk.
    File,
}

impl TaskChangeOrigin {
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Request { .. } => "request",
            Self::File => "file",
        }
    }
}

/// Describes a change before the log assigns its sequence and time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTaskChange {
    pub task_id: TaskId,
    pub kind: TaskChangeKind,
    /// Absent when the resulting file's status could not be read.
    pub status: Option<TaskStatus>,
    /// The resulting file content; absent for deletions or when it could not be read.
    pub revision: Option<ContentRevision>,
    pub origin: TaskChangeOrigin,
}

/// One committed change in sequence order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskChange {
    pub seq: ChangeSeq,
    pub recorded_at: ChangeRecordedAt,
    pub task_id: TaskId,
    pub kind: TaskChangeKind,
    pub status: Option<TaskStatus>,
    pub revision: Option<ContentRevision>,
    pub origin: TaskChangeOrigin,
}

/// Identifies one idempotent mutation attempt and the inputs it was first applied with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskRequest {
    pub id: RequestId,
    pub fingerprint: RequestFingerprint,
}

/// The stored result returned when a request ID is retried with the same inputs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedTaskRequest {
    pub fingerprint: RequestFingerprint,
    pub task: TaskMutationSummary,
}

/// One message on a change stream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskChangeEvent {
    /// One or more consecutive changes in sequence order.
    Changes(Vec<TaskChange>),
    /// Every change through `through` was delivered; the stream is live.
    Heartbeat { through: ChangeSeq },
}

/// The retained range of the change log.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaskChangeBounds {
    /// The oldest retained change; absent when every change was pruned or none exist.
    pub first: Option<ChangeSeq>,
    /// The newest change ever committed, retained or not.
    pub head: ChangeSeq,
}

impl TaskChangeBounds {
    /// Reports whether every change after `after` is still retained.
    #[must_use]
    pub fn retains_after(self, after: ChangeSeq) -> bool {
        after <= self.head
            && self.first.map_or(after == self.head, |first| {
                after.get().saturating_add(1) >= first.get()
            })
    }
}

impl fmt::Display for TaskChangeBounds {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.first {
            Some(first) => write!(formatter, "{first} through {}", self.head),
            None => write!(formatter, "none retained through {}", self.head),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ChangeSeq, TaskChangeBounds};

    #[test]
    fn bounds_retain_only_cursors_without_pruned_or_future_changes() {
        let seq = ChangeSeq::new;
        let retained = TaskChangeBounds {
            first: Some(seq(5)),
            head: seq(9),
        };
        for after in [4, 5, 9] {
            assert!(retained.retains_after(seq(after)), "{after}");
        }
        for after in [0, 3, 10] {
            assert!(!retained.retains_after(seq(after)), "{after}");
        }
        let pruned = TaskChangeBounds {
            first: None,
            head: seq(9),
        };
        assert!(pruned.retains_after(seq(9)));
        assert!(!pruned.retains_after(seq(8)));
        let empty = TaskChangeBounds {
            first: None,
            head: ChangeSeq::BEFORE_FIRST,
        };
        assert!(empty.retains_after(ChangeSeq::BEFORE_FIRST));
    }
}
