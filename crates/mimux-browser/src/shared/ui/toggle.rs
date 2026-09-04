use leptos::prelude::*;

/// Renders a controlled on/off switch with shared touch, focus, and pending states.
#[component]
pub fn Toggle(
    checked: Signal<bool>,
    on_change: Callback<bool>,
    #[prop(into)] aria_label: String,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            role="switch"
            class="group grid h-touch-target w-14 flex-none place-items-center rounded-full border-0 bg-transparent cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-50"
            data-testid=test_id
            aria-label=aria_label
            aria-checked=move || checked.get().to_string()
            aria-busy=move || aria_busy.get().to_string()
            prop:disabled=move || disabled.get() || aria_busy.get()
            on:click=move |_| on_change.run(!checked.get_untracked())
        >
            <span
                class="relative h-6 w-11 rounded-full border"
                class:border-accent=move || checked.get()
                class:bg-accent=move || checked.get()
                class:border-line=move || !checked.get()
                class:bg-bg=move || !checked.get()
                aria-hidden="true"
            >
                <span
                    class="absolute left-0.5 top-0.5 h-5 w-5 rounded-full bg-text shadow-sm motion-safe:transition-transform motion-reduce:transition-none"
                    class:translate-x-5=move || checked.get()
                ></span>
            </span>
        </button>
    }
}
