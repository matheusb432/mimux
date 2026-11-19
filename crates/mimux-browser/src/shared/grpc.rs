use leptos_i18n::td_string;
use mimux_client::RpcError;
use mimux_i18n::Locale;
use mimux_wire::pb::{ErrorDetail, ErrorReason};
use thiserror::Error;
use tonic::{Code, Status};

use super::error::log_error;

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub(crate) enum RequestError {
    #[error("request timed out")]
    Timeout,
    #[error("network error - is the box reachable?")]
    Transport,
    #[error("unexpected response from the server")]
    InvalidResponse,
    /// The server rejected the browser's credential before running the request.
    #[error("the browser is not paired")]
    Unauthenticated,
    #[error("server error: {detail:?}")]
    Api { detail: Box<ErrorDetail> },
}

impl RequestError {
    pub(crate) const fn invalid_response() -> Self {
        Self::InvalidResponse
    }

    pub(crate) const fn requires_reconciliation(&self) -> bool {
        !matches!(self, Self::Api { .. })
    }

    pub(crate) fn has_api_reason(&self, reason: ErrorReason) -> bool {
        matches!(self, Self::Api { detail } if detail.reason == i32::from(reason))
    }

    pub(crate) fn api_detail(&self) -> Option<&ErrorDetail> {
        match self {
            Self::Api { detail } => Some(detail),
            _ => None,
        }
    }
}

impl From<RpcError> for RequestError {
    fn from(error: RpcError) -> Self {
        if let Some(detail) = error.detail().cloned() {
            return Self::Api {
                detail: Box::new(detail),
            };
        }
        match error.code() {
            Code::DeadlineExceeded => Self::Timeout,
            Code::DataLoss => Self::InvalidResponse,
            Code::Unauthenticated => Self::Unauthenticated,
            _ => Self::Transport,
        }
    }
}

impl From<Status> for RequestError {
    fn from(status: Status) -> Self {
        RpcError::from(status).into()
    }
}

/// Runs `invalidate` unless the server rejected the mutation.
pub(crate) fn settle_mutation<T, E: Into<RequestError>>(
    result: Result<T, E>,
    invalidate: impl FnOnce(),
) -> Result<T, RequestError> {
    let result = result.map_err(Into::into);
    if result
        .as_ref()
        .err()
        .is_none_or(RequestError::requires_reconciliation)
    {
        invalidate();
    }
    result
}

pub(crate) fn report_request_error(
    context: impl Into<String>,
    locale: Locale,
    error: &RequestError,
    api_error_message: impl FnOnce(Locale, &ErrorDetail) -> String,
) -> String {
    log_error(context, error.clone());
    match error {
        RequestError::Api { detail } => api_error_message(locale, detail),
        RequestError::Timeout => td_string!(locale, errors.client.timeout).to_owned(),
        RequestError::Transport => td_string!(locale, errors.client.transport).to_owned(),
        RequestError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response).to_owned()
        }
        RequestError::Unauthenticated => {
            td_string!(locale, errors.client.unauthenticated).to_owned()
        }
    }
}

/// Words for a failed call to a module's service, which answers in its own words rather than
/// with Mimux's error details.
pub(crate) fn module_status_message(locale: Locale, status: &Status) -> String {
    match RequestError::from(status.clone()) {
        RequestError::Timeout => td_string!(locale, errors.client.timeout).to_owned(),
        RequestError::Unauthenticated => {
            td_string!(locale, errors.client.unauthenticated).to_owned()
        }
        RequestError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response).to_owned()
        }
        RequestError::Transport | RequestError::Api { .. } if status.message().is_empty() => {
            td_string!(locale, errors.client.transport).to_owned()
        }
        RequestError::Transport | RequestError::Api { .. } => status.message().to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_i18n::{Locale, list_projects_error_message, update_project_error_message};
    use mimux_wire::pb::ErrorReason;

    use super::*;

    #[test]
    fn tonic_statuses_keep_client_failure_categories() {
        for (status, expected) in [
            (Status::deadline_exceeded("deadline"), RequestError::Timeout),
            (
                Status::data_loss("invalid data"),
                RequestError::InvalidResponse,
            ),
            (Status::unavailable("offline"), RequestError::Transport),
            (
                Status::unauthenticated("pair first"),
                RequestError::Unauthenticated,
            ),
        ] {
            assert_eq!(RequestError::from(status), expected);
        }
    }

    #[test]
    fn request_errors_keep_localized_client_categories() {
        for (error, expected) in [
            (RequestError::Timeout, "The request timed out. Try again."),
            (RequestError::Transport, "Mimux could not reach the server."),
            (
                RequestError::InvalidResponse,
                "The server returned an unexpected response.",
            ),
            (
                RequestError::Unauthenticated,
                "Pair this browser to continue.",
            ),
        ] {
            assert_eq!(
                report_request_error(
                    "loading projects failed",
                    Locale::en,
                    &error,
                    list_projects_error_message,
                ),
                expected,
            );
        }
    }

    #[test]
    fn request_errors_delegate_typed_api_details() {
        let error = RequestError::Api {
            detail: Box::new(ErrorDetail {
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
    fn only_uncertain_request_outcomes_require_reconciliation() {
        assert!(RequestError::Timeout.requires_reconciliation());
        assert!(RequestError::Transport.requires_reconciliation());
        assert!(RequestError::InvalidResponse.requires_reconciliation());
        assert!(
            !RequestError::Api {
                detail: Box::new(ErrorDetail::default()),
            }
            .requires_reconciliation()
        );
    }

    #[test]
    fn mutation_reconciles_success_and_uncertain_outcomes_but_not_rejections() {
        for (result, expected) in [
            (Ok(()), true),
            (Err(RequestError::Timeout), true),
            (Err(RequestError::Transport), true),
            (Err(RequestError::InvalidResponse), true),
            (
                Err(RequestError::Api {
                    detail: Box::new(ErrorDetail {
                        reason: ErrorReason::NotFound.into(),
                        ..ErrorDetail::default()
                    }),
                }),
                false,
            ),
        ] {
            let mut reconciled = false;
            let settled = settle_mutation(result.clone(), || reconciled = true);
            assert_eq!(settled, result);
            assert_eq!(reconciled, expected);
        }
    }
}
