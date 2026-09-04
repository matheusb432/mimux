//! Application composition, routing, providers, and global browser setup.

mod application_layout;
pub(crate) mod application_navigation;
mod application_router;
mod keyboard_viewport;
mod settings_detail_layout;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use leptos_i18n::t_string;
use leptos_router::{
    components::Router,
    hooks::{use_location, use_query_map},
};
use mimux_client::MimuxClient;
use mimux_i18n::{mimux_i18n_provider, use_i18n};
use mimux_models::SessionName;
use thiserror::Error;

use crate::{
    app::application_navigation::provide_terminal_navigation,
    entities::{
        system_settings::provide_system_settings,
        terminal_settings::terminal_settings_storage::provide_terminal_settings,
    },
    shared::{
        error::{log_error, opaque_diagnostic},
        theme::application_theme_context::provide_theme,
        toast::toast_context::{ToastLayer, provide_toasts},
        ui::{
            file_icon::provide_file_icon_assets,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::{
        files::files_view_state::provide_files_state,
        terminal::{
            available_terminal_sessions::provide_available_terminal_sessions,
            profile_terminal_tabs::provide_profile_terminal_tabs,
            terminal_state::provide_terminal_state, terminal_view::TerminalWorkspace,
        },
    },
};

#[component]
fn MimuxI18nProvider(children: Children) -> impl IntoView {
    mimux_i18n_provider(children)
}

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
    let grpc_client = match mimux_client_from_browser() {
        Ok(client) => client,
        Err(error) => {
            log_error("Mimux gRPC client initialization failed", error);
            return view! {
                <div id="app" data-testid=mimux_ui_contracts::test_ids::APPLICATION_ROOT.value()>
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
    provide_context(grpc_client.clone());
    let system_settings = provide_system_settings(&grpc_client);
    provide_file_icon_assets(system_settings.file_icon_theme());
    provide_toasts();
    provide_theme();
    provide_terminal_settings();
    crate::entities::files::sort_order_storage::provide_file_sort_order();
    provide_files_state();
    provide_terminal_state();
    provide_profile_terminal_tabs();
    provide_terminal_navigation();
    provide_available_terminal_sessions();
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
        <div id="app" data-testid=mimux_ui_contracts::test_ids::APPLICATION_ROOT.value()>
            <TerminalWorkspace terminal_route route_target />
            <application_router::AppRoutes />
            <ToastLayer />
        </div>
    }
    .into_any()
}

#[derive(Debug, Error)]
enum MimuxClientInitError {
    #[error("the client requires a browser window")]
    MissingWindow,
    #[error("the browser location did not expose its origin")]
    MissingOrigin(#[source] anyhow::Error),
    #[error("the browser origin is not a valid URL")]
    InvalidOrigin(#[from] url::ParseError),
    #[cfg(not(target_arch = "wasm32"))]
    #[error("the native gRPC channel could not be created")]
    NativeChannel(#[from] tonic::transport::Error),
}

fn mimux_client_from_browser() -> Result<MimuxClient, MimuxClientInitError> {
    let origin = web_sys::window()
        .ok_or(MimuxClientInitError::MissingWindow)?
        .location()
        .origin()
        .map_err(|error| MimuxClientInitError::MissingOrigin(opaque_diagnostic(&error)))?;
    let origin = url::Url::parse(&origin)?
        .to_string()
        .trim_end_matches('/')
        .to_owned();

    #[cfg(target_arch = "wasm32")]
    {
        Ok(MimuxClient::connect_grpc_web(origin))
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        Ok(MimuxClient::connect_lazy(origin)?)
    }
}
