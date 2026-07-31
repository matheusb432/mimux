use leptos::{html, prelude::*};

#[component]
pub fn HeaderIconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: String,
    #[prop(optional, into)] class: Option<String>,
    #[prop(optional)] node_ref: NodeRef<html::Button>,
    #[prop(optional, into)] aria_controls: Option<String>,
    #[prop(optional)] aria_expanded: Option<Signal<bool>>,
) -> impl IntoView {
    let class = class.unwrap_or_else(|| {
        "grid place-items-center w-11 h-11 rounded-[11px] bg-transparent border-0 text-dim cursor-pointer transition-[transform,background-color,color] duration-150 hover:text-text hover:bg-surface focus:outline-none focus-visible:ring-2 focus-visible:ring-accent active:scale-[0.96]"
            .to_string()
    });

    view! {
        <button
            node_ref=node_ref
            type="button"
            class=class
            aria-label=aria_label
            aria-controls=aria_controls
            aria-expanded=move || { aria_expanded.map(|expanded| expanded.get().to_string()) }
            on:click=move |_| on_click.run(())
        >
            {children()}
        </button>
    }
}
