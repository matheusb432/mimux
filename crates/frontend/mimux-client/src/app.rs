//! Application composition, routing, providers, and global browser setup.

mod application_layout;
mod application_navigation;
mod application_router;
mod keyboard_viewport;

pub(crate) use application_navigation::use_app_navigation;
use leptos::prelude::*;
use leptos_fetch::QueryClient;
use leptos_router::components::Router;

use crate::{
    entities::terminal_settings::provide_terminal_settings,
    shared::{
        http::HttpClient,
        theme::provide_theme,
        toast::{ToastLayer, provide_toasts},
        ui::{StatusState, StatusStateVariant},
    },
    views::{files::provide_files_state, terminal::provide_terminal_state},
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
    let http_client = match HttpClient::from_browser() {
        Ok(client) => client,
        Err(error) => {
            return view! {
                <div id="app">
                    <StatusState
                        message="Mimux could not start"
                        detail=Some(error.to_string())
                        variant=StatusStateVariant::Error
                    />
                </div>
            }
            .into_any();
        }
    };
    QueryClient::new().provide();
    provide_context(http_client);
    provide_toasts();
    provide_theme();
    provide_terminal_settings();
    provide_files_state();
    provide_terminal_state();
    view! {
        <div id="app">
            <application_router::AppRoutes />
            <ToastLayer />
        </div>
    }
    .into_any()
}
