//! Application composition, routing, providers, and global browser setup.

mod application_layout;
pub(crate) mod application_navigation;
mod application_router;
mod keyboard_viewport;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use leptos_i18n::t_string;
use leptos_router::{
    components::Router,
    hooks::{use_location, use_query_map},
};
use mimux_i18n::{MimuxI18nProvider, use_i18n};
use mimux_models::SessionName;

use crate::{
    entities::terminal_settings::terminal_settings_storage::provide_terminal_settings,
    shared::{
        http::http_client::HttpClient,
        theme::application_theme_context::provide_theme,
        toast::toast_context::{ToastLayer, provide_toasts},
        ui::status_state::{StatusState, StatusStateVariant},
    },
    views::{
        files::files_view_state::provide_files_state,
        terminal::{terminal_state::provide_terminal_state, terminal_view::TerminalWorkspace},
    },
};

#[component]
pub(crate) fn App() -> impl IntoView {
    keyboard_viewport::install_keyboard_viewport_metrics();
    application_router::canonicalize_legacy_terminal_route();

    view! {
        <MimuxI18nProvider>
            <Router>
                <AppShell />
            </Router>
        </MimuxI18nProvider>
    }
}

#[component]
fn AppShell() -> impl IntoView {
    let i18n = use_i18n();
    let http_client = match HttpClient::from_browser() {
        Ok(client) => client,
        Err(error) => {
            web_sys::console::error_1(
                &format!("Mimux HTTP client initialization failed: {error}").into(),
            );
            return view! {
                <div id="app">
                    <StatusState
                        message=t_string!(i18n, application.startup_failed)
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
    let location = use_location();
    let route_location = location.clone();
    let query = use_query_map();
    let terminal_route = Memo::new(move |_| {
        route_location.pathname.get() == application_router::AppRoute::TerminalSession.path()
    });
    let route_target = Memo::new(move |_| {
        if !terminal_route.get() {
            return None;
        }
        let name = query.with(|query| {
            query
                .get_str("term")
                .and_then(|name| SessionName::try_new(name.to_owned()).ok())
        })?;
        Some(name)
    });
    view! {
        <div id="app">
            <TerminalWorkspace terminal_route route_target />
            <application_router::AppRoutes />
            <ToastLayer />
        </div>
    }
    .into_any()
}
