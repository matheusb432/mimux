use leptos::{prelude::*, task::spawn_local};
use leptos_router::{
    NavigateOptions,
    hooks::use_location,
    location::{Location, State},
};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, terminal_rejection_message, use_i18n};
use mimux_models::{
    CmdPaletteMenuId, ProfileId, ProjectId, SessionName, TerminalActionId,
    terminal_keybar::TerminalKeybarId, terminal_layout::TerminalLayoutId,
};
use mimux_wire::terminal::TerminalRejection;
use wasm_bindgen::JsValue;

use super::application_router::AppRoute;
use crate::{
    shared::{
        error::log_error,
        grpc::RequestError,
        toast::toast_context::ToastContext,
        unsaved_changes::{UnsavedChanges, use_guarded_navigate},
    },
    views::terminal::{
        api::check_terminal_session::check_terminal_session,
        profile_terminal_tabs::{ProfileTerminalTabsContext, persist_open_terminal},
        terminal_state::{
            TerminalOpenActivation, TerminalSessionsContext, terminal_open_error_message,
        },
    },
};

#[derive(Clone, Copy)]
pub(crate) struct AppNavigation {
    pub(crate) files: FilesNavigation,
    pub(crate) settings: SettingsNavigation,
    pub(crate) terminal: TerminalNavigation,
}

#[derive(Clone, Copy)]
pub(crate) struct FilesNavigation {
    settings: Callback<()>,
    browse: Callback<()>,
}

impl FilesNavigation {
    pub(crate) fn settings(self) {
        self.settings.run(());
    }

