use leptos::{html, prelude::*};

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
) -> impl IntoView {
    view! {
        <button
            node_ref=node_ref
            type="button"
            class="grid h-11 w-11 flex-none place-items-center rounded-xl border-0 bg-transparent text-dim cursor-pointer motion-safe:transition-transform hover:bg-surface hover:text-text active:scale-[0.96] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-default disabled:opacity-50"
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
