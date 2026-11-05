//! The order of requests that sends one file through a resumable upload session, retrying lost
//! connections and resuming from what the server staged. Callers perform each step and report
//! its outcome, so browser and native clients share these decisions.

use std::time::Duration;

use mimux_wire::pb::ErrorReason;
use tonic::{Code, Status};

use crate::{RpcError, streamed_upload::UploadProgress};

/// Failed requests in a row, without any staged progress between them, before the upload gives
/// up: about three minutes of backoff.
const UPLOAD_FAILURES_WITHOUT_PROGRESS_MAX: u32 = 10;
const UPLOAD_RETRY_DELAY_MIN: Duration = Duration::from_secs(1);
const UPLOAD_RETRY_DELAY_MAX: Duration = Duration::from_secs(30);
/// Sessions an upload starts, so a server that keeps forgetting them cannot restart it forever.
const UPLOAD_SESSIONS_STARTED_MAX: u32 = 3;

/// The next request a resumable upload needs.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ResumableUploadStep {
    /// Start a session; report it with [`ResumableUpload::record_session_created`].
    CreateSession,
    /// Wait before retrying a failed request.
    Wait(Duration),
    /// Ask the server how much it staged, after a failure left that unknown; report it with
    /// [`ResumableUpload::record_staged`].
    ProbeSession,
    /// Send these bytes of the file; report the returned length with
    /// [`ResumableUpload::record_staged`].
    AppendChunk(UploadChunkRange),
    /// Every byte is staged; commit the session.
    Commit,
}

/// The bytes `offset_bytes..end_bytes` of the file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct UploadChunkRange {
    pub offset_bytes: u64,
    pub end_bytes: u64,
}

impl UploadChunkRange {
    #[must_use]
    pub const fn size_bytes(self) -> u64 {
        self.end_bytes - self.offset_bytes
    }
}

#[derive(Debug)]
pub struct ResumableUpload {
    size_bytes: u64,
    /// The chunk size of the current session, absent until one is created.
    chunk_size_bytes: Option<u64>,
    staged_bytes: u64,
    staged_bytes_unknown: bool,
    wait: Option<Duration>,
    failures_without_progress: u32,
    sessions_started: u32,
}

impl ResumableUpload {
    #[must_use]
    pub const fn new(size_bytes: u64) -> Self {
        Self {
            size_bytes,
            chunk_size_bytes: None,
            staged_bytes: 0,
            staged_bytes_unknown: false,
            wait: None,
            failures_without_progress: 0,
            sessions_started: 0,
        }
    }

    /// Continues a session an earlier attempt created, first asking how much it staged.
    #[must_use]
    pub const fn resume(size_bytes: u64, chunk_size_bytes_max: u64) -> Self {
        Self {
            size_bytes,
            chunk_size_bytes: Some(if chunk_size_bytes_max == 0 {
                1
            } else {
                chunk_size_bytes_max
            }),
            staged_bytes: 0,
            staged_bytes_unknown: true,
            wait: None,
            failures_without_progress: 0,
            sessions_started: 1,
        }
    }

    pub fn next_step(&mut self) -> ResumableUploadStep {
        if let Some(delay) = self.wait.take() {
            return ResumableUploadStep::Wait(delay);
        }
        let Some(chunk_size_bytes) = self.chunk_size_bytes else {
            return ResumableUploadStep::CreateSession;
        };
        if self.staged_bytes_unknown {
            return ResumableUploadStep::ProbeSession;
        }
        if self.staged_bytes == self.size_bytes {
            return ResumableUploadStep::Commit;
        }
        ResumableUploadStep::AppendChunk(UploadChunkRange {
            offset_bytes: self.staged_bytes,
            end_bytes: self
                .staged_bytes
                .saturating_add(chunk_size_bytes)
                .min(self.size_bytes),
        })
    }

    pub fn record_session_created(&mut self, chunk_size_bytes_max: u64) {
        self.chunk_size_bytes = Some(chunk_size_bytes_max.max(1));
        self.staged_bytes = 0;
        self.staged_bytes_unknown = false;
        self.sessions_started += 1;
    }

    /// Records the staged length the server reported, refusing one past the file's size.
    pub fn record_staged(&mut self, staged_bytes: u64) -> Result<(), RpcError> {
        if staged_bytes > self.size_bytes {
            return Err(RpcError::invalid_response());
        }
        if staged_bytes > self.staged_bytes {
            self.failures_without_progress = 0;
        }
        self.staged_bytes = staged_bytes;
        self.staged_bytes_unknown = false;
        Ok(())
    }

