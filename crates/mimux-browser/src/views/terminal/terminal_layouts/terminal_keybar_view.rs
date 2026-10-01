mod draft;
mod drag;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{
    get_terminal_keybar_error_message, replace_terminal_keybar_error_message,
    terminal_setup_error_message, use_i18n,
};
use mimux_models::{
    TerminalAction, TerminalActionId, TerminalBuiltInAction, TerminalKeybarConfiguration,
    terminal_keybar::{TerminalKeybarId, TerminalKeybarTitle},
};
use mimux_ui_contracts::test_ids;

use self::draft::{KeybarDraft, KeybarDraftError, MoveDirection};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            button::{Button, ButtonSize, ButtonVariant},
            card::{Card, CardPresentation},
            chevron::Chevron,
            dialog::{DialogRoot, DialogTrigger, DialogTriggerPresentation, use_dialog_control},
            icon_tile::{IconTile, IconTileSize},
            keycap::{KeyTray, Keycap, KeycapVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            note::Note,
            reorderable_list_item::{
                ReorderableListItem, ReorderableListItemContent, ReorderableListItemControls,
                ReorderableListPlacement,
            },
            status_state::{StatusState, StatusStateVariant},
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::terminal::{
        terminal_actions::{
            TerminalActionPresentation,
            api::{
                query::{
                    invalidate_terminal_keybar_query, use_get_terminal_keybar,
                    use_list_terminal_actions,
                },
                replace_terminal_keybar::{ReplaceTerminalKeybar, use_replace_terminal_keybar},
            },
            resolve_terminal_action, terminal_action_icon, terminal_action_key,
            terminal_action_presentation,
        },
        terminal_layouts::api::use_keybar_metadata,
        ui::{
            action_chooser::TerminalActionChooserSheet, keycap_content::TerminalActionKeycapContent,
        },
    },
};

#[derive(Clone, Copy)]
struct KeybarEditorState {
    title: RwSignal<String>,
    saved_title: RwSignal<String>,
    draft: RwSignal<Option<KeybarDraft>>,
    saved: RwSignal<Option<KeybarDraft>>,
    status: RwSignal<Option<String>>,
    selected: RwSignal<Option<TerminalActionId>>,
    arrange: RwSignal<bool>,
}

impl KeybarEditorState {
    fn load(self, configuration: &TerminalKeybarConfiguration) {
        let draft = KeybarDraft::new(configuration.clone());
        self.draft.set(Some(draft.clone()));
        self.saved.set(Some(draft));
    }

    fn dirty(self) -> bool {
        self.draft.get() != self.saved.get() || self.title.get().trim() != self.saved_title.get()
    }

    fn dirty_untracked(self) -> bool {
        self.draft.get_untracked() != self.saved.get_untracked()
            || self.title.get_untracked().trim() != self.saved_title.get_untracked()
    }

    fn is_full(self) -> bool {
        self.draft
            .with(|draft| draft.as_ref().is_some_and(KeybarDraft::is_full))
    }

    fn placements(self) -> Vec<TerminalActionId> {
        self.draft
            .with(|draft| draft.as_ref().map(|draft| draft.placements().to_vec()))
            .unwrap_or_default()
    }

    fn add(self, target: TerminalActionId) -> Result<(), KeybarDraftError> {
        self.mutate(|draft| draft.add(target))?;
        self.selected.set(Some(target));
        Ok(())
    }

    fn remove(self, target: TerminalActionId) -> Result<(), KeybarDraftError> {
        self.mutate(|draft| draft.remove(target))
    }

    fn move_target(
        self,
        target: TerminalActionId,
        direction: MoveDirection,
    ) -> Result<(), KeybarDraftError> {
        self.mutate(|draft| draft.move_target(target, direction))
    }

    fn mutate(
        self,
        change: impl FnOnce(&mut KeybarDraft) -> Result<(), KeybarDraftError>,
    ) -> Result<(), KeybarDraftError> {
        let mut result = Err(KeybarDraftError::Invalid);
        self.draft.update(|draft| {
            result = draft
                .as_mut()
                .map_or(Err(KeybarDraftError::Invalid), change);
        });
        result
    }
}

