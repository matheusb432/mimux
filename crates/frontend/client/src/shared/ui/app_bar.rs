use leptos::{html, prelude::*};

use super::LucideIcon;

/// Renders a title bar with optional back and trailing actions.
///
/// `node_ref` supports gestures; `shell-*` classes are stable browser-test selectors.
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
            class="shell-bar flex items-center gap-[11px] pt-[calc(11px+env(safe-area-inset-top,0px))] px-3.5 pb-[9px] border-b border-line touch-pan-y select-none"
        >
            {on_back
                .map(|cb| {
                    view! {
                        <button
                            class="shell-nav grid place-items-center bg-transparent border-0 cursor-pointer text-accent leading-none w-11 h-11 -ml-2 rounded-[11px] focus:outline-none focus-visible:ring-2 focus-visible:ring-accent"
                            aria-label=back_label
                            on:click=move |_| cb.run(())
                        >
                            <LucideIcon icon=icondata::LuArrowLeft size=22 />
                        </button>
                    }
                })}
            <span class=if title_visually_hidden {
                "shell-title sr-only"
            } else {
                "shell-title flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-base font-bold tracking-[-0.01em]"
            }>{title}</span>
            {children.map(|c| c())}
        </div>
    }
}