    pub(crate) fn browse(self) {
        self.browse.run(());
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SettingsNavigation {
    back: Callback<()>,
    application: Callback<()>,
    profiles: Callback<()>,
    profile: Callback<ProfileId>,
    project: Callback<ProjectId>,
    project_create: Callback<()>,
    projects: Callback<()>,
    system: Callback<()>,
    connections: Callback<()>,
    terminal: Callback<()>,
    terminal_action: Callback<TerminalActionId>,
    terminal_action_create: Callback<()>,
    terminal_action_placements: Callback<TerminalActionId>,
    terminal_layout_settings: Callback<()>,
    terminal_layouts: Callback<()>,
    terminal_layout_create: Callback<()>,
    terminal_layout: Callback<TerminalLayoutId>,
    terminal_keybars: Callback<()>,
    terminal_keybar_create: Callback<()>,
    terminal_keybar: Callback<TerminalKeybarId>,
    command_palette_menus: Callback<()>,
    command_palette_menu_create: Callback<()>,
    command_palette_menu: Callback<CmdPaletteMenuId>,
    terminal_actions: Callback<()>,
}

impl SettingsNavigation {
    pub(crate) fn connections(self) {
        self.connections.run(());
    }

    pub(crate) fn back(self) {
        self.back.run(());
    }

    pub(crate) fn application(self) {
        self.application.run(());
    }

    pub(crate) fn profiles(self) {
        self.profiles.run(());
    }

    pub(crate) fn profile(self, profile_id: ProfileId) {
        self.profile.run(profile_id);
    }

    pub(crate) fn project(self, project_id: ProjectId) {
        self.project.run(project_id);
    }

    pub(crate) fn project_create(self) {
        self.project_create.run(());
    }

    pub(crate) fn projects(self) {
        self.projects.run(());
    }

    pub(crate) fn system(self) {
        self.system.run(());
    }

    pub(crate) fn terminal(self) {
        self.terminal.run(());
    }

    pub(crate) fn terminal_action(self, action_id: TerminalActionId) {
        self.terminal_action.run(action_id);
    }

    pub(crate) fn terminal_action_create(self) {
        self.terminal_action_create.run(());
    }

    pub(crate) fn terminal_action_placements(self, action_id: TerminalActionId) {
        self.terminal_action_placements.run(action_id);
    }

    pub(crate) fn terminal_layout_settings(self) {
        self.terminal_layout_settings.run(());
    }

    pub(crate) fn terminal_layouts(self) {
        self.terminal_layouts.run(());
    }
    pub(crate) fn terminal_layout_create(self) {
        self.terminal_layout_create.run(());
    }
    pub(crate) fn terminal_layout(self, id: TerminalLayoutId) {
        self.terminal_layout.run(id);
    }
    pub(crate) fn terminal_keybars(self) {
        self.terminal_keybars.run(());
    }
    pub(crate) fn terminal_keybar_create(self) {
        self.terminal_keybar_create.run(());
    }
    pub(crate) fn terminal_keybar(self, id: TerminalKeybarId) {
        self.terminal_keybar.run(id);
    }
    pub(crate) fn command_palette_menus(self) {
        self.command_palette_menus.run(());
    }
    pub(crate) fn command_palette_menu_create(self) {
        self.command_palette_menu_create.run(());
    }
    pub(crate) fn command_palette_menu(self, id: CmdPaletteMenuId) {
        self.command_palette_menu.run(id);
    }
    pub(crate) fn terminal_actions(self) {
        self.terminal_actions.run(());
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalNavigation {
    other_sessions: Callback<()>,
    cancel_pending: Callback<()>,
    picker: Callback<()>,
    settings: Callback<()>,
    terminal: Callback<SessionName>,
}

impl TerminalNavigation {
    pub(crate) fn other_sessions(self) {
        self.other_sessions.run(());
    }
    pub(crate) fn cancel_pending(self) {
        self.cancel_pending.run(());
    }

    pub(crate) fn picker(self) {
        self.picker.run(());
    }

    pub(crate) fn settings(self) {
        self.settings.run(());
    }

    pub(crate) fn terminal(self, session_name: SessionName) {
        self.terminal.run(session_name);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TerminalNavigationRequest {
    session_name: SessionName,
    source_url: String,
}

#[derive(Clone)]
struct TerminalNavigationCompletion<N> {
    workspace: super::project_workspace::WorkspaceRoutes,
    unsaved: UnsavedChanges,
    navigate: N,
    location: Location,
    terminal_sessions: TerminalSessionsContext,
    toasts: ToastContext,
    locale: Locale,
    grpc_client: MimuxClient,
    tabs: ProfileTerminalTabsContext,
}

impl<N> TerminalNavigationCompletion<N>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    fn handle(self, request: TerminalNavigationRequest, result: Result<bool, RequestError>) {
        match result {
            Ok(true) => spawn_local(self.persist_and_open(request)),
            Ok(false) => self
                .terminal_sessions
                .show_missing_session_dialog(request.session_name),
            Err(error) => self.report_healthcheck_error(error),
        }
    }

    async fn persist_and_open(self, request: TerminalNavigationRequest) {
        let requested_profile_id = self.tabs.active_profile_id_untracked();
        let persisted =
            persist_open_terminal(&self.grpc_client, self.tabs, &request.session_name).await;
        if current_url(&self.location) != request.source_url {
            return;
        }
        if self.tabs.active_profile_id_untracked() != requested_profile_id {
            return;
        }
        let profile_id = match persisted {
            Ok(profile_id) => profile_id,
            Err(error) => {
                self.report_persistence_error(error);
                return;
            }
        };
        self.open(&request, profile_id);
    }

    fn open(&self, request: &TerminalNavigationRequest, profile_id: Option<ProfileId>) {
        let Some(opened) = self
            .terminal_sessions
            .try_activate_profile_terminal(request.session_name.clone(), profile_id)
        else {
            return;
        };
        if let Err(error) = opened {
            self.toasts
                .error(terminal_open_error_message(self.locale, error));
            return;
        }
        self.navigate_to_terminal(request);
    }

    fn leaving_dirty_settings(&self, target: &SessionName) -> bool {
        self.workspace.leaving_settings(target) && untrack(|| self.unsaved.is_dirty())
    }

    fn navigate_to_terminal(&self, request: &TerminalNavigationRequest) {
        let target = self.workspace.url(&request.session_name);
        let path = self.location.pathname.get_untracked();
        let canonicalizing =
            path == AppRoute::TerminalSession.path() && target != request.source_url;
        (self.navigate)(
            &target,
            NavigateOptions {
                replace: canonicalizing,
                ..NavigateOptions::default()
            },
        );
    }

    fn report_healthcheck_error(&self, error: RequestError) {
        log_error("checking terminal session health failed", error);
        self.toasts.error(terminal_rejection_message(
            self.locale,
            &TerminalRejection::SessionInspectionFailed,
        ));
    }

    fn report_persistence_error(&self, error: RequestError) {
        if error.has_api_reason(mimux_wire::pb::ErrorReason::ProfileTerminalCapacityReached) {
            self.toasts.error(terminal_open_error_message(
                self.locale,
                crate::views::terminal::terminal_state::OpenTerminalError::LimitReached {
                    maximum: mimux_models::PROFILE_TERMINAL_TABS_MAX,
                },
            ));
            return;
        }
        log_error("saving open profile terminal tab failed", error);
        self.toasts.error(terminal_rejection_message(
            self.locale,
            &TerminalRejection::SessionInspectionFailed,
        ));
    }
}

fn request_terminal_healthcheck(
    terminal_sessions: TerminalSessionsContext,
    healthcheck_request: RwSignal<Option<TerminalNavigationRequest>>,
    location: &Location,
    session_name: SessionName,
    toasts: ToastContext,
    locale: Locale,
) {
    let Some(can_activate) = terminal_sessions.can_activate_terminal(&session_name) else {
        return;
    };
    if let Err(error) = can_activate {
        toasts.error(terminal_open_error_message(locale, error));
        return;
    }
    healthcheck_request.set(Some(TerminalNavigationRequest {
        session_name,
        source_url: current_url(location),
    }));
}

pub(crate) fn use_app_navigation() -> AppNavigation {
    let navigate = use_guarded_navigate();
    let location = use_location();

    AppNavigation {
        files: files_navigation(navigate.clone(), &location),
        settings: settings_navigation(navigate.clone(), &location),
        terminal: expect_context::<TerminalNavigation>(),
    }
}

pub(crate) fn provide_terminal_navigation() {
    let navigate = use_guarded_navigate();
    let location = use_location();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let tabs = expect_context::<ProfileTerminalTabsContext>();
    let toasts = expect_context::<ToastContext>();
    let locale = use_i18n().get_locale_untracked();
    provide_context(terminal_navigation(
        navigate,
        &location,
        terminal_sessions_ctx,
        &grpc_client,
        tabs,
        toasts,
        locale,
    ));
}

fn files_navigation<N>(navigate: N, location: &Location) -> FilesNavigation
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = location.clone();
    let history = expect_context::<super::files_route_view::FilesRouteHistory>();
    FilesNavigation {
        browse: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                navigate(&history.0.get_untracked(), NavigateOptions::default());
            }
        }),
        settings: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::ApplicationSettings,
                    Some(&current_url(&location)),
                );
            }
        }),
    }
}

