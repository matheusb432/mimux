mod draft;
mod entry_chooser;
mod menu_editor;
mod menu_form;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{
    create_command_palette_action_error_message, get_profile_command_palette_error_message,
    list_profiles_error_message, replace_profile_command_palette_error_message,
    update_command_palette_action_error_message, use_i18n,
};
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteIcon, CmdPaletteItemLabel,
    CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, ProfileId, ProfileName,
    TerminalActionTarget,
};
use mimux_ui_contracts::test_ids;

use self::{
    draft::{CommandPaletteDraft, CommandPaletteDraftError, MoveDirection},
    menu_editor::CommandPaletteMenuEditor,
    menu_form::{CommandPaletteMenuForm, NewCommandPaletteMenu},
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        cmd_pallete::api::{
            create_action::use_create_command_palette_action,
            query::{
                invalidate_profile_command_palette_query, use_get_profile_command_palette,
                use_list_command_palette_actions,
            },
            replace_profile_command_palette::{
                ReplaceProfileCommandPalette, use_replace_profile_command_palette,
            },
            update_action::{UpdateCommandPaletteAction, use_update_command_palette_action},
        },
        profiles::api::query::use_get_profile,
        terminal_actions::{action_form::TerminalActionForm, custom_action_display_label},
    },
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonSize},
            icon_button::{IconButton, IconButtonTone},
            lucide_icon::LucideIcon,
            screen::Screen,
            status_state::{StatusState, StatusStateVariant},
        },
    },
};

#[derive(Clone, Copy)]
struct CommandPaletteEditorState {
    draft: RwSignal<Option<CommandPaletteDraft>>,
    menu_path: RwSignal<Vec<CmdPaletteMenuId>>,
    dirty: RwSignal<bool>,
    status: RwSignal<Option<String>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum CommandPaletteScreen {
    Menu,
    CreateAction { destination: CmdPaletteMenuId },
    EditAction(CmdPaletteAction),
    CreateMenu { destination: CmdPaletteMenuId },
}

fn move_draft_target(
    draft: &mut Option<CommandPaletteDraft>,
    menu_id: CmdPaletteMenuId,
    target: &CmdPaletteMenuTarget,
    direction: MoveDirection,
) -> Result<(), CommandPaletteDraftError> {
    draft
        .as_mut()
        .ok_or(CommandPaletteDraftError::MenuNotFound)?
        .move_target(menu_id, target, direction)
}

fn remove_draft_target(
    draft: &mut Option<CommandPaletteDraft>,
    menu_id: CmdPaletteMenuId,
    target: &CmdPaletteMenuTarget,
) -> Result<(), CommandPaletteDraftError> {
    draft
        .as_mut()
        .ok_or(CommandPaletteDraftError::MenuNotFound)?
        .remove_target(menu_id, target)
}

fn create_draft_submenu(
    draft: &mut Option<CommandPaletteDraft>,
    parent_menu_id: CmdPaletteMenuId,
    label: CmdPaletteItemLabel,
    icon: CmdPaletteIcon,
    first_target: CmdPaletteMenuTarget,
) -> Result<CmdPaletteMenuId, CommandPaletteDraftError> {
    draft
        .as_mut()
        .ok_or(CommandPaletteDraftError::MenuNotFound)?
        .create_submenu(parent_menu_id, label, icon, first_target)
}

impl CommandPaletteEditorState {
    fn load(self, graph: &CmdPaletteMenuGraph) {
        let draft = CommandPaletteDraft::new(graph.clone());
        self.menu_path.set(vec![draft.root_menu_id()]);
        self.draft.set(Some(draft));
        self.dirty.set(false);
    }

    fn current_menu_id(self) -> Option<CmdPaletteMenuId> {
        self.menu_path.with(|path| path.last().copied())
    }

    fn current_menu_id_untracked(self) -> Option<CmdPaletteMenuId> {
        self.menu_path.with_untracked(|path| path.last().copied())
    }

    fn place_target(self, menu_id: CmdPaletteMenuId, target: CmdPaletteMenuTarget) -> bool {
        let mut placed = false;
        self.draft.update(|draft| {
            placed = draft
                .as_mut()
                .is_some_and(|draft| draft.add_target(menu_id, target).is_ok());
        });
        if placed {
            self.dirty.set(true);
        }
        placed
    }

