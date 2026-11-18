use anyhow::{Context as _, Result, bail};
use pwf_client::{PwfClient, pb};
use pwf_models::{
    project::ProjectId,
    task::{FoldChoice, TaskGroupName, TaskId},
};

use super::Outcome;
use crate::grouping_review::{FoldProposal, GroupProposal, GroupingDecision, Proposal};

pub(super) async fn propose(client: &PwfClient, project: ProjectId) -> Result<Outcome> {
    let response = client
        .task()
        .propose_task_grouping(pb::ProposeTaskGroupingRequest {
            project_id: project.to_string(),
        })
        .await?;
    Ok(Outcome::GroupingProposals(proposals(response)?))
}

pub(super) async fn apply(client: &PwfClient, decision: GroupingDecision) -> Result<Outcome> {
    let message = decision.summary();
    client
        .task()
        .apply_task_grouping(apply_request(decision))
        .await?;
    Ok(Outcome::Saved { message })
}

fn proposals(response: pb::ProposeTaskGroupingResponse) -> Result<Vec<Proposal>> {
    let invalid = "The server returned an invalid grouping proposal.";
    let mut proposals = Vec::with_capacity(response.groups.len() + response.folds.len());
    for group in response.groups {
        proposals.push(Proposal::Group(GroupProposal {
            name: TaskGroupName::try_new(group.name).context(invalid)?,
            parent: group
                .parent
                .map(TaskGroupName::try_new)
                .transpose()
                .context(invalid)?,
            existing: group.existing,
            members: group
                .member_ids
                .into_iter()
                .map(TaskId::try_new)
                .collect::<Result<_, _>>()
                .context(invalid)?,
            reason: group.reason,
        }));
    }
    for fold in response.folds {
        proposals.push(Proposal::Fold(FoldProposal {
            task: TaskId::try_new(fold.task_id).context(invalid)?,
            choice: match pb::TaskFoldChoice::try_from(fold.choice) {
                Ok(pb::TaskFoldChoice::Followup) => FoldChoice::Followup,
                Ok(pb::TaskFoldChoice::Independent) => FoldChoice::Independent,
                Ok(pb::TaskFoldChoice::Unspecified) | Err(_) => bail!(invalid),
            },
            reason: fold.reason,
        }));
    }
    Ok(proposals)
}

fn apply_request(decision: GroupingDecision) -> pb::ApplyTaskGroupingRequest {
    pb::ApplyTaskGroupingRequest {
        project_id: decision.project.to_string(),
        folds: decision
            .folds
            .into_iter()
            .map(|fold| pb::AcceptedTaskFold {
                task_id: fold.task.to_string(),
                choice: match fold.choice {
                    FoldChoice::Followup => pb::TaskFoldChoice::Followup,
                    FoldChoice::Independent => pb::TaskFoldChoice::Independent,
                } as i32,
            })
            .collect(),
        groups: decision
            .groups
            .into_iter()
            .map(|group| pb::AcceptedTaskGroup {
                name: group.name.to_string(),
                parent: group.parent.map(|parent| parent.to_string()),
                member_ids: group.members.iter().map(ToString::to_string).collect(),
            })
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn proposals_decode_and_accepted_ones_map_to_one_apply_request() {
        let decoded = proposals(pb::ProposeTaskGroupingResponse {
            folds: vec![pb::TaskFoldProposal {
                task_id: "FOO-0004".into(),
                choice: pb::TaskFoldChoice::Independent as i32,
                reason: "new work".into(),
            }],
            groups: vec![pb::TaskGroupProposal {
                name: "docs".into(),
                parent: Some("release_prep".into()),
                existing: false,
                member_ids: vec!["FOO-0001".into(), "FOO-0002".into()],
                reason: "same pages".into(),
            }],
        })
        .unwrap();
        let mut review = crate::grouping_review::GroupingReview::new("FOO".parse().unwrap());
        review.proposed(decoded);
        let request = apply_request(review.decision().unwrap());
        assert_eq!(request.project_id, "FOO");
        assert_eq!(request.groups[0].name, "docs");
        assert_eq!(request.groups[0].parent.as_deref(), Some("release_prep"));
        assert_eq!(request.groups[0].member_ids, ["FOO-0001", "FOO-0002"]);
        assert_eq!(request.folds[0].task_id, "FOO-0004");
        assert_eq!(
            request.folds[0].choice,
            pb::TaskFoldChoice::Independent as i32
        );

        let invalid = proposals(pb::ProposeTaskGroupingResponse {
            folds: vec![pb::TaskFoldProposal {
                task_id: "FOO-0004".into(),
                choice: pb::TaskFoldChoice::Unspecified as i32,
                reason: String::new(),
            }],
            groups: Vec::new(),
        });
        assert!(invalid.is_err());
    }
}
