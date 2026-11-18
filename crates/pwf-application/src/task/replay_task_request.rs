use pwf_wire::{
    change::{RequestId, TaskRequest},
    task::TaskMutationSummary,
};

use crate::ports::task_change_log::{TaskChangeLog, TaskChangeLogError};

#[derive(Debug, thiserror::Error)]
pub enum ReplayTaskRequestError {
    #[error("request ID {id} was already used for a different request")]
    Reused { id: RequestId },
    #[error(transparent)]
    Log(#[from] TaskChangeLogError),
}

/// Returns the original result when this request was already applied with the same inputs.
#[cqrsy::query]
pub async fn execute(
    request: &TaskRequest,
    log: &impl TaskChangeLog,
) -> Result<Option<TaskMutationSummary>, ReplayTaskRequestError> {
    let Some(recorded) = log.find_request(&request.id).await? else {
        return Ok(None);
    };
    if recorded.fingerprint != request.fingerprint {
        return Err(ReplayTaskRequestError::Reused {
            id: request.id.clone(),
        });
    }
    Ok(Some(recorded.task))
}
