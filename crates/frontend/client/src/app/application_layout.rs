use leptos::prelude::*;
use leptos_router::{components::Outlet, hooks::use_location};

use super::application_router::AppRoute;
use crate::shared::ui::TabBarButton;

#[component]
pub(super) fn AppLayout() -> impl IntoView {
    view! {
        <Outlet />
        <TabBar />
    }
}

#[component]
fn TabBar() -> impl IntoView {
    let location = use_location();
    let terminal_active =
        Signal::derive(move || location.pathname.get() == AppRoute::TerminalPicker.path());
    let files_active = Signal::derive(move || location.pathname.get() == AppRoute::Files.path());
    let navigate = leptos_router::hooks::use_navigate();
    let files_navigation = navigate.clone();

    view! {
        <nav class="tabbar fixed bottom-0 left-0 right-0 z-10 flex bg-surface border-t border-line pb-[env(safe-area-inset-bottom,0px)]">
            <TabBarButton
                label="Terminal"
                icon=icondata::LuSquareTerminal
                active=terminal_active
                on_click=Callback::new(move |()| {
                    navigate(
                        AppRoute::TerminalPicker.path(),
                        leptos_router::NavigateOptions::default(),
                    );
                })
            />
            <TabBarButton
                label="Files"
                icon=icondata::LuFolder
                active=files_active
                on_click=Callback::new(move |()| {
                    files_navigation(
                        AppRoute::Files.path(),
                        leptos_router::NavigateOptions::default(),
                    );
                })
            />
        </nav>
    }
}
