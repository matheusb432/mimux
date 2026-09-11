use leptos::prelude::*;

use crate::{
    shared::ui::lucide_icon::LucideIcon,
    views::terminal::terminal_actions::{TerminalActionKeybarContent, TerminalActionPresentation},
};

#[component]
pub(crate) fn TerminalActionKeycapContent(
    presentation: TerminalActionPresentation,
) -> impl IntoView {
    match presentation.keybar_content {
        TerminalActionKeybarContent::CompactLabel(label) => {
            view! { <span aria-hidden="true">{label}</span> }.into_any()
        }
        TerminalActionKeybarContent::IconAndLabel => view! {
            <span aria-hidden="true" class="terminal-action-keycap-content">
                <LucideIcon icon=presentation.icon color=presentation.color size=14 />
                <span class="truncate">{presentation.label}</span>
            </span>
        }
        .into_any(),
        TerminalActionKeybarContent::IconOnly => view! {
            <span aria-hidden="true" class="flex items-center justify-center px-1">
                <LucideIcon icon=presentation.icon color=presentation.color size=14 />
            </span>
        }
        .into_any(),
    }
}
