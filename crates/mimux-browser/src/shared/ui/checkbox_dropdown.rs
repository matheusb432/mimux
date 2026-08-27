use leptos::prelude::*;

use super::{disclosure::use_disclosure_with_initial, lucide_icon::LucideIcon};

/// Renders an inline disclosure for a group of checkbox choices.
#[component]
pub fn CheckboxDropdown(
    children: ChildrenFn,
    #[prop(into)] label: String,
    selection_summary: Signal<String>,
    #[prop(optional)] open_initial: bool,
    #[prop(optional, into)] disabled: Signal<bool>,
) -> impl IntoView {
    let disclosure = use_disclosure_with_initial(open_initial);
    Effect::new(move |_| {
        if disabled.get() {
            disclosure.close();
        }
    });

    view! {
        <div
            node_ref=disclosure.container_ref()
            class="relative min-w-0"
            on:keydown=move |event| disclosure.close_on_escape(&event)
        >
            <button
                node_ref=disclosure.trigger_ref()
                type="button"
                class="flex min-h-touch-target w-full items-center gap-3 rounded-xl border border-line bg-surface px-3 py-2 text-left text-text cursor-pointer hover:bg-surface2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-not-allowed disabled:opacity-50"
                class:border-accent=move || disclosure.is_open()
                aria-expanded=move || disclosure.is_open().to_string()
                prop:disabled=move || disabled.get()
                on:click=move |_| disclosure.toggle()
            >
                <span class="min-w-0 flex-1">
                    <span class="block truncate text-sm font-semibold">{label}</span>
                    <span class="mt-0.5 block truncate text-caption text-dim">
                        {move || selection_summary.get()}
                    </span>
                </span>
                <span
                    class="flex-none text-faint motion-safe:transition-transform"
                    class:rotate-180=move || disclosure.is_open()
                    aria-hidden="true"
                >
                    <LucideIcon icon=icondata::LuChevronDown size=17 />
                </span>
            </button>
            <Show when=move || {
                disclosure.is_open() && !disabled.get()
            }>
                {
                    let children = children.clone();
                    move || {
                        view! {
                            <div class="mt-1.5 max-h-72 overflow-auto rounded-xl border border-line bg-surface shadow-popover">
                                {children()}
                            </div>
                        }
                    }
                }
            </Show>
        </div>
    }
}
