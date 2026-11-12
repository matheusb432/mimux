use leptos::{prelude::*, task::spawn_local};
use leptos_router::{
    NavigateOptions,
    hooks::use_location,
    location::{Location, State},
};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, terminal_rejection_message, use_i18n};
use mimux_models::{
    CmdPaletteMenuId, HostSession, ProfileId, ProjectId, TerminalActionId,
    apps::{AppId, AppLink},
    terminal_keybar::TerminalKeybarId,
    terminal_layout::TerminalLayoutId,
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
    pub(crate) apps: AppsNavigation,
    pub(crate) files: FilesNavigation,
    pub(crate) settings: SettingsNavigation,
    pub(crate) terminal: TerminalNavigation,
}

#[derive(Clone, Copy)]
pub(crate) struct AppsNavigation {
    screen: Callback<(AppId, AppLink)>,
    item: Callback<(Option<ProjectId>, AppId, AppLink)>,
}

impl AppsNavigation {
    /// Opens the app's standalone screen at `link`, whose back returns here.
    pub(crate) fn screen(self, app: AppId, link: AppLink) {
        self.screen.run((app, link));
    }

    /// Opens an app's item: in the workspace of the project it matched, on the app's section at
    /// its link, or on the app's screen when no project holds it.
    pub(crate) fn item(self, project: Option<ProjectId>, app: AppId, link: AppLink) {
        self.item.run((project, app, link));
    }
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
    route: Callback<AppRoute>,
    detail: Callback<String>,
    profile: Callback<ProfileId>,
}

impl SettingsNavigation {
    pub(crate) fn connections(self) {
        self.route.run(AppRoute::Connections);
    }

    pub(crate) fn back(self) {
        self.back.run(());
    }

    pub(crate) fn application(self) {
        self.route.run(AppRoute::ApplicationSettings);
    }

    pub(crate) fn profile(self, profile_id: ProfileId) {
        self.profile.run(profile_id);
    }

    pub(crate) fn project(self, project_id: &ProjectId) {
        self.detail.run(AppRoute::project_url(project_id));
    }

    pub(crate) fn project_create(self) {
        self.route.run(AppRoute::ProjectCreate);
    }

    pub(crate) fn projects(self) {
        self.route.run(AppRoute::ProjectSettings);
    }

    pub(crate) fn system(self) {
        self.route.run(AppRoute::SystemSettings);
    }

    pub(crate) fn terminal(self) {
        self.route.run(AppRoute::TerminalSettings);
    }

    pub(crate) fn terminal_action(self, action_id: TerminalActionId) {
        self.detail.run(AppRoute::terminal_action_url(action_id));
    }

    pub(crate) fn terminal_action_create(self) {
        self.route.run(AppRoute::TerminalActionCreate);
    }

    pub(crate) fn terminal_action_placements(self, action_id: TerminalActionId) {
        self.detail
            .run(AppRoute::terminal_action_placements_url(action_id));
    }

    pub(crate) fn terminal_layout_settings(self) {
        self.route.run(AppRoute::TerminalLayoutSettings);
    }

    pub(crate) fn terminal_layouts(self) {
        self.route.run(AppRoute::TerminalLayouts);
    }

    pub(crate) fn terminal_layout_create(self) {
        self.route.run(AppRoute::TerminalLayoutCreate);
    }

    pub(crate) fn terminal_layout(self, id: TerminalLayoutId) {
        self.detail.run(AppRoute::terminal_layout_url(id));
    }

    pub(crate) fn terminal_keybars(self) {
        self.route.run(AppRoute::TerminalKeybars);
    }

    pub(crate) fn terminal_keybar_create(self) {
        self.route.run(AppRoute::TerminalKeybarCreate);
    }

    pub(crate) fn terminal_keybar(self, id: TerminalKeybarId) {
        self.detail.run(AppRoute::terminal_keybar_url(id));
    }

    pub(crate) fn command_palette_menus(self) {
        self.route.run(AppRoute::CommandPaletteMenus);
    }

    pub(crate) fn command_palette_menu_create(self) {
        self.route.run(AppRoute::CommandPaletteMenuCreate);
    }

    pub(crate) fn command_palette_menu(self, id: CmdPaletteMenuId) {
        self.detail.run(AppRoute::command_palette_menu_url(id));
    }