    /// Decides how to go on after a request failed, returning the error when the upload cannot.
    pub fn record_failure(&mut self, error: RpcError) -> Result<(), RpcError> {
        if error.reason() == Some(ErrorReason::UploadSessionNotFound)
            && self.chunk_size_bytes.is_some()
        {
            if self.sessions_started >= UPLOAD_SESSIONS_STARTED_MAX {
                return Err(error);
            }
            self.chunk_size_bytes = None;
            self.staged_bytes = 0;
            self.staged_bytes_unknown = false;
            return Ok(());
        }
        if !is_transient(&error) {
            return Err(error);
        }
        self.failures_without_progress += 1;
        if self.failures_without_progress > UPLOAD_FAILURES_WITHOUT_PROGRESS_MAX {
            return Err(error);
        }
        self.wait = Some(retry_delay(self.failures_without_progress));
        self.staged_bytes_unknown = self.chunk_size_bytes.is_some();
        Ok(())
    }

    /// Progress across the file, counting `chunk_sent_bytes` of the chunk in flight.
    #[must_use]
    pub fn progress(&self, chunk_sent_bytes: u64) -> UploadProgress {
        UploadProgress::new(
            self.staged_bytes.saturating_add(chunk_sent_bytes),
            self.size_bytes,
        )
    }

    #[must_use]
    pub const fn staged_bytes(&self) -> u64 {
        self.staged_bytes
    }
}

/// Failures a later attempt can get past: a lost or timed-out connection, a gateway that could
/// not reach the server, or a busy server.
fn is_transient(error: &RpcError) -> bool {
    error.reason() == Some(ErrorReason::Busy)
        || (error.detail().is_none()
            && matches!(
                error.code(),
                Code::Cancelled
                    | Code::Unknown
                    | Code::DeadlineExceeded
                    | Code::Internal
                    | Code::Unavailable
                    | Code::Aborted
            ))
}

fn retry_delay(failures: u32) -> Duration {
    let doublings = failures.saturating_sub(1).min(16);
    UPLOAD_RETRY_DELAY_MIN
        .saturating_mul(1 << doublings)
        .min(UPLOAD_RETRY_DELAY_MAX)
}

/// Whether a server predates resumable uploads, so the caller sends the file in one request.
#[must_use]
pub fn is_unsupported(error: &RpcError) -> bool {
    error.code() == Code::Unimplemented
}

#[must_use]
pub fn connection_lost() -> RpcError {
    RpcError::from_status(&Status::unavailable("the connection was lost"))
}

#[cfg(test)]
mod tests {
    use mimux_wire::pb::ErrorDetail;
    use prost::Message as _;

    use super::*;

    const MIB: u64 = 1024 * 1024;

    fn reason_error(code: Code, reason: ErrorReason) -> RpcError {
        let detail = ErrorDetail {
            reason: reason.into(),
            ..ErrorDetail::default()
        };
        RpcError::from_status(&Status::with_details(
            code,
            "refused",
            detail.encode_to_vec().into(),
        ))
    }

    fn created(size_bytes: u64) -> ResumableUpload {
        let mut upload = ResumableUpload::new(size_bytes);
        assert_eq!(upload.next_step(), ResumableUploadStep::CreateSession);
        upload.record_session_created(MIB);
        upload
    }

    fn chunk(offset_bytes: u64, end_bytes: u64) -> ResumableUploadStep {
        ResumableUploadStep::AppendChunk(UploadChunkRange {
            offset_bytes,
            end_bytes,
        })
    }

    #[test]
    fn a_file_goes_in_chunks_then_commits() {
        let mut upload = created(2 * MIB + 5);

        assert_eq!(upload.next_step(), chunk(0, MIB));
        upload.record_staged(MIB).unwrap();
        assert_eq!(upload.next_step(), chunk(MIB, 2 * MIB));
        upload.record_staged(2 * MIB).unwrap();
        assert_eq!(upload.next_step(), chunk(2 * MIB, 2 * MIB + 5));
        upload.record_staged(2 * MIB + 5).unwrap();
        assert_eq!(upload.next_step(), ResumableUploadStep::Commit);
    }

    #[test]
    fn a_resumed_session_asks_where_to_continue() {
        let mut upload = ResumableUpload::resume(3 * MIB, MIB);

        assert_eq!(upload.next_step(), ResumableUploadStep::ProbeSession);
        upload.record_staged(2 * MIB).unwrap();
        assert_eq!(upload.next_step(), chunk(2 * MIB, 3 * MIB));
    }

