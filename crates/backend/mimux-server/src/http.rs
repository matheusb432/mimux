//! Axum router and HTTP adapters.

use axum::{Router, routing::get};
use utoipa_axum::router::OpenApiRouter;

pub(crate) mod assets;
pub mod endpoints;
mod error;
mod openapi;
mod route;
pub mod ws;

use crate::state::AppState;

/// Builds the route table with shared application and stream state.
pub fn router(state: AppState) -> Router {
    Router::from(
        openapi_router()
            .route("/ws", get(ws::ws_handler))
            .fallback(assets::static_handler)
            .with_state::<()>(state),
    )
}

pub(crate) fn openapi_document() -> utoipa::openapi::OpenApi {
    openapi_router().into_openapi()
}

fn openapi_router() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(openapi::base_document()).merge(endpoints::router())
}
