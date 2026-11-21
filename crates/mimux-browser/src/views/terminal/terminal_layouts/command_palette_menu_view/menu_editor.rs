use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{
    CMD_PALETTE_MENU_ENTRIES_MAX, CmdPaletteMenuTarget, TerminalAction, TerminalActionCatalog,
    rgb_color::RgbColor,
};
use mimux_ui_contracts::test_ids;

use super::{
    CommandPaletteEditorState,
    draft::{CommandPaletteDraftError, MoveDirection},
    entry_chooser::CommandPaletteEntryChooser,
};
use crate::{
    shared::{
        grpc::RequestError,
        ui::{
            card::{Card, CardPresentation},
            chevron::Chevron,
            dialog::{DialogRoot, DialogTrigger, DialogTriggerPresentation},
            icon_tile::{IconTile, IconTileSize},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            reorderable_list_item::{
                ReorderableListItem, ReorderableListItemContent, ReorderableListItemControls,
                ReorderableListPlacement,
            },
        },
    },
    views::terminal::{
        terminal_actions::{
            cmd_palette_menu_key, resolve_terminal_action, terminal_action_icon,
            terminal_action_key, terminal_action_presentation,
        },
        terminal_layouts::command_palette_menu_tour,
    },
};

#[component]
pub(super) fn CommandPaletteMenuEditor(
    root_menu_id: mimux_models::CmdPaletteMenuId,
    state: CommandPaletteEditorState,
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<TerminalActionCatalog, RequestError>>,
    on_create_action: Callback<()>,
    on_create_menu: Callback<()>,
    on_edit_action: Callback<TerminalAction>,
    embedded: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let arrange = RwSignal::new(false);
    let current_menu = current_menu(state);
    let entries = Signal::derive(move || {
        current_menu
            .with(|menu| menu.as_ref().map(|menu| menu.entries().to_vec()))
            .unwrap_or_default()
    });
    let menu_full = Signal::derive(move || entries.with(Vec::len) >= CMD_PALETTE_MENU_ENTRIES_MAX);

    view! {
        <div class="profile-editor-scroll layout-workspace-actions">
            {(!embedded).then(|| view! { <RootMenuTitle root_menu_id state /> })}
            <nav
                class="layout-workspace-breadcrumb"
                data-tour=command_palette_menu_tour::PATH_ANCHOR.value()
                aria-label=t_string!(i18n, terminal_layouts.menu_location)
            >
                <For each=move || state.menu_path.get() key=|id| *id let:id>
                    <button
                        type="button"
                        on:click=move |_| {
                            state
                                .menu_path
                                .update(|path| {
                                    if let Some(index) = path.iter().position(|entry| *entry == id)
                                    {
                                        path.truncate(index + 1);
                                    }
                                });
                        }
                    >
                        {move || {
                            state
                                .draft
                                .with(|draft| {
                                    draft
                                        .as_ref()
                                        .and_then(|draft| draft.find_menu(id))
                                        .map(|menu| menu.label().to_string())
                                })
                                .unwrap_or_default()
                        }}
                    </button>
                </For>
            </nav>
            <div
                class="layout-workspace-list-toolbar"
                data-tour=command_palette_menu_tour::TOOLBAR_ANCHOR.value()
            >
                <Show when=move || !menu_full.get()>
                    <DialogRoot>
                        <DialogTrigger
                            presentation=DialogTriggerPresentation::CompactDashed
                            test_id=test_ids::COMMAND_PALETTE_ADD_ENTRY.value()
                        >
                            <LucideIcon icon=icondata::LuPlus size=16 />
                            {t_string!(i18n, terminal_layouts.add)}
                        </DialogTrigger>
                        <CommandPaletteEntryChooser
                            state
                            actions
                            actions_resource
                            on_create_action
                            on_create_menu
                        />
                    </DialogRoot>
                </Show>
                <crate::views::terminal::terminal_layouts::layout_workspace::ArrangeButton
                    active=arrange
                    disabled=Signal::derive(move || entries.with(Vec::is_empty))
                    on_toggle=Callback::new(move |()| state.status.set(None))
                />
            </div>
            <Card
                attr:data-tour=command_palette_menu_tour::LIST_ANCHOR.value()
                presentation=CardPresentation::List
                role="list"
                aria_label=t_string!(i18n, command_palette.ordered_entries)
            >
                <For each=move || entries.get() key=CmdPaletteMenuTarget::clone let:target>
                    <CommandPaletteMenuEntryRow target state actions on_edit_action arrange />
                </For>
            </Card>
            {(!embedded)
                .then(|| {
                    view! {
                        <Show when=move || state.current_menu_id() == Some(root_menu_id)>
                            <crate::views::terminal::terminal_layouts::setup_delete::SetupDelete target=crate::views::terminal::terminal_layouts::setup_delete::SetupDeleteTarget::Menu(
                                root_menu_id,
                            ) />
                        </Show>
                    }
                })}
        </div>
    }
}

