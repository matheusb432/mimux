//! Application composition, routing, providers, and global browser setup.

mod application_layout;
pub(crate) mod application_navigation;
mod application_router;
pub(crate) mod catalog_changes;
mod files_route_view;
mod gateway_moves;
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
use mimux_models::{GatewayMachine, HostSession, connections::ConnectionOrigin};
pub(crate) use project_workspace::WorkspaceRoutes;
use thiserror::Error;

use crate::{
    app::application_navigation::provide_terminal_navigation,
    shared::{
        error::{log_error, opaque_diagnostic},
        snapshot_store::SnapshotStore,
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
            device_lock::{DeviceLock, DeviceLockGate},
            gateway::{Gateway, GatewayClientError},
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
    enable_pressed_states();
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

/// Mounts the application on the box it called last at once; which box answers is checked in the
/// background, so nothing waits for the network before the first frame.
#[component]
fn AppShell() -> impl IntoView {
    let i18n = use_i18n();
    Effect::new(move || crate::shared::panic_notice::follow_locale(i18n.get_locale()));
    provide_theme();
    match gateway_from_browser() {
        Ok((gateway, client)) => {
            let client = StoredValue::new_local(client);
            view! {
                <DeviceLockGate gateway>
                    <GatewayShell gateway client=client.get_value() />
                </DeviceLockGate>
            }
            .into_any()
        }
        Err(error) => {
            log_error("Mimux gRPC client initialization failed", error);
            view! { <StartupFailed /> }.into_any()
        }
    }
}

/// iOS Safari applies `:active` only to pages that listen for touches, so pressed states need a
/// listener even though it does nothing.
fn enable_pressed_states() {
    let _ = leptos_use_event_listener::use_event_listener_with_options(
        document(),
        leptos::ev::touchstart,
        |_| {},
        leptos_use_event_listener::UseEventListenerOptions::default().passive(true),
    );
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

/// Provides the application's client, which follows the box the app calls, and the snapshot of
/// what the app last showed of the workspace, which a device with a passcode does not keep.
#[component]
fn GatewayShell(gateway: Gateway, client: MimuxClient) -> impl IntoView {
    on_cleanup(crate::shared::view_transition::cancel_switch);
    QueryClient::new().provide();
    crate::shared::foreground::provide_foreground();
    let boxes = gateway.boxes_untracked();
    let legacy_origins = [gateway.origin_untracked(), gateway.page()]
        .into_iter()
        .chain(boxes.iter().map(|known| known.origin.clone()))
        .map(|origin| {
            let machine = boxes.get(&origin).and_then(|known| known.machine.clone());
            (origin, GatewayMachine::new(machine))
        })
        .collect::<Vec<_>>();
    let lock = expect_context::<DeviceLock>();
    SnapshotStore::load(
        &legacy_origins
            .iter()
            .map(|(origin, machine)| (origin.as_str(), machine.clone()))
            .collect::<Vec<_>>(),
        Signal::derive(move || !lock.has_passcode()),
    )
    .provide();
    provide_context(gateway);
    provide_context(client);
    on_cleanup(crate::shared::streaming::shutdown);
    view! {
        <crate::shared::unsaved_changes::UnsavedChangesDialog />
        <crate::views::connections::authentication_gate::AuthenticationGate>
            <AuthenticatedAppShell />
        </crate::views::connections::authentication_gate::AuthenticationGate>
    }
}

#[component]
fn AuthenticatedAppShell() -> impl IntoView {
    let grpc_client = expect_context::<MimuxClient>();
    crate::views::connections::authentication_gate::report_page_start_once_paired();
    crate::views::connections::client_event_upload::follow_client_events();
    crate::views::connections::device_credential::adopt_device_credential_once_paired();
    provide_active_profile();
    crate::views::profiles::chosen_profile::follow_chosen_profile();
    gateway_moves::leave_numbered_records_after_moves();
    provide_project_catalog();
    catalog_changes::follow_catalog_changes();
    crate::views::agents::agents_feed::provide_agents_feed();
    crate::views::agents::agents_app_badge::follow_agents_with_app_badge();
    crate::views::details::app_items_feed::provide_app_items_feed();
    crate::views::phone_card::phone_card_feed::provide_phone_card();
    provide_file_listing_generation();
    let system_settings = provide_system_settings(&grpc_client);
    if !expect_context::<DeviceLock>().has_passcode_untracked() {
        crate::views::settings::push_device::provide_registration_refresh(&grpc_client);
    }
    provide_file_icon_assets(system_settings.file_icon_theme());
    provide_toasts();
    provide_terminal_settings();
    crate::views::files::sort_order_storage::provide_file_sort_order();
    crate::views::settings::workspace_rail_storage::provide_workspace_rail_preference();
    crate::views::settings::workspace_resume_preference::provide_workspace_resume_preference();
    crate::views::settings::network_saving_preference::provide_network_saving_preference();
    provide_files_state();
    files_route_view::provide_files_route_history();
    provide_terminal_state();
    provide_available_terminal_sessions();
    crate::views::connections::host_wake::HostWakes::provide();
    crate::views::terminal::host_away_landing::AwaySessionsOpenedOnPurpose::provide();
    crate::views::terminal::host_away_landing::HostAwayRedirects::provide();
    crate::views::apps::api::list_apps::provide_local_apps();
    crate::views::apps::app_frames::AppFrames::provide();
    let workspace = project_workspace::provide_project_workspace();
    provide_profile_terminal_tabs();
    provide_terminal_navigation();
    workspace_resume::provide_workspace_resume(workspace.target);
    let location = use_location();
    let shown_app_location = location.clone();
    let shown_app = Memo::new(move |_| {
        if workspace.target.get().is_some() {
            return workspace.section.get().app().cloned();
        }
        crate::views::apps::app_screen_view::screen_app(&shown_app_location.pathname.get())
    });
    expect_context::<crate::views::details::app_items_feed::AppItemsContext>()
        .follow_shown_app(shown_app);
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
    let connection_status =
        crate::views::connections::connection_status_indicator::provide_connection_status();
    view! {
        <DialogNotificationProvider content=ViewFn::from(|| view! { <ToastLayer /> })>
            <div
                id="app"
                data-testid=mimux_ui_contracts::test_ids::APPLICATION_ROOT.value()
                data-project-workspace=move || {
                    (workspace_route.get() && workspace.project.get().is_some()).to_string()
                }
            >
                {connection_status}
                <TerminalWorkspace
                    workspace_route
                    terminal_route
                    route_target
                    content=Callback::new(|name: HostSession| {
                        view! { <project_workspace::ProjectWorkspaceContent name /> }.into_any()
                    })
                    overlay=Callback::new(|name: HostSession| {
                        view! { <project_workspace::ProjectWorkspaceOverlay name /> }.into_any()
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
    Client(#[from] GatewayClientError),
}

fn gateway_from_browser() -> Result<(Gateway, MimuxClient), MimuxClientInitError> {
    let origin = web_sys::window()
        .ok_or(MimuxClientInitError::MissingWindow)?
        .location()
        .origin()
        .map_err(|error| MimuxClientInitError::MissingOrigin(opaque_diagnostic(&error)))?;
    Ok(Gateway::start(ConnectionOrigin::parse(&origin)?)?)
}
