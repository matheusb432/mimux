//! Terminal binding for the vertical scroll joystick.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::terminal_controls::TerminalControlOpacityBehavior;
use mimux_ui_contracts::test_ids;
use send_wrapper::SendWrapper;

use super::{
    super::terminal_state::{TerminalSessionsContext, TerminalWheelGesture},
    terminal_floating_control_visibility::{
        TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
    },
};
use crate::shared::ui::{
    cardinal_direction::CardinalDirection,
    joystick::{Joystick, JoystickAxes},
    lucide_icon::LucideIcon,
};

fn drive_active_wheel(wheel_gesture: &SendWrapper<Option<TerminalWheelGesture>>, ticks: i32) {
    if let Some(wheel_gesture) = wheel_gesture.as_ref() {
        wheel_gesture(ticks);
    }
}

/// Connects the vertical joystick to the active terminal's wheel gesture.
#[component]
pub fn TerminalScrollJoystick(
    #[prop(into)] opacity_behavior: Signal<TerminalControlOpacityBehavior>,
) -> impl IntoView {
    let i18n = use_i18n();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let disabled = Signal::derive(move || !terminal_sessions_ctx.has_active_capabilities());
    let floating_control_interaction = TerminalFloatingControlInteraction::new();
    let active_wheel_gesture = RwSignal::new(SendWrapper::new(None::<TerminalWheelGesture>));
    let on_drive_start = Callback::new(move |()| {
        let wheel_gesture = terminal_sessions_ctx
            .map_active_capabilities_untracked(|capabilities| (capabilities.begin_wheel_gesture)());
        let scrolling_available = wheel_gesture.is_some();
        active_wheel_gesture.set(SendWrapper::new(wheel_gesture));
        if scrolling_available {
            floating_control_interaction.start_interaction();
        }
        scrolling_available
    });
    let on_drive = Callback::new(move |direction| {
        let ticks = match direction {
            CardinalDirection::Up => -1,
            CardinalDirection::Down => 1,
            _ => return,
        };
        active_wheel_gesture.with_untracked(|wheel_gesture| {
            drive_active_wheel(wheel_gesture, ticks);
        });
    });
    let on_drive_end = Callback::new(move |()| {
        active_wheel_gesture.set(SendWrapper::new(None));
        floating_control_interaction.finish_interaction();
    });

    view! {
        <TerminalFloatingControlSurface
            interaction=floating_control_interaction
            opacity_behavior
            disabled
        >
            <Joystick
                attr:data-testid=test_ids::TERMINAL_SCROLL_JOYSTICK.value()
                attr:style="opacity: 1"
                axes=JoystickAxes::Vertical
                aria_label=t_string!(i18n, terminal_controls.scroll_joystick).to_owned()
                disabled
                on_drive_start
                on_drive
                on_drive_end
            >
                <LucideIcon icon=icondata::LuChevronsUpDown size=20 />
            </Joystick>
        </TerminalFloatingControlSurface>
    }
}
