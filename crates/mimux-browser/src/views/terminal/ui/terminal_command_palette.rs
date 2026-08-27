//! Terminal-owned command-palette behavior rendered through the shared radial menu.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::CmdPaletteBuiltInAction;
use mimux_ui_contracts::test_ids;

use super::{
    super::{
        project_mux_sessions::ProjectMuxSessionsContext,
        terminal_model::terminal_input::cmd_palette_action_bytes,
        terminal_state::TerminalSessionsContext,
    },
    project_session_creator::ProjectSessionCreatorContext,
    terminal_paste_interaction::TerminalPasteInteraction,
    terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        cmd_pallete::{
            CmdPaletteActionHandlers, CmdPaletteActionSelection, use_cmd_palette_actions_menu,
        },
        terminal_settings::terminal_settings_storage::TerminalSettingsContext,
    },
    shared::{
        toast::toast_context::ToastContext,
        ui::radial_menu::{RadialMenu, RadialMenuLabels, use_radial_menu::RadialMenuState},
    },
};

const TERMINAL_COMMAND_PALETTE_ACTIONS_ID: &str = "terminal-command-palette-actions";

#[derive(Clone, Copy)]
struct TerminalCommandPaletteContext(RadialMenuState);

pub(in crate::views::terminal) fn provide_terminal_command_palette() {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let project_mux_sessions = expect_context::<ProjectMuxSessionsContext>();
    let project_session_creator = expect_context::<ProjectSessionCreatorContext>();
    let terminal_settings = expect_context::<TerminalSettingsContext>();
    let app_navigation = use_app_navigation();
    let paste_interaction = StoredValue::new(TerminalPasteInteraction::new(
        terminal_sessions_ctx,
        expect_context::<ToastContext>(),
        locale,
    ));
    let selection_interaction = StoredValue::new(expect_context::<TerminalSelectionInteraction>());

    let is_action_available =
        Callback::new(
            move |selection: CmdPaletteActionSelection| match selection {
                CmdPaletteActionSelection::Custom(_) => {
                    terminal_sessions_ctx.active_terminal_is_interactive()
                        && terminal_sessions_ctx.has_active_capabilities()
                }
                CmdPaletteActionSelection::BuiltIn(action) => match action {
                    CmdPaletteBuiltInAction::OpenTerminalPicker
                    | CmdPaletteBuiltInAction::OpenSettings
                    | CmdPaletteBuiltInAction::CycleTheme => true,
                    CmdPaletteBuiltInAction::CreateProjectSession => {
                        project_session_creator_available(
                            terminal_sessions_ctx,
                            project_mux_sessions,
                            project_session_creator,
                        )
                    }
                    CmdPaletteBuiltInAction::PasteClipboard => {
                        terminal_sessions_ctx.active_terminal_is_interactive()
                            && paste_interaction.with_value(TerminalPasteInteraction::can_paste)
                    }
                    CmdPaletteBuiltInAction::BeginSelection => {
                        terminal_sessions_ctx.active_terminal_is_interactive()
                            && selection_interaction
                                .with_value(TerminalSelectionInteraction::can_begin_selection)
                    }
                    CmdPaletteBuiltInAction::Reconnect => {
                        terminal_sessions_ctx.active_terminal_can_retry()
                    }
                },
            },
        );

    let on_select = Callback::new(
        move |selection: CmdPaletteActionSelection| match selection {
            CmdPaletteActionSelection::Custom(action) => {
                if !terminal_sessions_ctx.active_terminal_is_interactive_untracked() {
                    return false;
                }
                let bytes = cmd_palette_action_bytes(action.definition());
                terminal_sessions_ctx.try_with_active_capabilities_untracked(|capabilities| {
                    (capabilities.send)(&bytes);
                })
            }
            CmdPaletteActionSelection::BuiltIn(action) => match action {
                CmdPaletteBuiltInAction::OpenTerminalPicker => {
                    app_navigation.terminal.picker();
                    true
                }
                CmdPaletteBuiltInAction::PasteClipboard => {
                    paste_interaction.with_value(TerminalPasteInteraction::paste_clipboard)
                }
                CmdPaletteBuiltInAction::BeginSelection => {
                    selection_interaction.with_value(TerminalSelectionInteraction::begin_selection)
                }
                CmdPaletteBuiltInAction::OpenSettings => {
                    app_navigation.terminal.settings();
                    true
                }
                CmdPaletteBuiltInAction::CycleTheme => {
                    let next_theme = terminal_settings
                        .settings
                        .get_untracked()
                        .terminal_theme()
                        .next();
                    terminal_settings.set_terminal_theme.run(next_theme);
                    true
                }
                CmdPaletteBuiltInAction::CreateProjectSession => open_project_session_creator(
                    terminal_sessions_ctx,
                    project_mux_sessions,
                    project_session_creator,
                ),
                CmdPaletteBuiltInAction::Reconnect => terminal_sessions_ctx
                    .try_with_active_capabilities_untracked(|capabilities| (capabilities.retry)()),
            },
        },
    );

    let state = use_cmd_palette_actions_menu(CmdPaletteActionHandlers::new(
        is_action_available,
        on_select,
    ));
    provide_context(TerminalCommandPaletteContext(state));
}

fn project_session_creator_available(
    terminal_sessions: TerminalSessionsContext,
    project_mux_sessions: ProjectMuxSessionsContext,
    creator: ProjectSessionCreatorContext,
) -> bool {
    terminal_sessions.active_terminal.with(|active| {
        active
            .as_ref()
            .and_then(|name| project_mux_sessions.find_for_session(name))
            .is_some_and(|group| creator.can_open(&group))
    })
}

fn open_project_session_creator(
    terminal_sessions: TerminalSessionsContext,
    project_mux_sessions: ProjectMuxSessionsContext,
    creator: ProjectSessionCreatorContext,
) -> bool {
    let Some(active_session) = terminal_sessions.active_terminal.get_untracked() else {
        return false;
    };
    let Some(group) = project_mux_sessions.find_for_session_untracked(&active_session) else {
        return false;
    };
    creator.open(group, active_session);
    true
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
