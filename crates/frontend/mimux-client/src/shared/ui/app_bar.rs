use leptos::{html, prelude::*};
use mimux_ui_contracts::test_ids;

use super::LucideIcon;

/// Renders a title bar with optional back and trailing actions.
///
/// `node_ref` supports gestures.
#[component]
pub fn AppBar(
    #[prop(into)] title: String,
    #[prop(optional)] title_visually_hidden: bool,
    #[prop(optional)] on_back: Option<Callback<()>>,
    #[prop(optional, into)] back_label: Option<String>,
    #[prop(optional)] node_ref: NodeRef<html::Div>,
    #[prop(optional)] children: Option<Children>,
) -> impl IntoView {
    view! {
        <div
            node_ref=node_ref
            data-testid=test_ids::APP_BAR.value()
            class="flex items-center gap-3 border-b border-line px-3 pb-2 pt-[calc(12px+var(--spacing-safe-area-top))] touch-pan-y select-none"
        >
            {on_back
                .map(|cb| {
                    view! {
                        <button
                            data-testid=test_ids::APP_BAR_NAVIGATION.value()
                            class="-ml-2 grid h-11 w-11 place-items-center rounded-xl border-0 bg-transparent leading-none text-accent cursor-pointer focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                            aria-label=back_label
                            on:click=move |_| cb.run(())
                        >
                            <LucideIcon icon=icondata::LuArrowLeft size=22 />
                        </button>
                    }
                })}
            <span
                data-testid=test_ids::APP_BAR_TITLE.value()
                class:sr-only=title_visually_hidden
                class:flex-1=!title_visually_hidden
                class:min-w-0=!title_visually_hidden
                class:overflow-hidden=!title_visually_hidden
                class:text-ellipsis=!title_visually_hidden
                class:whitespace-nowrap=!title_visually_hidden
                class:text-base=!title_visually_hidden
                class:font-bold=!title_visually_hidden
                class=("tracking-[-0.01em]", !title_visually_hidden)
            >
                {title}
            </span>
            {children.map(|c| c())}
        </div>
    }
}
