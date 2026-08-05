use leptos::prelude::*;

/// Selects the semantic tone of an [`IconButton`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum IconButtonTone {
    /// Uses the standard text and surface colors.
    #[default]
    Neutral,
    /// Uses the application accent for navigation or selection actions.
    Accent,
    /// Uses the danger color for destructive actions.
    Danger,
}

/// Renders a square icon-only action with standard, compact, and danger presentations.
#[component]
pub fn IconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(optional, into)] aria_label: Option<String>,
    #[prop(optional)] compact: bool,
    #[prop(optional)] tone: IconButtonTone,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional, into)] aria_busy: Signal<bool>,
) -> impl IntoView {
    let neutral = tone == IconButtonTone::Neutral;
    let accent = tone == IconButtonTone::Accent;
    let danger = tone == IconButtonTone::Danger;

    view! {
        <button
            type="button"
            class="grid place-items-center w-touch-target h-touch-target border border-line bg-surface cursor-pointer motion-safe:transition-transform focus:outline-none focus-visible:ring-2 active:scale-95 disabled:opacity-35 disabled:cursor-default"
            class:text-text=neutral
            class:text-accent=accent
            class=("hover:bg-surface2", neutral || accent)
            class=("focus-visible:ring-accent", neutral || accent)
            class:text-danger=danger
            class=("hover:border-danger", danger)
            class=("focus-visible:ring-danger", danger)
            class=("[flex:0_0_44px]", !compact)
            class=("rounded-xl", !compact)
            class=("text-lg", !compact)
            class=("rounded-md", compact)
            class=("text-sm", compact)
            data-testid=test_id
            aria-label=aria_label
            prop:disabled=move || disabled.get()
            aria-busy=move || aria_busy.get().to_string()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
