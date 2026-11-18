use std::future::Future;

use pwf_models::{
    session::AgentModel,
    task::{TaskGroupPath, TaskId, TaskStatus},
};

/// One open task the advisor may group or classify.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupingCandidate {
    pub id: TaskId,
    pub title: String,
    pub status: TaskStatus,
    /// The task's current group, when it has one; grouped tasks only receive fold proposals.
    pub group: Option<TaskGroupPath>,
    /// Direct blockers with their status, or `None` when the blocker is missing.
    pub blocked_by: Vec<(TaskId, Option<TaskStatus>)>,
    /// Whether the task waits on an unresolved blocker and has no fold choice yet.
    pub needs_fold_choice: bool,
    /// The start of the body, bounded by the caller.
    pub excerpt: String,
}

/// Everything the advisor sees about one project.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupingQuestion {
    pub groups: Vec<TaskGroupPath>,
    pub candidates: Vec<GroupingCandidate>,
}

/// The advisor's unvalidated suggestion for one task's fold choice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedFold {
    pub task: String,
    pub choice: String,
    pub reason: String,
}

/// The advisor's unvalidated suggestion for one group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SuggestedGroup {
    pub name: String,
    pub parent: Option<String>,
    pub members: Vec<String>,
    pub reason: String,
}

/// Raw advisor output; the application validates every value against current state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct GroupingSuggestions {
    pub folds: Vec<SuggestedFold>,
    pub groups: Vec<SuggestedGroup>,
}

/// Classifies why the advisor gave no answer.
#[derive(Debug, thiserror::Error)]
pub enum GroupingAdviceError {
    #[error("too many grouping proposals are already running")]
    Busy,
    #[error("the grouping model did not answer in time")]
    TimedOut,
    #[error("the grouping model failed: {0}")]
    Failed(#[source] anyhow::Error),
}

/// Asks a model which tasks belong together and which blocked tasks continue their blocker.
pub trait TaskGroupingAdvisor: Send + Sync + 'static {
    fn suggest(
        &self,
        model: &AgentModel,
        question: &GroupingQuestion,
    ) -> impl Future<Output = Result<GroupingSuggestions, GroupingAdviceError>> + Send;
}
