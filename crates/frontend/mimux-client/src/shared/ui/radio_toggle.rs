use leptos::prelude::*;

use super::radio_indicator::RadioIndicator;

/// Renders a radio-style circular toggle button.
#[component]
pub fn RadioToggle(
    active: Signal<bool>,
    #[prop(into)] aria_label: String,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="grid h-touch-target w-touch-target place-items-center rounded-full border-0 bg-transparent p-0 cursor-pointer motion-safe:transition-transform hover:bg-surface motion-safe:active:scale-95 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            aria-label=aria_label
            aria-pressed=move || active.get().to_string()
            on:click=move |_| on_click.run(())
        >
            <RadioIndicator active=active />
        </button>
    }
}
