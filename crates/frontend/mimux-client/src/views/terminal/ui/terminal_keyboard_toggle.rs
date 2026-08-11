//! Explicit software-keyboard control for the terminal surface.

use leptos::prelude::*;

use super::super::TerminalSessionState;
use crate::{shared::ui::LucideIcon, views::terminal::TerminalSessionsContext};

/// Renders the floating control for the workspace keyboard preference.
#[component]
pub fn TerminalKeyboardToggle() -> impl IntoView {
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let terminal_session_state = expect_context::<TerminalSessionState>();

    let keyboard_is_showing = move || terminal_session_state.input_focused.get();

    view! {
        <button
            type="button"
            class="fixed left-[calc(0.5rem+var(--spacing-safe-area-left))] top-[40%] -translate-y-1/2 z-(--z-floating-control) grid h-11 w-11 touch-manipulation place-items-center rounded-full border-line bg-surface text-accent cursor-pointer transition-opacity duration-150 hover:text-accent2 focus:outline-none focus-visible:ring-2 focus-visible:ring-accent disabled:cursor-default disabled:opacity-30"
            class:opacity-90=move || !keyboard_is_showing()
            class:opacity-50=move || keyboard_is_showing()
            aria-label=move || {
                if keyboard_is_showing() { "Hide keyboard" } else { "Show keyboard" }
            }
            aria-pressed=move || keyboard_is_showing().to_string()
            disabled=move || !terminal_sessions_ctx.has_active_capabilities()
            on:mousedown=|event| event.prevent_default()
            on:click=move |_| {
                if keyboard_is_showing() {
                    terminal_sessions_ctx.hide_keyboard();
                } else {
                    terminal_sessions_ctx.show_keyboard();
                }
            }
        >
            {move || {
                let icon = if keyboard_is_showing() {
                    icondata::LuKeyboardOff
                } else {
                    icondata::LuKeyboard
                };
                view! { <LucideIcon icon size=19 /> }
            }}
        </button>
    }
}
