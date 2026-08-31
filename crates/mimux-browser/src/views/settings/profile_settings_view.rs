use leptos::prelude::*;
use leptos_router::components::Outlet;

pub(crate) mod profile_command_palette_view;
pub(crate) mod profile_detail;
mod profile_helpers;
pub(crate) mod profile_keybar_view;
pub(crate) mod profile_overview;

/// Hosts the profile overview and profile detail child routes.
#[component]
pub(crate) fn ProfileSettingsView() -> impl IntoView {
    view! { <Outlet /> }
}
