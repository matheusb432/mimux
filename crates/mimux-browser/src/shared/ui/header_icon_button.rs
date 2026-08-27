use leptos::{html, prelude::*};

/// Selects the semantic color of a [`HeaderIconButton`].
#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub enum HeaderIconButtonTone {
    /// Uses the standard secondary text color.
    #[default]
    Neutral,
    /// Uses the application accent color.
    Accent,
}

/// Renders an accessible icon-only action for a screen or panel header.
///
/// Use `node_ref`, `aria_controls`, and `aria_expanded` when the button controls a popover.
#[component]
pub fn HeaderIconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: String,
    #[prop(optional)] node_ref: NodeRef<html::Button>,
    #[prop(optional, into)] test_id: Option<String>,
    #[prop(optional, into)] aria_controls: Option<String>,
    #[prop(optional)] aria_expanded: Option<Signal<bool>>,
    #[prop(optional, into)] disabled: Signal<bool>,
    #[prop(optional)] tone: HeaderIconButtonTone,
) -> impl IntoView {
    let neutral = tone == HeaderIconButtonTone::Neutral;
    let accent = tone == HeaderIconButtonTone::Accent;

    view! {
        <button
            node_ref=node_ref
            type="button"
            class="grid h-11 w-11 flex-none place-items-center rounded-xl border-0 bg-transparent cursor-pointer motion-safe:transition-transform hover:bg-surface motion-safe:active:scale-95 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-default disabled:opacity-50 disabled:hover:bg-transparent"
            class:text-dim=neutral
            class=("hover:text-text", neutral)
            class=("disabled:hover:text-dim", neutral)
            class:text-accent=accent
            class=("hover:text-accent2", accent)
            class=("disabled:hover:text-accent", accent)
            data-testid=test_id
            aria-label=aria_label
            aria-controls=aria_controls
            aria-expanded=move || { aria_expanded.map(|expanded| expanded.get().to_string()) }
            prop:disabled=move || disabled.get()
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
