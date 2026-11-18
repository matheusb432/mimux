//! Protobuf mappings for task change streams.

use pwf_models::{
    revision::ContentRevision,
    task::{TaskId, TaskStatus},
};

use super::response::task_status_value;
use crate::{
    change::{
        BoxName, ChangeRecordedAt, ChangeSeq, RequestId, TaskChange, TaskChangeEvent,
        TaskChangeKind, TaskChangeOrigin,
    },
    pb,
};

#[derive(Debug, thiserror::Error)]
#[error("invalid task change {field}: {reason}")]
pub struct DecodeTaskChangeError {
    field: &'static str,
    reason: String,
}

fn invalid_change(field: &'static str, reason: impl std::fmt::Display) -> DecodeTaskChangeError {
    DecodeTaskChangeError {
        field,
        reason: reason.to_string(),
    }
}

impl From<TaskChange> for pb::TaskChange {
    fn from(change: TaskChange) -> Self {
        let (origin, box_name, request_id) = match change.origin {
            TaskChangeOrigin::Request {
                box_name,
                request_id,
            } => (
                pb::TaskChangeOrigin::Request,
                box_name.map(BoxName::into_inner),
                request_id.map(RequestId::into_inner),
            ),
            TaskChangeOrigin::File => (pb::TaskChangeOrigin::File, None, None),
        };
        Self {
            seq: change.seq.get(),
            task_id: change.task_id.into_string(),
            kind: match change.kind {
                TaskChangeKind::Created => pb::TaskChangeKind::Created,
                TaskChangeKind::Updated => pb::TaskChangeKind::Updated,
                TaskChangeKind::Deleted => pb::TaskChangeKind::Deleted,
            } as i32,
            status: change.status.map(task_status_value),
            revision: change.revision.map(ContentRevision::into_inner),
            origin: origin as i32,
            box_name,
            request_id,
            recorded_at: change.recorded_at.into_inner(),
        }
    }
}

impl TryFrom<pb::TaskChange> for TaskChange {
    type Error = DecodeTaskChangeError;

    fn try_from(change: pb::TaskChange) -> Result<Self, Self::Error> {
        let origin = match pb::TaskChangeOrigin::try_from(change.origin) {
            Ok(pb::TaskChangeOrigin::Request) => TaskChangeOrigin::Request {
                box_name: change
                    .box_name
                    .map(BoxName::try_new)
                    .transpose()
                    .map_err(|error| invalid_change("box_name", error))?,
                request_id: change
                    .request_id
                    .map(RequestId::try_new)
                    .transpose()
                    .map_err(|error| invalid_change("request_id", error))?,
            },
            Ok(pb::TaskChangeOrigin::File) => TaskChangeOrigin::File,
            Ok(pb::TaskChangeOrigin::Unspecified) | Err(_) => {
                return Err(invalid_change("origin", change.origin));
            }
        };
        let kind = match pb::TaskChangeKind::try_from(change.kind) {
            Ok(pb::TaskChangeKind::Created) => TaskChangeKind::Created,
            Ok(pb::TaskChangeKind::Updated) => TaskChangeKind::Updated,
            Ok(pb::TaskChangeKind::Deleted) => TaskChangeKind::Deleted,
            Ok(pb::TaskChangeKind::Unspecified) | Err(_) => {
                return Err(invalid_change("kind", change.kind));
            }
        };
        let status = change
            .status
            .map(|status| match pb::TaskStatus::try_from(status) {
                Ok(pb::TaskStatus::Active) => Ok(TaskStatus::Active),
                Ok(pb::TaskStatus::Backlog) => Ok(TaskStatus::Backlog),
                Ok(pb::TaskStatus::Done) => Ok(TaskStatus::Done),
                Ok(pb::TaskStatus::Cancelled) => Ok(TaskStatus::Cancelled),
                Ok(pb::TaskStatus::Unspecified) | Err(_) => Err(invalid_change("status", status)),
            })
            .transpose()?;
        Ok(Self {
            seq: ChangeSeq::new(change.seq),
            recorded_at: ChangeRecordedAt::try_new(change.recorded_at)
                .map_err(|error| invalid_change("recorded_at", error))?,
            task_id: TaskId::try_new(change.task_id)
                .map_err(|error| invalid_change("task_id", error))?,
            kind,
            status,
            revision: change
                .revision
                .map(ContentRevision::try_new)
                .transpose()
                .map_err(|error| invalid_change("revision", error))?,
            origin,
        })
    }
}

impl From<TaskChangeEvent> for pb::WatchTaskChangesResponse {
    fn from(event: TaskChangeEvent) -> Self {
        Self {
            event: Some(match event {
                TaskChangeEvent::Changes(changes) => {
                    pb::watch_task_changes_response::Event::Changes(pb::TaskChangeBatch {
                        changes: changes.into_iter().map(Into::into).collect(),
                    })
                }
                TaskChangeEvent::Heartbeat { through } => {
                    pb::watch_task_changes_response::Event::Heartbeat(pb::TaskChangeHeartbeat {
                        through_seq: through.get(),
                    })
                }
            }),
        }
    }
}

impl TryFrom<pb::WatchTaskChangesResponse> for TaskChangeEvent {
    type Error = DecodeTaskChangeError;

    fn try_from(response: pb::WatchTaskChangesResponse) -> Result<Self, Self::Error> {
        match response.event {
            Some(pb::watch_task_changes_response::Event::Changes(batch)) => {
                if batch.changes.is_empty() {
                    return Err(invalid_change("changes", "empty batch"));
                }
                batch
                    .changes
                    .into_iter()
                    .map(TryInto::try_into)
                    .collect::<Result<_, _>>()
                    .map(Self::Changes)
            }
            Some(pb::watch_task_changes_response::Event::Heartbeat(heartbeat)) => {
                Ok(Self::Heartbeat {
                    through: ChangeSeq::new(heartbeat.through_seq),
                })
            }
            None => Err(invalid_change("event", "missing")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn change_events_round_trip_through_protobuf() {
        let change = TaskChange {
            seq: ChangeSeq::new(7),
            recorded_at: ChangeRecordedAt::try_new("2026-10-11T18:42:15.123Z").unwrap(),
            task_id: TaskId::try_new("FOO-0001").unwrap(),
            kind: TaskChangeKind::Updated,
            status: Some(TaskStatus::Backlog),
            revision: Some(ContentRevision::try_new("ab".repeat(32)).unwrap()),
            origin: TaskChangeOrigin::Request {
                box_name: Some(BoxName::try_new("laptop").unwrap()),
                request_id: None,
            },
        };
        let deleted = TaskChange {
            seq: ChangeSeq::new(8),
            kind: TaskChangeKind::Deleted,
            status: None,
            revision: None,
            origin: TaskChangeOrigin::File,
            ..change.clone()
        };
        for event in [
            TaskChangeEvent::Changes(vec![change, deleted]),
            TaskChangeEvent::Heartbeat {
                through: ChangeSeq::new(7),
            },
        ] {
            let encoded = pb::WatchTaskChangesResponse::from(event.clone());
            assert_eq!(TaskChangeEvent::try_from(encoded).unwrap(), event);
        }
        assert!(TaskChangeEvent::try_from(pb::WatchTaskChangesResponse { event: None }).is_err());
        let empty = pb::WatchTaskChangesResponse {
            event: Some(pb::watch_task_changes_response::Event::Changes(
                pb::TaskChangeBatch::default(),
            )),
        };
        assert!(TaskChangeEvent::try_from(empty).is_err());
    }
}
