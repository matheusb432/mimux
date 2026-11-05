use std::time::Instant;

use mimux_models::files::upload_session::UploadSessionId;

use super::upload_sessions::{UploadSessionProgress, UploadSessions};
use crate::ports::UploadStaging;

#[derive(Clone, Debug)]
pub struct GetUploadSession {
    pub id: UploadSessionId,
    pub now: Instant,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, thiserror::Error)]
#[error("the upload session was not found")]
pub struct UploadSessionNotFound;

/// Reports how many bytes a session has staged, where a client resumes after reconnecting.
#[cqrsy::query]
pub fn execute(
    query: &GetUploadSession,
    sessions: &UploadSessions,
    staging: &impl UploadStaging,
) -> Result<UploadSessionProgress, UploadSessionNotFound> {
    sessions.sweep(staging, query.now);
    sessions
        .lock()
        .progress(&query.id, query.now)
        .ok_or(UploadSessionNotFound)
}