#[component]
pub(crate) fn TerminalKeybarView() -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let params = use_params_map();
    let terminal_keybar_id = params.with(|params| {
        params
            .get("terminal_keybar_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| TerminalKeybarId::try_new(value).ok())
    });
    RoutedAppBarController::expect().configure(RoutedAppBarConfig::new(
        t_string!(i18n, keybar.title),
        t_string!(i18n, keybar.back_to_catalog),
        Callback::new(move |()| {
            app_navigation.settings.terminal_keybars();
        }),
    ));

    match terminal_keybar_id {
        Some(terminal_keybar_id) => view! { <TerminalKeybarRoute terminal_keybar_id /> }.into_any(),
        None => view! {
            <StatusState
                message=t_string!(i18n, keybar.not_found)
                variant=StatusStateVariant::Error
            />
        }
        .into_any(),
    }
}

#[component]
fn TerminalKeybarRoute(terminal_keybar_id: TerminalKeybarId) -> impl IntoView {
    let i18n = use_i18n();
    let setup_resource = use_keybar_metadata(terminal_keybar_id);
    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, keybar.loading)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            <For
                each=move || {
                    setup_resource.get().and_then(Result::ok).into_iter().collect::<Vec<_>>()
                }
                key=|setup| setup.id()
                let:setup
            >
                <TerminalKeybarEditor terminal_keybar_id setup_title=setup.title().clone() />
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

fn use_keybar_editor_controls(
    state: KeybarEditorState,
    terminal_keybar_id: TerminalKeybarId,
) -> super::editor_controls::EditorControls {
    use super::editor_controls::EditorControls;
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let replace = use_replace_terminal_keybar(move |result| match result {
        Ok(()) => {
            state.saved.set(state.draft.get_untracked());
            state
                .saved_title
                .set(state.title.get_untracked().trim().to_owned());
            let saved_title = state.saved_title.get_untracked();
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                keybar.saved,
                setup_title = saved_title.as_str()
            )));
        }
        Err(error) => toasts.error(report_request_error(
            "saving a keybar failed",
            i18n.get_locale_untracked(),
            &error,
            replace_terminal_keybar_error_message,
        )),
    });
    let save = Callback::new(move |()| {
        if replace.pending().get_untracked() {
            return;
        }
        let Some(configuration) = state
            .draft
            .with_untracked(|draft| draft.as_ref().map(|draft| draft.configuration().clone()))
        else {
            return;
        };
        let Ok(title) = TerminalKeybarTitle::try_new(state.title.get_untracked()) else {
            toasts.warning(t_string!(i18n, terminal_layouts.title_field));
            return;
        };
        replace.dispatch_local(ReplaceTerminalKeybar {
            terminal_keybar_id,
            configuration,
            title: Some(title),
        });
    });
    EditorControls {
        save,
        dirty: Signal::derive(move || state.dirty()),
        pending: replace.pending().into(),
        disabled: Signal::derive(move || !state.dirty() || replace.pending().get()),
    }
}

