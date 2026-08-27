use leptos::prelude::*;

/// Renders a touch-sized row button for file and terminal lists.
#[component]
pub fn ListRow(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] aria_pressed: Option<Signal<bool>>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] data_file_name: Option<String>,
    #[prop(optional, into)] data_tab_name: Option<String>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="flex min-h-14 w-full items-center gap-3 border-0 border-b border-line bg-transparent px-1 py-1.5 text-left text-text last:border-b-0 cursor-pointer hover:bg-surface/60 focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-default disabled:opacity-45 disabled:hover:bg-transparent"
            data-testid=test_id
            data-file-name=data_file_name
            data-tab-name=data_tab_name
            aria-label=aria_label
            aria-pressed=move || aria_pressed.map(|pressed| pressed.get().to_string())
            prop:disabled=move || disabled.get()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
