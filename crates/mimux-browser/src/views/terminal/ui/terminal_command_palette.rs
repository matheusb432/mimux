//! Terminal command palette rendered through the shared radial-menu atom.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::radial_menu::{RadialMenu, RadialMenuLabels, use_radial_menu::RadialMenuState},
    views::terminal::{
        cmd_pallete::use_cmd_palette_actions_menu, terminal_actions::TerminalActionHandlers,
    },
};

const TERMINAL_COMMAND_PALETTE_ACTIONS_ID: &str = "terminal-command-palette-actions";

#[derive(Clone, Copy)]
struct TerminalCommandPaletteContext(RadialMenuState);

pub(in crate::views::terminal) fn provide_terminal_command_palette() {
    let state = use_cmd_palette_actions_menu(expect_context::<TerminalActionHandlers>());
    provide_context(TerminalCommandPaletteContext(state));
}

#[component]
pub fn TerminalCommandPalette() -> impl IntoView {
    let i18n = use_i18n();
    let state = expect_context::<TerminalCommandPaletteContext>().0;

    view! {
        <RadialMenu
            state
            labels=RadialMenuLabels {
                actions: t_string!(i18n, terminal_palette.actions).to_owned(),
                open: t_string!(i18n, terminal_palette.open).to_owned(),
                close: t_string!(i18n, terminal_palette.close).to_owned(),
                back: t_string!(i18n, terminal_palette.back).to_owned(),
                trigger: t_string!(i18n, terminal_palette.trigger).to_owned(),
            }
            actions_id=TERMINAL_COMMAND_PALETTE_ACTIONS_ID
            test_id=test_ids::TERMINAL_COMMAND_PALETTE.value()
        />
    }
}
