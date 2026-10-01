use leptos::prelude::*;
use leptos_router::components::Outlet;

mod manage_profile_tour;
mod profile_appearance_editor;
pub(crate) mod profile_detail;

/// Hosts profile management child routes.
#[component]
pub(crate) fn ProfileSettingsView() -> impl IntoView {
    view! { <Outlet /> }
}
