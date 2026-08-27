use leptos::prelude::*;

use super::lucide_icon::LucideIcon;

/// Renders the trailing disclosure chevron used by navigable rows.
#[component]
pub fn Chevron() -> impl IntoView {
    view! {
        <span class="shrink-0 text-faint" aria-hidden="true">
            <LucideIcon icon=icondata::LuChevronRight size=18 />
        </span>
    }
}
