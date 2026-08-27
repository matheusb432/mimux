use leptos::prelude::*;

/// Renders a controlled native browser color input with shared focus and disabled states.
#[component]
pub fn ColorInput(
    #[prop(into)] value: Signal<String>,
    #[prop(into)] aria_label: String,
    on_input: Callback<String>,
    #[prop(optional, into)] id: Option<String>,
    #[prop(optional, into)] name: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <input
            id=id
            name=name
            data-testid=test_id
            type="color"
            class="block min-h-touch-target w-full min-w-16 cursor-pointer rounded-lg border border-line bg-surface p-1 outline-none focus:border-accent focus-visible:ring-2 focus-visible:ring-accent/25 disabled:cursor-default disabled:opacity-60"
            aria-label=aria_label
            prop:disabled=move || disabled.get()
            prop:value=move || value.get()
            on:input=move |event| on_input.run(event_target_value(&event))
        />
    }
}
