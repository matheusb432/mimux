use leptos::prelude::*;

use super::IconButton;

/// Renders a labeled item with move and remove controls.
#[component]
pub fn ReorderableItem(
    #[prop(into)] label: String,
    can_move_up: Signal<bool>,
    can_move_down: Signal<bool>,
    #[prop(into)] move_up_aria_label: String,
    #[prop(into)] move_down_aria_label: String,
    #[prop(into)] remove_aria_label: String,
    on_move_up: Callback<()>,
    on_move_down: Callback<()>,
    on_remove: Callback<()>,
) -> impl IntoView {
    view! {
        <div class="flex items-center gap-1.5 rounded-lg border border-line bg-bg py-1.5 pl-2.5 pr-1.5">
            <span class="flex-1 min-w-0 text-[12px] font-semibold text-dim truncate">{label}</span>
            <IconButton
                compact=true
                disabled=Signal::derive(move || !can_move_up.get())
                aria_label=move_up_aria_label
                on_click=on_move_up
            >
                "↑"
            </IconButton>
            <IconButton
                compact=true
                disabled=Signal::derive(move || !can_move_down.get())
                aria_label=move_down_aria_label
                on_click=on_move_down
            >
                "↓"
            </IconButton>
            <IconButton compact=true danger=true aria_label=remove_aria_label on_click=on_remove>
                "×"
            </IconButton>
        </div>
    }
}
