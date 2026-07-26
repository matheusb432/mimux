use leptos::prelude::*;

use super::radio_indicator::radio_class;

/// Renders a radio-style circular toggle button.
#[component]
pub fn RadioToggle(
    active: Signal<bool>,
    #[prop(into)] aria_label: String,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            class=move || radio_class(active.get())
            aria-label=aria_label
            aria-pressed=move || active.get().to_string()
            on:click=move |_| on_click.run(())
        ></button>
    }
}
