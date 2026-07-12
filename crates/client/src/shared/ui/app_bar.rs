use leptos::{html, prelude::*};

/// Top app bar: an optional back button (rendered only when `on_back` is set),
/// a title, and an optional trailing action cluster (`children`). `node_ref`
/// exposes the root `<div>` so a caller can attach gestures (see
/// `terminal::gestures::use_session_swipe`). `shell-bar`/`shell-nav`/
/// `shell-title` are style-free test markers.
#[component]
pub fn AppBar(
    #[prop(into)] title: String,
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
                            class="shell-nav grid place-items-center bg-transparent border-0 cursor-pointer text-accent text-2xl font-light leading-none min-w-8 min-h-8"
                            aria-label=back_label
                            on:click=move |_| cb.run(())
                        >
                            "\u{2039}"
                        </button>
                    }
                })}
            <span class="shell-title flex-1 min-w-0 overflow-hidden text-ellipsis whitespace-nowrap text-base font-bold tracking-[-0.01em]">
                {title}
            </span>
            {children.map(|c| c())}
        </div>
    }
}
