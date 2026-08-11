use std::fmt::Display;

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use mimux_wire::ApiErrorBody;
use serde::Serialize;

pub(super) struct ApiError<Body = ApiErrorBody> {
    status: StatusCode,
    body: Body,
}

pub(super) type ApiResult<T, Body = ApiErrorBody> = Result<T, ApiError<Body>>;

impl ApiError {
    pub(super) fn new(status: StatusCode, message: impl Into<String>) -> Self {
        Self {
            status,
            body: ApiErrorBody {
                error: message.into(),
                path: None,
            },
        }
    }

    pub(super) fn with_path(
        status: StatusCode,
        message: impl Into<String>,
        path: impl Into<String>,
    ) -> Self {
        Self {
            status,
            body: ApiErrorBody {
                error: message.into(),
                path: Some(path.into()),
            },
        }
    }

    pub(super) fn internal(context: &str, error: &impl Display) -> Self {
        eprintln!("mimux-server: {context}: {error}");
        Self::new(StatusCode::INTERNAL_SERVER_ERROR, "internal server error")
    }
}

impl<Body> ApiError<Body> {
    pub(super) fn with_body(status: StatusCode, body: Body) -> Self {
        Self { status, body }
    }

    pub(super) fn internal_with_body(context: &str, error: &impl Display, body: Body) -> Self {
        eprintln!("mimux-server: {context}: {error}");
        Self::with_body(StatusCode::INTERNAL_SERVER_ERROR, body)
    }
}

impl<Body> IntoResponse for ApiError<Body>
where
    Body: Serialize,
{
    fn into_response(self) -> Response {
        (self.status, Json(self.body)).into_response()
    }
}

macro_rules! endpoint_error_responses {
    (
        $responses:ident,
        {
            $(
                $variant:ident => $status:ident : $message:literal
            ),* $(,)?
        }
    ) => {
        #[allow(dead_code)]
        #[derive(utoipa::IntoResponses)]
        enum $responses {
            $(
                #[response(status = $status, description = $message)]
                $variant(::mimux_wire::ApiErrorBody),
            )*
            #[response(
                status = INTERNAL_SERVER_ERROR,
                description = "Internal server error."
            )]
            Internal(::mimux_wire::ApiErrorBody),
        }
    };
}

pub(super) use endpoint_error_responses;

macro_rules! endpoint_errors {
    (
        $error:ident => $responses:ident,
        {
            $(
                $variant:ident => $status:ident : $message:literal
            ),* $(,)?
        }
    ) => {
        $crate::http::error::endpoint_error_responses! {
            $responses,
            {
                $(
                    $variant => $status: $message,
                )*
            }
        }

        impl From<$error> for $crate::http::error::ApiError {
            fn from(error: $error) -> Self {
                match error {
                    $(
                        $error::$variant { .. } => Self::new(
                            ::axum::http::StatusCode::$status,
                            $message,
                        ),
                    )*
                    $error::Unexpected(inner) => Self::internal(stringify!($error), &inner),
                }
            }
        }
    };
}

pub(super) use endpoint_errors;

#[cfg(test)]
mod tests {
    use std::{fmt, io};

    use axum::http::StatusCode;
    use mimux_wire::ApiErrorBody;
    use utoipa::IntoResponses as _;

    use super::ApiError;

    #[derive(Debug)]
    enum SampleError {
        NotFound(String),
        Unexpected(io::Error),
    }

    impl fmt::Display for SampleError {
        fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
            match self {
                Self::NotFound(message) => formatter.write_str(message),
                Self::Unexpected(error) => error.fmt(formatter),
            }
        }
    }

    #[derive(Debug)]
    enum UnexpectedOnlyError {
        Unexpected(io::Error),
    }

    super::endpoint_errors! {
        SampleError => SampleApiError,
        {
            NotFound => NOT_FOUND: "Sample not found",
        }
    }

    super::endpoint_errors! {
        UnexpectedOnlyError => UnexpectedOnlyApiError,
        {}
    }

    super::endpoint_error_responses! {
        FileApiError,
        {
            BadRequest => BAD_REQUEST: "The path is invalid.",
            ServiceUnavailable => SERVICE_UNAVAILABLE: "File access is unavailable.",
        }
    }

    #[test]
    fn endpoint_errors_maps_expected_error() {
        let error = ApiError::from(SampleError::NotFound("missing".into()));

        assert_eq!(error.status, StatusCode::NOT_FOUND);
        assert_eq!(
            error.body,
            ApiErrorBody {
                error: "Sample not found".into(),
                path: None,
            }
        );
    }

    #[test]
    fn endpoint_errors_redacts_unexpected_error() {
        let error = ApiError::from(SampleError::Unexpected(io::Error::other("boom")));

        assert_eq!(error.status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            error.body,
            ApiErrorBody {
                error: "internal server error".into(),
                path: None,
            }
        );
    }

    #[test]
    fn endpoint_errors_documents_expected_and_internal_errors() {
        let responses = SampleApiError::responses();
        let document = serde_json::to_value(responses).unwrap();

        assert_eq!(document["404"]["description"], "Sample not found");
        assert_eq!(document["500"]["description"], "Internal server error.");
        for status in ["404", "500"] {
            assert_eq!(
                document[status]["content"]["application/json"]["schema"]["$ref"],
                "#/components/schemas/ApiErrorBody",
            );
        }
    }

    #[test]
    fn endpoint_errors_supports_an_internal_only_mapping() {
        let _ = UnexpectedOnlyError::Unexpected(io::Error::other("boom"));
        let responses = UnexpectedOnlyApiError::responses();
        let document = serde_json::to_value(responses).unwrap();

        assert_eq!(document.as_object().unwrap().len(), 1);
        assert_eq!(document["500"]["description"], "Internal server error.");
    }

    #[test]
    fn endpoint_error_responses_documents_declared_and_internal_errors() {
        let responses = FileApiError::responses();
        let document = serde_json::to_value(responses).unwrap();

        assert_eq!(document.as_object().unwrap().len(), 3);
        assert_eq!(document["400"]["description"], "The path is invalid.");
        assert_eq!(
            document["503"]["description"],
            "File access is unavailable.",
        );
        assert_eq!(document["500"]["description"], "Internal server error.");
    }
}
