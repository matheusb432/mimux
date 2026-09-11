use leptos::prelude::*;

/// Groups related toggle options under one accessible label.
#[component]
pub fn ToggleGroup(children: Children, #[prop(into)] aria_label: String) -> impl IntoView {
    view! {
        <div class="ui-toggle-group" role="group" aria-label=aria_label>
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
            class="ui-toggle-option"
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