#[component]
pub(super) fn TerminalKeybarEditor(
    terminal_keybar_id: TerminalKeybarId,
    setup_title: TerminalKeybarTitle,
    #[prop(optional)] on_ready: Option<Callback<super::editor_controls::EditorControls>>,
) -> impl IntoView {
    use crate::views::terminal::ui::shared_action_dialog::{
        ActionDialogRequest, SharedActionDialog,
    };

    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let resource = use_get_terminal_keybar(terminal_keybar_id);
    let actions_resource = use_list_terminal_actions();
    let state = KeybarEditorState {
        title: RwSignal::new(setup_title.to_string()),
        saved_title: RwSignal::new(setup_title.into_inner()),
        draft: RwSignal::new(None),
        saved: RwSignal::new(None),
        status: RwSignal::new(None),
        selected: RwSignal::new(None),
        arrange: RwSignal::new(false),
    };
    use_unsaved_changes(move || state.dirty());
    let configuration_snapshot = Memo::new(move |_| resource.get());
    Effect::new(move |_| {
        if let Some(Ok(configuration)) = configuration_snapshot.get()
            && !state.dirty_untracked()
        {
            state.load(&configuration);
        }
    });
    let actions = Signal::derive(move || {
        actions_resource
            .get()
            .and_then(Result::ok)
            .unwrap_or_default()
    });
    let action_request = RwSignal::new(None);
    let controls = use_keybar_editor_controls(state, terminal_keybar_id);
    controls.bind(
        on_ready,
        RoutedAppBarConfig::new(
            t_string!(i18n, keybar.title),
            t_string!(i18n, keybar.back_to_catalog),
            Callback::new(move |()| navigation.settings.terminal_keybars()),
        ),
        super::terminal_keybar_tour::TERMINAL_KEYBAR_TOUR,
        t_string!(i18n, keybar.save_keybar).to_owned(),
        test_ids::PROFILE_KEYBAR_SAVE.value(),
    );
    view! {
        <Show when=move || state.draft.with(Option::is_some)>
            <fieldset class="layout-workspace-editor" disabled=move || controls.pending.get()>
                <KeybarEditorBody
                    terminal_keybar_id
                    state
                    actions
                    actions_resource
                    embedded=on_ready.is_some()
                    on_create_action=Callback::new(move |()| {
                        if !state.is_full() {
                            action_request.set(Some(ActionDialogRequest::Create));
                        }
                    })
                    on_edit_action=Callback::new(move |action| {
                        action_request.set(Some(ActionDialogRequest::Edit(action)));
                    })
                />
            </fieldset>
        </Show>
        <Show when=move || state.draft.with(Option::is_none)>
            <KeybarLoadState resource terminal_keybar_id />
        </Show>
        <KeybarEditorStatus state />
        <SharedActionDialog
            request=action_request
            on_created=Callback::new(move |id| {
                if state.add(id).is_err() {
                    toasts.warning(t_string!(i18n, keybar.edit_failed));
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
    }
}

#[component]
fn KeybarEditorStatus(state: KeybarEditorState) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <p class="profile-editor-status" aria-live="polite">
            {move || {
                state
                    .status
                    .get()
                    .unwrap_or_else(|| {
                        if state.dirty() {
                            t_string!(i18n, keybar.unsaved).to_owned()
                        } else {
                            t_string!(i18n, terminal_layouts.edit_actions_hint).to_owned()
                        }
                    })
            }}
        </p>
    }
}

#[component]
fn KeybarEditorBody(
    terminal_keybar_id: TerminalKeybarId,
    state: KeybarEditorState,
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    on_create_action: Callback<()>,
    on_edit_action: Callback<TerminalAction>,
    embedded: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let arrange = state.arrange;
    let scroll = NodeRef::<leptos::html::Div>::new();
    view! {
        <div
            class="keybar-editor-preview"
            data-tour=super::terminal_keybar_tour::PREVIEW_ANCHOR.value()
        >
            <p>{t_string!(i18n, keybar.live_keybar)}</p>
            <KeybarPreview state actions />
        </div>
        <div node_ref=scroll class="profile-editor-scroll layout-workspace-actions">
            {(!embedded)
                .then(|| {
                    view! {
                        <div class="ui-form-panel">
                            <crate::shared::ui::field_label::FieldLabel
                                for_id="terminal-keybar-title"
                                label=t_string!(i18n, terminal_layouts.title_field)
                            />
                            <crate::shared::ui::text_input::TextInput
                                id="terminal-keybar-title"
                                test_id="terminal-keybar-title"
                                value=state.title
                                on_input=Callback::new(move |value| state.title.set(value))
                                placeholder=t_string!(i18n, terminal_layouts.title_field)
                                aria_label=t_string!(i18n, terminal_layouts.title_field)
                                required=true
                                max_length=64
                            />
                        </div>
                    }
                })}
            <div
                class="layout-workspace-list-toolbar"
                data-tour=super::terminal_keybar_tour::TOOLBAR_ANCHOR.value()
            >
                <Show when=move || !state.is_full()>
                    <DialogRoot>
                        <DialogTrigger
                            presentation=DialogTriggerPresentation::CompactDashed
                            test_id=test_ids::PROFILE_KEYBAR_ADD_ACTION.value()
                        >
                            <LucideIcon icon=icondata::LuPlus size=16 />
                            {t_string!(i18n, terminal_layouts.add)}
                        </DialogTrigger>
                        <KeybarActionChooser state actions actions_resource on_create_action />
                    </DialogRoot>
                </Show>
                <super::layout_workspace::ArrangeButton
                    active=arrange
                    disabled=Signal::derive(move || state.placements().is_empty())
                    on_toggle=Callback::new(move |()| state.status.set(None))
                />
            </div>
            <Show when=move || arrange.get()>
                <Note>{t_string!(i18n, terminal_editor.reorder_hint)}</Note>
            </Show>
            <Card
                attr:data-tour=super::terminal_keybar_tour::LIST_ANCHOR.value()
                presentation=CardPresentation::List
                role="list"
                aria_label=t_string!(i18n, keybar.ordered_actions)
            >
                <For each=move || state.placements() key=|target| *target let:target>
                    <KeybarActionRow state actions target on_edit_action arrange scroll />
                </For>
            </Card>
            <Show when=move || state.placements().is_empty()>
                <StatusState message=t_string!(i18n, terminal_layouts.empty_keybar) />
            </Show>
            {(!embedded)
                .then(|| {
                    view! {
                        <super::setup_delete::SetupDelete target=super::setup_delete::SetupDeleteTarget::Keybar(
                            terminal_keybar_id,
                        ) />
                    }
                })}
        </div>
    }
}

#[component]
fn KeybarPreview(state: KeybarEditorState, actions: Signal<Vec<TerminalAction>>) -> impl IntoView {
    let i18n = use_i18n();
    let preview = NodeRef::<leptos::html::Div>::new();
    Effect::new(move |_| {
        let selected = state.selected.get();
        if preview.get().is_some() && selected.is_some() {
            leptos::leptos_dom::helpers::request_animation_frame(move || {
                reveal_selected_preview_action(preview);
            });
        }
    });

    view! {
        <div node_ref=preview>
            <KeyTray
                test_id=test_ids::PROFILE_KEYBAR_PREVIEW.value()
                aria_label=t_string!(i18n, keybar.live_keybar)
            >
                <For
                    each=move || state.placements()
                    key=|target| terminal_action_key(*target)
                    children=move |target| {
                        view! { <KeybarPreviewAction state actions target /> }
                    }
                />
            </KeyTray>
        </div>
    }
}

fn reveal_selected_preview_action(preview: NodeRef<leptos::html::Div>) {
    use wasm_bindgen::JsCast;
    let Some(preview) = preview.try_get_untracked().flatten() else {
        return;
    };
    let Some(scroll) = preview
        .query_selector(".ui-key-tray-scroll")
        .ok()
        .flatten()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let Some(selected) = scroll
        .query_selector("button[aria-pressed='true']")
        .ok()
        .flatten()
    else {
        return;
    };
    let selected_bounds = selected.get_bounding_client_rect();
    let scroll_bounds = scroll.get_bounding_client_rect();
    scroll.scroll_to_with_x_and_y(
        f64::from(scroll.scroll_left()) + selected_bounds.left()
            - scroll_bounds.left()
            - (f64::from(scroll.client_width()) - selected_bounds.width()) / 2.0,
        0.0,
    );
}

#[component]
fn KeybarPreviewAction(
    state: KeybarEditorState,
    actions: Signal<Vec<TerminalAction>>,
    target: TerminalActionId,
) -> impl IntoView {
    let i18n = use_i18n();
    let disabled = Signal::derive(move || {
        matches!(
            resolve_terminal_action(target, &actions.get())
                .map(|action| action.definition().clone()),
            Some(mimux_models::TerminalActionDefinition::BuiltIn(
                TerminalBuiltInAction::BeginSelection
            ))
        )
    });

    view! {
        {move || {
            resolve_terminal_action(target, &actions.get())
                .map(|selection| {
                    let presentation = terminal_action_presentation(i18n.get_locale(), &selection);
                    let label = presentation.label.clone();
                    let variant = Signal::derive(move || {
                        if state.selected.get() == Some(target) {
                            KeycapVariant::Active
                        } else {
                            match selection.definition() {
                                mimux_models::TerminalActionDefinition::BuiltIn(
                                    TerminalBuiltInAction::Interrupt,
                                ) => KeycapVariant::Danger,
                                _ => KeycapVariant::Default,
                            }
                        }
                    });
                    view! {
                        <Keycap
                            variant
                            disabled
                            aria_pressed=Signal::derive(move || Some(
                                state.selected.get() == Some(target),
                            ))
                            aria_label=presentation.label.clone()
                            test_id=test_ids::terminal_keybar_action(&terminal_action_key(target))
                            on_click=Callback::new(move |()| {
                                state.selected.set(Some(target));
                                state
                                    .status
                                    .set(
                                        Some(
                                            td_string!(
                                                i18n.get_locale_untracked(),
                                                keybar.previewed,
                                                label = label.as_str()
                                            ),
                                        ),
                                    );
                            })
                        >
                            <TerminalActionKeycapContent
                                icon=presentation.icon
                                color=presentation.color
                            />
                        </Keycap>
                    }
                })
        }}
    }
}

#[component]
fn KeybarActionRow(
    state: KeybarEditorState,
    actions: Signal<Vec<TerminalAction>>,
    target: TerminalActionId,
    on_edit_action: Callback<TerminalAction>,
    arrange: RwSignal<bool>,
    scroll: NodeRef<leptos::html::Div>,
) -> impl IntoView {
    let i18n = use_i18n();
    let presentation = Memo::new(move |_| {
        actions.with(|actions| {
            resolve_terminal_action(target, actions).map_or_else(
                || missing_action_presentation(i18n.get_locale(), target),
                |selection| terminal_action_presentation(i18n.get_locale(), &selection),
            )
        })
    });
    let placement = Signal::derive(move || {
        let placements = state.placements();
        let index = placements
            .iter()
            .position(|candidate| *candidate == target)?;
        ReorderableListPlacement::try_new(index, placements.len())
    });
    let action_id = Some(target);
    let edit = action_id.map(|action_id| {
        Callback::new(move |()| {
            state.selected.set(Some(target));
            if arrange.get_untracked() {
                return;
            }
            if let Some(action) = actions
                .get_untracked()
                .into_iter()
                .find(|action| action.id() == action_id)
            {
                on_edit_action.run(action);
            }
        })
    });
    let edit_label = Signal::derive(move || {
        action_id.map(|_| {
            let label = presentation.get().label;
            if arrange.get() {
                td_string!(
                    i18n.get_locale(),
                    terminal_editor.arrange_action,
                    label = label.as_str()
                )
            } else {
                td_string!(
                    i18n.get_locale(),
                    command_palette.edit_action,
                    label = label.as_str()
                )
            }
        })
    });
    let move_up = Callback::new(move |()| {
        if state.move_target(target, MoveDirection::Up).is_ok() {
            let label = presentation.get_untracked().label;
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                keybar.moved_up,
                label = label.as_str()
            )));
        }
    });
    let move_down = Callback::new(move |()| {
        if state.move_target(target, MoveDirection::Down).is_ok() {
            let label = presentation.get_untracked().label;
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                keybar.moved_down,
                label = label.as_str()
            )));
        }
    });
    let remove = Callback::new(move |()| {
        if state.remove(target).is_ok() {
            let label = presentation.get_untracked().label;
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                keybar.removed,
                label = label.as_str()
            )));
        }
    });

    view! {
        <ReorderableListItem
            placement
            animate=Signal::derive(move || !arrange.get())
            test_id=test_ids::profile_keybar_placement(&terminal_action_key(target))
        >
            <Show when=move || arrange.get()>
                <drag::KeybarDragHandle
                    state
                    target
                    scroll
                    label=Signal::derive(move || presentation.get().label)
                />
            </Show>
            <ReorderableListItemContent on_click=edit aria_label=edit_label>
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
            <Show when=move || {
                arrange.get() && state.selected.get() == Some(target)
            }>
                {move || {
                    let label = presentation.get().label;
                    let move_up_label = td_string!(
                        i18n.get_locale(),
                    keybar.move_up,
                    label = label.as_str()
                    );
                    let move_down_label = td_string!(
                        i18n.get_locale(),
                    keybar.move_down,
                    label = label.as_str()
                    );
                    let remove_label = td_string!(
                        i18n.get_locale(),
                    keybar.remove,
                    label = label.as_str()
                    );
                    view! {
                        <div class="keybar-row-move-actions">
                            <Button
                                size=ButtonSize::Compact
                                variant=ButtonVariant::Secondary
                                aria_label=t_string!(i18n, terminal_editor.move_first)
                                disabled=Signal::derive(move || {
                                    !placement
                                        .get()
                                        .is_some_and(ReorderableListPlacement::can_move_up)
                                })
                                on_click=Callback::new(move |()| {
                                    let _ = state.mutate(|draft| draft.move_to(target, 0));
                                })
                            >
                                <LucideIcon icon=icondata::LuChevronsUp size=18 />
                            </Button>
                            <Button
                                size=ButtonSize::Compact
                                variant=ButtonVariant::Secondary
                                aria_label=t_string!(i18n, terminal_editor.move_last)
                                disabled=Signal::derive(move || {
                                    !placement
                                        .get()
                                        .is_some_and(ReorderableListPlacement::can_move_down)
                                })
                                on_click=Callback::new(move |()| {
                                    let destination = state.placements().len().saturating_sub(1);
                                    let _ = state
                                        .mutate(|draft| draft.move_to(target, destination));
                                })
                            >
                                <LucideIcon icon=icondata::LuChevronsDown size=18 />
                            </Button>
                            <ReorderableListItemControls
                                placement
                                on_move_up=move_up
                                on_move_down=move_down
                                on_remove=remove
                                move_up_label
                                move_down_label
                                remove_label
                            />
                        </div>
                    }
                }}
            </Show>
        </ReorderableListItem>
    }
}