    fn move_target(
        self,
        menu_id: CmdPaletteMenuId,
        target: &CmdPaletteMenuTarget,
        direction: MoveDirection,
    ) -> Result<(), CommandPaletteDraftError> {
        let mut result = Err(CommandPaletteDraftError::MenuNotFound);
        self.draft.update(|draft| {
            result = move_draft_target(draft, menu_id, target, direction);
        });
        if result.is_ok() {
            self.dirty.set(true);
        }
        result
    }

    fn remove_target(
        self,
        menu_id: CmdPaletteMenuId,
        target: &CmdPaletteMenuTarget,
    ) -> Result<(), CommandPaletteDraftError> {
        let mut result = Err(CommandPaletteDraftError::MenuNotFound);
        self.draft.update(|draft| {
            result = remove_draft_target(draft, menu_id, target);
        });
        if result.is_ok() {
            self.dirty.set(true);
        }
        result
    }

    fn create_submenu(
        self,
        parent_menu_id: CmdPaletteMenuId,
        label: CmdPaletteItemLabel,
        icon: CmdPaletteIcon,
        first_target: CmdPaletteMenuTarget,
    ) -> Result<CmdPaletteMenuId, CommandPaletteDraftError> {
        let mut result = Err(CommandPaletteDraftError::MenuNotFound);
        self.draft.update(|draft| {
            result = create_draft_submenu(draft, parent_menu_id, label, icon, first_target);
        });
        if result.is_ok() {
            self.dirty.set(true);
        }
        result
    }
}

#[component]
pub(crate) fn ProfileCommandPaletteView() -> impl IntoView {
    let i18n = use_i18n();
    let params = use_params_map();
    let profile_id = params.with(|params| {
        params
            .get("profile_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| ProfileId::try_new(value).ok())
    });

    match profile_id {
        Some(profile_id) => view! { <ProfileCommandPalette profile_id /> }.into_any(),
        None => view! {
            <Screen>
                <StatusState
                    message=t_string!(i18n, command_palette.not_found)
                    variant=StatusStateVariant::Error
                />
            </Screen>
        }
        .into_any(),
    }
}

#[component]
fn ProfileCommandPalette(profile_id: ProfileId) -> impl IntoView {
    let i18n = use_i18n();
    let profile_resource = use_get_profile(profile_id);
    view! {
        <Transition fallback=move || {
            view! {
                <Screen>
                    <StatusState
                        message=t_string!(i18n, command_palette.loading)
                        variant=StatusStateVariant::Loading
                    />
                </Screen>
            }
        }>
            {move || match profile_resource.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    view! {
                        <Screen>
                            <StatusState
                                message=report_request_error(
                                    "loading command palette profile failed",
                                    i18n.get_locale(),
                                    &error,
                                    list_profiles_error_message,
                                )
                                variant=StatusStateVariant::Error
                            />
                        </Screen>
                    }
                        .into_any()
                }
                Some(Ok(profile)) => {
                    view! {
                        <ProfileCommandPaletteEditor
                            profile_id
                            profile_name=profile.name().clone()
                        />
                    }
                        .into_any()
                }
            }}
        </Transition>
    }
}

