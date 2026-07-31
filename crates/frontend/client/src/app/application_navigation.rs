use leptos::prelude::*;
use leptos_router::{
    NavigateOptions,
    hooks::{use_location, use_navigate},
    location::State,
};
use wasm_bindgen::JsValue;

use super::application_router::AppRoute;
use crate::pages::{
    files::FilesNavigation,
    settings::SettingsNavigation,
    terminal::{TerminalNavigation, TerminalTarget},
};

pub(super) fn install() {
    let location = use_location();
    let navigate = use_navigate();

    let files_settings_navigation = navigate.clone();
    provide_context(FilesNavigation::new(Callback::new(move |()| {
        navigate_to(
            &files_settings_navigation,
            AppRoute::ApplicationSettings,
            Some(AppRoute::Files.path()),
        );
    })));

    let settings_back_navigation = navigate.clone();
    let settings_application_navigation = navigate.clone();
    let profile_settings_navigation = navigate.clone();
    let terminal_settings_navigation = navigate.clone();
    provide_context(SettingsNavigation::new(
        Callback::new(move |()| {
            navigate_to(
                &settings_back_navigation,
                settings_return_route(&location.state.get_untracked()),
                None,
            );
        }),
        Callback::new(move |()| {
            navigate_to(
                &settings_application_navigation,
                AppRoute::ApplicationSettings,
                Some(settings_return_path(&location.state.get_untracked())),
            );
        }),
        Callback::new(move |()| {
            navigate_to(
                &profile_settings_navigation,
                AppRoute::ProfileSettings,
                Some(settings_return_path(&location.state.get_untracked())),
            );
        }),
        Callback::new(move |()| {
            navigate_to(
                &terminal_settings_navigation,
                AppRoute::TerminalSettings,
                Some(settings_return_path(&location.state.get_untracked())),
            );
        }),
    ));

    let terminal_picker_navigation = navigate.clone();
    let terminal_settings_navigation = navigate.clone();
    let terminal_session_navigation = navigate;
    provide_context(TerminalNavigation::new(
        Callback::new(move |()| {
            navigate_to(&terminal_picker_navigation, AppRoute::TerminalPicker, None);
        }),
        Callback::new(move |()| {
            navigate_to(
                &terminal_settings_navigation,
                AppRoute::ApplicationSettings,
                Some(AppRoute::TerminalPicker.path()),
            );
        }),
        Callback::new(move |target: TerminalTarget| {
            let replace = location.pathname.get_untracked() == AppRoute::TerminalSession.path();
            terminal_session_navigation(
                &AppRoute::terminal_url(&target.name),
                NavigateOptions {
                    replace,
                    state: State::new(target.cwd.as_deref().map(JsValue::from_str)),
                    ..NavigateOptions::default()
                },
            );
        }),
    ));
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
