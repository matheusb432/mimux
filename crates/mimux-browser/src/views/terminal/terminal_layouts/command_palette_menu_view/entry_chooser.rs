use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::use_i18n;
use mimux_models::{CmdPaletteMenuTarget, TerminalAction, TerminalActionCatalog, TerminalActionId};
use mimux_ui_contracts::test_ids;

use super::CommandPaletteEditorState;
use crate::{
    shared::{
        grpc::RequestError,
        ui::{
            chevron::Chevron,
            dialog::use_dialog_control,
            icon_tile::{IconTile, IconTileSize},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            settings_row::SettingsRow,
        },
    },
    views::terminal::ui::action_chooser::TerminalActionChooserSheet,
};

fn unavailable_action_targets(state: CommandPaletteEditorState) -> Vec<TerminalActionId> {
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
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<TerminalActionCatalog, RequestError>>,
    on_create_action: Callback<()>,
    on_create_menu: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let unavailable_targets = Signal::derive(move || unavailable_action_targets(state));
    let select = Callback::new(move |(target, label): (TerminalActionId, String)| {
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
        <TerminalActionChooserSheet
            title=t_string!(i18n, command_palette.add_entry_title)
            description=t_string!(i18n, command_palette.add_entry_description)
            actions
            actions_resource
            unavailable_targets
            on_select=select
            on_create_action=create_action
            create_options=ViewFn::from(move || {
                view! { <CreateSubmenuOption create_menu menu_creation_disabled /> }
            })
        />
    }
}

#[component]
fn CreateSubmenuOption(
    create_menu: Callback<()>,
    menu_creation_disabled: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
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
    }
}
