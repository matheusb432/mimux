use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::{CmdPaletteAction, CmdPaletteMenuTarget, TerminalActionTarget};
use mimux_ui_contracts::test_ids;

use super::CommandPaletteEditorState;
use crate::{
    entities::terminal_actions::action_chooser::{CreateSharedActionOption, TerminalActionChoices},
    shared::{
        grpc::RequestError,
        ui::{
            card::Card,
            chevron::Chevron,
            dialog::{
                DialogActions, DialogActionsPresentation, DialogCloseButton, DialogSheet,
                DialogSheetPresentation, use_dialog_control,
            },
            icon_tile::{IconTile, IconTileSize},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            settings_row::SettingsRow,
        },
    },
};

fn unavailable_action_targets(state: CommandPaletteEditorState) -> Vec<TerminalActionTarget> {
    let Some(menu_id) = state.current_menu_id() else {
        return Vec::new();
    };
    let Some(draft) = state.draft.get() else {
        return Vec::new();
    };
    let Some(menu) = draft.find_menu(menu_id) else {
        return Vec::new();
    };
    menu.entries()
        .iter()
        .filter_map(|target| match target {
            CmdPaletteMenuTarget::Action(target) => Some(*target),
            CmdPaletteMenuTarget::Menu(_) => None,
        })
        .collect()
}

#[component]
pub(super) fn CommandPaletteEntryChooser(
    state: CommandPaletteEditorState,
    actions: Signal<Vec<CmdPaletteAction>>,
    actions_resource: LocalResource<Result<Vec<CmdPaletteAction>, RequestError>>,
    on_create_action: Callback<()>,
    on_create_menu: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let unavailable_targets = Signal::derive(move || unavailable_action_targets(state));
    let select = Callback::new(move |(target, label): (TerminalActionTarget, String)| {
        let Some(menu_id) = state.current_menu_id_untracked() else {
            return;
        };
        if state.place_target(menu_id, CmdPaletteMenuTarget::Action(target)) {
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                command_palette.placed,
                label = label.as_str()
            )));
            dialog.close();
        }
    });
    let create_action = Callback::new(move |()| {
        dialog.close();
        on_create_action.run(());
    });
    let create_menu = Callback::new(move |()| {
        dialog.close();
        on_create_menu.run(());
    });
    let menu_creation_disabled = Signal::derive(move || {
        let Some(menu_id) = state.current_menu_id() else {
            return true;
        };
        state.draft.with(|draft| {
            draft
                .as_ref()
                .is_none_or(|draft| !draft.can_create_submenu(menu_id))
        })
    });

    view! {
        <DialogSheet
            title=t_string!(i18n, command_palette.add_entry_title)
            description=t_string!(i18n, command_palette.add_entry_description)
            presentation=DialogSheetPresentation::Floating
        >
            <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
                <CreateEntryOptions create_action create_menu menu_creation_disabled />
                <TerminalActionChoices
                    actions
                    actions_resource
                    unavailable_targets
                    selected_target=Signal::derive(|| None)
                    on_select=select
                />
            </div>
            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>{move || t_string!(i18n, common.cancel)}</DialogCloseButton>
            </DialogActions>
        </DialogSheet>
    }
}

#[component]
fn CreateEntryOptions(
    create_action: Callback<()>,
    create_menu: Callback<()>,
    menu_creation_disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
            {move || t_string!(i18n, command_palette.create_new)}
        </p>
        <Card>
            <CreateSharedActionOption
                on_click=create_action
                test_id=test_ids::TERMINAL_ACTION_CREATE_TRIGGER.value()
            />
            <SettingsRow
                test_id=test_ids::COMMAND_PALETTE_CREATE_SUBMENU.value()
                disabled=menu_creation_disabled
                on_click=create_menu
            >
                <IconTile size=IconTileSize::Compact>
                    <LucideIcon icon=icondata::LuFolderTree size=18 />
                </IconTile>
                <ListItemText>
                    <span>{move || t_string!(i18n, command_palette.create_submenu)}</span>
                    <span>{move || t_string!(i18n, command_palette.create_submenu_hint)}</span>
                </ListItemText>
                <Chevron />
            </SettingsRow>
        </Card>
    }
}
