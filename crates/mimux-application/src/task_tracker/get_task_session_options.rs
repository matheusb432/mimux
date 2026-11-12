use mimux_models::task_session::TaskSessionOptions;

use crate::ports::{TaskTracker, TaskTrackerError};

#[derive(Debug)]
pub struct GetTaskSessionOptions;

/// The choices `pwf session` accepts on this machine, through `tracker`, its pwf.
#[cqrsy::query]
pub async fn execute(
    _: GetTaskSessionOptions,
    tracker: &impl TaskTracker,
) -> Result<TaskSessionOptions, TaskTrackerError> {
    tracker.session_options().await
}