    pub(crate) fn terminal_actions(self) {
        self.route.run(AppRoute::TerminalActions);
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalNavigation {
    other_sessions: Callback<()>,
    cancel_pending: Callback<()>,
    picker: Callback<()>,
    settings: Callback<()>,
    terminal: Callback<HostSession>,
    created: Callback<HostSession>,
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

    pub(crate) fn terminal(self, session_name: HostSession) {
        self.terminal.run(session_name);
    }

    /// Opens a session the server just created, before a remote listing can report it.
    pub(crate) fn created(self, session: HostSession) {
        self.created.run(session);
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct TerminalNavigationRequest {
    session_name: HostSession,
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

    fn leaving_dirty_settings(&self, target: &HostSession) -> bool {
        self.workspace.leaving_settings(target) && untrack(|| self.unsaved.is_dirty())
    }

    fn navigate_to_terminal(&self, request: &TerminalNavigationRequest) {
        let target = self.workspace.url(&request.session_name);
        let path = self.location.pathname.get_untracked();
        let replace = (path == AppRoute::TerminalSession.path()
            || super::workspace_route::WorkspaceRoute::parse(&path, "").is_some())
            && target != request.source_url;
        (self.navigate)(
            &target,
            NavigateOptions {
                replace,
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
    session_name: HostSession,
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

    let terminal = expect_context::<TerminalNavigation>();
    AppNavigation {
        apps: apps_navigation(navigate.clone(), &location, terminal),
        files: files_navigation(navigate.clone(), &location),
        settings: settings_navigation(navigate.clone(), &location),
        terminal,
    }
}

fn apps_navigation<N>(
    navigate: N,
    location: &Location,
    terminal: TerminalNavigation,
) -> AppsNavigation
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let workspace = expect_context::<super::project_workspace::WorkspaceRoutes>();
    let open_screen = {
        let navigate = navigate.clone();
        let location = location.clone();
        move |app: &AppId, link: &AppLink| {
            navigate(
                &crate::views::apps::app_screen_view::app_screen_url(app, link),
                NavigateOptions {
                    state: State::new(Some(JsValue::from_str(&current_url(&location)))),
                    ..NavigateOptions::default()
                },
            );
        }
    };
    let screen = Callback::new({
        let open_screen = open_screen.clone();
        move |(app, link): (AppId, AppLink)| open_screen(&app, &link)
    });
    let item = Callback::new(
        move |(project, app, link): (Option<ProjectId>, AppId, AppLink)| match workspace
            .app_item_destination(project.as_ref(), app, link)
        {
            super::project_workspace::AppItemDestination::Screen { app, link } => {
                open_screen(&app, &link);
            }
            super::project_workspace::AppItemDestination::Workspace(route) => {
                let url = route.url();
                match workspace.remember(route) {
                    Some((_, true)) | None => navigate(&url, NavigateOptions::default()),
                    Some((session, false)) => terminal.terminal(session),
                }
            }
        },
    );
    AppsNavigation { screen, item }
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
    SettingsNavigation {
        back: settings_back_navigation(navigate.clone(), location),
        route: settings_route_navigation(navigate.clone(), location),
        detail: settings_detail_navigation(navigate.clone(), location),
        profile: profile_settings_navigation(navigate, location),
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

fn settings_route_navigation<N>(navigate: N, location: &Location) -> Callback<AppRoute>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = location.clone();
    Callback::new(move |route| {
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

fn settings_detail_navigation<N>(navigate: N, location: &Location) -> Callback<String>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let state = location.state;
    Callback::new(move |url: String| {
        navigate(
            &url,
            NavigateOptions {
                state: State::new(Some(JsValue::from_str(&settings_return_path(
                    &state.get_untracked(),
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
        other_sessions: route_navigation(&navigate, AppRoute::OtherSessions),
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
        created: created_session_navigation(completion.clone(), healthcheck_request),
        terminal: Callback::new({
            move |session_name: HostSession| {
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

fn created_session_navigation<N>(
    completion: TerminalNavigationCompletion<N>,
    healthcheck_request: RwSignal<Option<TerminalNavigationRequest>>,
) -> Callback<HostSession>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let available = expect_context::<
        crate::views::terminal::available_terminal_sessions::AvailableTerminalSessionsContext,
    >();
    Callback::new(move |session: HostSession| {
        healthcheck_request.set(None);
        available.insert_created_session(&session);
        completion.terminal_sessions.retry_terminal(&session);
        let request = TerminalNavigationRequest {
            source_url: current_url(&completion.location),
            session_name: session,
        };
        completion.clone().handle(request, Ok(true));
    })
}

fn route_navigation<N>(navigate: &N, route: AppRoute) -> Callback<()>
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let navigate = navigate.clone();
    Callback::new(move |()| navigate_to(&navigate, route, None))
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