#[component]
fn CommandPaletteMenuEntryRow(
    target: CmdPaletteMenuTarget,
    state: CommandPaletteEditorState,
    actions: Signal<Vec<TerminalAction>>,
    on_edit_action: Callback<TerminalAction>,
    arrange: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let target = StoredValue::new(target);
    let presentation = Memo::new(move |_| {
        entry_presentation(i18n.get_locale(), state, actions, &target.get_value())
    });
    let placement = Signal::derive(move || {
        let menu_id = state.current_menu_id()?;
        let target = target.get_value();
        state.draft.with(|draft| {
            let entries = draft.as_ref()?.find_menu(menu_id)?.entries();
            let index = entries.iter().position(|entry| entry == &target)?;
            ReorderableListPlacement::try_new(index, entries.len())
        })
    });
    let remove_disabled = Signal::derive(move || {
        let Some(menu_id) = state.current_menu_id() else {
            return true;
        };
        state.draft.with(|draft| {
            draft
                .as_ref()
                .and_then(|draft| draft.find_menu(menu_id))
                .is_none_or(|menu| menu.entries().len() == 1)
        })
    });
    let submenu_id = match target.get_value() {
        CmdPaletteMenuTarget::Menu(menu_id) => Some(menu_id),
        CmdPaletteMenuTarget::Action(_) => None,
    };
    let action_id = match target.get_value() {
        CmdPaletteMenuTarget::Action(action_id) => Some(action_id),
        CmdPaletteMenuTarget::Menu(_) => None,
    };
    let activate = match (submenu_id, action_id) {
        (Some(menu_id), None) => Some(Callback::new(move |()| {
            state.menu_path.update(|path| path.push(menu_id));
            let label = presentation.get_untracked().label;
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                command_palette.opened_submenu,
                label = label.as_str()
            )));
        })),
        (None, Some(action_id)) => Some(Callback::new(move |()| {
            if let Some(action) = actions
                .get_untracked()
                .into_iter()
                .find(|action| action.id() == action_id)
            {
                on_edit_action.run(action);
            }
        })),
        (None, None) | (Some(_), Some(_)) => None,
    };
    let move_target = target;
    let move_up = Callback::new(move |()| {
        let Some(menu_id) = state.current_menu_id_untracked() else {
            return;
        };
        if state
            .move_target(menu_id, &move_target.get_value(), MoveDirection::Up)
            .is_ok()
        {
            let label = presentation.get_untracked().label;
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                command_palette.moved_up,
                label = label.as_str()
            )));
        }
    });
    let move_target = target;
    let move_down = Callback::new(move |()| {
        let Some(menu_id) = state.current_menu_id_untracked() else {
            return;
        };
        if state
            .move_target(menu_id, &move_target.get_value(), MoveDirection::Down)
            .is_ok()
        {
            let label = presentation.get_untracked().label;
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                command_palette.moved_down,
                label = label.as_str()
            )));
        }
    });
    let remove_target = target;
    let remove = Callback::new(move |()| {
        let Some(menu_id) = state.current_menu_id_untracked() else {
            return;
        };
        match state.remove_target(menu_id, &remove_target.get_value()) {
            Ok(()) => {
                let label = presentation.get_untracked().label;
                state.status.set(Some(td_string!(
                    i18n.get_locale_untracked(),
                    command_palette.removed,
                    label = label.as_str()
                )));
            }
            Err(CommandPaletteDraftError::LastEntry) => state.status.set(Some(
                t_string!(i18n, command_palette.last_entry_required).to_owned(),
            )),
            Err(_) => state.status.set(Some(
                t_string!(i18n, command_palette.edit_failed).to_owned(),
            )),
        }
    });
    let test_id = test_ids::command_palette_entry(&target_key(&target.get_value()));
    let move_up_label = Signal::derive(move || {
        let label = presentation.get().label;
        td_string!(
            i18n.get_locale(),
            command_palette.move_up,
            label = label.as_str()
        )
    });
    let move_down_label = Signal::derive(move || {
        let label = presentation.get().label;
        td_string!(
            i18n.get_locale(),
            command_palette.move_down,
            label = label.as_str()
        )
    });
    let remove_label = Signal::derive(move || {
        let label = presentation.get().label;
        td_string!(
            i18n.get_locale(),
            command_palette.remove,
            label = label.as_str()
        )
    });
    let activation_label = Signal::derive(move || {
        let label = presentation.get().label;
        if submenu_id.is_some() {
            Some(td_string!(
                i18n.get_locale(),
                command_palette.open_submenu,
                label = label.as_str()
            ))
        } else if action_id.is_some() {
            Some(td_string!(
                i18n.get_locale(),
                command_palette.edit_action,
                label = label.as_str()
            ))
        } else {
            None
        }
    });

    view! {
        <ReorderableListItem placement test_id>
            <ReorderableListItemContent on_click=activate aria_label=activation_label>
                <IconTile size=IconTileSize::Compact>
                    {move || {
                        view! {
                            <LucideIcon
                                icon=presentation.get().icon
                                color=presentation.get().color
                                size=18
                            />
                        }
                    }}
                </IconTile>
                <ListItemText>
                    <span>{move || presentation.get().configured_label.unwrap_or_default()}</span>
                    <span>{move || presentation.get().detail}</span>
                </ListItemText>
                <Show when=move || !arrange.get()>
                    <Chevron />
                </Show>
            </ReorderableListItemContent>
            <Show when=move || arrange.get()>
                <ReorderableListItemControls
                    placement
                    on_move_up=move_up
                    on_move_down=move_down
                    on_remove=remove
                    move_up_label
                    move_down_label
                    remove_label
                    remove_disabled
                />
            </Show>
        </ReorderableListItem>
    }
}

