//! Axum router and HTTP adapters.

use axum::{
    Router,
    routing::{delete, get, patch, post},
};

pub(crate) mod assets;
pub mod endpoints;
pub mod ws;

use crate::state::AppState;

/// Builds the route table with shared application and stream state.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/ws", get(ws::ws_handler))
        .route("/fs/list", get(endpoints::files::list_v1::handle))
        .route("/fs/read", get(endpoints::files::read::handle))
        .route(
            "/fs/v2/compatibility",
            get(endpoints::files::compatibility::handle),
        )
        .route("/fs/v2/list", get(endpoints::files::list::handle))
        .route("/fs/v2/read", get(endpoints::files::read::handle))
        .route("/projects", get(endpoints::projects::handle))
        .route(
            "/tab-profiles",
            get(endpoints::tab_profiles::get::handle).post(endpoints::tab_profiles::create::handle),
        )
        .route(
            "/tab-profiles/tabs",
            patch(endpoints::tab_profiles::move_tab::handle)
                .delete(endpoints::tab_profiles::delete::handle_tabs),
        )
        .route(
            "/tab-profiles/{profile}",
            delete(endpoints::tab_profiles::delete::handle),
        )
        .route(
            "/tab-profiles/{profile}/file-access",
            patch(endpoints::tab_profiles::set_file_access::handle),
        )
        .route(
            "/tab-profiles/{profile}/tabs/{tab}",
            delete(endpoints::tab_profiles::delete_tab::handle),
        )
        .route(
            "/tab-profiles/{profile}/tabs",
            post(endpoints::tab_profiles::add_tabs::handle),
        )
        .route(
            "/tab-profiles/active",
            post(endpoints::tab_profiles::set_active::handle)
                .delete(endpoints::tab_profiles::delete::handle_active),
        )
        .fallback(assets::static_handler)
        .with_state(state)
}
