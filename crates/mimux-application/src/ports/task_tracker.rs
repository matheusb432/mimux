use std::time::Duration;

use mimux_models::{
    ProjectId,
    agents::AgentTaskId,
    task_session::TaskSessionOptions,
    task_tracker::{
        TrackedTask, TrackedTaskDraft, TrackedTaskListing, TrackedTaskRequestId,
        TrackedTaskShorthand,
    },
};
use thiserror::Error;

/// One task's title and status, which agents' rows show for the tasks their sessions name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TrackedTaskSummary {
    pub title: String,
    pub status: String,
}

/// The owner's task tracker, pwf: the tasks agents' sessions name, the choices of the command
/// that starts agents on them, and adding tasks from shorthand.
pub trait TaskTracker: Send + Sync + 'static {
    /// The task, or `None` when the tracker does not know it.
    fn task(
        &self,
        id: &AgentTaskId,
    ) -> impl Future<Output = anyhow::Result<Option<TrackedTaskSummary>>> + Send;

    /// Every project's active tasks, their bodies cut for previews.
    fn active_tasks(
        &self,
    ) -> impl Future<Output = Result<TrackedTaskListing, TaskTrackerError>> + Send;

    /// The choices `pwf session` accepts, and what a session that leaves them out uses.
    fn session_options(
        &self,
    ) -> impl Future<Output = Result<TaskSessionOptions, TaskTrackerError>> + Send;

    /// Adds a task to `project` from `shorthand`, its body cut for previews; adding again with
    /// `request_id` returns the task the first add added.
    fn add_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
        request_id: &TrackedTaskRequestId,
    ) -> impl Future<Output = Result<TrackedTask, TaskTrackerError>> + Send;

    /// The task adding `shorthand` to `project` would add, adding nothing.
    fn draft_task(
        &self,
        project: &ProjectId,
        shorthand: &TrackedTaskShorthand,
    ) -> impl Future<Output = Result<TrackedTaskDraft, TaskTrackerError>> + Send;
}

/// Why the task tracker did not answer.
#[derive(Debug, Error)]
pub enum TaskTrackerError {
    #[error("pwf is not installed on this machine")]
    NotInstalled,
    /// pwf could not reach its server, or its server never answered, so an add may or may not
    /// have added its task; `reason` is pwf's.
    #[error("pwf cannot reach its server: {reason}")]
    Unreachable { reason: String },
    /// pwf exited with another error, such as invalid settings, a project it does not know, or
    /// shorthand without a title; `reason` is pwf's.
    #[error("pwf failed: {reason}")]
    Failed { reason: String },
    /// pwf reported adding a task it then failed to read back, so it printed none, and adding
    /// again with the same request ID returns it; `reason` is pwf's.
    #[error("pwf did not print the task it added: {reason}")]
    AddUnconfirmed { reason: String },
    #[error("pwf did not finish within {} seconds", .duration_max.as_secs())]
    TimedOut { duration_max: Duration },
    #[error("pwf printed more than the {bytes_max} bytes this server reads")]
    OutputTooLarge { bytes_max: u64 },
    #[error("pwf printed output this server cannot read; they may be versions that do not match")]
    Undecodable(#[source] anyhow::Error),
    #[error("pwf could not run")]
    Process(#[source] std::io::Error),
}
