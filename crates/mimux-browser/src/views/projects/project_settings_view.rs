use leptos::prelude::*;
use leptos_router::components::Outlet;

mod project_appearance;
mod project_create_tour;
pub(crate) mod project_create_view;
pub(crate) mod project_detail_tour;
pub(crate) mod project_detail_view;
mod project_form;
pub(crate) mod project_overview;
mod project_overview_tour;
mod project_update_confirmation;

/// Hosts the project overview, creation, and detail routes.
#[component]
pub(crate) fn ProjectSettingsView() -> impl IntoView {
    view! { <Outlet /> }
}
