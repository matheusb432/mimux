//! Protobuf mappings for task-group operations.

use pwf_models::{
    project::ProjectId,
    task::{TaskGroupName, TaskId},
};
use tonic::Status;

use super::super::{fold_choice, fold_choice_value, invalid, parse, string_patch};
use crate::{
    pb,
    task::group::{
        AcceptedFold, AcceptedGroup, ApplyTaskGrouping, DeleteTaskGroup, ListedTaskGroup,
        TaskGroupingProposals, UpdateTaskGroup,
    },
};

/// Most accepted fold choices or groups in one apply request.
const ACCEPTED_PROPOSALS_MAX: usize = 256;
/// Most member IDs in one accepted group.
const ACCEPTED_MEMBERS_MAX: usize = 256;

impl TryFrom<pb::ListTaskGroupsRequest> for ProjectId {
    type Error = Status;

    fn try_from(request: pb::ListTaskGroupsRequest) -> Result<Self, Self::Error> {
        parse("project_id", &request.project_id)
    }
}

impl TryFrom<pb::ProposeTaskGroupingRequest> for ProjectId {
    type Error = Status;

    fn try_from(request: pb::ProposeTaskGroupingRequest) -> Result<Self, Self::Error> {
        parse("project_id", &request.project_id)
    }
}

#[must_use]
pub fn list_task_groups_response(groups: Vec<ListedTaskGroup>) -> pb::ListTaskGroupsResponse {
    pb::ListTaskGroupsResponse {
        groups: groups
            .into_iter()
            .map(|group| pb::TaskGroup {
                path: group.path.to_string(),
                open_member_count: group.open_member_count as u64,
            })
            .collect(),
    }
}

impl TryFrom<pb::UpdateTaskGroupRequest> for UpdateTaskGroup {
    type Error = Status;

    fn try_from(request: pb::UpdateTaskGroupRequest) -> Result<Self, Self::Error> {
        Self::try_new(
            parse("project_id", &request.project_id)?,
            parse("name", &request.name)?,
            request
                .new_name
                .map(|name| parse::<TaskGroupName>("new_name", &name))
                .transpose()?
                .into(),
            string_patch("parent", request.parent)?,
        )
        .map_err(|error| invalid("update", error))
    }
}

impl TryFrom<pb::DeleteTaskGroupRequest> for DeleteTaskGroup {
    type Error = Status;

    fn try_from(request: pb::DeleteTaskGroupRequest) -> Result<Self, Self::Error> {
        Ok(Self {
            project_id: parse("project_id", &request.project_id)?,
            name: parse("name", &request.name)?,
        })
    }
}

impl From<TaskGroupingProposals> for pb::ProposeTaskGroupingResponse {
    fn from(proposals: TaskGroupingProposals) -> Self {
        Self {
            folds: proposals
                .folds
                .into_iter()
                .map(|fold| pb::TaskFoldProposal {
                    task_id: fold.task_id.into_string(),
                    choice: fold_choice_value(fold.choice),
                    reason: fold.reason.as_ref().to_string(),
                })
                .collect(),
            groups: proposals
                .groups
                .into_iter()
                .map(|group| pb::TaskGroupProposal {
                    name: group.name.into_inner(),
                    parent: group.parent.map(TaskGroupName::into_inner),
                    existing: group.existing,
                    member_ids: group.members.into_iter().map(TaskId::into_string).collect(),
                    reason: group.reason.as_ref().to_string(),
                })
                .collect(),
        }
    }
}

impl TryFrom<pb::ApplyTaskGroupingRequest> for ApplyTaskGrouping {
    type Error = Status;

    fn try_from(request: pb::ApplyTaskGroupingRequest) -> Result<Self, Self::Error> {
        if request.folds.len() > ACCEPTED_PROPOSALS_MAX {
            return Err(invalid(
                "folds",
                format!("at most {ACCEPTED_PROPOSALS_MAX} values are allowed"),
            ));
        }
        if request.groups.len() > ACCEPTED_PROPOSALS_MAX {
            return Err(invalid(
                "groups",
                format!("at most {ACCEPTED_PROPOSALS_MAX} values are allowed"),
            ));
        }
        let folds = request
            .folds
            .into_iter()
            .map(|fold| {
                Ok(AcceptedFold {
                    task_id: parse("folds.task_id", &fold.task_id)?,
                    choice: fold_choice("folds.choice", fold.choice)?,
                })
            })
            .collect::<Result<_, Status>>()?;
        let groups = request
            .groups
            .into_iter()
            .map(|group| {
                if group.member_ids.len() > ACCEPTED_MEMBERS_MAX {
                    return Err(invalid(
                        "groups.member_ids",
                        format!("at most {ACCEPTED_MEMBERS_MAX} values are allowed"),
                    ));
                }
                Ok(AcceptedGroup {
                    name: parse("groups.name", &group.name)?,
                    parent: group
                        .parent
                        .map(|parent| parse("groups.parent", &parent))
                        .transpose()?,
                    members: group
                        .member_ids
                        .iter()
                        .map(|id| parse("groups.member_ids", id))
                        .collect::<Result<_, _>>()?,
                })
            })
            .collect::<Result<_, Status>>()?;
        Ok(Self {
            project_id: parse("project_id", &request.project_id)?,
            folds,
            groups,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn group_updates_require_a_change_and_parse_names() {
        let request = pb::UpdateTaskGroupRequest {
            project_id: "foo".into(),
            name: "Release-Prep".into(),
            new_name: None,
            parent: Some(pb::StringPatchField {
                operation: Some(pb::string_patch_field::Operation::Clear(pb::ClearField {})),
            }),
        };
        let update = UpdateTaskGroup::try_from(request.clone()).unwrap();
        assert_eq!(update.name.as_ref(), "release_prep");
        assert_eq!(update.parent, crate::patch_field::PatchField::Clear);
        let empty = pb::UpdateTaskGroupRequest {
            parent: None,
            ..request.clone()
        };
        assert_eq!(
            UpdateTaskGroup::try_from(empty).unwrap_err().code(),
            tonic::Code::InvalidArgument
        );
        let invalid_name = pb::UpdateTaskGroupRequest {
            new_name: Some("bad name".into()),
            ..request
        };
        assert!(UpdateTaskGroup::try_from(invalid_name).is_err());
    }

    #[test]
    fn apply_requests_bound_members_and_require_fold_choices() {
        let request = pb::ApplyTaskGroupingRequest {
            project_id: "FOO".into(),
            folds: vec![pb::AcceptedTaskFold {
                task_id: "foo1".into(),
                choice: pb::TaskFoldChoice::Followup as i32,
            }],
            groups: vec![pb::AcceptedTaskGroup {
                name: "docs".into(),
                parent: None,
                member_ids: vec!["FOO-0002".into()],
            }],
        };
        let apply = ApplyTaskGrouping::try_from(request.clone()).unwrap();
        assert_eq!(apply.folds[0].task_id.as_ref(), "FOO-0001");
        let mut unspecified = request.clone();
        unspecified.folds[0].choice = pb::TaskFoldChoice::Unspecified as i32;
        assert!(ApplyTaskGrouping::try_from(unspecified).is_err());
        let mut oversized = request;
        oversized.groups[0].member_ids = vec!["FOO-0002".into(); ACCEPTED_MEMBERS_MAX + 1];
        assert!(ApplyTaskGrouping::try_from(oversized).is_err());
    }
}
