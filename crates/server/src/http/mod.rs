//! HTTP driving adapters: shared app state + the axum router that wires every
//! request/response route to its endpoint wrapper. Streaming keeps its own
//! `ws` exception module.

use axum::{
    Router,
    routing::{get, post},
};

pub(crate) mod assets;
pub mod endpoints;
pub mod ws;

use crate::state::{AppMediator, AppState};

/// Assemble the complete route table and apply the shared state.
/// The composition root (`main::run_serve`) builds `AppState` and calls this.
pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/ws", get(ws::ws_handler::<AppMediator>))
        .route(
            "/sessions",
            get(endpoints::sessions::list::handle::<AppMediator>),
        )
        .route(
            "/fs/list",
            get(endpoints::files::list::handle::<AppMediator>),
        )
        .route(
            "/fs/read",
            get(endpoints::files::read::handle::<AppMediator>),
        )
        .route(
            "/tab-profiles",
            get(endpoints::tab_profiles::get::handle::<AppMediator>)
                .put(endpoints::tab_profiles::replace::handle::<AppMediator>),
        )
        .route(
            "/tab-profiles/active",
            post(endpoints::tab_profiles::set_active::handle::<AppMediator>),
        )
        .route(
            "/tab-profiles/active/tabs",
            post(endpoints::tab_profiles::add_tab::handle::<AppMediator>),
        )
        .fallback(assets::static_handler)
        .with_state(state)
}
