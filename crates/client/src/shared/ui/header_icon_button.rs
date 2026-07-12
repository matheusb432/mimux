use leptos::prelude::*;

/// Renders a compact icon-only action for app bars.
#[component]
pub fn HeaderIconButton(
    children: Children,
    on_click: Callback<()>,
    #[prop(into)] aria_label: String,
    #[prop(optional, into)] class: Option<String>,
) -> impl IntoView {
    let class = class.unwrap_or_else(|| {
        "grid place-items-center w-10 h-10 rounded-[9px] bg-transparent border-0 text-dim cursor-pointer hover:text-text hover:bg-surface focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
            .to_string()
    });

    view! {
        <button type="button" class=class aria-label=aria_label on:click=move |_| on_click.run(())>
            {children()}
        </button>
    }
}
