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
                type="radio"
                name=name
                value=value
                class="peer sr-only"
                aria-label=aria_label
                prop:checked=move || checked.get()
                prop:disabled=move || disabled.get()
                on:change=move |event| {
                    if event_target_checked(&event) {
                        on_change.run(());
                    }
                }
            />
            <span
                class="grid h-5 w-5 flex-none place-items-center rounded-full border-2 peer-focus-visible:ring-2 peer-focus-visible:ring-accent peer-focus-visible:ring-offset-2 peer-focus-visible:ring-offset-surface"
                class:border-accent=move || checked.get()
                class:border-faint=move || !checked.get()
                aria-hidden="true"
            >
                <span
                    class="h-2.5 w-2.5 rounded-full bg-accent"
                    class:invisible=move || !checked.get()
                ></span>
            </span>
            {children()}
        </label>
    }
}
