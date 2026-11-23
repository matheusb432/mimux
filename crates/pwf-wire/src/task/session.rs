//! Process-neutral session request and response contracts.

use std::{path::PathBuf, time::Duration};

use pwf_models::{
    AppDate,
    project::Project,
    revision::ContentRevision,
    session::{
        Agent, AgentAccount, AgentModel, AgentSelection, LaunchPrompt, PushedPrompt, SessionBranch,
        SessionEffort, SessionLaunchContext, SessionSetupId, SessionSnippetId, SessionTaskIds,
        SessionThreadTitle, SessionWorkingDirectory, WorktreeSetupCommand,
    },
    task::{TaskId, TaskTimestamp},
};

use super::{BlockedByIssue, BlockedByStatus, TaskHeading, claim::TaskClaim};

/// Requests one provider-neutral session plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlanSession {
    pub task_ids: SessionTaskIds,
    pub pushed_prompt: Option<PushedPrompt>,
    pub snippet_ids: Vec<SessionSnippetId>,
    pub agent: Option<AgentSelection>,
    pub model_override: Option<AgentModel>,
    pub effort: Option<SessionEffort>,
}

/// The agent a session runs, resolved once during planning so that confirmation and launch cannot
/// differ.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAgent {
    pub agent: Agent,
    /// Runs the agent through this account's program instead of the agent's plain program.
    pub account: Option<AgentAccount>,
    pub model: Option<AgentModel>,
    pub effort: SessionEffort,
}

impl ResolvedAgent {
    /// Names the program that runs the agent: its account's, or the agent's plain program.
    #[must_use]
    pub fn program(&self) -> &str {
        self.account
            .as_ref()
            .map_or(self.agent.as_str(), |account| account.executable.as_ref())
    }
}

/// Describes a provider-neutral agent launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentLaunch {
    pub resolved_agent: ResolvedAgent,
    pub task_ids: SessionTaskIds,
    pub title: SessionThreadTitle,
    pub project_path: SessionWorkingDirectory,
    pub prompt: LaunchPrompt,
}

/// Groups a provider-neutral launch for inline dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionPlan {
    pub launch: AgentLaunch,
    /// Present when the session starts in its own worktree; the launch runs inside it.
    pub worktree: Option<PlannedWorktree>,
}

/// A Git worktree beside the project's checkout, created or reused at dispatch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlannedWorktree {
    /// Top-level directory of the project's main checkout.
    pub checkout: PathBuf,
    /// Worktree root, `<checkout-parent>/<checkout-name>.<branch>`, or an existing one at the
    /// earlier `<checkout-parent>/<checkout-name>.worktrees/<branch>`.
    pub path: PathBuf,
    pub branch: SessionBranch,
    pub exists: bool,
    pub setup: Option<WorktreeSetupCommand>,
}

/// Progress of the setup command started in a session worktree.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSetupStatus {
    Running,
    Succeeded,
    Failed {
        exit_code: Option<i32>,
    },
    /// Nothing reported a finish within the setup time limit, so its supervisor is presumed dead.
    Abandoned,
}

/// How a session's setup command finished.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionSetupOutcome {
    Succeeded,
    Failed { exit_code: Option<i32> },
}

impl From<SessionSetupOutcome> for SessionSetupStatus {
    fn from(outcome: SessionSetupOutcome) -> Self {
        match outcome {
            SessionSetupOutcome::Succeeded => Self::Succeeded,
            SessionSetupOutcome::Failed { exit_code } => Self::Failed { exit_code },
        }
    }
}

/// Records that a frontend started a session's setup command on its own host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportSessionSetupStarted {
    pub task_ids: SessionTaskIds,
    /// Absolute path on the frontend's host.
    pub log_path: PathBuf,
}

/// Tells a frontend whether it may start the setup command it reported.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionSetupStart {
    Started {
        setup_id: SessionSetupId,
    },
    /// A setup for the same tasks is running in the same worktree, so another must not start.
    AlreadyRunning {
        log_path: PathBuf,
    },
}

/// Records how a session's setup command finished.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReportSessionSetupFinished {
    pub task_ids: SessionTaskIds,
    pub setup_id: SessionSetupId,
    pub outcome: SessionSetupOutcome,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSetup {
    pub status: SessionSetupStatus,
    pub log_path: PathBuf,
    pub started_at: TaskTimestamp,
}

/// Asks for one task's setup progress, optionally waiting for a running setup to finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GetSessionSetup {
    pub task_id: TaskId,
    pub wait: Duration,
}

/// Describes a validated dry-run plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DryRunSession {
    pub plan: SessionPlan,
    pub warnings: Vec<SessionWarning>,
}

/// Contains a validated session dispatch ready for confirmation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedSessionDispatch {
    pub project: Box<Project>,
    pub plan: SessionPlan,
    pub confirmation: DispatchConfirmation,
    pub warnings: Vec<SessionWarning>,
    pub task_revisions: Vec<PreparedTaskRevision>,
}

/// What the frontend decides on. Sending it moves the warnings and snippets, which can be long; the
/// rest of the prepared dispatch stays behind for after the decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionDispatchPreflight {
    pub resolved_agent: ResolvedAgent,
    pub worktree: Option<PlannedWorktree>,
    pub confirmation: DispatchConfirmation,
    pub warnings: Vec<SessionWarning>,
}

/// Retains one preflight task revision without exposing it in the transport response.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedTaskRevision {
    pub task_id: TaskId,
    pub revision: ContentRevision,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionWarning {
    BlockedBy(BlockedByStatus),
    BlockedByMetadata(BlockedByIssue),
    /// Another claimant is executing a selected task; dispatch still proceeds.
    Claimed(TaskClaim),
}

/// Describes the host target reached by a dispatched session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DispatchedSession {
    Aborted,
    InlineLaunch {
        /// What the frontend starts on its own host.
        launch: Box<AgentLaunch>,
        /// Exported to the agent so its own processes can claim the session's tasks.
        launch_context: SessionLaunchContext,
        /// Started by the frontend in the launch's project path just before the agent.
        setup: Option<WorktreeSetupCommand>,
    },
}

/// Contains what only the confirmation shows; the preflight supplies the rest of its context.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchConfirmation {
    /// Every task of the session in its order.
    pub tasks: Vec<SessionTaskHeading>,
    /// Creation date of the first task.
    pub created: Option<AppDate>,
    /// Whether the user pushed a prompt; selected snippets are listed separately.
    pub has_pushed_prompt: bool,
    pub snippets: Vec<SessionSnippetSummary>,
}

/// A task of the session with the heading the confirmation shows beside its ID.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionTaskHeading {
    pub id: TaskId,
    pub heading: TaskHeading,
}

/// A selected snippet with the text it adds or, for built-ins, the action it takes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionSnippetSummary {
    pub id: SessionSnippetId,
    pub description: String,
}
