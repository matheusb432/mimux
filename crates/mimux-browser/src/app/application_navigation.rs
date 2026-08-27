use leptos::prelude::*;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_navigate},
    location::{Location, State},
};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, terminal_rejection_message, use_i18n};
use mimux_models::{ProfileName, ProjectId, SessionName};
use mimux_wire::terminal::TerminalRejection;
use wasm_bindgen::JsValue;

use super::application_router::AppRoute;
use crate::{
    shared::{grpc::log_request_error, toast::toast_context::ToastContext},
    views::terminal::{
        api::check_terminal_session::check_terminal_session,
        terminal_state::{TerminalSessionsContext, terminal_open_error_message},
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
}

impl FilesNavigation {
    pub(crate) fn settings(self) {
        self.settings.run(());
    }
}

#[derive(Clone, Copy)]
pub(crate) struct SettingsNavigation {
    back: Callback<()>,
    application: Callback<()>,
    profiles: Callback<()>,
    profile: Callback<ProfileName>,
    project: Callback<ProjectId>,
    project_create: Callback<()>,
    projects: Callback<()>,
    terminal: Callback<()>,
}

impl SettingsNavigation {
    pub(crate) fn back(self) {
        self.back.run(());
    }

    pub(crate) fn application(self) {
        self.application.run(());
    }

    pub(crate) fn profiles(self) {
        self.profiles.run(());
    }

    pub(crate) fn profile(self, profile_name: ProfileName) {
        self.profile.run(profile_name);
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

    pub(crate) fn terminal(self) {
        self.terminal.run(());
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalNavigation {
    cancel_pending: Callback<()>,
    picker: Callback<()>,
    settings: Callback<()>,
    terminal: Callback<SessionName>,
}

impl TerminalNavigation {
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

pub(crate) fn use_app_navigation() -> AppNavigation {
    let navigate = use_navigate();
    let location = use_location();

    AppNavigation {
        files: files_navigation(navigate.clone()),
        settings: settings_navigation(navigate.clone(), &location),
        terminal: expect_context::<TerminalNavigation>(),
    }
}

pub(crate) fn provide_terminal_navigation() {
    let navigate = use_navigate();
    let location = use_location();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let grpc_client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let locale = use_i18n().get_locale_untracked();
    provide_context(terminal_navigation(
        navigate,
        &location,
        terminal_sessions_ctx,
        grpc_client,
        toasts,
        locale,
    ));
}

fn files_navigation<N>(navigate: N) -> FilesNavigation
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    FilesNavigation {
        settings: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::ApplicationSettings,
                    Some(AppRoute::Files.path()),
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
        back: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    settings_return_route(&location.state.get_untracked()),
                    None,
                );
            }
        }),
        application: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::ApplicationSettings,
                    Some(settings_return_path(&location.state.get_untracked())),
                );
            }
        }),
        profiles: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::ProfileSettings,
                    Some(settings_return_path(&location.state.get_untracked())),
                );
            }
        }),
        profile: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |profile_name: ProfileName| {
                navigate(
                    &AppRoute::profile_url(&profile_name),
                    NavigateOptions {
                        state: State::new(Some(JsValue::from_str(settings_return_path(
                            &location.state.get_untracked(),
                        )))),
                        ..NavigateOptions::default()
                    },
                );
            }
        }),
        project: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |project_id: ProjectId| {
                navigate(
                    &AppRoute::project_url(&project_id),
                    NavigateOptions {
                        state: State::new(Some(JsValue::from_str(settings_return_path(
                            &location.state.get_untracked(),
                        )))),
                        ..NavigateOptions::default()
                    },
                );
            }
        }),
        project_create: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::ProjectCreate,
                    Some(settings_return_path(&location.state.get_untracked())),
                );
            }
        }),
        projects: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::ProjectSettings,
                    Some(settings_return_path(&location.state.get_untracked())),
                );
            }
        }),
        terminal: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::TerminalSettings,
                    Some(settings_return_path(&location.state.get_untracked())),
                );
            }
        }),
    }
}

fn terminal_navigation<N>(
    navigate: N,
    location: &Location,
    terminal_sessions_ctx: TerminalSessionsContext,
    grpc_client: MimuxClient,
    toasts: ToastContext,
    locale: Locale,
) -> TerminalNavigation
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = (*location).clone();
    let healthcheck_request = RwSignal::new(None::<TerminalNavigationRequest>);
    let healthcheck_resource = LocalResource::new(move || {
        let request = healthcheck_request.get();
        let grpc_client = grpc_client.clone();
        async move {
            let request = request?;
            let result = check_terminal_session(&grpc_client, &request.session_name).await;
            Some((request, result))
        }
    });
    let healthcheck_location = location.clone();
    let healthcheck_navigate = navigate.clone();
    Effect::new(move |_| {
        let Some(Some((request, result))) = healthcheck_resource.get() else {
            return;
        };
        if healthcheck_request.get_untracked().as_ref() != Some(&request) {
            return;
        }
        healthcheck_request.set(None);
        if current_url(&healthcheck_location) != request.source_url {
            return;
        }
        match result {
            Ok(true) => {
                let Some(opened) =
                    terminal_sessions_ctx.try_activate_terminal(request.session_name.clone())
                else {
                    return;
                };
                if let Err(error) = opened {
                    toasts.error(terminal_open_error_message(locale, error));
                    return;
                }
                let replace = healthcheck_location.pathname.get_untracked()
                    == AppRoute::TerminalSession.path();
                healthcheck_navigate(
                    &AppRoute::terminal_url(&request.session_name),
                    NavigateOptions {
                        replace,
                        ..NavigateOptions::default()
                    },
                );
            }
            Ok(false) => {
                terminal_sessions_ctx.show_missing_session_dialog(request.session_name);
            }
            Err(error) => {
                log_request_error("checking terminal session health failed", &error);
                toasts.error(terminal_rejection_message(
                    locale,
                    &TerminalRejection::SessionInspectionFailed,
                ));
            }
        }
    });
    let picker_request = healthcheck_request;
    let settings_request = healthcheck_request;
    let terminal_location = location.clone();
    TerminalNavigation {
        cancel_pending: Callback::new(move |()| healthcheck_request.set(None)),
        picker: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                picker_request.set(None);
                navigate_to(&navigate, AppRoute::TerminalPicker, None);
            }
        }),
        settings: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                settings_request.set(None);
                navigate_to(
                    &navigate,
                    AppRoute::ApplicationSettings,
                    Some(AppRoute::TerminalPicker.path()),
                );
            }
        }),
        terminal: Callback::new({
            move |session_name: SessionName| {
                let Some(can_activate) = terminal_sessions_ctx.can_activate_terminal(&session_name)
                else {
                    return;
                };
                if let Err(error) = can_activate {
                    toasts.error(terminal_open_error_message(locale, error));
                    return;
                }
                healthcheck_request.set(Some(TerminalNavigationRequest {
                    session_name,
                    source_url: current_url(&terminal_location),
                }));
            }
        }),
    }
}

fn current_url(location: &Location) -> String {
    format!(
        "{}{}",
        location.pathname.get_untracked(),
        location.search.get_untracked()
    )
}

fn settings_return_path(state: &State) -> &'static str {
    if state.to_js_value().as_string().as_deref() == Some(AppRoute::Files.path()) {
        AppRoute::Files.path()
    } else {
        AppRoute::TerminalPicker.path()
    }
}

fn settings_return_route(state: &State) -> AppRoute {
    if settings_return_path(state) == AppRoute::Files.path() {
        AppRoute::Files
    } else {
        AppRoute::TerminalPicker
    }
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
