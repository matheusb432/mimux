//! Setting-selected floating terminal arrow-key control.

use leptos::prelude::*;

use super::{
    terminal_keyboard_dpad::TerminalKeyboardDpad,
    terminal_keyboard_joystick::TerminalKeyboardJoystick,
};
use crate::views::terminal::terminal_settings::{
    terminal_settings_model::{TerminalDirectionalControl, TerminalSettings},
    terminal_settings_storage::TerminalSettingsContext,
};

/// Renders only the selected floating terminal directional control.
#[component]
pub fn TerminalKeyboardDirectionalControl() -> impl IntoView {
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let directional_control = Memo::new(move |_| {
        terminal_settings
            .settings
            .with(TerminalSettings::directional_control)
    });

    view! {
        {move || match directional_control.get() {
            TerminalDirectionalControl::Joystick => {
                view! { <TerminalKeyboardJoystick /> }.into_any()
            }
            TerminalDirectionalControl::Dpad => view! { <TerminalKeyboardDpad /> }.into_any(),
            TerminalDirectionalControl::None => ().into_any(),
        }}
    }
}
