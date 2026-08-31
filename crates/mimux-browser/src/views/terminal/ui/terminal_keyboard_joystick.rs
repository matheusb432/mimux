//! Cardinal terminal arrow navigation.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use super::{
    terminal_action_execution::send_input,
    terminal_floating_control_visibility::{
        TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
    },
};
use crate::{
    shared::ui::{
        floating_control::{FloatingControl, FloatingControlPlacement},
        joystick::{Joystick, JoystickAxes, JoystickDirection},
        lucide_icon::LucideIcon,
    },
    views::terminal::{
        terminal_model::terminal_input::{TerminalInput, TerminalKey},
        terminal_state::TerminalSessionsContext,
    },
};

fn terminal_arrow_key(direction: JoystickDirection) -> TerminalKey {
    match direction {
        JoystickDirection::Up => TerminalKey::Up,
        JoystickDirection::Right => TerminalKey::Right,
        JoystickDirection::Down => TerminalKey::Down,
        JoystickDirection::Left => TerminalKey::Left,
    }
}

/// Renders a cardinal-direction terminal keyboard joystick.
#[component]
pub fn TerminalKeyboardJoystick() -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let disabled = Signal::derive(move || !terminal_sessions_ctx.has_active_capabilities());
    let floating_control_interaction = TerminalFloatingControlInteraction::new();

    view! {
        <FloatingControl placement=FloatingControlPlacement::MiddleStart>
            <TerminalFloatingControlSurface interaction=floating_control_interaction disabled>
                <Joystick
                    attr:data-testid=test_ids::TERMINAL_KEYBOARD_JOYSTICK.value()
                    attr:style="opacity: 1"
                    axes=JoystickAxes::HorizontalAndVertical
                    aria_label=t_string!(i18n, terminal_controls.keyboard_joystick).to_owned()
                    disabled
                    initial_tick_on_engage=true
                    on_drive_start=Callback::new(move |()| {
                        let available = terminal_sessions_ctx.has_active_capabilities_untracked();
                        if available {
                            floating_control_interaction.start_interaction();
                        }
                        available
                    })
                    on_drive=Callback::new(move |direction| {
                        send_input(
                            terminal_sessions_ctx,
                            TerminalInput::Key(terminal_arrow_key(direction)),
                        );
                    })
                    on_drive_end=Callback::new(move |()| {
                        floating_control_interaction.finish_interaction();
                    })
                >
                    <LucideIcon icon=icondata::LuKeyboard size=20 />
                </Joystick>
            </TerminalFloatingControlSurface>
        </FloatingControl>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joystick_directions_select_one_terminal_arrow() {
        let cases = [
            (JoystickDirection::Up, TerminalKey::Up),
            (JoystickDirection::Right, TerminalKey::Right),
            (JoystickDirection::Down, TerminalKey::Down),
            (JoystickDirection::Left, TerminalKey::Left),
        ];

        for (direction, expected) in cases {
            assert_eq!(terminal_arrow_key(direction), expected);
        }
    }
}