#[derive(Clone, PartialEq)]
struct EntryPresentation {
    label: String,
    configured_label: Option<String>,
    detail: String,
    icon: icondata::Icon,
    color: Option<RgbColor>,
}

fn entry_presentation(
    locale: Locale,
    state: CommandPaletteEditorState,
    actions: Signal<Vec<TerminalAction>>,
    target: &CmdPaletteMenuTarget,
) -> EntryPresentation {
    match target {
        CmdPaletteMenuTarget::Menu(menu_id) => state.draft.with(|draft| {
            draft
                .as_ref()
                .and_then(|draft| draft.find_menu(*menu_id))
                .map_or_else(
                    || missing_action_presentation(locale, &menu_id.to_string()),
                    |menu| {
                        let label = menu.label().to_string();
                        EntryPresentation {
                            configured_label: Some(label.clone()),
                            label,
                            detail: td_string!(
                                locale,
                                command_palette.submenu_entries,
                                count = menu.entries().len()
                            ),
                            icon: terminal_action_icon(menu.icon().as_ref()),
                            color: None,
                        }
                    },
                )
        }),
        CmdPaletteMenuTarget::Action(target) => actions.with(|actions| {
            resolve_terminal_action(*target, actions).map_or_else(
                || missing_action_presentation(locale, &terminal_action_key(*target)),
                |selection| {
                    let presentation = terminal_action_presentation(locale, &selection);
                    EntryPresentation {
                        label: presentation.label,
                        configured_label: presentation.configured_label,
                        detail: presentation.detail,
                        icon: presentation.icon,
                        color: presentation.color,
                    }
                },
            )
        }),
    }
}

fn missing_action_presentation(locale: Locale, identity: &str) -> EntryPresentation {
    let label = td_string!(locale, command_palette.missing_entry, identity = identity);
    EntryPresentation {
        configured_label: Some(label.clone()),
        label,
        detail: td_string!(locale, command_palette.edit_failed).to_owned(),
        icon: icondata::LuCircleHelp,
        color: None,
    }
}

fn target_key(target: &CmdPaletteMenuTarget) -> String {
    match target {
        CmdPaletteMenuTarget::Action(target) => terminal_action_key(*target),
        CmdPaletteMenuTarget::Menu(menu_id) => cmd_palette_menu_key(*menu_id),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{CmdPaletteMenuId, TerminalActionId};

    use super::*;

    #[test]
    fn target_keys_keep_kind_and_domain_identity() {
        let action_id = TerminalActionId::try_new(7).unwrap();
        let menu_id = CmdPaletteMenuId::try_new(3).unwrap();

        assert_eq!(
            target_key(&CmdPaletteMenuTarget::Action(action_id)),
            "action:7"
        );
        assert_eq!(target_key(&CmdPaletteMenuTarget::Menu(menu_id)), "menu:3");
    }
}

#[component]
fn RootMenuTitle(
    root_menu_id: mimux_models::CmdPaletteMenuId,
    state: CommandPaletteEditorState,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <Show when=move || state.current_menu_id() == Some(root_menu_id)>
            <div class="terminal-menu-name-field">
                <crate::shared::ui::field_label::FieldLabel
                    for_id="terminal-menu-title"
                    label=t_string!(i18n, terminal_layouts.title_field)
                />
                <crate::shared::ui::text_input::TextInput
                    id="terminal-menu-title"
                    test_id="terminal-menu-title"
                    value=state.title
                    on_input=Callback::new(move |value| {
                        state.title.set(value);
                        state.dirty.set(true);
                    })
                    placeholder=t_string!(i18n, terminal_layouts.title_field)
                    aria_label=t_string!(i18n, terminal_layouts.title_field)
                    required=true
                    max_length=64
                />
            </div>
        </Show>
    }
}

fn current_menu(state: CommandPaletteEditorState) -> Signal<Option<mimux_models::CmdPaletteMenu>> {
    Signal::derive(move || {
        let menu_id = state.current_menu_id()?;
        state
            .draft
            .with(|draft| draft.as_ref()?.find_menu(menu_id).cloned())
    })
}
