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
            class="flex min-h-touch-target w-full items-center gap-3 rounded-lg border px-3 py-2.5 text-left"
            class:border-accent=move || checked.get()
            class=("bg-accent/10", move || checked.get())
            class:border-line=move || !checked.get()
            class:bg-surface=move || !checked.get()
            class:cursor-pointer=move || !disabled.get()
            class:cursor-not-allowed=move || disabled.get()
            class:opacity-50=move || disabled.get()
        >
            <input
                type="checkbox"
                class="peer sr-only"
                aria-label=aria_label
                prop:checked=move || checked.get()
                prop:disabled=move || disabled.get()
                on:change=move |event| on_change.run(event_target_checked(&event))
            />
            <span
                class="grid h-5 w-5 flex-none place-items-center rounded-md border-2 peer-focus-visible:ring-2 peer-focus-visible:ring-accent peer-focus-visible:ring-offset-2 peer-focus-visible:ring-offset-surface"
                class:border-accent=move || checked.get()
                class:bg-accent=move || checked.get()
                class:text-bg2=move || checked.get()
                class:border-faint=move || !checked.get()
                class:bg-transparent=move || !checked.get()
                aria-hidden="true"
            >
                <span class:invisible=move || !checked.get()>
                    <LucideIcon icon=icondata::LuCheck size=14 />
                </span>
            </span>
            {children()}
        </label>
    }
}
