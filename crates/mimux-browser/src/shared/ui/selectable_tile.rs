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
) -> impl IntoView {
    let icon = presentation == SelectableTilePresentation::Icon;
    let color = presentation == SelectableTilePresentation::Color;
    let text = presentation == SelectableTilePresentation::Text;

    view! {
        <SelectableTileElement
            selected
            on_click
            aria_label
            title
            test_id
            icon
            text
            {..}
            class:group=icon
            class:grid=icon
            class:aspect-square=icon
            class:min-h-touch-target=icon || text
            class:place-items-center=icon
            class=("motion-safe:transition-transform", icon)
            class=("motion-safe:hover:-translate-y-0.5", icon)
            class=("hover:bg-surface2", icon)
            class:flex=color || text
            class:min-h-12=color
            class:flex-col=color
            class:items-center=color || text
            class:justify-center=color || text
            class:gap-1=color
            class:px-3=text
            class:text-sm=text
            class:font-semibold=text
        >
            {children()}
        </SelectableTileElement>
    }
}

#[component]
fn SelectableTileElement(
    children: Children,
    selected: Signal<bool>,
    on_click: Callback<()>,
    aria_label: String,
    title: Option<String>,
    test_id: Option<String>,
    icon: bool,
    text: bool,
) -> impl IntoView {
    let color = !icon && !text;
    view! {
        <button
            type="button"
            class="rounded-xl border cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            class:border-accent=move || selected.get()
            class=("bg-accent/15", move || icon && selected.get())
            class:text-accent=move || (icon || text) && selected.get()
            class=("bg-accent/10", move || !icon && selected.get())
            class:border-line=move || !selected.get()
            class:bg-surface=move || !selected.get()
            class:text-dim=move || color || !selected.get()
            aria-label=aria_label
            aria-pressed=move || selected.get().to_string()
            title=title
            data-testid=test_id
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
