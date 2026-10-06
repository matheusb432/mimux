use leptos::prelude::*;

use super::lucide_icon::LucideIcon;

/// Renders a controlled native checkbox with shared row layout and interaction states.
#[component]
pub fn Checkbox(
    children: Children,
    checked: Signal<bool>,
    on_change: Callback<bool>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_label: Option<String>,
) -> impl IntoView {
    view! {
        <label
            class="ui-checkbox-row"
            class:ui-checkbox-row-checked=move || checked.get()
            class:ui-checkbox-row-unchecked=move || !checked.get()
            class:ui-checkbox-row-enabled=move || !disabled.get()
            class:ui-checkbox-row-disabled=move || disabled.get()
        >
            <input
                type="checkbox"
                class="ui-checkbox-input"
                aria-label=aria_label
                prop:checked=move || checked.get()
                prop:disabled=move || disabled.get()
                on:change=move |event| on_change.run(event_target_checked(&event))
            />
            <span class="ui-checkbox-control" aria-hidden="true">
                <span class:ui-checkbox-check-hidden=move || !checked.get()>
                    <LucideIcon icon=icondata::LuCheck size=14 />
                </span>
            </span>
            {children()}
        </label>
    }
}
