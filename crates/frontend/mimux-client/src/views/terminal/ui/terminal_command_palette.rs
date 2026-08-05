//! Fuzzy command palette for navigation, terminal input, and app actions.

use leptos::prelude::*;
use mimux_ui_contracts::test_ids;

use super::{
    super::{
        TerminalSessionState,
        terminal_model::{PaletteAction, PaletteEntry, PaletteGroup, fuzzy_palette_entry_indices},
    },
    TerminalPasteInteraction, TerminalSelectionInteraction,
};
use crate::{
    app::use_app_navigation,
    shared::{
        toast::ToastContext,
        ui::{
            DialogSheet, DialogSheetPresentation, TextInput, TextInputSurface, TextInputType,
            use_dialog_control,
        },
    },
};

/// Builds the unfiltered static entry list.
fn build_command_palette_entries() -> Vec<PaletteEntry> {
    let mut entries = Vec::new();
    entries.push(PaletteEntry {
        label: "Ctrl-L  clear".into(),
        group: PaletteGroup::Keys,
        action: PaletteAction::SendBytes(vec![0x0c]),
    });
    for (label, action) in [
        ("Paste clipboard", PaletteAction::PasteClipboard),
        ("Select text", PaletteAction::BeginSelection),
        ("Settings", PaletteAction::OpenSettings),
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
    terminal_session_state: TerminalSessionState,
    query: RwSignal<String>,
    paste_interaction: StoredValue<TerminalPasteInteraction>,
    selection_interaction: StoredValue<TerminalSelectionInteraction>,
    run_action: Callback<PaletteAction>,
) -> impl IntoView {
    let entries = build_command_palette_entries();
    let terminal_mounted = terminal_session_state
        .mounted_capabilities
        .with(Option::is_some);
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
                "Pasting clipboard...".to_string()
            } else {
                entry.label.clone()
            };
            let action = entry.action.clone();
            let test_id = is_selection_action.then(|| test_ids::TERMINAL_SELECT.value().to_owned());
            Some(view! {
                <button
                    data-testid=test_id
                    class="block w-full text-left bg-transparent border-0 rounded-lg \
                    text-text [font:inherit] text-sm py-3 px-2.5 cursor-pointer \
                    touch-manipulation hover:bg-surface2 active:bg-surface2 \
                    focus:outline-none focus-visible:ring-2 focus-visible:ring-inset \
                    focus-visible:ring-accent disabled:cursor-default disabled:opacity-50"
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
pub fn TerminalCommandPalette(
    selection_interaction: TerminalSelectionInteraction,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let terminal_session_state = expect_context::<TerminalSessionState>();
    let mounted_capabilities = terminal_session_state.mounted_capabilities;
    let app_navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let paste_interaction = StoredValue::new(TerminalPasteInteraction::new(
        terminal_session_state,
        toasts,
    ));
    let selection_interaction = StoredValue::new(selection_interaction);
    let query = RwSignal::new(String::new());

    let run_action = Callback::new(move |action: PaletteAction| {
        match action {
            PaletteAction::SendBytes(bytes) => {
                mounted_capabilities.with_untracked(|mounted| {
                    if let Some(capabilities) = mounted.as_ref() {
                        (capabilities.send)(&bytes);
                    }
                });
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
            terminal_session_state,
            query,
            paste_interaction,
            selection_interaction,
            run_action,
        )
    };

    view! {
        <DialogSheet
            title="Command palette"
            description="Switch sessions, send terminal input, and run application actions."
            presentation=DialogSheetPresentation::KeyboardDocked
        >
            <TextInput
                test_id=test_ids::TERMINAL_COMMAND_PALETTE_QUERY.value()
                input_type=TextInputType::Search
                surface=TextInputSurface::Inset
                placeholder="Type a session, action, or key\u{2026}"
                aria_label="Search command palette"
                autofocus=true
                value=query
            />
            <div class="flex-auto min-h-0 mt-2 overflow-auto overscroll-contain">{rows}</div>
        </DialogSheet>
    }
}
