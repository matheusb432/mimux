use pwf_models::task::{TaskId, TaskStatus, TaskTimestampError};
use pwf_wire::{
    project::ProjectStatusFilter,
    task::claim::{ClaimTask, TaskClaim},
};

use super::{
    get_task_record::{self, GetTaskRecordError, LoadedTaskRecord},
    task_claims::{ClaimOutcome, ClaimsStoppedError, TaskClaims},
};
use crate::ports::{clock::Clock, project_store::ProjectStore, task_vault::TaskVault};

#[derive(Debug, thiserror::Error)]
pub enum ClaimTaskError {
    #[error("only active tasks can be claimed; {id} is {status}")]
    NotActive { id: TaskId, status: TaskStatus },
    #[error(transparent)]
    Read(#[from] GetTaskRecordError),
    #[error("could not read the clock: {0}")]
    Clock(#[from] TaskTimestampError),
    #[error(transparent)]
    Stopped(#[from] ClaimsStoppedError),
}

#[cqrsy::command]
pub async fn execute(
    request: ClaimTask,
    store: &impl TaskVault,
    project_store: &impl ProjectStore,
    clock: &impl Clock,
    claims: &TaskClaims,
) -> Result<ClaimOutcome, ClaimTaskError> {
    let LoadedTaskRecord { record, .. } = get_task_record::load(
        &request.task_id,
        store,
        project_store,
        ProjectStatusFilter::ActiveOnly,
    )
    .await?;
    if record.status != TaskStatus::Active {
        return Err(ClaimTaskError::NotActive {
            id: request.task_id,
            status: record.status,
        });
    }
    let claim = TaskClaim {
        task_id: request.task_id,
        claimant: request.claimant,
        claimed_at: clock.now()?,
    };
    Ok(claims.acquire(claim, request.takeover)?)
}
