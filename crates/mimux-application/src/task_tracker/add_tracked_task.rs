use mimux_models::{
    ProjectId,
    task_tracker::{TrackedTask, TrackedTaskRequestId, TrackedTaskShorthand},
};

use crate::ports::{TaskTracker, TaskTrackerError};

#[derive(Debug)]
pub struct AddTrackedTask {
    pub project_id: ProjectId,
    pub shorthand: TrackedTaskShorthand,
    /// Kept across retries of one add, so that pwf adds the task at most once.
    pub request_id: TrackedTaskRequestId,
}

/// Adds the task `shorthand` describes to the project through `tracker`, this machine's pwf, or
/// returns the task an earlier add with the same request ID added.
#[cqrsy::command]
pub async fn execute(
    request: AddTrackedTask,
    tracker: &impl TaskTracker,
) -> Result<TrackedTask, TaskTrackerError> {
    tracker
        .add_task(&request.project_id, &request.shorthand, &request.request_id)
        .await
}
