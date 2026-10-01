//! Terminal command palette rendered through the shared radial-menu atom.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::terminal_controls::TerminalControlOpacityBehavior;
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::radial_menu::{RadialMenu, RadialMenuLabels, use_radial_menu::RadialMenuState},
    views::terminal::{
        cmd_pallete::use_terminal_actions_menu,
        terminal_actions::TerminalActionHandlers,
        ui::terminal_floating_control_visibility::{
            TerminalFloatingControlInteraction, TerminalFloatingControlSurface,
        },
    },
};

const TERMINAL_COMMAND_PALETTE_ACTIONS_ID: &str = "terminal-command-palette-actions";

#[derive(Clone, Copy)]
struct TerminalCommandPaletteContext(RadialMenuState);

pub(in crate::views::terminal) fn provide_terminal_command_palette() {
    let state = use_terminal_actions_menu(expect_context::<TerminalActionHandlers>());
    provide_context(TerminalCommandPaletteContext(state));
}

#[component]
pub fn TerminalCommandPalette(
    #[prop(into)] opacity_behavior: Signal<TerminalControlOpacityBehavior>,
) -> impl IntoView {
    let i18n = use_i18n();
    let state = expect_context::<TerminalCommandPaletteContext>().0;
    let interaction = TerminalFloatingControlInteraction::new();
    let disabled = Signal::derive(move || !state.has_items());
    view! {
        <TerminalFloatingControlSurface interaction opacity_behavior disabled>
            <button
                type="button"
                class="controls-control"
                data-testid=test_ids::TERMINAL_COMMAND_PALETTE.value()
                data-tour=crate::views::terminal::workspace_tour::COMMAND_PALETTE_ANCHOR.value()
                aria-label=t_string!(i18n,terminal_palette.open)
                aria-haspopup="dialog"
                aria-expanded=move || state.open_signal().get().to_string()
                disabled=move || disabled.get()
                on:click=move |_| {
                    interaction.pulse_interaction();
                    state.open();
                }
            >
                <crate::shared::ui::lucide_icon::LucideIcon icon=icondata::LuCommand size=22 />
            </button>
        </TerminalFloatingControlSurface>
    }
}
#[component]
pub(in crate::views::terminal) fn TerminalCommandPaletteSurface() -> impl IntoView {
    use crate::shared::ui::dialog::{DialogBackdrop, DialogRoot};
    let i18n = use_i18n();
    let state = expect_context::<TerminalCommandPaletteContext>().0;
    view! {
        <DialogRoot
            open=state.open_signal()
            trigger_test_id=test_ids::TERMINAL_COMMAND_PALETTE.value()
        >
            <DialogBackdrop aria_label=t_string!(i18n,terminal_palette.actions)>
                <div class="terminal-control-menu-surface">
                    <RadialMenu
                        state
                        collapse_on_close=false
                        labels=RadialMenuLabels {
                            actions: t_string!(i18n,terminal_palette.actions).to_owned(),
                            open: t_string!(i18n,terminal_palette.open).to_owned(),
                            close: t_string!(i18n,common.close).to_owned(),
                            back: t_string!(i18n,common.back).to_owned(),
                            trigger: t_string!(i18n,terminal_palette.trigger).to_owned(),
                        }
                        actions_id=TERMINAL_COMMAND_PALETTE_ACTIONS_ID
                    />
                </div>
            </DialogBackdrop>
        </DialogRoot>
    }
}
