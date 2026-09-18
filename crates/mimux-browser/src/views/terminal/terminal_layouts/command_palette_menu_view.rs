mod draft;
mod entry_chooser;
mod menu_editor;
mod menu_form;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{
    get_command_palette_menu_graph_error_message, replace_command_palette_menu_graph_error_message,
    terminal_setup_error_message, use_i18n,
};
use mimux_models::{
    CmdPaletteMenuGraph, CmdPaletteMenuId, CmdPaletteMenuTarget, TerminalActionIcon,
    TerminalActionLabel,
};
use mimux_ui_contracts::test_ids;

use self::{
    draft::{CommandPaletteDraft, CommandPaletteDraftError, MoveDirection},
    menu_editor::CommandPaletteMenuEditor,
    menu_form::{CommandPaletteMenuForm, NewCommandPaletteMenu},
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            button::{Button, ButtonSize},
            status_state::{StatusState, StatusStateVariant},
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::terminal::{
        terminal_actions::api::{
            query::{
                invalidate_command_palette_menu_graph_query, use_get_command_palette_menu_graph,
                use_list_terminal_actions,
            },
            replace_command_palette_menu_graph::{
                ReplaceCommandPaletteMenuGraph, use_replace_command_palette_menu_graph,
            },
        },
        terminal_layouts::api::use_menu_metadata,
    },
};

#[derive(Clone, Copy)]
struct CommandPaletteEditorState {
    title: RwSignal<String>,
    draft: RwSignal<Option<CommandPaletteDraft>>,
    menu_path: RwSignal<Vec<CmdPaletteMenuId>>,
    dirty: RwSignal<bool>,
    status: RwSignal<Option<String>>,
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
    label: TerminalActionLabel,
    icon: TerminalActionIcon,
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
        let path = self.menu_path.get_untracked();
        let path = if path.first() == Some(&draft.root_menu_id())
            && path.iter().all(|id| draft.find_menu(*id).is_some())
        {
            path
        } else {
            vec![draft.root_menu_id()]
        };
        self.menu_path.set(path);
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
        label: TerminalActionLabel,
        icon: TerminalActionIcon,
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
pub(crate) fn CommandPaletteMenuView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let params = use_params_map();
    let cmd_palette_menu_id = params.with(|params| {
        params
            .get("cmd_palette_menu_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| CmdPaletteMenuId::try_new(value).ok())
    });
    RoutedAppBarController::expect().configure(RoutedAppBarConfig::new(
        t_string!(i18n, command_palette.title),
        t_string!(i18n, command_palette.back_to_catalog),
        Callback::new(move |()| {
            app_navigation.settings.command_palette_menus();
        }),
    ));

    match cmd_palette_menu_id {
        Some(cmd_palette_menu_id) => {
            view! { <CommandPaletteMenu cmd_palette_menu_id /> }.into_any()
        }
        None => view! {
            <StatusState
                message=t_string!(i18n, command_palette.not_found)
                variant=StatusStateVariant::Error
            />
        }
        .into_any(),
    }
}

#[component]
fn CommandPaletteMenu(cmd_palette_menu_id: CmdPaletteMenuId) -> impl IntoView {
    let i18n = use_i18n();
    let setup_resource = use_menu_metadata(cmd_palette_menu_id);
    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, command_palette.loading)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            <For
                each=move || {
                    setup_resource.get().and_then(Result::ok).into_iter().collect::<Vec<_>>()
                }
                key=|setup| setup.menu_id()
                let:setup
            >
                <CommandPaletteGraphEditor cmd_palette_menu_id setup_title=setup.label().clone() />
            </For>
            {move || {
                setup_resource
                    .get()
                    .and_then(Result::err)
                    .map(|error| {
                        view! {
                            <StatusState
                                message=report_request_error(
                                    "loading terminal setup failed",
                                    i18n.get_locale(),
                                    &error,
                                    terminal_setup_error_message,
                                )
                                variant=StatusStateVariant::Error
                            />
                        }
                    })
            }}
        </Transition>
    }
}

