use holt_book::{story, variant};
use leptos::prelude::*;

use super::{
    shared_action_form::PreviewSharedActionForm,
    terminal_actions::{PreviewBuiltInAction, PreviewSharedAction, initial_shared_actions},
};
use crate::{
    badge::{Badge, BadgeTone},
    button::Button,
    card::{Card, CardPresentation},
    chevron::Chevron,
    dialog::{
        DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot, DialogSheet,
        DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation, use_dialog_control,
    },
    icon_button::{IconButton, IconButtonTone},
    icon_tile::{IconTile, IconTileSize},
    key_combination_picker::KeyCombination,
    list_item_text::ListItemText,
    lucide_icon::LucideIcon,
    preview::ComponentPreview,
    project_icon_catalog::PROJECT_ICON_OPTIONS,
    reorderable_list_item::{
        ReorderableListItem, ReorderableListItemContent, ReorderableListItemControls,
        ReorderableListPlacement,
    },
    settings_row::SettingsRow,
};

const MENU_ENTRY_COUNT_MAX: usize = 6;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PreviewMenuId {
    Main,
    Terminal,
}

impl PreviewMenuId {
    const fn label(self) -> &'static str {
        match self {
            Self::Main => "Main",
            Self::Terminal => "Terminal actions",
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PreviewMenuEntryTarget {
    Menu(PreviewMenuId),
    BuiltIn(PreviewBuiltInAction),
    SharedAction(u32),
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct PreviewMenuEntry {
    id: u32,
    label: String,
    detail: String,
    icon_id: String,
    target: PreviewMenuEntryTarget,
}

#[derive(Clone, Copy)]
struct PreviewMenus {
    main: RwSignal<Vec<PreviewMenuEntry>>,
    terminal: RwSignal<Vec<PreviewMenuEntry>>,
}

impl PreviewMenus {
    fn entries(self, menu_id: PreviewMenuId) -> Vec<PreviewMenuEntry> {
        match menu_id {
            PreviewMenuId::Main => self.main.get(),
            PreviewMenuId::Terminal => self.terminal.get(),
        }
    }

    fn entries_untracked(self, menu_id: PreviewMenuId) -> Vec<PreviewMenuEntry> {
        match menu_id {
            PreviewMenuId::Main => self.main.get_untracked(),
            PreviewMenuId::Terminal => self.terminal.get_untracked(),
        }
    }

    fn update(self, menu_id: PreviewMenuId, update: impl FnOnce(&mut Vec<PreviewMenuEntry>)) {
        match menu_id {
            PreviewMenuId::Main => self.main.update(update),
            PreviewMenuId::Terminal => self.terminal.update(update),
        }
    }

    fn add_entry(self, menu_id: PreviewMenuId, entry: PreviewMenuEntry) -> bool {
        let entries = self.entries_untracked(menu_id);
        if entries.len() >= MENU_ENTRY_COUNT_MAX
            || entries.iter().any(|current| current.target == entry.target)
        {
            return false;
        }

        self.update(menu_id, |entries| entries.push(entry));
        true
    }

    fn contains_target(self, menu_id: PreviewMenuId, target: PreviewMenuEntryTarget) -> bool {
        self.entries(menu_id)
            .iter()
            .any(|entry| entry.target == target)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum PreviewMoveDirection {
    Up,
    Down,
}

fn move_entry(entries: &mut [PreviewMenuEntry], entry_id: u32, direction: PreviewMoveDirection) {
    let Some(index) = entries.iter().position(|entry| entry.id == entry_id) else {
        return;
    };
    let target_index = match direction {
        PreviewMoveDirection::Up => index.saturating_sub(1),
        PreviewMoveDirection::Down => index.saturating_add(1).min(entries.len().saturating_sub(1)),
    };
    entries.swap(index, target_index);
}

fn built_in_entry(id: u32, action: PreviewBuiltInAction) -> PreviewMenuEntry {
    PreviewMenuEntry {
        id,
        label: action.label().to_owned(),
        detail: action.detail().to_owned(),
        icon_id: action.icon_id().to_owned(),
        target: PreviewMenuEntryTarget::BuiltIn(action),
    }
}

fn shared_action_entry(action: &PreviewSharedAction, entry_id: u32) -> PreviewMenuEntry {
    PreviewMenuEntry {
        id: entry_id,
        label: action.label.clone(),
        detail: format!("Shared / {}", action.detail()),
        icon_id: action.icon_id.clone(),
        target: PreviewMenuEntryTarget::SharedAction(action.id),
    }
}

fn preview_icon_data(icon_id: &str) -> icondata::Icon {
    PROJECT_ICON_OPTIONS
        .iter()
        .find(|option| option.id == icon_id)
        .map_or(icondata::LuCircleHelp, |option| option.data)
}

fn initial_main_entries() -> Vec<PreviewMenuEntry> {
    vec![
        PreviewMenuEntry {
            id: 1,
            label: PreviewMenuId::Terminal.label().to_owned(),
            detail: "3 entries".to_owned(),
            icon_id: "terminal".to_owned(),
            target: PreviewMenuEntryTarget::Menu(PreviewMenuId::Terminal),
        },
        built_in_entry(2, PreviewBuiltInAction::CreateProjectSession),
        built_in_entry(3, PreviewBuiltInAction::OpenSettings),
    ]
}

fn initial_terminal_entries() -> Vec<PreviewMenuEntry> {
    vec![
        built_in_entry(4, PreviewBuiltInAction::PasteClipboard),
        built_in_entry(5, PreviewBuiltInAction::BeginSelection),
        built_in_entry(6, PreviewBuiltInAction::CycleTheme),
    ]
}

#[component]
fn CommandPaletteEditorPreview() -> impl IntoView {
    let menus = PreviewMenus {
        main: RwSignal::new(initial_main_entries()),
        terminal: RwSignal::new(initial_terminal_entries()),
    };
    let current_menu = RwSignal::new(PreviewMenuId::Main);
    let creating_action = RwSignal::new(false);
    let dirty = RwSignal::new(false);
    let status = RwSignal::new("Choose a menu entry to inspect or edit.".to_owned());
    let shared_actions = RwSignal::new(initial_shared_actions());
    let next_entry_id = RwSignal::new(100_u32);
    let next_action_id = RwSignal::new(3_u32);
    let action_label = RwSignal::new(String::new());
    let action_icon_id = RwSignal::new("terminal".to_owned());
    let action_combination = RwSignal::new(None::<KeyCombination>);
    let begin_create = Callback::new(move |()| {
        action_label.set(String::new());
        action_icon_id.set("terminal".to_owned());
        action_combination.set(None);
        creating_action.set(true);
        status.set("Define a shared action, then place it in this menu.".to_owned());
    });
    let finish_create = Callback::new(move |()| {
        let label = action_label.get_untracked().trim().to_owned();
        let Some(combination) = action_combination.get_untracked() else {
            return;
        };
        if label.is_empty() || label.len() > 64 {
            return;
        }

        let action_id = next_action_id.get_untracked();
        next_action_id.update(|id| *id = id.saturating_add(1));
        let action = PreviewSharedAction {
            id: action_id,
            label,
            icon_id: action_icon_id.get_untracked(),
            combination,
        };
        let entry_id = next_entry_id.get_untracked();
        next_entry_id.update(|id| *id = id.saturating_add(1));
        shared_actions.update(|actions| actions.push(action.clone()));
        let _ = menus.add_entry(
            current_menu.get_untracked(),
            shared_action_entry(&action, entry_id),
        );
        creating_action.set(false);
        dirty.set(true);
        status.set("Shared action saved. Its placement is waiting for Save palette.".to_owned());
    });
    let back = Callback::new(move |()| {
        if creating_action.get_untracked() {
            creating_action.set(false);
            status.set("Shared action form discarded.".to_owned());
        } else {
            current_menu.set(PreviewMenuId::Main);
            status.set("Returned to the Main menu.".to_owned());
        }
    });
    let save = Callback::new(move |()| {
        dirty.set(false);
        status.set("Palette saved for the Work profile.".to_owned());
    });
    let can_save = Signal::derive(move || !dirty.get());

    view! {
        <ComponentPreview>
            <div data-component-preview-fill class="flex h-112 flex-col overflow-hidden bg-bg2">
                <header class="flex min-h-16 items-center gap-2 border-b border-line bg-surface px-3 py-2">
                    <Show when=move || {
                        creating_action.get() || current_menu.get() != PreviewMenuId::Main
                    }>
                        <IconButton aria_label="Back" on_click=back>
                            <LucideIcon icon=icondata::LuArrowLeft size=18 />
                        </IconButton>
                    </Show>
                    <div class="min-w-0 flex-1">
                        <div class="flex min-w-0 items-center gap-2">
                            <h2 class="truncate text-base font-bold tracking-tight">
                                {move || {
                                    if creating_action.get() {
                                        "New shared action"
                                    } else {
                                        current_menu.get().label()
                                    }
                                }}
                            </h2>
                            <Show when=move || dirty.get() && !creating_action.get()>
                                <Badge tone=BadgeTone::Accent>"Unsaved"</Badge>
                            </Show>
                        </div>
                        <p class="truncate text-xs text-faint">
                            {move || {
                                if creating_action.get() {
                                    "Reusable across profiles".to_owned()
                                } else {
                                    let count = menus.entries(current_menu.get()).len();
                                    format!(
                                        "Work profile / {count} of {MENU_ENTRY_COUNT_MAX} entries",
                                    )
                                }
                            }}
                        </p>
                    </div>
                    <Show when=move || !creating_action.get()>
                        <IconButton
                            tone=IconButtonTone::Accent
                            aria_label="Save palette"
                            disabled=can_save
                            on_click=save
                        >
                            <LucideIcon icon=icondata::LuSave size=18 />
                        </IconButton>
                    </Show>
                </header>

                {move || {
                    if creating_action.get() {
                        view! {
                            <PreviewSharedActionForm
                                action_label
                                action_icon_id
                                action_combination
                                on_cancel=back
                                on_create=finish_create
                                test_id_prefix="command-palette"
                            />
                        }
                            .into_any()
                    } else {
                        view! {
                            <PreviewMenuEditor
                                menus
                                current_menu
                                shared_actions
                                next_entry_id
                                dirty
                                status
                                on_create=begin_create
                            />
                        }
                            .into_any()
                    }
                }}

                <p
                    class="min-h-11 shrink-0 border-t border-line bg-surface px-3 py-2 text-xs leading-relaxed text-dim"
                    aria-live="polite"
                >
                    {move || status.get()}
                </p>
            </div>
        </ComponentPreview>
    }
}

#[component]
fn PreviewMenuEditor(
    menus: PreviewMenus,
    current_menu: RwSignal<PreviewMenuId>,
    shared_actions: RwSignal<Vec<PreviewSharedAction>>,
    next_entry_id: RwSignal<u32>,
    dirty: RwSignal<bool>,
    status: RwSignal<String>,
    on_create: Callback<()>,
) -> impl IntoView {
    let entries = Signal::derive(move || menus.entries(current_menu.get()));
    let menu_full =
        Signal::derive(move || entries.with(|entries| entries.len() >= MENU_ENTRY_COUNT_MAX));

    view! {
        <div class="min-h-0 flex-1 overflow-y-auto px-3 py-3">
            <div class="mb-2 flex items-end justify-between gap-3 px-1">
                <div>
                    <p class="text-xs font-bold uppercase tracking-overline text-faint">
                        "Ordered entries"
                    </p>
                    <p class="mt-1 text-xs text-dim">
                        "Open submenus or use the controls to reorder this wheel."
                    </p>
                </div>
                <span class="font-mono text-xs text-faint">
                    {move || format!("{}/{}", entries.with(Vec::len), MENU_ENTRY_COUNT_MAX)}
                </span>
            </div>

            <Card
                presentation=CardPresentation::List
                role="list"
                aria_label="Command palette menu entries"
            >
                <For
                    each=move || entries.get()
                    key=|entry| entry.id
                    children=move |entry| {
                        view! { <PreviewMenuEntryRow entry menus current_menu dirty status /> }
                    }
                />
            </Card>

            <Show
                when=move || !menu_full.get()
                fallback=move || {
                    view! {
                        <p class="mx-1 mt-3 text-xs text-faint">
                            "This menu is full. Remove an entry before adding another."
                        </p>
                    }
                }
            >
                <div class="mt-3">
                    <DialogRoot>
                        <DialogTrigger
                            presentation=DialogTriggerPresentation::FullWidthDashed
                            test_id="command-palette-add-entry"
                        >
                            <span class="flex items-center justify-center gap-2">
                                <LucideIcon icon=icondata::LuPlus size=18 />
                                "Add entry"
                            </span>
                        </DialogTrigger>
                        <PreviewEntryChooser
                            menus
                            current_menu
                            shared_actions
                            next_entry_id
                            dirty
                            status
                            on_create
                        />
                    </DialogRoot>
                </div>
            </Show>
        </div>
    }
}

#[component]
fn PreviewMenuEntryRow(
    entry: PreviewMenuEntry,
    menus: PreviewMenus,
    current_menu: RwSignal<PreviewMenuId>,
    dirty: RwSignal<bool>,
    status: RwSignal<String>,
) -> impl IntoView {
    let entry_id = entry.id;
    let entry_target = entry.target;
    let entry_label = StoredValue::new(entry.label.clone());
    let entry_detail = StoredValue::new(entry.detail.clone());
    let placement = Signal::derive(move || {
        let entries = menus.entries(current_menu.get());
        let index = entries.iter().position(|entry| entry.id == entry_id)?;
        ReorderableListPlacement::try_new(index, entries.len())
    });
    let activate = Callback::new(move |()| match entry_target {
        PreviewMenuEntryTarget::Menu(menu_id) => {
            current_menu.set(menu_id);
            status.set(format!("Opened the {} submenu.", menu_id.label()));
        }
        PreviewMenuEntryTarget::BuiltIn(_) => {
            status.set(format!("{} is a built-in action.", entry_label.get_value()));
        }
        PreviewMenuEntryTarget::SharedAction(_) => {
            status.set(format!(
                "{} is a shared custom action.",
                entry_label.get_value()
            ));
        }
    });
    let move_up = Callback::new(move |()| {
        menus.update(current_menu.get_untracked(), |entries| {
            move_entry(entries, entry_id, PreviewMoveDirection::Up);
        });
        dirty.set(true);
        status.set(format!("Moved {} up.", entry_label.get_value()));
    });
    let move_down = Callback::new(move |()| {
        menus.update(current_menu.get_untracked(), |entries| {
            move_entry(entries, entry_id, PreviewMoveDirection::Down);
        });
        dirty.set(true);
        status.set(format!("Moved {} down.", entry_label.get_value()));
    });
    let remove = Callback::new(move |()| {
        menus.update(current_menu.get_untracked(), |entries| {
            entries.retain(|entry| entry.id != entry_id);
        });
        dirty.set(true);
        status.set(format!(
            "Removed {} from this menu.",
            entry_label.get_value()
        ));
    });
    let trigger_label = match entry.target {
        PreviewMenuEntryTarget::Menu(_) => format!("Open {}", entry.label),
        PreviewMenuEntryTarget::BuiltIn(_) | PreviewMenuEntryTarget::SharedAction(_) => {
            format!("Inspect {}", entry.label)
        }
    };
    let move_up_label = format!("Move {} up", entry.label);
    let move_down_label = format!("Move {} down", entry.label);
    let remove_label = format!("Remove {}", entry.label);
    let icon = preview_icon_data(&entry.icon_id);

    view! {
        <ReorderableListItem placement>
            <ReorderableListItemContent aria_label=trigger_label on_click=Some(activate)>
                <IconTile size=IconTileSize::Compact>
                    <LucideIcon icon size=18 />
                </IconTile>
                <ListItemText>
                    <span>{entry.label}</span>
                    <span>
                        {move || match entry_target {
                            PreviewMenuEntryTarget::Menu(menu_id) => {
                                format!("{} entries", menus.entries(menu_id).len())
                            }
                            PreviewMenuEntryTarget::BuiltIn(_)
                            | PreviewMenuEntryTarget::SharedAction(_) => entry_detail.get_value(),
                        }}
                    </span>
                </ListItemText>
                {matches!(entry.target, PreviewMenuEntryTarget::Menu(_))
                    .then(|| view! { <Chevron /> })}
            </ReorderableListItemContent>
            <ReorderableListItemControls
                placement
                on_move_up=move_up
                on_move_down=move_down
                on_remove=remove
                move_up_label
                move_down_label
                remove_label
            />
        </ReorderableListItem>
    }
}

#[component]
fn PreviewEntryChooser(
    menus: PreviewMenus,
    current_menu: RwSignal<PreviewMenuId>,
    shared_actions: RwSignal<Vec<PreviewSharedAction>>,
    next_entry_id: RwSignal<u32>,
    dirty: RwSignal<bool>,
    status: RwSignal<String>,
    on_create: Callback<()>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let place_shared = move |action: PreviewSharedAction| {
        let entry_id = next_entry_id.get_untracked();
        let menu_id = current_menu.get_untracked();
        if menus.add_entry(menu_id, shared_action_entry(&action, entry_id)) {
            next_entry_id.update(|id| *id = id.saturating_add(1));
            dirty.set(true);
            status.set(format!(
                "Placed {} in {}. Save the palette to commit it.",
                action.label,
                menu_id.label()
            ));
        }
        dialog.close();
    };
    let create = Callback::new(move |()| {
        dialog.close();
        on_create.run(());
    });

    view! {
        <DialogSheet
            title="Add entry"
            description="Choose a reusable action or create a shared action for this menu."
            presentation=DialogSheetPresentation::Floating
        >
            <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
                <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
                    "Shared actions"
                </p>
                <Card>
                    <For
                        each=move || shared_actions.get()
                        key=|action| action.id
                        children=move |action| {
                            let action_id = action.id;
                            let action_for_click = action.clone();
                            let action_icon = preview_icon_data(&action.icon_id);
                            let disabled = Signal::derive(move || {
                                menus
                                    .contains_target(
                                        current_menu.get(),
                                        PreviewMenuEntryTarget::SharedAction(action_id),
                                    )
                            });
                            view! {
                                <SettingsRow
                                    disabled
                                    on_click=Callback::new(move |()| {
                                        place_shared(action_for_click.clone());
                                    })
                                >
                                    <IconTile size=IconTileSize::Compact>
                                        <LucideIcon icon=action_icon size=18 />
                                    </IconTile>
                                    <ListItemText>
                                        <span>{action.label}</span>
                                        <span>{action.combination.label("Ctrl", "Alt")}</span>
                                    </ListItemText>
                                    <Chevron />
                                </SettingsRow>
                            }
                        }
                    />
                </Card>

                <p class="mb-2 mt-4 text-xs font-bold uppercase tracking-overline text-faint">
                    "Built-in actions"
                </p>
                <Card>
                    <For
                        each=move || PreviewBuiltInAction::ALL.to_vec()
                        key=|action| *action
                        children=move |action| {
                            let target = PreviewMenuEntryTarget::BuiltIn(action);
                            let disabled = Signal::derive(move || {
                                menus.contains_target(current_menu.get(), target)
                            });
                            let icon = preview_icon_data(action.icon_id());
                            let place = Callback::new(move |()| {
                                let entry_id = next_entry_id.get_untracked();
                                let menu_id = current_menu.get_untracked();
                                if menus.add_entry(menu_id, built_in_entry(entry_id, action)) {
                                    next_entry_id.update(|id| *id = id.saturating_add(1));
                                    dirty.set(true);
                                    status
                                        .set(
                                            format!(
                                                "Placed {} in {}. Save the palette to commit it.",
                                                action.label(),
                                                menu_id.label(),
                                            ),
                                        );
                                }
                                dialog.close();
                            });

                            view! {
                                <SettingsRow disabled on_click=place>
                                    <IconTile size=IconTileSize::Compact>
                                        <LucideIcon icon size=18 />
                                    </IconTile>
                                    <ListItemText>
                                        <span>{action.label()}</span>
                                        <span>{action.detail()}</span>
                                    </ListItemText>
                                    <Chevron />
                                </SettingsRow>
                            }
                        }
                    />
                </Card>
            </div>
            <DialogActions presentation=DialogActionsPresentation::Sheet>
                <DialogCloseButton>"Cancel"</DialogCloseButton>
                <Button on_click=create>"Create shared action"</Button>
            </DialogActions>
        </DialogSheet>
    }
}

#[variant]
fn definition_and_placement() -> AnyView {
    view! { <CommandPaletteEditorPreview /> }.into_any()
}

/// Interactive shared-action definition and nested profile-menu placement.
#[story(id = "command-palette-editor", name = "Command Palette Editor")]
const COMMAND_PALETTE_EDITOR: () = &[definition_and_placement];