fn missing_action_presentation(
    locale: mimux_i18n::Locale,
    target: TerminalActionId,
) -> TerminalActionPresentation {
    let label = td_string!(
        locale,
        command_palette.missing_entry,
        identity = terminal_action_key(target)
    );
    TerminalActionPresentation {
        configured_label: Some(label.clone()),
        label,
        detail: td_string!(locale, keybar.edit_failed).to_owned(),
        icon: terminal_action_icon("missing"),
        color: None,
    }
}

#[component]
fn KeybarActionChooser(
    state: KeybarEditorState,
    actions: Signal<Vec<TerminalAction>>,
    actions_resource: LocalResource<Result<Vec<TerminalAction>, RequestError>>,
    on_create_action: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let unavailable_targets = Signal::derive(move || state.placements());
    let select = Callback::new(move |(target, label): (TerminalActionId, String)| {
        if state.add(target).is_ok() {
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                keybar.placed,
                label = label.as_str()
            )));
            dialog.close();
        }
    });
    let create = Callback::new(move |()| {
        dialog.close();
        on_create_action.run(());
    });

    view! {
        <TerminalActionChooserSheet
            title=t_string!(i18n, keybar.add_action_title)
            description=t_string!(i18n, keybar.add_action_description)
            actions
            actions_resource
            unavailable_targets
            on_select=select
            on_create_action=create
        />
    }
}

#[component]
fn KeybarLoadState(
    resource: LocalResource<
        Result<mimux_models::TerminalKeybarConfiguration, crate::shared::grpc::RequestError>,
    >,
    terminal_keybar_id: TerminalKeybarId,
) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        {move || match resource.get() {
            Some(Err(error)) => {
                view! {
                    <StatusState
                        variant=StatusStateVariant::Error
                        message=report_request_error(
                            "loading a keybar failed",
                            i18n.get_locale(),
                            &error,
                            get_terminal_keybar_error_message,
                        )
                    />
                    <Button
                        size=ButtonSize::Compact
                        on_click=Callback::new(move |()| invalidate_terminal_keybar_query(
                            terminal_keybar_id,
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
                        message=t_string!(i18n, keybar.loading)
                    />
                }
                    .into_any()
            }
        }}
    }
}