fn use_menu_editor_controls(
    state: CommandPaletteEditorState,
    cmd_palette_menu_id: CmdPaletteMenuId,
) -> super::editor_controls::EditorControls {
    use super::editor_controls::EditorControls;
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let replace = use_replace_command_palette_menu_graph(move |result| match result {
        Ok(()) => {
            state.dirty.set(false);
            let saved_title = state.title.get_untracked();
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                command_palette.saved,
                setup_title = saved_title.trim()
            )));
        }
        Err(error) => toasts.error(report_request_error(
            "saving a command palette menu failed",
            i18n.get_locale_untracked(),
            &error,
            replace_command_palette_menu_graph_error_message,
        )),
    });
    let save = Callback::new(move |()| {
        if replace.pending().get_untracked() {
            return;
        }
        let Some(graph) = state
            .draft
            .with_untracked(|draft| draft.as_ref().map(|draft| draft.graph().clone()))
        else {
            return;
        };
        let Ok(label) = TerminalActionLabel::try_new(state.title.get_untracked()) else {
            toasts.warning(t_string!(i18n, terminal_layouts.title_field));
            return;
        };
        let menus = graph
            .menus()
            .iter()
            .map(|menu| {
                if menu.id() == graph.root_menu_id() {
                    mimux_models::CmdPaletteMenu::new(
                        menu.id(),
                        label.clone(),
                        menu.icon().clone(),
                        menu.entries().to_vec(),
                    )
                } else {
                    menu.clone()
                }
            })
            .collect();
        let Ok(graph) = CmdPaletteMenuGraph::try_new(graph.root_menu_id(), menus) else {
            toasts.warning(t_string!(i18n, command_palette.edit_failed));
            return;
        };
        replace.dispatch_local(ReplaceCommandPaletteMenuGraph {
            cmd_palette_menu_id,
            graph,
        });
    });
    EditorControls {
        save,
        dirty: state.dirty.into(),
        pending: replace.pending().into(),
        disabled: Signal::derive(move || !state.dirty.get() || replace.pending().get()),
    }
}

#[component]
pub(super) fn CommandPaletteGraphEditor(
    cmd_palette_menu_id: CmdPaletteMenuId,
    setup_title: TerminalActionLabel,
    #[prop(optional)] on_ready: Option<Callback<super::editor_controls::EditorControls>>,
) -> impl IntoView {
    use crate::views::terminal::ui::shared_action_dialog::{
        ActionDialogRequest, SharedActionDialog,
    };

    let navigation = use_app_navigation();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let resource = use_get_command_palette_menu_graph(cmd_palette_menu_id);
    let actions_resource = use_list_terminal_actions();
    let state = CommandPaletteEditorState {
        title: RwSignal::new(setup_title.into_inner()),
        draft: RwSignal::new(None),
        menu_path: RwSignal::new(Vec::new()),
        dirty: RwSignal::new(false),
        status: RwSignal::new(None),
    };
    use_unsaved_changes(move || state.dirty.get());
    sync_menu_resource(state, resource);
    let actions = Signal::derive(move || {
        actions_resource
            .get()
            .and_then(Result::ok)
            .unwrap_or_default()
    });
    let action_request = RwSignal::new(None);
    let submenu_requested = RwSignal::new(false);
    let controls = use_menu_editor_controls(state, cmd_palette_menu_id);
    controls.bind(
        on_ready,
        RoutedAppBarConfig::new(
            t_string!(i18n, command_palette.title),
            t_string!(i18n, command_palette.back_to_catalog),
            Callback::new(move |()| navigation.settings.command_palette_menus()),
        ),
        t_string!(i18n, command_palette.save_palette).to_owned(),
        test_ids::COMMAND_PALETTE_SAVE.value(),
    );
    view! {
        <Show when=move || state.draft.with(Option::is_some)>
            <fieldset class="layout-workspace-editor" disabled=move || controls.pending.get()>
                <CommandPaletteMenuEditor
                    root_menu_id=cmd_palette_menu_id
                    state
                    actions
                    actions_resource
                    embedded=on_ready.is_some()
                    on_create_action=Callback::new(move |()| {
                        action_request.set(Some(ActionDialogRequest::Create));
                    })
                    on_create_menu=Callback::new(move |()| submenu_requested.set(true))
                    on_edit_action=Callback::new(move |action| {
                        action_request.set(Some(ActionDialogRequest::Edit(action)));
                    })
                />
            </fieldset>
        </Show>
        <Show when=move || state.draft.with(Option::is_none)>
            <MenuLoadState resource cmd_palette_menu_id />
        </Show>
        <p class="profile-editor-status" aria-live="polite">
            {move || {
                state
                    .status
                    .get()
                    .unwrap_or_else(|| {
                        if state.dirty.get() {
                            t_string!(i18n, command_palette.unsaved).to_owned()
                        } else {
                            t_string!(i18n, terminal_layouts.edit_actions_hint).to_owned()
                        }
                    })
            }}
        </p>
        <SharedActionDialog
            request=action_request
            on_created=Callback::new(move |id| {
                if !state
                    .current_menu_id_untracked()
                    .is_some_and(|menu| state.place_target(menu, CmdPaletteMenuTarget::Action(id)))
                {
                    toasts.warning(t_string!(i18n, command_palette.edit_failed));
                }
            })
            on_saved=Callback::new(move |label: String| {
                state
                    .status
                    .set(
                        Some(
                            td_string!(
                                i18n.get_locale_untracked(), command_palette.action_updated, label = label.as_str()
                            ),
                        ),
                    );
            })
        />
        <SubmenuDialog requested=submenu_requested state actions actions_resource />
    }
}

