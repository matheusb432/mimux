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

impl ListRowPresentation {
    #[inline]
    const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::CompactMenu => "compact",
        }
    }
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
    view! {
        <button
            type="button"
            class="list-row"
            data-presentation=presentation.as_str()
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
