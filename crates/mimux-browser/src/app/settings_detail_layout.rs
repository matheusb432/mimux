use leptos::prelude::*;
use leptos_router::components::Outlet;

use crate::shared::ui::{
    app_bar::{AppBar, RoutedAppBarController},
    screen::Screen,
};

/// Keeps settings-detail navigation chrome mounted while nested route content changes.
#[component]
pub(super) fn SettingsDetailLayout() -> impl IntoView {
    let app_bar = RoutedAppBarController::provide();
    // Preserve an open tour when other header fields change.
    let guide = Memo::new(move |_| app_bar.guide());

    view! {
        <Screen>
            <AppBar
                title=app_bar.title()
                guide
                on_back=app_bar.on_back()
                back_label=app_bar.back_label()
            >
                {move || app_bar.action()}
            </AppBar>
            <Outlet />
        </Screen>
    }
}
