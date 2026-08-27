use std::fmt::Display;

use leptos_i18n::td_string;
use mimux_client::RpcError;
use mimux_i18n::Locale;
use mimux_wire::v1::ErrorDetail;
use thiserror::Error;
use tonic::{Code, Status};

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub(crate) enum ClientApiError {
    #[error("request timed out")]
    Timeout,
    #[error("network error - is the box reachable?")]
    Transport,
    #[error("unexpected response from the server")]
    InvalidResponse,
}

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub(crate) enum EndpointApiError {
    #[error(transparent)]
    Client(#[from] ClientApiError),
    #[error("server error: {error:?}")]
    Api { error: Box<ErrorDetail> },
}

impl From<RpcError> for EndpointApiError {
    fn from(error: RpcError) -> Self {
        if let Some(detail) = error.detail().cloned() {
            return Self::Api {
                error: Box::new(detail),
            };
        }
        let error = match error.code() {
            Code::DeadlineExceeded => ClientApiError::Timeout,
            Code::DataLoss => ClientApiError::InvalidResponse,
            _ => ClientApiError::Transport,
        };
        Self::Client(error)
    }
}

impl From<Status> for EndpointApiError {
    fn from(status: Status) -> Self {
        RpcError::from(status).into()
    }
}

pub(crate) trait RequestError {
    fn requires_reconciliation(&self) -> bool;
}

impl RequestError for EndpointApiError {
    fn requires_reconciliation(&self) -> bool {
        match self {
            Self::Client(_) => true,
            Self::Api { .. } => false,
        }
    }
}

pub(crate) fn log_request_error(context: &str, error: &impl Display) {
    let report = request_error_report(context, error);
    let message = format!("{report:#}");
    #[cfg(target_arch = "wasm32")]
    web_sys::console::error_1(&message.into());
    #[cfg(not(target_arch = "wasm32"))]
    eprintln!("{message}");
}

pub(crate) fn report_request_error(
    context: &str,
    locale: Locale,
    error: &EndpointApiError,
    api_error_message: impl FnOnce(Locale, &ErrorDetail) -> String,
) -> String {
    log_request_error(context, error);
    match error {
        EndpointApiError::Api { error } => api_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    let message = match error {
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout),
        ClientApiError::Transport => td_string!(locale, errors.client.transport),
        ClientApiError::InvalidResponse => td_string!(locale, errors.client.invalid_response),
    };
    message.to_owned()
}

fn request_error_report(context: &str, error: &impl Display) -> anyhow::Error {
    anyhow::Error::msg(error.to_string()).context(context.to_owned())
}

pub(crate) fn endpoint_error(status: tonic::Status) -> EndpointApiError {
    status.into()
}

pub(crate) fn invalid_response() -> EndpointApiError {
    RpcError::invalid_response().into()
}

#[cfg(test)]
mod tests {
    use mimux_i18n::{Locale, list_projects_error_message, update_project_error_message};
    use mimux_wire::v1::ErrorReason;

    use super::*;

    #[test]
    fn tonic_statuses_keep_client_failure_categories() {
        for (status, expected) in [
            (
                Status::deadline_exceeded("deadline"),
                ClientApiError::Timeout,
            ),
            (
                Status::data_loss("invalid data"),
                ClientApiError::InvalidResponse,
            ),
            (Status::unavailable("offline"), ClientApiError::Transport),
        ] {
            assert_eq!(EndpointApiError::from(status), expected.into());
        }
    }

    #[test]
    fn request_errors_keep_localized_client_categories() {
        for (error, expected) in [
            (ClientApiError::Timeout, "The request timed out. Try again."),
            (
                ClientApiError::Transport,
                "Mimux could not reach the server.",
            ),
            (
                ClientApiError::InvalidResponse,
                "The server returned an unexpected response.",
            ),
        ] {
            assert_eq!(
                report_request_error(
                    "loading projects failed",
                    Locale::en,
                    &EndpointApiError::Client(error),
                    list_projects_error_message,
                ),
                expected,
            );
        }
    }

    #[test]
    fn request_errors_delegate_typed_api_details() {
        let error = EndpointApiError::Api {
            error: Box::new(ErrorDetail {
                reason: ErrorReason::ProjectNotFound.into(),
                project_id: Some("MUX".to_owned()),
                ..ErrorDetail::default()
            }),
        };

        assert_eq!(
            report_request_error(
                "updating a project failed",
                Locale::en,
                &error,
                update_project_error_message,
            ),
            "The project \"MUX\" no longer exists.",
        );
    }

    #[test]
    fn request_error_report_keeps_operation_context() {
        let error = EndpointApiError::Client(ClientApiError::Timeout);

        assert_eq!(
            format!(
                "{:#}",
                request_error_report("loading projects failed", &error)
            ),
            "loading projects failed: request timed out",
        );
    }
}
