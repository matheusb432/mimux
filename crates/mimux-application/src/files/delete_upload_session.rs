use mimux_models::files::upload_session::UploadSessionId;

use super::{
    get_upload_session::UploadSessionNotFound,
    upload_sessions::{self, UploadSessions},
};
use crate::ports::UploadStaging;

/// Forgets a session and deletes its staged bytes, as when the client abandons the upload.
#[cqrsy::command]
pub fn execute(
    id: UploadSessionId,
    sessions: &UploadSessions,
    staging: &impl UploadStaging,
) -> Result<(), UploadSessionNotFound> {
    if !sessions.lock().remove(&id) {
        return Err(UploadSessionNotFound);
    }
    upload_sessions::remove_staged_uploads(staging, &[id]);
    Ok(())
}
