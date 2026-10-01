use leptos::prelude::*;

/// Renders a controlled on/off switch with shared touch, focus, and pending states.
#[component]
pub fn Toggle(
    checked: Signal<bool>,
    on_change: Callback<bool>,
    #[prop(into)] aria_label: String,
    #[prop(optional, into)] id: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            role="switch"
            id=id
            class="group ui-toggle"
            data-testid=test_id
            aria-label=aria_label
            aria-checked=move || checked.get().to_string()
            aria-busy=move || aria_busy.get().to_string()
            prop:disabled=move || disabled.get() || aria_busy.get()
            on:click=move |_| on_change.run(!checked.get_untracked())
        >
            <span class="ui-toggle-track" aria-hidden="true">
                <span class="ui-toggle-thumb"></span>
            </span>
        </button>
    }
}
