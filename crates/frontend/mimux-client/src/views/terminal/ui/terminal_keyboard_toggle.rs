//! Explicit software-keyboard control for the terminal surface.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use crate::{
    shared::ui::{
        floating_control::{FloatingControl, FloatingControlPlacement},
        icon_button::{IconButton, IconButtonShape, IconButtonTone},
        lucide_icon::LucideIcon,
    },
    views::terminal::terminal_state::TerminalSessionsContext,
};

/// Renders the floating control for the workspace keyboard preference.
#[component]
pub fn TerminalKeyboardToggle() -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();

    let keyboard_is_showing = move || terminal_sessions_ctx.input_focused.get();
    let keyboard_pressed = Signal::derive(keyboard_is_showing);
    let keyboard_disabled =
        Signal::derive(move || !terminal_sessions_ctx.has_active_capabilities());

    view! {
        <FloatingControl placement=FloatingControlPlacement::MiddleStart>
            <IconButton
                tone=IconButtonTone::Accent
                shape=IconButtonShape::Circle
                aria_label_signal=Signal::derive(move || {
                    if keyboard_is_showing() {
                        t_string!(i18n, terminal_controls.hide_keyboard).to_owned()
                    } else {
                        t_string!(i18n, terminal_controls.show_keyboard).to_owned()
                    }
                })
                aria_pressed=keyboard_pressed
                disabled=keyboard_disabled
                preserve_focus=true
                subdued=true
                on_click=Callback::new(move |()| {
                    if keyboard_is_showing() {
                        terminal_sessions_ctx.hide_keyboard();
                    } else {
                        terminal_sessions_ctx.show_keyboard();
                    }
                })
            >
                {move || {
                    let icon = if keyboard_is_showing() {
                        icondata::LuKeyboardOff
                    } else {
                        icondata::LuKeyboard
                    };
                    view! { <LucideIcon icon size=19 /> }
                }}
            </IconButton>
        </FloatingControl>
    }
}
