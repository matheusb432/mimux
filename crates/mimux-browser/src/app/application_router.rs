use leptos::prelude::*;
use leptos_i18n::t_string;
use leptos_router::{
    AsPath, ParamSegment, StaticSegment, WildcardSegment,
    components::{Outlet, ParentRoute, Route, Routes},
};
use mimux_i18n::use_i18n;
use mimux_models::{CmdPaletteActionId, ProfileId, ProjectId, SessionName};

use super::{
    application_layout::AppLayout, files_route_view::FilesRouteView,
    settings_detail_layout::SettingsDetailLayout,
};
use crate::{
    shared::ui::{screen::Screen, status_state::StatusState},
    views::{
        profiles::profile_settings_view::{
            ProfileSettingsView, profile_command_palette_view::ProfileCommandPaletteView,
            profile_detail::ProfileDetailView, profile_keybar_view::ProfileKeybarView,
            profile_overview::ProfileOverview,
        },
        projects::project_settings_view::{
            ProjectSettingsView, project_create_view::ProjectCreateView,
            project_detail_view::ProjectDetailView, project_overview::ProjectOverview,
        },
        settings::{
            application_settings_view::ApplicationSettingsView,
            system_settings_view::SystemSettingsView,
        },
        terminal::{
            terminal_actions_view::{
                TerminalActionCatalogView, TerminalActionCreateView, TerminalActionEditorView,
                TerminalActionPlacementsView,
            },
            terminal_picker_view::TerminalPickerView,
            terminal_settings_view::TerminalSettingsView,
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppRoute {
    TerminalPicker,
    TerminalSession,
    Files,
    ApplicationSettings,
    SystemSettings,
    Connections,
    TerminalSettings,
    TerminalActions,
    TerminalActionCreate,
    ProfileSettings,
    ProjectSettings,
    ProjectCreate,
}

impl AppRoute {
    const PROFILE_COMMAND_PALETTE_SEGMENT: &'static str = "command-palette";
    const PROFILE_KEYBAR_SEGMENT: &'static str = "keybar";
    const TERMINAL_ACTION_PLACEMENTS_SEGMENT: &'static str = "placements";

    pub(super) const fn path(self) -> &'static str {
        match self {
            Self::TerminalPicker => "/",
            Self::TerminalSession => "/terminal",
            Self::Files => "/files",
            Self::ApplicationSettings => "/settings",
            Self::Connections => "/settings/connections",
            Self::SystemSettings => "/settings/system",
            Self::TerminalSettings => "/settings/terminal",
            Self::TerminalActions => "/settings/terminal/actions",
            Self::TerminalActionCreate => "/settings/terminal/actions/new",
            Self::ProfileSettings => "/settings/profiles",
            Self::ProjectSettings => "/settings/projects",
            Self::ProjectCreate => "/settings/projects/new",
        }
    }

    pub(super) fn terminal_url(name: &SessionName) -> String {
        format!("{}?term={name}", Self::TerminalSession.path())
    }

    pub(super) fn terminal_action_url(action_id: CmdPaletteActionId) -> String {
        format!("{}/{action_id}", Self::TerminalActions.path())
    }

    pub(super) fn terminal_action_placements_url(action_id: CmdPaletteActionId) -> String {
        format!(
            "{}/{}/{}",
            Self::TerminalActions.path(),
            action_id,
            Self::TERMINAL_ACTION_PLACEMENTS_SEGMENT
        )
    }

    pub(super) fn profile_url(profile_id: ProfileId) -> String {
        format!("{}/{profile_id}", Self::ProfileSettings.path())
    }

    pub(super) fn profile_command_palette_url(profile_id: ProfileId) -> String {
        format!(
            "{}/{}",
            Self::profile_url(profile_id),
            Self::PROFILE_COMMAND_PALETTE_SEGMENT
        )
    }

    pub(super) fn profile_keybar_url(profile_id: ProfileId) -> String {
        format!(
            "{}/{}",
            Self::profile_url(profile_id),
            Self::PROFILE_KEYBAR_SEGMENT
        )
    }

    pub(super) fn project_url(project_id: &ProjectId) -> String {
        format!(
            "{}/{}",
            Self::ProjectSettings.path(),
            leptos_router::location::Url::escape(project_id.as_ref())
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
                <Route path=StaticSegment(AppRoute::Files) view=FilesRouteView />
                <Route
                    path=(
                        StaticSegment(AppRoute::Files),
                        StaticSegment("directory"),
                        WildcardSegment("directory"),
                    )
                    view=FilesRouteView
                />
                <ParentRoute path=StaticSegment(AppRoute::ApplicationSettings) view=Outlet>
                    <Route path=() view=ApplicationSettingsView />
                    <Route path=StaticSegment(AppRoute::SystemSettings) view=SystemSettingsView />
                    <Route
                        path=StaticSegment(AppRoute::Connections)
                        view=|| {
                            let navigation = super::application_navigation::use_app_navigation();
                            view! {
                                <crate::views::connections::connections_view::ConnectionsView on_back=Callback::new(move |
                                    ()|
                                navigation.settings.application()) />
                            }
                        }
                    />
                    <ParentRoute path=StaticSegment(AppRoute::TerminalSettings) view=Outlet>
                        <Route path=() view=TerminalSettingsView />
                        <ParentRoute path=StaticSegment(AppRoute::TerminalActions) view=Outlet>
                            <Route path=() view=TerminalActionCatalogView />
                            <Route
                                path=StaticSegment(AppRoute::TerminalActionCreate)
                                view=TerminalActionCreateView
                            />
                            <ParentRoute path=ParamSegment("action_id") view=SettingsDetailLayout>
                                <Route path=() view=TerminalActionEditorView />
                                <Route
                                    path=StaticSegment(AppRoute::TERMINAL_ACTION_PLACEMENTS_SEGMENT)
                                    view=TerminalActionPlacementsView
                                />
                            </ParentRoute>
                        </ParentRoute>
                    </ParentRoute>
                    <ParentRoute
                        path=StaticSegment(AppRoute::ProfileSettings)
                        view=ProfileSettingsView
                    >
                        <Route path=() view=ProfileOverview />
                        <ParentRoute path=ParamSegment("profile_id") view=SettingsDetailLayout>
                            <Route path=() view=ProfileDetailView />
                            <Route
                                path=StaticSegment(AppRoute::PROFILE_COMMAND_PALETTE_SEGMENT)
                                view=ProfileCommandPaletteView
                            />
                            <Route
                                path=StaticSegment(AppRoute::PROFILE_KEYBAR_SEGMENT)
                                view=ProfileKeybarView
                            />
                        </ParentRoute>
                    </ParentRoute>
                    <ParentRoute
                        path=StaticSegment(AppRoute::ProjectSettings)
                        view=ProjectSettingsView
                    >
                        <Route path=() view=ProjectOverview />
                        <Route path=StaticSegment(AppRoute::ProjectCreate) view=ProjectCreateView />
                        <ParentRoute path=ParamSegment("project_id") view=SettingsDetailLayout>
                            <Route path=() view=ProjectDetailView />
                        </ParentRoute>
                    </ParentRoute>
                </ParentRoute>
            </ParentRoute>
            <Route path=StaticSegment(AppRoute::TerminalSession) view=|| () />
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
pub(super) fn NotFoundView() -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Screen>
            <StatusState message=t_string!(i18n, application.view_not_found) />
        </Screen>
    }
}
