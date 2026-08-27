use leptos::prelude::*;
use leptos_router::components::Outlet;

mod project_appearance;
pub(crate) mod project_create_view;
pub(crate) mod project_detail_view;
mod project_form;
pub(crate) mod project_overview;

/// Hosts the project overview, creation, and detail routes.
#[component]
pub(crate) fn ProjectSettingsView() -> impl IntoView {
    view! { <Outlet /> }
}