#[component]
fn SubmenuDialog(
    requested: RwSignal<bool>,
    state: CommandPaletteEditorState,
    actions: Signal<Vec<mimux_models::TerminalAction>>,
    actions_resource: LocalResource<
        Result<Vec<mimux_models::TerminalAction>, crate::shared::grpc::RequestError>,
    >,
) -> impl IntoView {
    use crate::shared::ui::dialog::{DialogActions, DialogModal, DialogRoot};
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let open = RwSignal::new(false);
    let dirty = RwSignal::new(false);
    let disabled = RwSignal::new(true);
    Effect::new(move |_| {
        if requested.get() {
            open.set(true);
        }
    });
    let submit = Callback::new(move |menu: NewCommandPaletteMenu| {
        let Some(destination) = state.current_menu_id_untracked() else {
            return;
        };
        let (label, icon, first) = menu.into_parts();
        match state.create_submenu(destination, label, icon, first) {
            Ok(id) => {
                state.menu_path.update(|path| path.push(id));
                open.set(false);
            }
            Err(CommandPaletteDraftError::DuplicateMenuLabel) => {
                toasts.warning(t_string!(i18n, command_palette.menu_label_duplicate));
            }
            Err(_) => toasts.warning(t_string!(i18n, command_palette.cannot_create_submenu)),
        }
    });
    view! {
        <DialogRoot open>
            <Show when=move || requested.get()>
                <DialogModal
                    title=t_string!(i18n, command_palette.new_submenu)
                    description=""
                    close_label=t_string!(i18n, common.close)
                    on_close=Callback::new(move |()| requested.set(false))
                >
                    <CommandPaletteMenuForm
                        state
                        dirty
                        actions
                        actions_resource
                        submit_disabled=disabled
                        on_submit=submit
                    />
                    <DialogActions slot:actions>
                        <menu_form::CommandPaletteMenuSubmit disabled />
                    </DialogActions>
                </DialogModal>
            </Show>
        </DialogRoot>
    }
}

#[component]
fn MenuLoadState(
    resource: LocalResource<
        Result<mimux_models::CmdPaletteMenuGraph, crate::shared::grpc::RequestError>,
    >,
    cmd_palette_menu_id: CmdPaletteMenuId,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        {move || match resource.get() {
            Some(Err(error)) => {
                view! {
                    <StatusState
                        variant=StatusStateVariant::Error
                        message=report_request_error(
                            "loading a command palette menu failed",
                            i18n.get_locale(),
                            &error,
                            get_command_palette_menu_graph_error_message,
                        )
                    />
                    <Button
                        size=ButtonSize::Compact
                        on_click=Callback::new(move |()| invalidate_command_palette_menu_graph_query(
                            cmd_palette_menu_id,
                        ))
                    >
                        {t_string!(i18n, common.retry)}
                    </Button>
                }
                    .into_any()
            }
            _ => {
                view! {
                    <StatusState
                        variant=StatusStateVariant::Loading
                        message=t_string!(i18n, command_palette.loading)
                    />
                }
                    .into_any()
            }
        }}
    }
}

fn sync_menu_resource(
    state: CommandPaletteEditorState,
    resource: LocalResource<Result<CmdPaletteMenuGraph, crate::shared::grpc::RequestError>>,
) {
    Effect::new(move |_| {
        let dirty = state.dirty.get();
        if let Some(Ok(graph)) = resource.get() {
            let changed = state
                .draft
                .with_untracked(|draft| draft.as_ref().is_none_or(|draft| draft.graph() != &graph));
            if changed && !dirty {
                state.load(&graph);
            }
        }
    });
}