    #[test]
    fn an_empty_file_commits_without_chunks() {
        let mut upload = created(0);

        assert_eq!(upload.next_step(), ResumableUploadStep::Commit);
    }

    #[test]
    fn a_lost_connection_waits_then_resumes_where_the_server_says() {
        let mut upload = created(3 * MIB);
        upload.next_step();
        upload.record_staged(MIB).unwrap();

        upload.record_failure(connection_lost()).unwrap();

        assert_eq!(
            upload.next_step(),
            ResumableUploadStep::Wait(UPLOAD_RETRY_DELAY_MIN)
        );
        assert_eq!(upload.next_step(), ResumableUploadStep::ProbeSession);
        upload.record_staged(2 * MIB).unwrap();
        assert_eq!(
            upload.next_step(),
            chunk(2 * MIB, 3 * MIB),
            "the chunk whose response was lost is not sent again"
        );
    }

    #[test]
    fn backoff_doubles_to_its_cap_and_gives_up_without_progress() {
        let mut upload = created(MIB);
        let mut delays = Vec::new();
        for _ in 0..UPLOAD_FAILURES_WITHOUT_PROGRESS_MAX {
            upload.record_failure(connection_lost()).unwrap();
            if let ResumableUploadStep::Wait(delay) = upload.next_step() {
                delays.push(delay.as_secs());
            }
            assert_eq!(upload.next_step(), ResumableUploadStep::ProbeSession);
            upload.record_staged(0).unwrap();
        }
        assert_eq!(delays, [1, 2, 4, 8, 16, 30, 30, 30, 30, 30]);

        assert_eq!(
            upload.record_failure(connection_lost()).unwrap_err().code(),
            Code::Unavailable
        );
    }

    #[test]
    fn progress_resets_the_backoff() {
        let mut upload = created(2 * MIB);
        for _ in 0..3 {
            upload.record_failure(connection_lost()).unwrap();
            upload.next_step();
        }
        upload.record_staged(MIB).unwrap();

        upload.record_failure(connection_lost()).unwrap();

        assert_eq!(
            upload.next_step(),
            ResumableUploadStep::Wait(UPLOAD_RETRY_DELAY_MIN)
        );
    }

    #[test]
    fn a_failed_creation_is_retried_as_a_creation() {
        let mut upload = ResumableUpload::new(MIB);
        upload.next_step();

        upload.record_failure(connection_lost()).unwrap();

        assert!(matches!(upload.next_step(), ResumableUploadStep::Wait(_)));
        assert_eq!(upload.next_step(), ResumableUploadStep::CreateSession);
    }

    #[test]
    fn a_forgotten_session_starts_over_a_bounded_number_of_times() {
        let mut upload = created(2 * MIB);
        upload.record_staged(MIB).unwrap();
        for _ in 1..UPLOAD_SESSIONS_STARTED_MAX {
            upload
                .record_failure(reason_error(
                    Code::NotFound,
                    ErrorReason::UploadSessionNotFound,
                ))
                .unwrap();
            assert_eq!(upload.next_step(), ResumableUploadStep::CreateSession);
            upload.record_session_created(MIB);
            assert_eq!(upload.next_step(), chunk(0, MIB));
        }

        let error = upload
            .record_failure(reason_error(
                Code::NotFound,
                ErrorReason::UploadSessionNotFound,
            ))
            .unwrap_err();
        assert_eq!(error.reason(), Some(ErrorReason::UploadSessionNotFound));
    }

    #[test]
    fn refusals_and_busy_servers_are_told_apart() {
        let mut upload = created(MIB);

        upload
            .record_failure(reason_error(Code::ResourceExhausted, ErrorReason::Busy))
            .unwrap();
        let refused = upload
            .record_failure(reason_error(
                Code::AlreadyExists,
                ErrorReason::AlreadyExists,
            ))
            .unwrap_err();
        assert_eq!(refused.reason(), Some(ErrorReason::AlreadyExists));
    }

    #[test]
    fn a_staged_length_past_the_file_is_an_invalid_response() {
        let mut upload = created(MIB);

        assert_eq!(
            upload.record_staged(MIB + 1).unwrap_err().code(),
            Code::DataLoss
        );
    }

    #[test]
    fn progress_counts_staged_bytes_and_the_chunk_in_flight() {
        let mut upload = created(4 * MIB);
        upload.record_staged(MIB).unwrap();

        assert_eq!(upload.progress(MIB).percent(), 50);
    }
}
