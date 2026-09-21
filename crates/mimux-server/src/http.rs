//! HTTP adapter for embedded browser assets.

use axum::Router;

pub(crate) mod assets;

use crate::state::AppState;

/// Builds the route table with shared application and stream state.
pub fn router(state: AppState) -> Router {
    Router::new()
        .fallback(assets::static_handler)
        .with_state(state)
}
