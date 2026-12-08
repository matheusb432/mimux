use leptos::prelude::*;
use leptos_i18n::t_string;
use leptos_router::{
    AsPath, NavigateOptions, ParamSegment, StaticSegment, WildcardSegment,
    components::{Outlet, ParentRoute, Redirect, Route, Routes},
};
use mimux_i18n::use_i18n;
use mimux_models::{
    CmdPaletteMenuId, HostSession, ProfileId, ProjectId, TerminalActionId,
    terminal_keybar::TerminalKeybarId, terminal_layout::TerminalLayoutId,
};

use super::{
    application_layout::AppLayout,
    files_route_view::FilesRouteView,
    settings_detail_layout::SettingsDetailLayout,
    workspace_route::{
        PROJECT_PARAMETER, PROJECTS_SEGMENT, SECTION_PARAMETER, SLOT_PARAMETER, TERMINAL_QUERY,
        WORKSPACES_SEGMENT,
    },
};
use crate::{
    shared::ui::{screen::Screen, status_state::StatusState},
    views::{
        apps::app_screen_view::{APP_PARAMETER, APPS_SEGMENT, AppScreenView},
        profiles::profile_settings_view::{ProfileSettingsView, profile_detail::ProfileDetailView},
        projects::{
            project_settings_view::{
                ProjectSettingsView, project_create_view::ProjectCreateView,
                project_detail_view::ProjectDetailView, project_overview::ProjectOverview,
            },
            workspace_navigation::ProjectSection,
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
            terminal_layouts::{
                catalog::{CommandPaletteMenusView, TerminalKeybarsView, TerminalLayoutsView},
                command_palette_menu_view::CommandPaletteMenuView,
                layout_settings_view::TerminalLayoutSettingsView,
                layout_view::{TerminalLayoutCreateView, TerminalLayoutView},
                setup_create_view::{CommandPaletteMenuCreateView, TerminalKeybarCreateView},
                terminal_keybar_view::TerminalKeybarView,
            },
            terminal_picker_view::{OtherSessionsView, TerminalPickerView},
            terminal_settings_view::TerminalSettingsView,
        },
    },
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum AppRoute {
    TerminalPicker,
    OtherSessions,
    Details,
    TerminalSession,
    Files,
    ApplicationSettings,
    SystemSettings,
    Connections,
    TerminalSettings,
    TerminalLayoutSettings,
    TerminalActions,
    TerminalLayouts,
    TerminalLayoutCreate,
    TerminalKeybars,
    TerminalKeybarCreate,
    CommandPaletteMenus,
    CommandPaletteMenuCreate,
    TerminalActionCreate,
    ProfileSettings,
    ProjectSettings,
    ProjectCreate,
    HomePhone,
}

impl AppRoute {
    const TERMINAL_ACTION_PLACEMENTS_SEGMENT: &'static str = "placements";
    /// Where Details lived when it was the Agents screen, which redirects to it.
    const AGENTS_SEGMENT: &'static str = "agents";

    pub(super) const fn path(self) -> &'static str {
        match self {
            Self::TerminalPicker => "/",
            Self::OtherSessions => "/sessions",
            Self::Details => "/details",
            Self::TerminalSession => "/terminal",
            Self::Files => "/files",
            Self::ApplicationSettings => "/settings",
            Self::Connections => "/settings/connections",
            Self::SystemSettings => "/settings/system",
            Self::TerminalSettings => "/settings/terminal",
            Self::TerminalLayoutSettings => "/settings/terminal/layout",
            Self::TerminalActions => "/settings/terminal/layout/actions",
            Self::TerminalActionCreate => "/settings/terminal/layout/actions/new",
            Self::ProfileSettings => "/settings/profiles",
            Self::ProjectSettings => "/settings/projects",
            Self::TerminalLayouts => "/settings/terminal/layout/layouts",
            Self::TerminalLayoutCreate => "/settings/terminal/layout/layouts/new",
            Self::TerminalKeybars => "/settings/terminal/layout/keybars",
            Self::TerminalKeybarCreate => "/settings/terminal/layout/keybars/new",
            Self::CommandPaletteMenus => "/settings/terminal/layout/menus",
            Self::CommandPaletteMenuCreate => "/settings/terminal/layout/menus/new",
            Self::ProjectCreate => "/settings/projects/new",
            Self::HomePhone => crate::views::home_phone::HOME_PHONE_PATH,
        }
    }

    pub(super) fn terminal_url(session: &HostSession) -> String {
        format!(
            "{}?{TERMINAL_QUERY}={}",
            Self::TerminalSession.path(),
            session.key()
        )
    }

    pub(super) fn terminal_action_url(action_id: TerminalActionId) -> String {
        format!("{}/{action_id}", Self::TerminalActions.path())
    }

    pub(super) fn terminal_action_placements_url(action_id: TerminalActionId) -> String {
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

    pub(super) fn terminal_layout_url(id: TerminalLayoutId) -> String {
        format!("{}/{id}", Self::TerminalLayouts.path())
    }
    pub(super) fn terminal_keybar_url(id: TerminalKeybarId) -> String {
        format!("{}/{id}", Self::TerminalKeybars.path())
    }
    pub(super) fn command_palette_menu_url(id: CmdPaletteMenuId) -> String {
        format!("{}/{id}", Self::CommandPaletteMenus.path())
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

/// The home phone screen, whose back returns to the screen that opened it, or Home.
#[component]
fn HomePhoneRouteView() -> impl IntoView {
    let navigation = super::application_navigation::use_app_navigation();
    let opened_over_another =
        crate::views::home_phone::home_phone_view::opened_over_another_screen();
    let on_back = Callback::new(move |()| {
        if opened_over_another {
            let _ = window().history().and_then(|history| history.back());
        } else {
            navigation.terminal.picker();
        }
    });
    view! { <crate::views::home_phone::home_phone_view::HomePhoneView on_back /> }
}

#[component]
fn HomeRedirectView() -> impl IntoView {
    view! {
        <Redirect
            path=AppRoute::TerminalPicker.path()
            options=NavigateOptions {
                replace: true,
                ..NavigateOptions::default()
            }
        />
    }
}

#[component]
pub(super) fn AppRoutes() -> impl IntoView {
    view! {
        <Routes fallback=NotFoundView>
            <ParentRoute path=StaticSegment(AppRoute::TerminalPicker) view=AppLayout>
                <Route path=() view=TerminalPickerView />
                <Route path=StaticSegment(AppRoute::OtherSessions) view=OtherSessionsView />
                <Route path=StaticSegment(AppRoute::Details) view=HomeRedirectView />
                <Route path=StaticSegment(AppRoute::AGENTS_SEGMENT) view=HomeRedirectView />
                <Route
                    path=(StaticSegment(APPS_SEGMENT), ParamSegment(APP_PARAMETER))
                    view=AppScreenView
                />
                <Route path=StaticSegment(AppRoute::Files) view=FilesRouteView />
                <Route path=StaticSegment(AppRoute::HomePhone) view=HomePhoneRouteView />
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
                        <TerminalLayoutRoutes />
                    </ParentRoute>
                    <ParentRoute
                        path=StaticSegment(AppRoute::ProfileSettings)
                        view=ProfileSettingsView
                    >
                        <Route
                            path=()
                            view=|| view! { <Redirect path=AppRoute::TerminalPicker.path() /> }
                        />
                        <ParentRoute path=ParamSegment("profile_id") view=SettingsDetailLayout>
                            <Route path=() view=ProfileDetailView />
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
            <Route
                path=(
                    StaticSegment(WORKSPACES_SEGMENT),
                    StaticSegment(PROJECTS_SEGMENT),
                    ParamSegment(PROJECT_PARAMETER),
                    ParamSegment(SLOT_PARAMETER),
                    ParamSegment(SECTION_PARAMETER),
                )
                view=WorkspaceRouteView
            />
            <Route
                path=(
                    StaticSegment(WORKSPACES_SEGMENT),
                    StaticSegment(PROJECTS_SEGMENT),
                    ParamSegment(PROJECT_PARAMETER),
                    ParamSegment(SLOT_PARAMETER),
                    StaticSegment(ProjectSection::APPS),
                    ParamSegment(APP_PARAMETER),
                )
                view=WorkspaceRouteView
            />
        </Routes>
    }
}

#[component]
fn WorkspaceRouteView() -> impl IntoView {
    let workspace = expect_context::<
        crate::views::projects::workspace_navigation::ProjectWorkspaceNavigation,
    >();
    let projects = crate::views::projects::api::query::use_list_projects();
    view! {
        <Show
            when=move || projects.get().is_some()
            fallback=|| view! { <crate::shared::ui::loading_ping::LoadingPing /> }
        >
            <Show when=move || workspace.target.get().is_none()>
                <NotFoundView />
            </Show>
        </Show>
    }
}

#[component(transparent)]
fn TerminalLayoutRoutes() -> impl leptos_router::MatchNestedRoutes + Clone + Send {
    view! {
        <ParentRoute path=StaticSegment(AppRoute::TerminalLayoutSettings) view=Outlet>
            <Route path=() view=TerminalLayoutSettingsView />
            <ParentRoute path=StaticSegment(AppRoute::TerminalLayouts) view=SettingsDetailLayout>
                <Route path=() view=TerminalLayoutsView />
                <Route path=StaticSegment("new") view=TerminalLayoutCreateView />
                <Route path=ParamSegment("layout_id") view=TerminalLayoutView />
            </ParentRoute>
            <ParentRoute path=StaticSegment(AppRoute::TerminalKeybars) view=SettingsDetailLayout>
                <Route path=() view=TerminalKeybarsView />
                <Route path=StaticSegment("new") view=TerminalKeybarCreateView />
                <Route path=ParamSegment("terminal_keybar_id") view=TerminalKeybarView />
            </ParentRoute>
            <ParentRoute
                path=StaticSegment(AppRoute::CommandPaletteMenus)
                view=SettingsDetailLayout
            >
                <Route path=() view=CommandPaletteMenusView />
                <Route path=StaticSegment("new") view=CommandPaletteMenuCreateView />
                <Route path=ParamSegment("cmd_palette_menu_id") view=CommandPaletteMenuView />
            </ParentRoute>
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
    }
    .into_inner()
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
        .get(TERMINAL_QUERY)
        .and_then(|name| HostSession::from_key(&name))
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