fn settings_navigation<N>(navigate: N, location: &Location) -> SettingsNavigation
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = (*location).clone();
    SettingsNavigation {
        connections: settings_route_navigation(navigate.clone(), &location, AppRoute::Connections),
        back: settings_back_navigation(navigate.clone(), &location),
        application: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::ApplicationSettings,
        ),
        profiles: settings_route_navigation(navigate.clone(), &location, AppRoute::ProfileSettings),
        profile: profile_settings_navigation(navigate.clone(), &location),
        project: settings_entity_navigation(navigate.clone(), &location, |id| {
            AppRoute::project_url(&id)
        }),
        project_create: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::ProjectCreate,
        ),
        projects: settings_route_navigation(navigate.clone(), &location, AppRoute::ProjectSettings),
        system: settings_route_navigation(navigate.clone(), &location, AppRoute::SystemSettings),
        terminal: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::TerminalSettings,
        ),
        terminal_action: terminal_action_settings_navigation(
            navigate.clone(),
            &location,
            AppRoute::terminal_action_url,
        ),
        terminal_action_create: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::TerminalActionCreate,
        ),
        terminal_action_placements: terminal_action_settings_navigation(
            navigate.clone(),
            &location,
            AppRoute::terminal_action_placements_url,
        ),
        terminal_layout_settings: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::TerminalLayoutSettings,
        ),
        terminal_layouts: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::TerminalLayouts,
        ),
        terminal_layout_create: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::TerminalLayoutCreate,
        ),
        terminal_layout: settings_entity_navigation(
            navigate.clone(),
            &location,
            AppRoute::terminal_layout_url,
        ),
        terminal_keybars: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::TerminalKeybars,
        ),
        terminal_keybar_create: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::TerminalKeybarCreate,
        ),
        terminal_keybar: settings_entity_navigation(
            navigate.clone(),
            &location,
            AppRoute::terminal_keybar_url,
        ),
        command_palette_menus: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::CommandPaletteMenus,
        ),
        command_palette_menu_create: settings_route_navigation(
            navigate.clone(),
            &location,
            AppRoute::CommandPaletteMenuCreate,
        ),
        command_palette_menu: settings_entity_navigation(
            navigate.clone(),
            &location,
            AppRoute::command_palette_menu_url,
        ),
        terminal_actions: settings_route_navigation(navigate, &location, AppRoute::TerminalActions),
    }
}

