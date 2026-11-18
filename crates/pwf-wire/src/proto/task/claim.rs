//! Protobuf mappings for task claims.

use pwf_models::{
    change::BoxName,
    claim::{ClaimAgent, ConversationId},
    session::SessionId,
    task::TaskId,
};
use tonic::Status;

use super::super::parse;
use crate::{
    pb,
    task::claim::{ClaimTask, Claimant, TaskClaim, TaskClaimRelease},
};

/// Parses a claim request; the box name comes from request metadata.
pub fn claim_task_request(
    request: pb::ClaimTaskRequest,
    box_name: Option<BoxName>,
) -> Result<ClaimTask, Status> {
    let pb::ClaimTaskRequest {
        task_id,
        agent,
        takeover,
        session_id,
        conversation_id,
    } = request;
    Ok(ClaimTask {
        task_id: parse::<TaskId>("task_id", &task_id)?,
        claimant: Claimant {
            agent: parse::<ClaimAgent>("agent", &agent)?,
            box_name,
            session_id: session_id
                .as_deref()
                .map(|value| parse::<SessionId>("session_id", value))
                .transpose()?,
            conversation_id: conversation_id
                .as_deref()
                .map(|value| parse::<ConversationId>("conversation_id", value))
                .transpose()?,
        },
        takeover,
    })
}

impl From<TaskClaim> for pb::TaskClaim {
    fn from(claim: TaskClaim) -> Self {
        Self {
            task_id: claim.task_id.into_string(),
            agent: claim.claimant.agent.into_inner(),
            box_name: claim.claimant.box_name.map(BoxName::into_inner),
            session_id: claim.claimant.session_id.map(SessionId::into_inner),
            claimed_at: claim.claimed_at.to_string(),
            conversation_id: claim
                .claimant
                .conversation_id
                .map(ConversationId::into_inner),
        }
    }
}

#[must_use]
pub fn claim_granted(claim: TaskClaim) -> pb::ClaimTaskResponse {
    claim_event(pb::claim_task_response::Event::Granted(claim.into()))
}

#[must_use]
pub fn claim_held(holder: TaskClaim) -> pb::ClaimTaskResponse {
    claim_event(pb::claim_task_response::Event::Held(holder.into()))
}

#[must_use]
pub fn claim_released(release: TaskClaimRelease) -> pb::ClaimTaskResponse {
    let (reason, holder) = match release {
        TaskClaimRelease::TakenOver(holder) => {
            (pb::TaskClaimReleaseReason::TakenOver, Some(holder.into()))
        }
        TaskClaimRelease::TaskClosed => (pb::TaskClaimReleaseReason::TaskClosed, None),
        TaskClaimRelease::ServerStopping => (pb::TaskClaimReleaseReason::ServerStopping, None),
    };
    claim_event(pb::claim_task_response::Event::Released(
        pb::TaskClaimReleased {
            reason: reason as i32,
            holder,
        },
    ))
}

fn claim_event(event: pb::claim_task_response::Event) -> pb::ClaimTaskResponse {
    pb::ClaimTaskResponse { event: Some(event) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requests_parse_identity_and_reject_invalid_agents() {
        let request = |agent: &str| pb::ClaimTaskRequest {
            task_id: "pwf218".to_string(),
            agent: agent.to_string(),
            takeover: true,
            session_id: Some("3f9c2e".to_string()),
            conversation_id: Some("7c1e5f2b-0000-4000-8000-000000000001".to_string()),
        };
        let claim = claim_task_request(request("claude"), None).unwrap();
        assert_eq!(claim.task_id.as_ref(), "PWF-0218");
        assert!(claim.takeover);
        assert_eq!(
            claim.claimant.session_id.map(SessionId::into_inner),
            Some("3f9c2e".to_string())
        );
        assert_eq!(
            claim
                .claimant
                .conversation_id
                .map(ConversationId::into_inner),
            Some("7c1e5f2b-0000-4000-8000-000000000001".to_string())
        );
        assert!(claim_task_request(request("two words"), None).is_err());
    }
}
