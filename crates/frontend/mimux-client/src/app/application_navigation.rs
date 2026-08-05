use leptos::prelude::*;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_navigate},
    location::{Location, State},
};
use mimux_models::ProfileName;
use wasm_bindgen::JsValue;

use super::application_router::AppRoute;
use crate::views::terminal::TerminalTarget;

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

    pub(crate) fn terminal(self) {
        self.terminal.run(());
    }
}

#[derive(Clone, Copy)]
pub(crate) struct TerminalNavigation {
    picker: Callback<()>,
    settings: Callback<()>,
    terminal: Callback<TerminalTarget>,
}

impl TerminalNavigation {
    pub(crate) fn picker(self) {
        self.picker.run(());
    }

    pub(crate) fn settings(self) {
        self.settings.run(());
    }

    pub(crate) fn terminal(self, target: TerminalTarget) {
        self.terminal.run(target);
    }
}

pub(crate) fn use_app_navigation() -> AppNavigation {
    let navigate = use_navigate();
    let location = use_location();

    AppNavigation {
        files: files_navigation(navigate.clone()),
        settings: settings_navigation(navigate.clone(), &location),
        terminal: terminal_navigation(navigate, &location),
    }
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

fn terminal_navigation<N>(navigate: N, location: &Location) -> TerminalNavigation
where
    N: Fn(&str, NavigateOptions) + Clone + Send + Sync + 'static,
{
    let location = (*location).clone();
    TerminalNavigation {
        picker: Callback::new({
            let navigate = navigate.clone();
            move |()| navigate_to(&navigate, AppRoute::TerminalPicker, None)
        }),
        settings: Callback::new({
            let navigate = navigate.clone();
            move |()| {
                navigate_to(
                    &navigate,
                    AppRoute::ApplicationSettings,
                    Some(AppRoute::TerminalPicker.path()),
                );
            }
        }),
        terminal: Callback::new({
            let navigate = navigate.clone();
            let location = location.clone();
            move |target: TerminalTarget| {
                let replace = location.pathname.get_untracked() == AppRoute::TerminalSession.path();
                navigate(
                    &AppRoute::terminal_url(&target.name),
                    NavigateOptions {
                        replace,
                        state: State::new(target.cwd.as_deref().map(JsValue::from_str)),
                        ..NavigateOptions::default()
                    },
                );
            }
        }),
    }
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
