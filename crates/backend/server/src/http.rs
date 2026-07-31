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
            "/profiles",
            get(endpoints::profiles::get::handle).post(endpoints::profiles::create::handle),
        )
        .route(
            "/profiles/projects",
            patch(endpoints::profiles::move_project::handle)
                .delete(endpoints::profiles::delete::handle_projects),
        )
        .route(
            "/profiles/{profile}",
            delete(endpoints::profiles::delete::handle),
        )
        .route(
            "/profiles/{profile}/file-access",
            patch(endpoints::profiles::set_file_access::handle),
        )
        .route(
            "/profiles/{profile}/projects/{project}",
            delete(endpoints::profiles::delete_project::handle),
        )
        .route(
            "/profiles/{profile}/projects/{project}/appearance",
            patch(endpoints::profiles::set_project_appearance::handle),
        )
        .route(
            "/profiles/{profile}/projects",
            post(endpoints::profiles::add_projects::handle),
        )
        .route(
            "/profiles/active",
            post(endpoints::profiles::set_active::handle)
                .delete(endpoints::profiles::delete::handle_active),
        )
        .fallback(assets::static_handler)
        .with_state(state)
}
