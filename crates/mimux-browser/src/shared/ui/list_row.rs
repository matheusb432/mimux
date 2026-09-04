use leptos::prelude::*;

/// Selects the density of a [`ListRow`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ListRowPresentation {
    /// Uses the standard full-page list rhythm.
    #[default]
    Standard,
    /// Uses the compact rhythm of a popover menu.
    CompactMenu,
}

/// Renders a touch-sized row button for file and terminal lists.
#[component]
pub fn ListRow(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional)] presentation: ListRowPresentation,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] aria_pressed: Option<Signal<bool>>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] data_file_name: Option<String>,
    #[prop(optional, into)] data_tab_name: Option<String>,
) -> impl IntoView {
    let standard = presentation == ListRowPresentation::Standard;
    let compact_menu = presentation == ListRowPresentation::CompactMenu;

    view! {
        <button
            type="button"
            class="flex w-full items-center border-0 bg-transparent text-left text-text cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-inset focus-visible:ring-accent disabled:cursor-default disabled:opacity-45 disabled:hover:bg-transparent"
            class=("min-h-14", standard)
            class=("gap-3", standard)
            class=("border-b", standard)
            class=("border-line", standard)
            class=("px-1", standard)
            class=("py-1.5", standard)
            class=("last:border-b-0", standard)
            class=("hover:bg-surface/60", standard)
            class=("min-h-touch-target", compact_menu)
            class=("gap-2.5", compact_menu)
            class=("rounded-xl", compact_menu)
            class=("px-2.5", compact_menu)
            class=("py-2", compact_menu)
            class=("hover:bg-surface", compact_menu)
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