fn profile_settings_navigation<N>(navigate: N, location: &Location) -> Callback<ProfileId>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = location.clone();
    Callback::new(move |id| {
        navigate(
            &AppRoute::profile_url(id),
            NavigateOptions {
                state: State::new(Some(JsValue::from_str(&current_url(&location)))),
                ..NavigateOptions::default()
            },
        );
    })
}

fn settings_back_navigation<N>(navigate: N, location: &Location) -> Callback<()>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let state = location.state;
    Callback::new(move |()| {
        navigate(
            &settings_return_path(&state.get_untracked()),
            NavigateOptions::default(),
        );
    })
}

fn terminal_action_settings_navigation<N>(
    navigate: N,
    location: &Location,
    destination: fn(TerminalActionId) -> String,
) -> Callback<TerminalActionId>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = location.clone();
    Callback::new(move |action_id| {
        navigate(
            &destination(action_id),
            NavigateOptions {
                state: State::new(Some(JsValue::from_str(&settings_return_path(
                    &location.state.get_untracked(),
                )))),
                ..NavigateOptions::default()
            },
        );
    })
}

fn settings_route_navigation<N>(navigate: N, location: &Location, route: AppRoute) -> Callback<()>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = location.clone();
    Callback::new(move |()| {
        let path = location.pathname.get_untracked();
        let return_to = if path == AppRoute::TerminalSession.path()
            || path.starts_with("/settings/profiles/")
        {
            current_url(&location)
        } else {
            settings_return_path(&location.state.get_untracked())
        };
        navigate_to(&navigate, route, Some(&return_to));
    })
}

fn settings_entity_navigation<N, Id>(
    navigate: N,
    location: &Location,
    destination: fn(Id) -> String,
) -> Callback<Id>
where
    Id: Send + Sync + 'static,
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = location.clone();
    Callback::new(move |id: Id| {
        navigate(
            &destination(id),
            NavigateOptions {
                state: State::new(Some(JsValue::from_str(&settings_return_path(
                    &location.state.get_untracked(),
                )))),
                ..NavigateOptions::default()
            },
        );
    })
}

