//! Shared Claude-session identity refresh for every hook event: the
//! `session_id` and `transcript_path` a hook payload carries, applied after the
//! event's own transition so a record's identity stays current turn to turn.

use domain::tracking::{AgentsStore, apply_identity};

/// The identity fields every hook payload carries, threaded into each tracking
/// command. Absent (`None`) when the payload omitted them — a pre-identity
/// event, or a `Stop`/`SessionEnd` without a `session_id`.
#[derive(Debug, Clone, Default)]
pub struct HookIdentity {
    pub session_id: Option<String>,
    pub transcript_path: Option<String>,
}

/// Refresh the tracked record's Claude identity, given a `title` the caller
/// already resolved from the [`TitleRegistry`](crate::ports::TitleRegistry).
/// A no-op when the payload carried no `session_id` — identity capture keys off
/// it, and [`apply_identity`] overwrites stale title/transcript only when the
/// id actually changed.
pub(crate) fn refresh_identity(
    store: &mut AgentsStore,
    session: &str,
    identity: &HookIdentity,
    title: Option<String>,
) {
    if let Some(session_id) = identity.session_id.as_deref() {
        apply_identity(
            store,
            session,
            session_id,
            title,
            identity.transcript_path.clone(),
        );
    }
}
