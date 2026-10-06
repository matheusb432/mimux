use leptos::prelude::*;

/// Renders a passive radio-style circular indicator.
#[component]
pub fn RadioIndicator(active: Signal<bool>) -> impl IntoView {
    view! {
        <span
            class="ui-radio-indicator"
            class=("ui-radio-indicator-active", move || active.get())
            class=("ui-radio-indicator-idle", move || !active.get())
        >
            <span
                class="ui-radio-indicator-dot"
                class:ui-radio-indicator-dot-hidden=move || !active.get()
                aria-hidden="true"
            ></span>
        </span>
    }
}
