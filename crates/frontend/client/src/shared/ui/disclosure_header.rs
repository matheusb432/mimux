use leptos::prelude::*;

use super::Badge;

/// Renders an expandable header with a label, badge, and chevron.
#[component]
pub fn DisclosureHeader(
    #[prop(into)] label: String,
    badge: Signal<String>,
    trigger_id: Signal<String>,
    content_id: Signal<String>,
    expanded: Signal<bool>,
    on_toggle: Callback<()>,
) -> impl IntoView {
    view! {
        <button
            id=move || trigger_id.get()
            class="group flex-1 flex items-center gap-2.5 min-w-0 text-left bg-transparent border-0 text-inherit [font:inherit] cursor-pointer py-[13px] px-3.5 focus-visible:outline-2 focus-visible:outline-offset-[-2px] focus-visible:outline-accent"
            aria-controls=move || content_id.get()
            aria-expanded=move || expanded.get().to_string()
            on:click=move |_| on_toggle.run(())
        >
            <span class="flex-1 min-w-0 text-[14.5px] font-semibold truncate">{label}</span>
            <Badge>{move || badge.get()}</Badge>
            <span class="flex-none text-faint text-xs transition-transform duration-150 group-aria-expanded:rotate-90 group-aria-expanded:text-accent">
                "\u{203a}"
            </span>
        </button>
    }
}
