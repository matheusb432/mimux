use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::terminal_controls::TerminalControlOpacityBehavior;

use super::terminal_floating_control_visibility::{
    TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
};
use crate::{
    shared::ui::{
        cardinal_direction::CardinalDirection,
        joystick::{Joystick, JoystickAxes},
        lucide_icon::LucideIcon,
    },
    views::terminal::{
        terminal_model::terminal_tabs::TerminalTabDirection,
        terminal_navigation::TerminalNavigation,
    },
};

#[component]
pub(in crate::views::terminal) fn TerminalNavigationJoystick(
    #[prop(into)] opacity_behavior: Signal<TerminalControlOpacityBehavior>,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = expect_context::<TerminalNavigation>();
    let disabled = Signal::derive(move || {
        navigation.target(TerminalTabDirection::Previous).is_none()
            && navigation.target(TerminalTabDirection::Next).is_none()
    });
    let interaction = TerminalFloatingControlInteraction::new();
    let label = t_string!(i18n, floating_controls.session_navigation);

    view! {
        <TerminalFloatingControlSurface interaction opacity_behavior disabled>
            <Joystick
                axes=JoystickAxes::Horizontal
                aria_label=label
                disabled
                initial_tick_on_engage=true
                ticks_per_second_maximum=3.0
                on_drive_start=Callback::new(move |()| {
                    interaction.start_interaction();
                    true
                })
                on_drive=Callback::new(move |direction| {
                    let direction = match direction {
                        CardinalDirection::Left => TerminalTabDirection::Previous,
                        CardinalDirection::Right => TerminalTabDirection::Next,
                        CardinalDirection::Up | CardinalDirection::Down => return,
                    };
                    navigation.navigate(direction);
                })
                on_drive_end=Callback::new(move |()| interaction.finish_interaction())
            >
                <LucideIcon icon=icondata::LuPanelTop size=20 />
            </Joystick>
        </TerminalFloatingControlSurface>
    }
}
