use leptos::prelude::*;

use crate::{
    entities::terminal_actions::{TerminalActionKeybarContent, TerminalActionPresentation},
    shared::ui::lucide_icon::LucideIcon,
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
            <span aria-hidden="true" class="flex max-w-24 min-w-0 items-center gap-1.5 px-1">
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
