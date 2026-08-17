use std::fmt::Display;

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use serde::Serialize;

pub(super) struct ApiError<Body> {
    status: StatusCode,
    body: Body,
}

pub(super) type ApiResult<T, Body> = Result<T, ApiError<Body>>;

pub(super) trait HttpApiError {
    fn status_code(&self) -> StatusCode;
}

impl<Body> ApiError<Body>
where
    Body: HttpApiError,
{
    pub(super) fn with_body(body: Body) -> Self {
        let status = body.status_code();
        Self { status, body }
    }

    pub(super) fn logged_with_body(context: &str, error: &impl Display, body: Body) -> Self {
        eprintln!("mimux-server: {context}: {error}");
        Self::with_body(body)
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
        $responses:ident($body:ty) {
            $(
                $variant:ident => $status:ident [
                    $($wire_variant:ident),+ $(,)?
                ]
            ),+ $(,)?
        }
    ) => {
        impl $crate::http::error::HttpApiError for $body {
            fn status_code(&self) -> ::axum::http::StatusCode {
                match self {
                    $(
                        $(Self::$wire_variant { .. })|+
                            => ::axum::http::StatusCode::$status,
                    )+
                }
            }
        }

        #[allow(dead_code)]
        #[derive(utoipa::IntoResponses)]
        enum $responses {
            $(
                #[response(
                    status = $status,
                    description = ::axum::http::StatusCode::$status
                        .canonical_reason()
                        .unwrap_or("HTTP error")
                )]
                $variant($body),
            )+
        }
    };
}

pub(super) use endpoint_error_responses;
