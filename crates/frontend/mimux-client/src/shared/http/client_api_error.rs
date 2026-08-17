use std::fmt::Display;

use thiserror::Error;

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ClientApiError {
    #[error("invalid client request path: {path}")]
    InvalidRequest { path: String },
    #[error("request timed out")]
    Timeout,
    #[error("network error - is the box reachable?")]
    Transport,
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

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum EndpointApiError<ApiError> {
    #[error(transparent)]
    Client(#[from] ClientApiError),
    #[error("server error ({status}): {error}")]
    Api { status: u16, error: ApiError },
}

impl<ApiError> EndpointApiError<ApiError> {
    #[must_use]
    pub const fn requires_reconciliation(&self) -> bool {
        match self {
            Self::Client(error) => error.requires_reconciliation(),
            Self::Api { .. } => false,
        }
    }
}

pub(crate) trait RequestError {
    fn requires_reconciliation(&self) -> bool;
}

impl RequestError for ClientApiError {
    fn requires_reconciliation(&self) -> bool {
        self.requires_reconciliation()
    }
}

impl<ApiError> RequestError for EndpointApiError<ApiError> {
    fn requires_reconciliation(&self) -> bool {
        self.requires_reconciliation()
    }
}

pub(crate) fn log_request_error(context: &str, error: &impl Display) {
    let message = format!("{context}: {error}");
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&message.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{message}");
}
