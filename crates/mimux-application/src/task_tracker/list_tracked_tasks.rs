use mimux_models::task_tracker::TrackedTaskListing;

use crate::ports::{TaskTracker, TaskTrackerError};

#[derive(Debug)]
pub struct ListTrackedTasks;

/// Every project's active tasks through `tracker`, this machine's pwf.
#[cqrsy::query]
pub async fn execute(
    _: ListTrackedTasks,
    tracker: &impl TaskTracker,
) -> Result<TrackedTaskListing, TaskTrackerError> {
    tracker.active_tasks().await
}
