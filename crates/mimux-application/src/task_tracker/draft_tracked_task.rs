use mimux_models::{
    ProjectId,
    task_tracker::{TrackedTaskDraft, TrackedTaskShorthand},
};

use crate::ports::{TaskTracker, TaskTrackerError};

#[derive(Debug)]
pub struct DraftTrackedTask {
    pub project_id: ProjectId,
    pub shorthand: TrackedTaskShorthand,
}

/// The task adding `shorthand` to the project would add, as `tracker`, this machine's pwf,
/// renders it; adds nothing.
#[cqrsy::query]
pub async fn execute(
    request: DraftTrackedTask,
    tracker: &impl TaskTracker,
) -> Result<TrackedTaskDraft, TaskTrackerError> {
    tracker
        .draft_task(&request.project_id, &request.shorthand)
        .await
}
