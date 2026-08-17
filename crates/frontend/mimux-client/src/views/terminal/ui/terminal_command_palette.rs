//! Fuzzy command palette for navigation, terminal input, and app actions.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_ui_contracts::test_ids;

use super::{
    super::{
        terminal_model::command_palette::{
            PaletteAction, PaletteEntry, PaletteGroup, fuzzy_palette_entry_indices,
        },
        terminal_state::TerminalSessionsContext,
    },
    terminal_paste_interaction::TerminalPasteInteraction,
    terminal_selection_interaction::TerminalSelectionInteraction,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        toast::toast_context::ToastContext,
        ui::{
            dialog::{DialogSheet, DialogSheetPresentation, use_dialog_control},
            text_input::{TextInput, TextInputSurface, TextInputType},
        },
    },
};

/// Builds the unfiltered static entry list.
fn build_command_palette_entries(locale: Locale) -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    // TODO: [cmd-pallete] integrate server cmd-pallete instead
    entries.push(PaletteEntry {
        label: td_string!(locale, terminal_palette.ctrl_l_clear).into(),
        group: PaletteGroup::Keys,
        action: PaletteAction::SendBytes(vec![0x0c]),
    });
    // TODO: [cmd-pallete] integrate server cmd-pallete instead
    for (label, action) in [
        (
            td_string!(locale, terminal_palette.paste_clipboard),
            PaletteAction::PasteClipboard,
        ),
        (
            td_string!(locale, terminal_palette.select_text),
            PaletteAction::BeginSelection,
        ),
        (
            td_string!(locale, common.settings),
            PaletteAction::OpenSettings,
        ),
    ] {
        entries.push(PaletteEntry {
            label: label.into(),
            group: PaletteGroup::Actions,
            action,
        });
    }
    entries
}

fn command_palette_rows(
    locale: Locale,
    terminal_sessions_ctx: TerminalSessionsContext,
    query: RwSignal<String>,
    paste_interaction: StoredValue<TerminalPasteInteraction>,
    selection_interaction: StoredValue<TerminalSelectionInteraction>,
    run_action: Callback<PaletteAction>,
) -> impl IntoView {
    let entries = build_command_palette_entries(locale);
    let terminal_mounted = terminal_sessions_ctx.has_active_capabilities();
    fuzzy_palette_entry_indices(&query.get(), &entries)
        .into_iter()
        .filter_map(|index| {
            let entry = entries[index].clone();
            if entry.group == PaletteGroup::Keys && !terminal_mounted {
                return None;
            }
            let is_paste_action = matches!(&entry.action, PaletteAction::PasteClipboard);
            let is_selection_action = matches!(&entry.action, PaletteAction::BeginSelection);
            let paste_pending = is_paste_action
                && paste_interaction.with_value(TerminalPasteInteraction::is_pending);
            let enabled = if is_paste_action {
                paste_interaction.with_value(TerminalPasteInteraction::can_paste)
            } else if is_selection_action {
                selection_interaction.with_value(TerminalSelectionInteraction::can_begin_selection)
            } else {
                true
            };
            let label = if paste_pending {
                td_string!(locale, terminal_palette.pasting_clipboard).to_owned()
            } else {
                entry.label.clone()
            };
            let action = entry.action.clone();
            let test_id = is_selection_action.then(|| test_ids::TERMINAL_SELECT.value().to_owned());
            Some(view! {
                <button
                    data-testid=test_id
                    class="block w-full text-left bg-transparent border-0 rounded-lg \
                    text-text text-sm py-3 px-2.5 cursor-pointer \
                    touch-manipulation hover:bg-surface2 active:bg-surface2 \
                    focus:outline-none focus-visible:ring-2 focus-visible:ring-inset \
                    focus-visible:ring-accent disabled:cursor-default disabled:opacity-50 \
                    disabled:hover:bg-transparent"
                    disabled=!enabled
                    aria-busy=paste_pending.to_string()
                    on:click=move |_| run_action.run(action.clone())
                >
                    {label}
                </button>
            })
        })
        .collect_view()
}

#[component]
pub fn TerminalCommandPalette() -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let dialog = use_dialog_control();
    let terminal_sessions_ctx = expect_context::<TerminalSessionsContext>();
    let app_navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let selection_interaction = expect_context::<TerminalSelectionInteraction>();
    let paste_interaction = StoredValue::new(TerminalPasteInteraction::new(
        terminal_sessions_ctx,
        toasts,
        locale,
    ));
    let selection_interaction = StoredValue::new(selection_interaction);
    let query = RwSignal::new(String::new());

    let run_action = Callback::new(move |action: PaletteAction| {
        match action {
            PaletteAction::SendBytes(bytes) => {
                terminal_sessions_ctx
                    .with_active_capabilities_untracked(|capabilities| (capabilities.send)(&bytes));
            }
            PaletteAction::OpenSettings => {
                app_navigation.terminal.settings();
            }
            PaletteAction::PasteClipboard => {
                if !paste_interaction.with_value(TerminalPasteInteraction::paste_clipboard) {
                    return;
                }
            }
            PaletteAction::BeginSelection => {
                if !selection_interaction.with_value(TerminalSelectionInteraction::begin_selection)
                {
                    return;
                }
            }
        }
        dialog.close();
        query.set(String::new());
    });

    let rows = move || {
        command_palette_rows(
            locale,
            terminal_sessions_ctx,
            query,
            paste_interaction,
            selection_interaction,
            run_action,
        )
    };

    view! {
        <DialogSheet
            title=t_string!(i18n, terminal_palette.title)
            description=t_string!(i18n, terminal_palette.description)
            presentation=DialogSheetPresentation::KeyboardDocked
        >
            <TextInput
                test_id=test_ids::TERMINAL_COMMAND_PALETTE_QUERY.value()
                input_type=TextInputType::Search
                surface=TextInputSurface::Inset
                placeholder=t_string!(i18n, terminal_palette.placeholder)
                aria_label=t_string!(i18n, terminal_palette.search)
                autofocus=true
                value=query
            />
            <div class="flex-auto min-h-0 mt-2 overflow-auto overscroll-contain">{rows}</div>
        </DialogSheet>
    }
}
