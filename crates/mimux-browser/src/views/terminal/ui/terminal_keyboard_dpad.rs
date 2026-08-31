//! D-pad binding for terminal arrow-key input.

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
        dpad::{Dpad, DpadDirection, DpadLabels},
        floating_control::{FloatingControl, FloatingControlPlacement},
    },
    views::terminal::{
        terminal_model::terminal_input::{
            TERMINAL_KEY_REPEAT_DELAY_MS, TERMINAL_KEY_REPEAT_INTERVAL_MS, TerminalInput,
            TerminalKey,
        },
        terminal_state::TerminalSessionsContext,
    },
};

fn terminal_arrow_key(direction: DpadDirection) -> TerminalKey {
    match direction {
        DpadDirection::Up => TerminalKey::Up,
        DpadDirection::Right => TerminalKey::Right,
        DpadDirection::Down => TerminalKey::Down,
        DpadDirection::Left => TerminalKey::Left,
    }
}

/// Connects the floating D-pad to the active terminal's arrow-key input.
#[component]
pub fn TerminalKeyboardDpad() -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let labels = DpadLabels::new(
        t_string!(i18n, terminal_controls.keyboard_dpad),
        t_string!(i18n, terminal_controls.move_up),
        t_string!(i18n, terminal_controls.move_right),
        t_string!(i18n, terminal_controls.move_down),
        t_string!(i18n, terminal_controls.move_left),
    );
    let disabled = Signal::derive(move || !terminal_sessions_ctx.has_active_capabilities());
    let floating_control_interaction = TerminalFloatingControlInteraction::new();

    view! {
        <FloatingControl placement=FloatingControlPlacement::MiddleStartNearEdge>
            <TerminalFloatingControlSurface interaction=floating_control_interaction disabled>
                <Dpad
                    attr:data-testid=test_ids::TERMINAL_KEYBOARD_DPAD.value()
                    attr:style="opacity: 1"
                    labels
                    repeat_delay_ms=TERMINAL_KEY_REPEAT_DELAY_MS
                    repeat_interval_ms=TERMINAL_KEY_REPEAT_INTERVAL_MS
                    disabled
                    on_direction_start=Callback::new(move |()| {
                        let available = terminal_sessions_ctx.has_active_capabilities_untracked();
                        if available {
                            floating_control_interaction.start_interaction();
                        }
                        available
                    })
                    on_direction=Callback::new(move |direction| {
                        send_input(
                            terminal_sessions_ctx,
                            TerminalInput::Key(terminal_arrow_key(direction)),
                        );
                    })
                    on_direction_end=Callback::new(move |()| {
                        floating_control_interaction.finish_interaction();
                    })
                />
            </TerminalFloatingControlSurface>
        </FloatingControl>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpad_directions_select_one_terminal_arrow() {
        let cases = [
            (DpadDirection::Up, TerminalKey::Up),
            (DpadDirection::Right, TerminalKey::Right),
            (DpadDirection::Down, TerminalKey::Down),
            (DpadDirection::Left, TerminalKey::Left),
        ];

        for (direction, expected) in cases {
            assert_eq!(terminal_arrow_key(direction), expected);
        }
    }
}
