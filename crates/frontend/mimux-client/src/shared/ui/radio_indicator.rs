use leptos::prelude::*;

/// Renders a passive radio-style circular indicator.
#[component]
pub fn RadioIndicator(active: Signal<bool>) -> impl IntoView {
    view! {
        <span
            class="relative h-5 w-5 flex-none rounded-full border-2"
            class=("border-accent", move || active.get())
            class=("border-faint", move || !active.get())
        >
            <span
                class="absolute inset-[3px] rounded-full bg-accent"
                class:invisible=move || !active.get()
                aria-hidden="true"
            ></span>
        </span>
    }
}
