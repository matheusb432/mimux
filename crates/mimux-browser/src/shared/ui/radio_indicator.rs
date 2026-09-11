use leptos::prelude::*;

/// Renders a passive radio-style circular indicator.
#[component]
pub fn RadioIndicator(active: Signal<bool>) -> impl IntoView {
    view! {
        <span
            class="ui-radio-indicator"
            class=("border-accent", move || active.get())
            class=("border-faint", move || !active.get())
        >
            <span
                class="ui-radio-indicator-dot"
                class:invisible=move || !active.get()
                aria-hidden="true"
            ></span>
        </span>
    }
}
