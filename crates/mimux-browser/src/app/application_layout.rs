use leptos::prelude::*;
use leptos_i18n::t_string;
use leptos_router::{components::Outlet, hooks::use_location};
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{
    application_router::AppRoute,
    files_route_view::{FilesRouteHistory, is_files_path},
};
use crate::shared::ui::tab_bar_button::TabBarButton;

#[component]
pub(super) fn AppLayout() -> impl IntoView {
    view! {
        <Outlet />
        <TabBar />
    }
}

#[component]
fn TabBar() -> impl IntoView {
    let i18n = use_i18n();
    let location = use_location();
    let terminal_active =
        Signal::derive(move || location.pathname.get() == AppRoute::TerminalPicker.path());
    let files_active = Signal::derive(move || is_files_path(&location.pathname.get()));
    let navigate = crate::shared::unsaved_changes::use_guarded_navigate();
    let files_navigation = navigate.clone();
    let files_history = expect_context::<FilesRouteHistory>();

    view! {
        <nav data-testid=test_ids::APPLICATION_TAB_BAR.value() class="application-tab-bar">
            <TabBarButton
                label=Signal::derive(move || t_string!(i18n, navigation.terminal).to_owned())
                badge=move || {
                    view! {
                        <crate::views::terminal::ui::terminal_tab_status::TerminalNoticeBadge />
                    }
                }
                icon=icondata::LuSquareTerminal
                active=terminal_active
                test_id=test_ids::TERMINAL_TAB_BUTTON.value()
                on_click=Callback::new(move |()| {
                    navigate(
                        AppRoute::TerminalPicker.path(),
                        leptos_router::NavigateOptions::default(),
                    );
                })
            />
            <TabBarButton
                label=Signal::derive(move || t_string!(i18n, navigation.files).to_owned())
                icon=icondata::LuFolder
                active=files_active
                test_id=test_ids::FILES_TAB_BUTTON.value()
                on_click=Callback::new(move |()| {
                    files_navigation(
                        &files_history.0.get_untracked(),
                        leptos_router::NavigateOptions::default(),
                    );
                })
            />
        </nav>
    }
}