#[component]
fn ProfileCommandPaletteEditor(profile_id: ProfileId, profile_name: ProfileName) -> impl IntoView {
    let app_navigation = use_app_navigation();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let command_palette_resource = use_get_profile_command_palette(profile_id);
    let actions_resource = use_list_command_palette_actions();
    let state = CommandPaletteEditorState {
        draft: RwSignal::new(None),
        menu_path: RwSignal::new(Vec::new()),
        dirty: RwSignal::new(false),
        status: RwSignal::new(None),
    };
    Effect::new(move |_| {
        let Some(Ok(graph)) = command_palette_resource.get() else {
            return;
        };
        let graph_changed = state
            .draft
            .with_untracked(|draft| draft.as_ref().is_none_or(|draft| draft.graph() != &graph));
        if graph_changed && !state.dirty.get_untracked() {
            state.load(&graph);
        }
    });
    let actions = Signal::derive(move || {
        actions_resource
            .with(|result| {
                result
                    .as_ref()
                    .and_then(|result| result.as_ref().ok())
                    .cloned()
            })
            .unwrap_or_default()
    });
    let screen = RwSignal::new(CommandPaletteScreen::Menu);
    let pending_created_action_label = RwSignal::new(None::<String>);
    let create_action = use_create_command_palette_action(move |result| {
        let destination = match screen.get_untracked() {
            CommandPaletteScreen::CreateAction { destination } => Some(destination),
            CommandPaletteScreen::Menu
            | CommandPaletteScreen::EditAction(_)
            | CommandPaletteScreen::CreateMenu { .. } => None,
        };
        match result {
            Ok(action_id) => {
                let placed = destination.is_some_and(|menu_id| {
                    state.place_target(
                        menu_id,
                        CmdPaletteMenuTarget::Action(TerminalActionTarget::Custom(action_id)),
                    )
                });
                screen.set(CommandPaletteScreen::Menu);
                if placed {
                    let label = pending_created_action_label
                        .get_untracked()
                        .unwrap_or_default();
                    state.status.set(Some(td_string!(
                        i18n.get_locale_untracked(),
                        command_palette.created_and_placed,
                        label = label.as_str()
                    )));
                } else {
                    toasts.warning(t_string!(i18n, command_palette.edit_failed));
                }
                pending_created_action_label.set(None);
            }
            Err(error) => {
                pending_created_action_label.set(None);
                toasts.error(report_request_error(
                    "creating a command palette action failed",
                    i18n.get_locale_untracked(),
                    &error,
                    create_command_palette_action_error_message,
                ));
            }
        }
    });
    let pending_updated_action_label = RwSignal::new(None::<String>);
    let update_action = use_update_command_palette_action(move |result| match result {
        Ok(()) => {
            let label = pending_updated_action_label
                .get_untracked()
                .unwrap_or_default();
            screen.set(CommandPaletteScreen::Menu);
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                command_palette.action_updated,
                label = label.as_str()
            )));
            pending_updated_action_label.set(None);
        }
        Err(error) => {
            pending_updated_action_label.set(None);
            toasts.error(report_request_error(
                "updating a command palette action failed",
                i18n.get_locale_untracked(),
                &error,
                update_command_palette_action_error_message,
            ));
        }
    });
    let saved_profile_name = profile_name.as_str().to_owned();
    let replace_command_palette = use_replace_profile_command_palette(move |result| match result {
        Ok(()) => {
            state.dirty.set(false);
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                command_palette.saved,
                profile_name = saved_profile_name.as_str()
            )));
        }
        Err(error) => toasts.error(report_request_error(
            "saving a profile command palette failed",
            i18n.get_locale_untracked(),
            &error,
            replace_profile_command_palette_error_message,
        )),
    });
    let save_profile_id = profile_id;
    let save = Callback::new(move |()| {
        let Some(graph) = state
            .draft
            .with_untracked(|draft| draft.as_ref().map(|draft| draft.graph().clone()))
        else {
            return;
        };
        replace_command_palette.dispatch_local(ReplaceProfileCommandPalette {
            profile_id: save_profile_id,
            graph,
        });
    });
    let save_disabled =
        Signal::derive(move || !state.dirty.get() || replace_command_palette.pending().get());
    let back_profile_id = profile_id;
    let back = Callback::new(move |()| {
        if create_action.pending().get_untracked() || update_action.pending().get_untracked() {
            return;
        }
        match screen.get_untracked() {
            CommandPaletteScreen::CreateAction { .. } => {
                screen.set(CommandPaletteScreen::Menu);
                state.status.set(Some(
                    t_string!(i18n, command_palette.discarded_action).to_owned(),
                ));
            }
            CommandPaletteScreen::EditAction(_) => {
                screen.set(CommandPaletteScreen::Menu);
                state.status.set(Some(
                    t_string!(i18n, command_palette.discarded_action_changes).to_owned(),
                ));
            }
            CommandPaletteScreen::CreateMenu { .. } => {
                screen.set(CommandPaletteScreen::Menu);
                state.status.set(Some(
                    t_string!(i18n, command_palette.discarded_submenu).to_owned(),
                ));
            }
            CommandPaletteScreen::Menu => {
                if state.menu_path.with_untracked(Vec::len) > 1 {
                    state.menu_path.update(|path| {
                        path.pop();
                    });
                } else {
                    app_navigation.settings.profile(back_profile_id);
                }
            }
        }
    });
    let form_cancel = Callback::new(move |()| back.run(()));
    let create_action_for_menu = Callback::new(move |()| {
        let Some(destination) = state.current_menu_id_untracked() else {
            return;
        };
        screen.set(CommandPaletteScreen::CreateAction { destination });
        state.status.set(Some(
            t_string!(i18n, command_palette.define_action).to_owned(),
        ));
    });
    let create_submenu_for_menu = Callback::new(move |()| {
        let Some(destination) = state.current_menu_id_untracked() else {
            return;
        };
        screen.set(CommandPaletteScreen::CreateMenu { destination });
        state.status.set(Some(
            t_string!(i18n, command_palette.define_submenu).to_owned(),
        ));
    });
    let edit_action = Callback::new(move |action: CmdPaletteAction| {
        let label = custom_action_display_label(action.label(), action.icon().as_ref());
        state.status.set(Some(td_string!(
            i18n.get_locale_untracked(),
            command_palette.editing_action,
            label = label
        )));
        screen.set(CommandPaletteScreen::EditAction(action));
    });
    let submit_action = Callback::new(move |configuration: CmdPaletteActionConfiguration| {
        let label =
            custom_action_display_label(configuration.label(), configuration.icon().as_ref());
        match screen.get_untracked() {
            CommandPaletteScreen::CreateAction { .. } => {
                pending_created_action_label.set(Some(label));
                create_action.dispatch_local(configuration);
            }
            CommandPaletteScreen::EditAction(action) => {
                pending_updated_action_label.set(Some(label));
                update_action.dispatch_local(UpdateCommandPaletteAction {
                    action_id: action.id(),
                    configuration,
                });
            }
            CommandPaletteScreen::Menu | CommandPaletteScreen::CreateMenu { .. } => {}
        }
    });
    let submit_submenu = Callback::new(move |menu: NewCommandPaletteMenu| {
        let CommandPaletteScreen::CreateMenu { destination } = screen.get_untracked() else {
            return;
        };
        let (label, icon, first_target) = menu.into_parts();
        let label_text = label.to_string();
        match state.create_submenu(destination, label, icon, first_target) {
            Ok(menu_id) => {
                state.menu_path.update(|path| path.push(menu_id));
                screen.set(CommandPaletteScreen::Menu);
                state.status.set(Some(td_string!(
                    i18n.get_locale_untracked(),
                    command_palette.submenu_created,
                    label = label_text.as_str()
                )));
            }
            Err(CommandPaletteDraftError::DuplicateMenuLabel) => state.status.set(Some(
                t_string!(i18n, command_palette.menu_label_duplicate).to_owned(),
            )),
            Err(CommandPaletteDraftError::MenuFull | CommandPaletteDraftError::MenuLimit) => {
                state.status.set(Some(
                    t_string!(i18n, command_palette.cannot_create_submenu).to_owned(),
                ));
            }
            Err(_) => state.status.set(Some(
                t_string!(i18n, command_palette.edit_failed).to_owned(),
            )),
        }
    });
    let retry_profile_id = profile_id;
    let profile_context_name = profile_name.as_str().to_owned();

    view! {
        <Screen>
            {move || {
                let current_screen = screen.get();
                let title = match &current_screen {
                    CommandPaletteScreen::Menu => t_string!(i18n, command_palette.title).to_owned(),
                    CommandPaletteScreen::CreateAction { .. } => {
                        t_string!(i18n, command_palette.new_action).to_owned()
                    }
                    CommandPaletteScreen::EditAction(_) => {
                        t_string!(i18n, command_palette.edit_shared_action).to_owned()
                    }
                    CommandPaletteScreen::CreateMenu { .. } => {
                        t_string!(i18n, command_palette.new_submenu).to_owned()
                    }
                };
                let back_label = if current_screen != CommandPaletteScreen::Menu
                    || state.menu_path.with(|path| path.len() > 1)
                {
                    t_string!(i18n, common.back).to_owned()
                } else {
                    t_string!(i18n, command_palette.back_to_profile).to_owned()
                };
                let header_action = (current_screen == CommandPaletteScreen::Menu)
                    .then(|| {
                        view! {
                            <IconButton
                                tone=IconButtonTone::Accent
                                aria_label=t_string!(i18n, command_palette.save_palette)
                                test_id=test_ids::COMMAND_PALETTE_SAVE.value()
                                disabled=save_disabled
                                aria_busy=replace_command_palette.pending()
                                on_click=save
                            >
                                <LucideIcon icon=icondata::LuSave size=18 />
                            </IconButton>
                        }
                    });
                view! {
                    <AppBar title on_back=back back_label>
                        {header_action}
                    </AppBar>
                }
            }}
            <Transition fallback=move || {
                view! {
                    <div class="flex min-h-0 flex-1 items-center justify-center">
                        <StatusState
                            message=t_string!(i18n, command_palette.loading)
                            variant=StatusStateVariant::Loading
                        />
                    </div>
                }
            }>
                {move || match command_palette_resource.get() {
                    None => ().into_any(),
                    Some(Err(error)) => {
                        let detail = report_request_error(
                            "loading a profile command palette failed",
                            i18n.get_locale(),
                            &error,
                            get_profile_command_palette_error_message,
                        );
                        let action: Children = Box::new({
                            let profile_id = retry_profile_id;
                            move || {
                                view! {
                                    <Button
                                        size=ButtonSize::Compact
                                        on_click=Callback::new(move |()| {
                                            invalidate_profile_command_palette_query(profile_id);
                                        })
                                    >
                                        {t_string!(i18n, common.retry)}
                                    </Button>
                                }
                                    .into_any()
                            }
                        });
                        view! {
                            <div class="flex min-h-0 flex-1 items-center justify-center">
                                <StatusState
                                    message=t_string!(i18n, command_palette.load_failed)
                                    detail=Some(detail)
                                    action=Some(action)
                                    variant=StatusStateVariant::Error
                                />
                            </div>
                        }
                            .into_any()
                    }
                    Some(Ok(_)) => {
                        match screen.get() {
                            CommandPaletteScreen::Menu => {
                                view! {
                                    <CommandPaletteMenuEditor
                                        state
                                        actions
                                        actions_resource
                                        on_create_action=create_action_for_menu
                                        on_create_menu=create_submenu_for_menu
                                        on_edit_action=edit_action
                                    />
                                }
                                    .into_any()
                            }
                            CommandPaletteScreen::CreateAction { .. } => {
                                view! {
                                    <TerminalActionForm
                                        pending=create_action.pending().into()
                                        on_cancel=form_cancel
                                        on_submit=submit_action
                                    />
                                }
                                    .into_any()
                            }
                            CommandPaletteScreen::EditAction(action) => {
                                view! {
                                    <TerminalActionForm
                                        initial=action.configuration().clone()
                                        pending=update_action.pending().into()
                                        on_cancel=form_cancel
                                        on_submit=submit_action
                                    />
                                }
                                    .into_any()
                            }
                            CommandPaletteScreen::CreateMenu { .. } => {
                                view! {
                                    <CommandPaletteMenuForm
                                        state
                                        actions
                                        actions_resource
                                        on_cancel=form_cancel
                                        on_submit=submit_submenu
                                    />
                                }
                                    .into_any()
                            }
                        }
                    }
                }}
            </Transition>
            <p
                class="min-h-11 shrink-0 border-t border-line bg-surface px-3 py-2 text-xs leading-relaxed text-dim"
                aria-live="polite"
            >
                {move || {
                    state
                        .status
                        .get()
                        .unwrap_or_else(|| {
                            td_string!(
                                i18n.get_locale(),
                            command_palette.profile_context,
                            profile_name = profile_context_name.as_str()
                            )
                        })
                }}
            </p>
        </Screen>
    }
}
