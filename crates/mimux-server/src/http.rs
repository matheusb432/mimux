//! HTTP adapters for embedded browser assets and native file previews.

use axum::{Router, routing::get};

pub(crate) mod assets;
pub(crate) mod file_preview;

use crate::state::AppState;

/// Builds the route table with shared application and stream state.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(mimux_wire::file_preview::PATH, get(file_preview::read))
        .route(
            mimux_wire::file_preview::MOUNT_PATH,
            get(file_preview::mount),
        )
        .route(
            mimux_wire::file_preview::MOUNT_ROUTE,
            get(file_preview::read_mounted),
        )
        .fallback(assets::static_handler)
        .with_state(state)
}
