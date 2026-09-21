//! Horizontal arrow-key binding for terminal input.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::terminal_controls::TerminalControlOpacityBehavior;
use mimux_ui_contracts::test_ids;

use super::{
    terminal_action_execution::send_input,
    terminal_floating_control_visibility::{
        TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
    },
};
use crate::{
    shared::ui::{arrow_keys::ArrowKeys, cardinal_direction::DirectionalInputLabels},
    views::terminal::{
        terminal_model::terminal_input::{
            TERMINAL_KEY_REPEAT_DELAY_MS, TERMINAL_KEY_REPEAT_INTERVAL_MS, TerminalInput,
            terminal_arrow_key,
        },
        terminal_state::TerminalSessionsContext,
    },
};

/// Connects the floating arrow-key rail to the active terminal.
#[component]
pub fn TerminalArrowKeys(
    #[prop(into)] opacity_behavior: Signal<TerminalControlOpacityBehavior>,
) -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let labels = DirectionalInputLabels::new(
        t_string!(i18n, terminal_controls.arrow_keys),
        t_string!(i18n, terminal_controls.move_up),
        t_string!(i18n, terminal_controls.move_right),
        t_string!(i18n, terminal_controls.move_down),
        t_string!(i18n, terminal_controls.move_left),
    );
    let disabled = Signal::derive(move || !terminal_sessions_ctx.has_active_capabilities());
    let floating_control_interaction = TerminalFloatingControlInteraction::new();

    view! {
        <TerminalFloatingControlSurface
            interaction=floating_control_interaction
            opacity_behavior
            disabled
        >
            <ArrowKeys
                attr:data-testid=test_ids::TERMINAL_ARROW_KEYS.value()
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
    }
}
