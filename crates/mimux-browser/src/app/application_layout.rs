use leptos::prelude::*;
use leptos_router::components::Outlet;

#[component]
pub(super) fn AppLayout() -> impl IntoView {
    view! { <Outlet /> }
}
