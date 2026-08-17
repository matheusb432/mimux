use leptos::prelude::*;

/// Selects the layout of a [`ToggleGroup`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ToggleGroupPresentation {
    /// Groups compact options on one bordered surface.
    #[default]
    Segmented,
    /// Presents scrollable category chips.
    Scrollable,
}

/// Selects the shape and density of a [`ToggleOption`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum ToggleOptionPresentation {
    /// Fits inside a segmented group.
    #[default]
    Segmented,
    /// Uses a touch-sized pill for scrollable categories.
    Chip,
}

/// Groups related toggle options under one accessible label.
#[component]
pub fn ToggleGroup(
    children: Children,
    #[prop(into)] aria_label: String,
    #[prop(optional)] presentation: ToggleGroupPresentation,
) -> impl IntoView {
    let segmented = presentation == ToggleGroupPresentation::Segmented;
    let scrollable = presentation == ToggleGroupPresentation::Scrollable;

    view! {
        <div
            class="flex"
            class:ml-auto=segmented
            class:flex-none=segmented
            class=("gap-0.5", segmented)
            class:rounded-lg=segmented
            class:border=segmented
            class:border-line=segmented
            class:bg-bg=segmented
            class=("p-0.5", segmented)
            class=("gap-1.5", scrollable)
            class:overflow-x-auto=scrollable
            class:pb-1=scrollable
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
    #[prop(optional)] presentation: ToggleOptionPresentation,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional, into)] test_id: Option<String>,
) -> impl IntoView {
    let segmented = presentation == ToggleOptionPresentation::Segmented;
    let chip = presentation == ToggleOptionPresentation::Chip;

    view! {
        <ToggleOptionElement
            selected
            on_click
            aria_label
            test_id
            segmented
            chip
            {..}
            class="border font-semibold cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            class:rounded-md=segmented
            class:px-2=segmented
            class=("py-1.5", segmented)
            class:text-caption=segmented
            class=("motion-safe:transition-transform", segmented)
            class=("motion-safe:active:scale-95", segmented)
            class:min-h-touch-target=chip
            class:shrink-0=chip
            class:rounded-full=chip
            class:px-3=chip
            class:text-xs=chip
            class=("hover:bg-surface2", chip)
        >
            {children()}
        </ToggleOptionElement>
    }
}

#[component]
fn ToggleOptionElement(
    children: Children,
    selected: Signal<bool>,
    on_click: Callback<()>,
    aria_label: Option<String>,
    test_id: Option<String>,
    segmented: bool,
    chip: bool,
) -> impl IntoView {
    view! {
        <button
            type="button"
            class:border-accent=move || selected.get()
            class=("bg-accent/15", move || selected.get())
            class:text-accent=move || selected.get()
            class:border-transparent=move || segmented && !selected.get()
            class:bg-transparent=move || segmented && !selected.get()
            class:border-line=move || chip && !selected.get()
            class:bg-surface=move || chip && !selected.get()
            class:text-dim=move || !selected.get()
            data-testid=test_id
            aria-label=aria_label
            aria-pressed=move || selected.get().to_string()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
