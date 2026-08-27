use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

/// Renders compact uppercase text with the shared overline typography.
#[component]
pub fn Overline(children: Children) -> impl IntoView {
    view! { <span class="text-xs font-bold uppercase tracking-overline text-faint">{children()}</span> }
}

/// Renders an overline label.
#[component]
pub fn Eyebrow(children: Children) -> impl IntoView {
    view! {
        <div data-testid=test_ids::EYEBROW.value() class="mx-1 mb-2 mt-2">
            <Overline>{children()}</Overline>
        </div>
    }
}
