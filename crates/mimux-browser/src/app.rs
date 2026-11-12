//! Application composition, routing, providers, and global browser setup.

mod application_layout;
pub(crate) mod application_navigation;
mod application_router;
mod catalog_changes;
mod files_route_view;
mod keyboard_viewport;
mod project_workspace;
mod settings_detail_layout;
mod workspace_resume;
mod workspace_route;

use leptos::prelude::*;
use leptos_fetch::QueryClient;
use leptos_i18n::t_string;
use leptos_router::{components::Router, hooks::use_location};
use mimux_client::MimuxClient;
use mimux_i18n::{mimux_i18n_provider, use_i18n};
use mimux_models::HostSession;
pub(crate) use project_workspace::WorkspaceRoutes;
use thiserror::Error;

use crate::{
    app::application_navigation::provide_terminal_navigation,
    shared::{
        error::{log_error, opaque_diagnostic},
        theme::application_theme_context::provide_theme,
        toast::toast_context::{ToastLayer, provide_toasts},
        ui::{
            dialog::DialogNotificationProvider,
            file_icon::provide_file_icon_assets,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::{
        connections::{
            computer_launch,
            computers::{self, ComputerClientError, ComputerSelection},
        },
        files::files_view_state::{provide_file_listing_generation, provide_files_state},
        profiles::api::query::provide_active_profile,
        projects::api::query::provide_project_catalog,
        settings::system_settings::provide_system_settings,
        terminal::{
            available_terminal_sessions::provide_available_terminal_sessions,
            profile_terminal_tabs::provide_profile_terminal_tabs,
            terminal_settings::terminal_settings_storage::provide_terminal_settings,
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
    crate::views::connections::page_start::record_page_start();
    keyboard_viewport::install_keyboard_viewport_metrics();
    application_router::canonicalize_legacy_terminal_route();
    // Register before Router so a blocked history traversal cannot replace the form.
    crate::shared::unsaved_changes::provide_unsaved_changes();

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
    let selection = match computer_selection_from_browser() {
        Ok(selection) => selection,
        Err(error) => {
            log_error("Mimux gRPC client initialization failed", error);
            return view! { <StartupFailed /> }.into_any();
        }
    };
    view! {
        <computer_launch::ComputerLaunchGate
            selection
            shell=Callback::new(|(selection, reachability)| {
                view! { <ComputerShell selection reachability /> }.into_any()
            })
        />
    }
    .into_any()
}

#[component]
fn StartupFailed() -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <div id="app" data-testid=mimux_ui_contracts::test_ids::APPLICATION_ROOT.value()>
            <StatusState
                message=t_string!(i18n, application.startup_failed)
                variant=StatusStateVariant::Error
            />
        </div>
    }
}

/// Provides the application's client for the computer chosen at launch.
#[component]
fn ComputerShell(
    selection: ComputerSelection,
    reachability: computer_launch::LaunchReachability,
) -> impl IntoView {
    let grpc_client = match computers::client_for(&selection.selected) {
        Ok(client) => client,
        Err(error) => {
            log_error(
                "Mimux gRPC client initialization failed",
                MimuxClientInitError::from(error),
            );
            return view! { <StartupFailed /> }.into_any();
        }
    };
    QueryClient::new().provide();
    provide_context(selection);
    provide_context(reachability);
    provide_context(grpc_client);
    crate::shared::foreground::provide_foreground();
    on_cleanup(crate::shared::streaming::shutdown);
    provide_theme();
    view! {
        <crate::shared::unsaved_changes::UnsavedChangesDialog />
        <crate::views::connections::authentication_gate::AuthenticationGate>
            <AuthenticatedAppShell />
        </crate::views::connections::authentication_gate::AuthenticationGate>
    }
    .into_any()
}

#[component]
fn AuthenticatedAppShell() -> impl IntoView {
    let grpc_client = expect_context::<MimuxClient>();
    crate::views::connections::authentication_gate::report_page_start_once_paired();
    provide_active_profile();
    provide_project_catalog();
    catalog_changes::follow_catalog_changes();
    crate::views::agents::agents_feed::provide_agents_feed();
    crate::views::details::app_items_feed::provide_app_items_feed();
    provide_file_listing_generation();
    let system_settings = provide_system_settings(&grpc_client);
    crate::views::settings::push_device::provide_registration_refresh(&grpc_client);
    provide_file_icon_assets(system_settings.file_icon_theme());
    provide_toasts();
    provide_terminal_settings();
    crate::views::files::sort_order_storage::provide_file_sort_order();
    crate::views::settings::workspace_rail_storage::provide_workspace_rail_preference();
    crate::views::settings::workspace_resume_preference::provide_workspace_resume_preference();
    provide_files_state();
    files_route_view::provide_files_route_history();
    provide_terminal_state();
    provide_available_terminal_sessions();
    crate::views::apps::api::list_apps::provide_local_apps();
    crate::views::apps::app_frames::AppFrames::provide();
    let workspace = project_workspace::provide_project_workspace();
    provide_profile_terminal_tabs();
    provide_terminal_navigation();
    workspace_resume::provide_workspace_resume();
    let location = use_location();
    let route_location = location.clone();
    let workspace_route = Memo::new(move |_| {
        route_location.pathname.get() == application_router::AppRoute::TerminalSession.path()
            || workspace.target.get().is_some()
    });
    let terminal_route = Memo::new(move |_| {
        workspace_route.get()
            && workspace.section.get()
                == crate::views::projects::workspace_navigation::ProjectSection::Terminal
    });
    let route_target = workspace.target;
    let activity_enabled = Memo::new(move |_| {
        system_settings.snapshot.get().is_some_and(|settings| {
            settings.active_terminal_shell_lifecycle
                == mimux_models::TerminalShellLifecycle::Multiplexer(
                    mimux_models::TerminalMultiplexer::Tmux,
                )
        })
    });
    crate::views::terminal::terminal_activity::provide_terminal_activity(
        activity_enabled,
        terminal_route,
    );
    view! {
        <DialogNotificationProvider content=ViewFn::from(|| view! { <ToastLayer /> })>
            <div
                id="app"
                data-testid=mimux_ui_contracts::test_ids::APPLICATION_ROOT.value()
                data-project-workspace=move || {
                    (workspace_route.get() && workspace.project.get().is_some()).to_string()
                }
            >
                <crate::views::connections::authentication_gate::ConnectionNotice />
                <crate::views::connections::computer_notice::ComputerFallbackNotice />
                <TerminalWorkspace
                    workspace_route
                    terminal_route
                    route_target
                    content=Callback::new(|name: HostSession| {
                        view! { <project_workspace::ProjectWorkspaceContent name /> }.into_any()
                    })
                />
                <application_router::AppRoutes />
            </div>
        </DialogNotificationProvider>
    }
    .into_any()
}

#[derive(Debug, Error)]
enum MimuxClientInitError {
    #[error("the client requires a browser window")]
    MissingWindow,
    #[error("the browser location did not expose its origin")]
    MissingOrigin(#[source] anyhow::Error),
    #[error("the browser origin is not a valid connection origin")]
    InvalidOrigin(#[from] mimux_models::connections::ConnectionValueError),
    #[error(transparent)]
    Client(#[from] ComputerClientError),
}

fn computer_selection_from_browser() -> Result<ComputerSelection, MimuxClientInitError> {
    let origin = web_sys::window()
        .ok_or(MimuxClientInitError::MissingWindow)?
        .location()
        .origin()
        .map_err(|error| MimuxClientInitError::MissingOrigin(opaque_diagnostic(&error)))?;
    Ok(ComputerSelection::load(
        mimux_models::connections::ConnectionOrigin::parse(&origin)?,
    ))
}
