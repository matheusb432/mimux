use leptos::prelude::*;
use leptos_router::components::Outlet;

mod profile_detail;
mod profile_helpers;
mod profile_overview;
mod project_appearance;

pub(crate) use profile_detail::ProfileDetailView;
pub(crate) use profile_overview::ProfileOverview;

/// Hosts the profile overview and profile detail child routes.
#[component]
pub fn ProfileSettingsView() -> impl IntoView {
    view! { <Outlet /> }
}
