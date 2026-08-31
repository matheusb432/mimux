use leptos::prelude::*;

/// Groups related toggle options under one accessible label.
#[component]
pub fn ToggleGroup(children: Children, #[prop(into)] aria_label: String) -> impl IntoView {
    view! {
        <div
            class="ml-auto flex flex-none gap-0.5 rounded-lg border border-line bg-bg p-0.5"
            role="group"
            aria-label=aria_label
        >
            {children()}
        </div>
    }
}

/// Renders one selected or unselected option in a [`ToggleGroup`].
#[component]
pub fn ToggleOption(
    children: Children,
    selected: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="cursor-pointer rounded-md border px-2 py-1.5 text-caption font-semibold motion-safe:transition-transform motion-safe:active:scale-95 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-50"
            class:border-accent=move || selected.get()
            class=("bg-accent/15", move || selected.get())
            class:text-accent=move || selected.get()
            class:border-transparent=move || !selected.get()
            class:bg-transparent=move || !selected.get()
            class:text-dim=move || !selected.get()
            data-testid=test_id
            aria-label=aria_label
            aria-pressed=move || selected.get().to_string()
            prop:disabled=move || disabled.get()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
