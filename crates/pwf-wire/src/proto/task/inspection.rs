use std::path::PathBuf;

use pwf_models::{
    revision::ContentRevision,
    task::{CommitRanges, FoldChoice, Tag, TaskBody, TaskId, TaskTitle},
};
use tonic::Status;

use super::{
    get::{
        DecodeGetTaskResponseError, blocked_by, effort_tier, invalid, parse, priority_tier,
        task_status, task_tags,
    },
    response::{effort_tier_value, priority_tier_value, task_status_value},
};
use crate::{
    pb,
    task::{
        GetTaskInspection, TaskAttachment, TaskAttachments, TaskFilePath, TaskInspection,
        TaskInspectionMetadata, TaskInspectionOutcome,
        claim::{Claimant, TaskClaim},
    },
};

impl TryFrom<pb::GetTaskInspectionRequest> for GetTaskInspection {
    type Error = Status;

    fn try_from(request: pb::GetTaskInspectionRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            id: super::super::parse("id", &request.id)?,
            include_body: request.include_body,
        })
    }
}

impl From<TaskInspection> for pb::GetTaskInspectionResponse {
    fn from(inspection: TaskInspection) -> Self {
        let metadata = match inspection.metadata {
            TaskInspectionOutcome::Valid(metadata) => {
                pb::task_inspection::Metadata::Valid(metadata.into())
            }
            TaskInspectionOutcome::Repair {
                title_raw,
                diagnostic,
            } => pb::task_inspection::Metadata::Repair(pb::TaskMetadataRepair {
                title_raw,
                diagnostic,
            }),
        };
        Self {
            inspection: Some(pb::TaskInspection {
                id: inspection.id.into_string(),
                status: task_status_value(inspection.status),
                revision: inspection.revision.into_inner(),
                locator: inspection.locator.into_display_string(),
                attachments: inspection.attachments.map(Into::into),
                group: inspection.group.map(|group| group.to_string()),
                fold_choice: inspection.fold_choice.map(super::super::fold_choice_value),
                body: inspection.body.map(TaskBody::into_string),
                metadata: Some(metadata),
            }),
            claim: inspection.claim.map(Into::into),
        }
    }
}

