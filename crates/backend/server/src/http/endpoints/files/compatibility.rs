use axum::{
    http::StatusCode,
    response::{IntoResponse, Response},
};

use super::with_api_version_v2;

pub async fn handle() -> Response {
    with_api_version_v2(StatusCode::NO_CONTENT.into_response())
}
