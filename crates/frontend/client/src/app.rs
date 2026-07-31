//! Application composition, routing, providers, and global browser setup.

mod application_layout;
mod application_navigation;
mod application_router;
mod keyboard_viewport;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use leptos_router::components::Router;

use crate::{
    entities::terminal_settings::provide_terminal_settings,
    pages::{files::provide_files_state, terminal::provide_terminal_state},
    shared::{
        http::HttpClient,
        theme::provide_theme,
        toast::{ToastLayer, provide_toasts},
    },
};

#[component]
pub(crate) fn App() -> impl IntoView {
    keyboard_viewport::install_keyboard_viewport_offset();
    application_router::canonicalize_legacy_terminal_route();

    view! {
        <Router>
            <AppShell />
        </Router>
    }
}

#[component]
fn AppShell() -> impl IntoView {
    QueryClient::new().provide();
    provide_context(HttpClient::from_browser());
    provide_toasts();
    provide_theme();
    provide_terminal_settings();
    provide_files_state();
    provide_terminal_state();
    application_navigation::install();

    view! {
        <div id="app">
            <application_router::AppRoutes />
            <ToastLayer />
        </div>
    }
}
