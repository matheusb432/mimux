//! Live claims that show who is executing a task right now.

use pwf_models::{
    change::BoxName,
    claim::{ClaimAgent, ConversationId},
    session::SessionId,
    task::{TaskId, TaskTimestamp},
};

/// Identifies the agent process holding a claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Claimant {
    pub agent: ClaimAgent,
    pub box_name: Option<BoxName>,
    /// The dispatched session the claimant belongs to, when it was launched by one.
    pub session_id: Option<SessionId>,
    pub conversation_id: Option<ConversationId>,
}

impl Claimant {
    /// Reports whether both claimants belong to one dispatched session.
    #[must_use]
    pub fn shares_session_with(&self, other: &Self) -> bool {
        self.session_id.is_some() && self.session_id == other.session_id
    }
}

/// One live claim; it exists only while its claimant keeps the claim stream open.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TaskClaim {
    pub task_id: TaskId,
    pub claimant: Claimant,
    pub claimed_at: TaskTimestamp,
}

/// Requests an exclusive claim on one active task.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClaimTask {
    pub task_id: TaskId,
    pub claimant: Claimant,
    /// Replaces a holder from another session instead of reporting it.
    pub takeover: bool,
}

/// Explains why the server ended a granted claim.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TaskClaimRelease {
    TakenOver(TaskClaim),
    TaskClosed,
    ServerStopping,
}
