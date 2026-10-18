use leptos::prelude::*;

/// Selects the content layout of a [`SelectableTile`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum SelectableTilePresentation {
    /// Centers one icon in a square tile.
    #[default]
    Icon,
    /// Stacks a color swatch and label in a compact tile.
    Color,
    /// Centers a short text option in a touch-sized rectangular tile.
    Text,
}

/// Renders one accessible option in a visual selection grid.
#[component]
pub fn SelectableTile(
    children: Children,
    #[prop(into)] aria_label: String,
    selected: Signal<bool>,
    on_click: Callback<()>,
    #[prop(optional)] presentation: SelectableTilePresentation,
    #[prop(optional, into)] title: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let icon = presentation == SelectableTilePresentation::Icon;
    let color = presentation == SelectableTilePresentation::Color;
    let text = presentation == SelectableTilePresentation::Text;

    view! {
        <SelectableTileElement
            selected
            disabled
            on_click
            aria_label
            title
            test_id
            {..}
            class:ui-selectable-tile-icon=icon
            class:ui-selectable-tile-color=color
            class:ui-selectable-tile-text=text
        >
            {children()}
        </SelectableTileElement>
    }
}

#[component]
fn SelectableTileElement(
    children: Children,
    selected: Signal<bool>,
    disabled: Signal<bool>,
    on_click: Callback<()>,
    aria_label: String,
    title: Option<String>,
    test_id: Option<String>,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class="ui-selectable-tile"
            aria-label=aria_label
            aria-pressed=move || selected.get().to_string()
            disabled=move || disabled.get()
            title=title
            data-testid=test_id
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
