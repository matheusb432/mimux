use leptos::prelude::*;

use super::lucide_icon::LucideIcon;

/// Keeps the star's geometry fixed while its selected state changes.
#[component]
pub fn StarIndicator(
    #[prop(into)] selected: Signal<bool>,
    #[prop(default = 18)] size: u8,
) -> impl IntoView {
    view! {
        <span
            class="ui-star-indicator"
            data-selected=move || selected.get().to_string()
            aria-hidden="true"
        >
            <LucideIcon icon=icondata::LuStar size />
        </span>
    }
}
