use pwf_wire::change::RequestId;
use tonic::{Code, Status};

use crate::{
    DecodeGetTaskDagResponseError, DecodeGetTaskInspectionResponseError,
    DecodeGetTaskResponseError, DecodeTaskChangeError,
};

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("pwf-server returned an invalid task: {0}")]
    InvalidTaskResponse(#[from] DecodeGetTaskResponseError),
    #[error("pwf-server returned an invalid task inspection: {0}")]
    InvalidTaskInspectionResponse(#[from] DecodeGetTaskInspectionResponseError),
    /// The server answered with this status.
    #[error("pwf-server request failed: {0}")]
    Rpc(#[source] Status),
    /// The server never answered a read, so nothing was written.
    #[error("pwf-server did not answer: {}", .0.message())]
    Unanswered(#[source] Status),
    /// The server never answered a mutation, which may or may not have been applied.
    #[error("pwf-server did not answer: {}", status.message())]
    OutcomeUnknown {
        #[source]
        status: Status,
        /// Retrying with this ID returns the original result instead of applying it again.
        request_id: Option<RequestId>,
    },
    #[error("pwf-server returned an invalid task dependency graph: {0}")]
    InvalidTaskDagResponse(#[from] DecodeGetTaskDagResponseError),
    #[error("pwf-server returned an invalid task change: {0}")]
    InvalidTaskChangeResponse(#[from] DecodeTaskChangeError),
}

impl From<Status> for ClientError {
    fn from(status: Status) -> Self {
        if is_unanswered(&status) {
            Self::Unanswered(status)
        } else {
            Self::Rpc(status)
        }
    }
}

/// Server responses carry `pwf-server-version`; transport failures lack it.
pub(crate) fn is_unanswered(status: &Status) -> bool {
    status.metadata().get("pwf-server-version").is_none()
        && matches!(
            status.code(),
            Code::Unavailable | Code::Unknown | Code::Cancelled | Code::DeadlineExceeded
        )
}

impl ClientError {
    pub(crate) fn from_mutation(status: Status, request_id: Option<RequestId>) -> Self {
        if is_unanswered(&status) {
            Self::OutcomeUnknown { status, request_id }
        } else {
            Self::Rpc(status)
        }
    }

    /// Reports that a change cursor is no longer retained or is ahead of the server's history.
    #[must_use]
    pub fn is_out_of_range(&self) -> bool {
        matches!(self, Self::Rpc(status) if status.code() == tonic::Code::OutOfRange)
    }

    #[must_use]
    pub fn is_not_found(&self) -> bool {
        matches!(self, Self::Rpc(status) if status.code() == tonic::Code::NotFound)
    }

    /// Reports whether the server and this client rejected each other's release versions.
    #[must_use]
    pub fn is_release_mismatch(&self) -> bool {
        matches!(
            self,
            Self::Rpc(status) if status.code() == tonic::Code::FailedPrecondition
                && status
                    .metadata()
                    .get("pwf-server-version")
                    .is_some_and(|version| version.to_str().ok() != Some(env!("CARGO_PKG_VERSION")))
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rejection(code: tonic::Code, server_version: &'static str) -> ClientError {
        let mut status = Status::new(code, "rejected");
        status.metadata_mut().insert(
            "pwf-server-version",
            tonic::metadata::MetadataValue::from_static(server_version),
        );
        ClientError::Rpc(status)
    }

    #[test]
    fn statuses_without_server_metadata_are_unanswered() {
        let answered = rejection(tonic::Code::Unavailable, env!("CARGO_PKG_VERSION"));
        assert!(matches!(answered, ClientError::Rpc(_)));
        for code in [
            tonic::Code::Unavailable,
            tonic::Code::Unknown,
            tonic::Code::Cancelled,
            tonic::Code::DeadlineExceeded,
        ] {
            assert!(matches!(
                ClientError::from(Status::new(code, "transport")),
                ClientError::Unanswered(_)
            ));
            assert!(matches!(
                ClientError::from_mutation(Status::new(code, "transport"), None),
                ClientError::OutcomeUnknown { .. }
            ));
        }
        assert!(matches!(
            ClientError::from(Status::invalid_argument("rejected locally")),
            ClientError::Rpc(_)
        ));
    }

    #[test]
    fn release_mismatch_requires_a_different_server_version() {
        assert!(rejection(tonic::Code::FailedPrecondition, "0.0.0-other").is_release_mismatch());
        assert!(
            !rejection(tonic::Code::FailedPrecondition, env!("CARGO_PKG_VERSION"))
                .is_release_mismatch()
        );
        assert!(!rejection(tonic::Code::NotFound, "0.0.0-other").is_release_mismatch());
    }
}