impl From<TaskInspectionMetadata> for pb::TaskInspectionMetadata {
    fn from(metadata: TaskInspectionMetadata) -> Self {
        Self {
            title: metadata.title.into_inner(),
            created_at: metadata.created_at.map(|value| value.to_string()),
            completed_at: metadata.completed_at.map(|value| value.to_string()),
            commits: metadata.commits.map(CommitRanges::into_inner),
            tags: metadata
                .tags
                .map_or_default(|tags| tags.into_iter().map(Tag::into_string).collect()),
            effort: metadata.effort.map(effort_tier_value),
            priority: metadata.priority.map(priority_tier_value),
            blocked_by: metadata
                .blocked_by
                .map_or_default(|ids| ids.into_iter().map(TaskId::into_string).collect()),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum DecodeGetTaskInspectionResponseError {
    #[error("task inspection response is empty")]
    MissingInspection,
    #[error("task inspection metadata is missing")]
    MissingMetadata,
    #[error(transparent)]
    Value(#[from] DecodeGetTaskResponseError),
    #[error("task inspection claim belongs to another task")]
    ClaimTaskMismatch,
}

impl TryFrom<pb::GetTaskInspectionResponse> for TaskInspection {
    type Error = DecodeGetTaskInspectionResponseError;

    fn try_from(response: pb::GetTaskInspectionResponse) -> Result<Self, Self::Error> {
        let inspection = response.inspection.ok_or(Self::Error::MissingInspection)?;
        let id = TaskId::try_new(inspection.id).map_err(|error| invalid("id", error))?;
        let claim = response.claim.map(decode_task_claim).transpose()?;
        if claim.as_ref().is_some_and(|claim| claim.task_id != id) {
            return Err(Self::Error::ClaimTaskMismatch);
        }
        let metadata = match inspection.metadata.ok_or(Self::Error::MissingMetadata)? {
            pb::task_inspection::Metadata::Valid(metadata) => {
                TaskInspectionOutcome::Valid(metadata.try_into()?)
            }
            pb::task_inspection::Metadata::Repair(repair) => TaskInspectionOutcome::Repair {
                title_raw: repair.title_raw,
                diagnostic: repair.diagnostic,
            },
        };
        Ok(Self {
            id,
            status: task_status(inspection.status)?,
            revision: ContentRevision::try_new(inspection.revision)
                .map_err(|error| invalid("revision", error))?,
            locator: TaskFilePath::new(inspection.locator.into()),
            attachments: inspection.attachments.map(|attachments| TaskAttachments {
                plan: TaskAttachment {
                    path: PathBuf::from(attachments.plan_path),
                    exists: attachments.plan_exists,
                },
                docs: TaskAttachment {
                    path: PathBuf::from(attachments.docs_path),
                    exists: attachments.docs_exists,
                },
            }),
            group: inspection
                .group
                .as_deref()
                .map(|raw| parse("group", raw))
                .transpose()?,
            fold_choice: inspection
                .fold_choice
                .map(|value| match pb::TaskFoldChoice::try_from(value) {
                    Ok(pb::TaskFoldChoice::Followup) => Ok(FoldChoice::Followup),
                    Ok(pb::TaskFoldChoice::Independent) => Ok(FoldChoice::Independent),
                    Ok(pb::TaskFoldChoice::Unspecified) | Err(_) => {
                        Err(DecodeGetTaskResponseError::Enum {
                            field: "fold_choice",
                            value,
                        })
                    }
                })
                .transpose()?,
            claim,
            metadata,
            body: inspection.body.map(TaskBody::new),
        })
    }
}

impl TryFrom<pb::TaskInspectionMetadata> for TaskInspectionMetadata {
    type Error = DecodeGetTaskResponseError;

    fn try_from(metadata: pb::TaskInspectionMetadata) -> Result<Self, Self::Error> {
        let tags = task_tags(metadata.tags)?;
        let blocked_by = blocked_by(metadata.blocked_by)?;
        Ok(Self {
            title: TaskTitle::try_new(metadata.title).map_err(|error| invalid("title", error))?,
            created_at: metadata
                .created_at
                .as_deref()
                .map(|raw| parse("created_at", raw))
                .transpose()?,
            completed_at: metadata
                .completed_at
                .as_deref()
                .map(|raw| parse("completed_at", raw))
                .transpose()?,
            commits: metadata
                .commits
                .map(|raw| CommitRanges::try_new(raw).map_err(|error| invalid("commits", error)))
                .transpose()?,
            tags,
            effort: metadata.effort.map(effort_tier).transpose()?,
            priority: metadata.priority.map(priority_tier).transpose()?,
            blocked_by,
        })
    }
}

/// Decodes a claim a task read or a peer's presence list carries.
pub fn decode_task_claim(claim: pb::TaskClaim) -> Result<TaskClaim, DecodeGetTaskResponseError> {
    Ok(TaskClaim {
        task_id: TaskId::try_new(claim.task_id).map_err(|error| invalid("claim.task_id", error))?,
        claimant: Claimant {
            agent: parse("claim.agent", &claim.agent)?,
            box_name: claim
                .box_name
                .as_deref()
                .map(|raw| parse("claim.box_name", raw))
                .transpose()?,
            session_id: claim
                .session_id
                .as_deref()
                .map(|raw| parse("claim.session_id", raw))
                .transpose()?,
            conversation_id: claim
                .conversation_id
                .as_deref()
                .map(|raw| parse("claim.conversation_id", raw))
                .transpose()?,
        },
        claimed_at: parse("claim.claimed_at", &claim.claimed_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn response() -> pb::GetTaskInspectionResponse {
        pb::GetTaskInspectionResponse {
            inspection: Some(pb::TaskInspection {
                id: "FOO-0001".to_string(),
                status: pb::TaskStatus::Active as i32,
                revision: "a".repeat(64),
                locator: "/tasks/FOO-0001.md".to_string(),
                attachments: Some(pb::TaskAttachments {
                    plan_path: "/tasks/FOO-0001.plan.md".to_string(),
                    plan_exists: false,
                    docs_path: "/tasks/FOO-0001".to_string(),
                    docs_exists: true,
                }),
                group: Some("release/prep".to_string()),
                fold_choice: Some(pb::TaskFoldChoice::Followup as i32),
                body: None,
                metadata: Some(pb::task_inspection::Metadata::Valid(
                    pb::TaskInspectionMetadata {
                        title: "Typed task".to_string(),
                        created_at: Some("2026-07-26T09:34:56-03:00".to_string()),
                        completed_at: None,
                        commits: Some("a..b".to_string()),
                        tags: vec!["rust".to_string()],
                        effort: Some(pb::EffortTier::High as i32),
                        priority: Some(pb::PriorityTier::Highest as i32),
                        blocked_by: vec!["BAR-0001".to_string()],
                    },
                )),
            }),
            claim: Some(pb::TaskClaim {
                task_id: "FOO-0001".to_string(),
                agent: "codex".to_string(),
                box_name: Some("tower".to_string()),
                session_id: Some("3f9c2e".to_string()),
                claimed_at: "2026-07-26T09:34:56-03:00".to_string(),
                conversation_id: Some("7c1e5f2b-0000-4000-8000-000000000001".to_string()),
            }),
        }
    }

    #[test]
    fn inspection_round_trips_metadata_claims_and_body_presence() {
        for body in [
            None,
            Some(String::new()),
            Some("\n authored body \n".to_string()),
        ] {
            let mut response = response();
            response.inspection.as_mut().unwrap().body = body.clone();
            let inspected = TaskInspection::try_from(response.clone()).unwrap();
            assert_eq!(
                inspected.body.as_ref().map(TaskBody::as_str),
                body.as_deref()
            );
            assert_eq!(pb::GetTaskInspectionResponse::from(inspected), response);
        }
        let mut response = response();
        response.inspection.as_mut().unwrap().metadata = Some(
            pb::task_inspection::Metadata::Repair(pb::TaskMetadataRepair {
                title_raw: "x".repeat(201),
                diagnostic: "invalid title".to_string(),
            }),
        );
        assert_eq!(
            pb::GetTaskInspectionResponse::from(
                TaskInspection::try_from(response.clone()).unwrap()
            ),
            response
        );
    }

    #[test]
    fn inspection_rejects_missing_shapes_and_invalid_values()
    -> Result<(), DecodeGetTaskInspectionResponseError> {
        assert!(matches!(
            TaskInspection::try_from(pb::GetTaskInspectionResponse::default()),
            Err(DecodeGetTaskInspectionResponseError::MissingInspection)
        ));
        let mut missing = response();
        missing.inspection.as_mut().unwrap().metadata = None;
        assert!(matches!(
            TaskInspection::try_from(missing),
            Err(DecodeGetTaskInspectionResponseError::MissingMetadata)
        ));
        for field in [
            "id",
            "status",
            "revision",
            "group",
            "fold_choice",
            "title",
            "effort",
            "priority",
            "tags",
            "blocked_by",
            "commits",
            "created_at",
            "completed_at",
            "claim.task_id",
            "claim.agent",
            "claim.box_name",
            "claim.session_id",
            "claim.conversation_id",
            "claim.claimed_at",
        ] {
            let mut response = response();
            let inspection = response.inspection.as_mut().unwrap();
            let Some(pb::task_inspection::Metadata::Valid(metadata)) = &mut inspection.metadata
            else {
                return Err(DecodeGetTaskInspectionResponseError::MissingMetadata);
            };
            let claim = response.claim.as_mut().unwrap();
            match field {
                "id" => inspection.id = "foo1".to_string(),
                "status" => inspection.status = 0,
                "revision" => inspection.revision.clear(),
                "group" => inspection.group = Some("bad group".to_string()),
                "fold_choice" => inspection.fold_choice = Some(0),
                "title" => metadata.title = "x".repeat(201),
                "effort" => metadata.effort = Some(0),
                "priority" => metadata.priority = Some(999),
                "tags" => metadata.tags = vec!["bad tag".to_string()],
                "blocked_by" => metadata.blocked_by = vec!["bar1".to_string()],
                "commits" => metadata.commits = Some(String::new()),
                "created_at" => metadata.created_at = Some("today".to_string()),
                "completed_at" => metadata.completed_at = Some("today".to_string()),
                "claim.task_id" => claim.task_id = "bar1".to_string(),
                "claim.agent" => claim.agent.clear(),
                "claim.box_name" => claim.box_name = Some(String::new()),
                "claim.session_id" => claim.session_id = Some(String::new()),
                "claim.conversation_id" => claim.conversation_id = Some(String::new()),
                "claim.claimed_at" => claim.claimed_at = "today".to_string(),
                _ => {}
            }
            let error = TaskInspection::try_from(response).unwrap_err().to_string();
            assert!(error.contains(field), "{field}: {error}");
        }
        let mut response = response();
        response.claim.as_mut().unwrap().task_id = "BAR-0001".to_string();
        assert!(matches!(
            TaskInspection::try_from(response),
            Err(DecodeGetTaskInspectionResponseError::ClaimTaskMismatch)
        ));
        Ok(())
    }
}
