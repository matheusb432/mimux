use leptos::prelude::*;
use leptos_router::components::Outlet;

pub(crate) mod profile_detail;
mod profile_helpers;
pub(crate) mod profile_overview;
mod project_appearance;

/// Hosts the profile overview and profile detail child routes.
#[component]
pub(crate) fn ProfileSettingsView() -> impl IntoView {
    view! { <Outlet /> }
}
