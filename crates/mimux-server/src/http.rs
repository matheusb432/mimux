//! HTTP adapters for embedded browser assets, native file previews, local app frames, and the
//! Android app's builds.

use axum::{Router, handler::Handler as _, routing::get};

pub(crate) mod android_app;
pub(crate) mod apps;
pub(crate) mod assets;
pub(crate) mod file_preview;

use crate::state::AppState;

/// Builds the route table with shared application and stream state.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route(
            mimux_wire::android_app::RELEASE_PATH,
            get(android_app::release),
        )
        .route(mimux_wire::android_app::APK_ROUTE, get(android_app::apk))
        .route(mimux_wire::file_preview::PATH, get(file_preview::read))
        .route(
            mimux_wire::file_preview::MOUNT_PATH,
            get(file_preview::mount),
        )
        .route(
            mimux_wire::file_preview::MOUNT_ROUTE,
            get(file_preview::read_mounted),
        )
        .fallback(assets::static_handler.layer(crate::connections::asset_cross_origin_layer()))
        .with_state(state)
}
