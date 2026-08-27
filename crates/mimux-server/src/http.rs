//! HTTP adapters for embedded browser assets and terminal `WebSockets`.

use axum::{Router, routing::get};

pub(crate) mod assets;
pub mod ws;

use crate::state::AppState;

/// Builds the route table with shared application and stream state.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/ws", get(ws::ws_handler))
        .fallback(assets::static_handler)
        .with_state(state)
}
