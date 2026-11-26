use std::{mem::DropGuard, time::Instant};

use mimux_models::files::upload_session::{UploadChunkBytes, UploadSessionId};

use super::upload_sessions::{self, AppendRefusal, AppendStep, UploadSessions};
use crate::ports::{UploadStaging, UploadStagingError};

#[derive(Debug)]
pub struct AppendUploadChunk {
    pub id: UploadSessionId,
    /// Where the chunk starts in the file.
    pub offset_bytes: u64,
    pub chunk: UploadChunkBytes,
    pub now: Instant,
}

#[derive(Debug, thiserror::Error)]
pub enum AppendUploadChunkError {
    #[error("the upload session was not found")]
    NotFound,
    #[error("the upload session is busy")]
    Busy,
    #[error("the chunk ends past the upload's {size_bytes} bytes")]
    BeyondSize { size_bytes: u64 },
    #[error(transparent)]
    Staging(#[from] UploadStagingError),
}

/// Stages a chunk that starts where the staged bytes end, and returns the staged length.
///
/// A chunk starting anywhere else writes nothing and returns the staged length too, so a chunk
/// retried after its response was lost is never written twice, and the caller continues from
/// the returned length either way.
#[cqrsy::command]
pub fn execute(
    command: AppendUploadChunk,
    sessions: &UploadSessions,
    staging: &impl UploadStaging,
) -> Result<u64, AppendUploadChunkError> {
    let AppendUploadChunk {
        id,
        offset_bytes,
        chunk,
        now,
    } = command;
    sessions.sweep(staging, now);
    let step = sessions
        .lock()
        .begin_append(&id, offset_bytes, chunk.size_bytes(), now)
        .map_err(|refusal| match refusal {
            AppendRefusal::NotFound => AppendUploadChunkError::NotFound,
            AppendRefusal::Busy => AppendUploadChunkError::Busy,
            AppendRefusal::BeyondSize { size_bytes } => {
                AppendUploadChunkError::BeyondSize { size_bytes }
            }
        })?;
    if let AppendStep::Acknowledge { staged_bytes } = step {
        return Ok(staged_bytes);
    }
    let writing = sessions.abandon_append_on_drop(&id, now);
    let written = staging.write_staged_upload(&id, offset_bytes, chunk.as_slice());
    DropGuard::dismiss(writing);
    let staged_bytes =
        sessions
            .lock()
            .finish_append(&id, written.as_ref().ok().map(|()| chunk.size_bytes()), now);
    written?;
    staged_bytes.ok_or_else(|| {
        upload_sessions::remove_staged_uploads(staging, std::slice::from_ref(&id));
        AppendUploadChunkError::NotFound
    })
}
