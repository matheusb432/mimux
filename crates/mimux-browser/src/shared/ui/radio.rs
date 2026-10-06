use leptos::prelude::*;

/// Renders a controlled native radio input with shared row presentation.
#[component]
pub fn Radio(
    children: Children,
    #[prop(into)] name: String,
    #[prop(into)] value: String,
    checked: Signal<bool>,
    on_change: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_label: Option<String>,
) -> impl IntoView {
    view! {
        <label
            class="ui-radio-row"
            class:ui-radio-row-checked=move || checked.get()
            class:ui-radio-row-unchecked=move || !checked.get()
            class:ui-radio-row-enabled=move || !disabled.get()
            class:ui-radio-row-disabled=move || disabled.get()
        >
            <input
                type="radio"
                name=name
                value=value
                class="ui-radio-input"
                aria-label=aria_label
                prop:checked=move || checked.get()
                prop:disabled=move || disabled.get()
                on:change=move |event| {
                    if event_target_checked(&event) {
                        on_change.run(());
                    }
                }
            />
            <span class="ui-radio-control" aria-hidden="true">
                <span class="ui-radio-dot" class:ui-radio-dot-hidden=move || !checked.get()></span>
            </span>
            {children()}
        </label>
    }
}
