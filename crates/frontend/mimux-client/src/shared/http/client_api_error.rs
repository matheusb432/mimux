use thiserror::Error;

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ClientApiError {
    #[error("invalid client request path: {path}")]
    InvalidRequest { path: String },
    #[error("request timed out")]
    Timeout,
    #[error("network error - is the box reachable?")]
    Transport,
    #[error("{message}")]
    Server { status: u16, message: String },
    #[error("unexpected response from the server")]
    InvalidResponse,
}

impl ClientApiError {
    pub(super) fn from_request(error: &reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else {
            Self::Transport
        }
    }

    pub(super) fn from_response(error: &reqwest::Error) -> Self {
        if error.is_timeout() {
            Self::Timeout
        } else if error.is_decode() {
            Self::InvalidResponse
        } else {
            Self::Transport
        }
    }

    #[must_use]
    pub const fn requires_reconciliation(&self) -> bool {
        matches!(
            self,
            Self::Timeout | Self::Transport | Self::InvalidResponse
        )
    }
}
