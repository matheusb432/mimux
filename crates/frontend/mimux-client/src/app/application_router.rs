use leptos::prelude::*;
use leptos_router::{
    AsPath, ParamSegment, StaticSegment,
    components::{Outlet, ParentRoute, Route, Routes},
};
use mimux_models::{ProfileName, SessionName};

use super::application_layout::AppLayout;
use crate::{
    shared::ui::{Screen, StatusState},
    views::{
        files::FilesView,
        settings::{
            ApplicationSettingsView, ProfileDetailView, ProfileOverview, ProfileSettingsView,
            TerminalSettingsView,
        },
        terminal::{TerminalPickerView, TerminalView},
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppRoute {
    TerminalPicker,
    TerminalSession,
    Files,
    ApplicationSettings,
    TerminalSettings,
    ProfileSettings,
}

impl AppRoute {
    pub(super) const fn path(self) -> &'static str {
        match self {
            Self::TerminalPicker => "/",
            Self::TerminalSession => "/terminal",
            Self::Files => "/files",
            Self::ApplicationSettings => "/settings",
            Self::TerminalSettings => "/settings/terminal",
            Self::ProfileSettings => "/settings/profiles",
        }
    }

    pub(super) fn terminal_url(name: &SessionName) -> String {
        format!("{}?term={name}", Self::TerminalSession.path())
    }

    pub(super) fn profile_url(name: &ProfileName) -> String {
        format!(
            "{}/{}",
            Self::ProfileSettings.path(),
            leptos_router::location::Url::escape(name.as_str())
        )
    }
}

impl AsPath for AppRoute {
    fn as_path(&self) -> &'static str {
        self.path().rsplit('/').next().unwrap_or("")
    }
}

#[component]
pub(super) fn AppRoutes() -> impl IntoView {
    view! {
        <Routes fallback=NotFoundView>
            <ParentRoute path=StaticSegment(AppRoute::TerminalPicker) view=AppLayout>
                <Route path=() view=TerminalPickerView />
                <Route path=StaticSegment(AppRoute::Files) view=FilesView />
                <ParentRoute path=StaticSegment(AppRoute::ApplicationSettings) view=Outlet>
                    <Route path=() view=ApplicationSettingsView />
                    <Route
                        path=StaticSegment(AppRoute::TerminalSettings)
                        view=TerminalSettingsView
                    />
                    <ParentRoute
                        path=StaticSegment(AppRoute::ProfileSettings)
                        view=ProfileSettingsView
                    >
                        <Route path=() view=ProfileOverview />
                        <Route path=ParamSegment("profile_name") view=ProfileDetailView />
                    </ParentRoute>
                </ParentRoute>
            </ParentRoute>
            <Route path=StaticSegment(AppRoute::TerminalSession) view=TerminalView />
        </Routes>
    }
}

pub(super) fn canonicalize_legacy_terminal_route() {
    let Some(window) = web_sys::window() else {
        return;
    };
    let location = window.location();
    if location.pathname().as_deref() != Ok(AppRoute::TerminalPicker.path()) {
        return;
    }
    let Ok(search) = location.search() else {
        return;
    };
    let Ok(parameters) = web_sys::UrlSearchParams::new_with_str(&search) else {
        return;
    };
    let Some(name) = parameters
        .get("term")
        .and_then(|name| SessionName::try_new(name).ok())
    else {
        return;
    };
    let Ok(history) = window.history() else {
        return;
    };
    let state = history.state().unwrap_or(wasm_bindgen::JsValue::UNDEFINED);
    let _ = history.replace_state_with_url(&state, "", Some(&AppRoute::terminal_url(&name)));
}

#[component]
fn NotFoundView() -> impl IntoView {
    view! {
        <Screen>
            <StatusState message="view not found" />
        </Screen>
    }
}