fn terminal_navigation<N>(
    navigate: N,
    location: &Location,
    terminal_sessions_ctx: TerminalSessionsContext,
    grpc_client: &MimuxClient,
    tabs: ProfileTerminalTabsContext,
    toasts: ToastContext,
    locale: Locale,
) -> TerminalNavigation
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = (*location).clone();
    let healthcheck_request = RwSignal::new(None::<TerminalNavigationRequest>);
    let healthcheck_client = grpc_client.clone();
    let healthcheck_resource = LocalResource::new(move || {
        let request = healthcheck_request.get();
        let grpc_client = healthcheck_client.clone();
        async move {
            let request = request?;
            let result = check_terminal_session(&grpc_client, &request.session_name).await;
            Some((request, result))
        }
    });
    let healthcheck_location = location.clone();
    let completion = TerminalNavigationCompletion {
        workspace: expect_context(),
        unsaved: UnsavedChanges::expect(),
        navigate: navigate.clone(),
        location: location.clone(),
        terminal_sessions: terminal_sessions_ctx,
        toasts,
        locale,
        grpc_client: grpc_client.clone(),
        tabs,
    };
    let healthcheck_completion = completion.clone();
    Effect::new(move |_| {
        let Some(Some((request, result))) = healthcheck_resource.get() else {
            return;
        };
        if matches!(result, Ok(true)) && !tabs.active_profile_loaded() {
            return;
        }
        if healthcheck_request.get_untracked().as_ref() != Some(&request) {
            return;
        }
        healthcheck_request.set(None);
        if current_url(&healthcheck_location) != request.source_url {
            return;
        }
        healthcheck_completion.clone().handle(request, result);
    });
    let settings_location = location.clone();
    let terminal_location = location.clone();
    TerminalNavigation {
        other_sessions: Callback::new({
            let navigate = navigate.clone();
            move |()| navigate_to(&navigate, AppRoute::OtherSessions, None)
        }),
        cancel_pending: Callback::new(move |()| healthcheck_request.set(None)),
        picker: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                healthcheck_request.set(None);
                navigate_to(&navigate, AppRoute::TerminalPicker, None);
            }
        }),
        settings: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                healthcheck_request.set(None);
                navigate_to(
                    &navigate,
                    AppRoute::ApplicationSettings,
                    Some(&current_url(&settings_location)),
                );
            }
        }),
        terminal: Callback::new({
            move |session_name: SessionName| {
                let request = TerminalNavigationRequest {
                    source_url: current_url(&terminal_location),
                    session_name,
                };
                if completion.leaving_dirty_settings(&request.session_name) {
                    // Let the form's navigation guard run before changing the active terminal.
                    completion.navigate_to_terminal(&request);
                    return;
                }
                match terminal_sessions_ctx.activate_open_terminal(request.session_name.clone()) {
                    TerminalOpenActivation::Activated => {
                        healthcheck_request.set(None);
                        completion.navigate_to_terminal(&request);
                    }
                    TerminalOpenActivation::Missing => {
                        healthcheck_request.set(None);
                        terminal_sessions_ctx.show_missing_session_dialog(request.session_name);
                    }
                    TerminalOpenActivation::NotOpen => {
                        request_terminal_healthcheck(
                            terminal_sessions_ctx,
                            healthcheck_request,
                            &terminal_location,
                            request.session_name,
                            toasts,
                            locale,
                        );
                    }
                }
            }
        }),
    }
}

fn current_url(location: &Location) -> String {
    let path = location.pathname.get_untracked();
    let query = location.search.get_untracked();
    if query.is_empty() {
        path
    } else {
        format!("{path}?{query}")
    }
}

fn settings_return_path(state: &State) -> String {
    state
        .to_js_value()
        .as_string()
        .filter(|path| {
            let route = path.split('?').next().unwrap_or(path);
            super::files_route_view::is_files_path(route)
                || route == AppRoute::TerminalSession.path()
                || route == AppRoute::OtherSessions.path()
                || route.starts_with("/settings/")
        })
        .unwrap_or_else(|| AppRoute::TerminalPicker.path().to_owned())
}

fn navigate_to(navigate: &impl Fn(&str, NavigateOptions), route: AppRoute, state: Option<&str>) {
    navigate(
        route.path(),
        NavigateOptions {
            state: State::new(state.map(JsValue::from_str)),
            ..NavigateOptions::default()
        },
    );
}
