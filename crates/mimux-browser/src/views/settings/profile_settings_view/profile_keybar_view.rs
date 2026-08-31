mod draft;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{
    create_command_palette_action_error_message, get_profile_keybar_error_message,
    list_profiles_error_message, replace_profile_keybar_error_message,
    update_command_palette_action_error_message, use_i18n,
};
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, PROFILE_KEYBAR_ACTIONS_MAX, ProfileId,
    ProfileKeybarConfiguration, ProfileName, TerminalActionTarget, TerminalBuiltInAction,
};
use mimux_ui_contracts::test_ids;

use self::draft::{KeybarDraft, KeybarDraftError, MoveDirection};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        cmd_pallete::api::{
            create_action::use_create_command_palette_action,
            query::{
                invalidate_profile_keybar_query, use_get_profile_keybar,
                use_list_command_palette_actions,
            },
            replace_profile_keybar::{ReplaceProfileKeybar, use_replace_profile_keybar},
            update_action::{UpdateCommandPaletteAction, use_update_command_palette_action},
        },
        profiles::api::query::use_get_profile,
        terminal_actions::{
            TerminalActionPresentation, TerminalActionSelection,
            action_chooser::{CreateSharedActionOption, TerminalActionChoices},
            action_form::TerminalActionForm,
            custom_action_display_label,
            keycap_content::TerminalActionKeycapContent,
            terminal_action_icon, terminal_action_key, terminal_action_presentation,
        },
    },
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize},
            card::{Card, CardPresentation},
            chevron::Chevron,
            dialog::{
                DialogActions, DialogActionsPresentation, DialogCloseButton, DialogRoot,
                DialogSheet, DialogSheetPresentation, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            icon_tile::{IconTile, IconTileSize},
            keycap::{KeyTray, Keycap, KeycapVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            reorderable_list_item::{
                ReorderableListItem, ReorderableListItemContent, ReorderableListItemControls,
                ReorderableListPlacement,
            },
            screen::Screen,
            status_state::{StatusState, StatusStateVariant},
        },
    },
};

#[derive(Clone, Copy)]
struct KeybarEditorState {
    draft: RwSignal<Option<KeybarDraft>>,
    saved: RwSignal<Option<KeybarDraft>>,
    status: RwSignal<Option<String>>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum KeybarEditorScreen {
    Actions,
    CreateAction,
    EditAction(CmdPaletteAction),
}

impl KeybarEditorState {
    fn load(self, configuration: &ProfileKeybarConfiguration) {
        let draft = KeybarDraft::new(configuration.clone());
        self.draft.set(Some(draft.clone()));
        self.saved.set(Some(draft));
    }

    fn dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }

    fn dirty_untracked(self) -> bool {
        self.draft.get_untracked() != self.saved.get_untracked()
    }

    fn is_full(self) -> bool {
        self.draft
            .with(|draft| draft.as_ref().is_some_and(KeybarDraft::is_full))
    }

    fn placements(self) -> Vec<TerminalActionTarget> {
        self.draft
            .with(|draft| draft.as_ref().map(|draft| draft.placements().to_vec()))
            .unwrap_or_default()
    }

    fn add(self, target: TerminalActionTarget) -> Result<(), KeybarDraftError> {
        self.mutate(|draft| draft.add(target))
    }

    fn remove(self, target: TerminalActionTarget) -> Result<(), KeybarDraftError> {
        self.mutate(|draft| draft.remove(target))
    }

    fn move_target(
        self,
        target: TerminalActionTarget,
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
pub(crate) fn ProfileKeybarView() -> impl IntoView {
    let i18n = use_i18n();
    let params = use_params_map();
    let profile_id = params.with(|params| {
        params
            .get("profile_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| ProfileId::try_new(value).ok())
    });

    match profile_id {
        Some(profile_id) => view! { <ProfileKeybarRoute profile_id /> }.into_any(),
        None => view! {
            <Screen>
                <StatusState
                    message=t_string!(i18n, keybar.not_found)
                    variant=StatusStateVariant::Error
                />
            </Screen>
        }
        .into_any(),
    }
}

#[component]
fn ProfileKeybarRoute(profile_id: ProfileId) -> impl IntoView {
    let i18n = use_i18n();
    let profile_resource = use_get_profile(profile_id);
    view! {
        <Transition fallback=move || {
            view! {
                <Screen>
                    <StatusState
                        message=t_string!(i18n, keybar.loading)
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
                                    "loading keybar profile failed",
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
                    view! { <ProfileKeybarEditor profile_id profile_name=profile.name().clone() /> }
                        .into_any()
                }
            }}
        </Transition>
    }
}

#[component]
fn ProfileKeybarEditor(profile_id: ProfileId, profile_name: ProfileName) -> impl IntoView {
    let i18n = use_i18n();
    let app_navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let keybar_resource = use_get_profile_keybar(profile_id);
    let actions_resource = use_list_command_palette_actions();
    let state = KeybarEditorState {
        draft: RwSignal::new(None),
        saved: RwSignal::new(None),
        status: RwSignal::new(None),
    };
    let screen = RwSignal::new(KeybarEditorScreen::Actions);

    Effect::new(move |_| {
        let Some(Ok(configuration)) = keybar_resource.get() else {
            return;
        };
        if !state.dirty_untracked() {
            state.load(&configuration);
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

    let pending_created_action_label = RwSignal::new(None::<String>);
    let create_action = use_create_command_palette_action(move |result| match result {
        Ok(action_id) => {
            match state.add(TerminalActionTarget::Custom(action_id)) {
                Ok(()) => {
                    let label = pending_created_action_label
                        .get_untracked()
                        .unwrap_or_default();
                    screen.set(KeybarEditorScreen::Actions);
                    state.status.set(Some(td_string!(
                        i18n.get_locale_untracked(),
                        keybar.created_and_placed,
                        label = label.as_str()
                    )));
                }
                Err(_) => toasts.warning(t_string!(i18n, keybar.edit_failed)),
            }
            pending_created_action_label.set(None);
        }
        Err(error) => {
            pending_created_action_label.set(None);
            toasts.error(report_request_error(
                "creating a shared terminal action failed",
                i18n.get_locale_untracked(),
                &error,
                create_command_palette_action_error_message,
            ));
        }
    });
    let pending_updated_action_label = RwSignal::new(None::<String>);
    let update_action = use_update_command_palette_action(move |result| match result {
        Ok(()) => {
            let label = pending_updated_action_label
                .get_untracked()
                .unwrap_or_default();
            screen.set(KeybarEditorScreen::Actions);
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
                "updating a shared terminal action failed",
                i18n.get_locale_untracked(),
                &error,
                update_command_palette_action_error_message,
            ));
        }
    });
    let saved_profile_name = profile_name.as_str().to_owned();
    let replace_keybar = use_replace_profile_keybar(move |result| match result {
        Ok(()) => {
            state.saved.set(state.draft.get_untracked());
            state.status.set(Some(td_string!(
                i18n.get_locale_untracked(),
                keybar.saved,
                profile_name = saved_profile_name.as_str()
            )));
        }
        Err(error) => toasts.error(report_request_error(
            "saving a profile keybar failed",
            i18n.get_locale_untracked(),
            &error,
            replace_profile_keybar_error_message,
        )),
    });
    let save_profile_id = profile_id;
    let save = Callback::new(move |()| {
        let Some(configuration) = state
            .draft
            .with_untracked(|draft| draft.as_ref().map(|draft| draft.configuration().clone()))
        else {
            return;
        };
        replace_keybar.dispatch_local(ReplaceProfileKeybar {
            profile_id: save_profile_id,
            configuration,
        });
    });
    let save_disabled = Signal::derive(move || !state.dirty() || replace_keybar.pending().get());
    let back_profile_id = profile_id;
    let back = Callback::new(move |()| {
        if create_action.pending().get_untracked() || update_action.pending().get_untracked() {
            return;
        }
        match screen.get_untracked() {
            KeybarEditorScreen::CreateAction => {
                screen.set(KeybarEditorScreen::Actions);
                state
                    .status
                    .set(Some(t_string!(i18n, keybar.discarded_action).to_owned()));
            }
            KeybarEditorScreen::EditAction(_) => {
                screen.set(KeybarEditorScreen::Actions);
                state.status.set(Some(
                    t_string!(i18n, command_palette.discarded_action_changes).to_owned(),
                ));
            }
            KeybarEditorScreen::Actions => app_navigation.settings.profile(back_profile_id),
        }
    });
    let begin_create = Callback::new(move |()| {
        if state.is_full() {
            return;
        }
        screen.set(KeybarEditorScreen::CreateAction);
        state
            .status
            .set(Some(t_string!(i18n, keybar.define_action).to_owned()));
    });
    let cancel_create = Callback::new(move |()| back.run(()));
    let edit_action = Callback::new(move |action: CmdPaletteAction| {
        let label = custom_action_display_label(action.label(), action.icon().as_ref());
        state.status.set(Some(td_string!(
            i18n.get_locale_untracked(),
            command_palette.editing_action,
            label = label.as_str()
        )));
        screen.set(KeybarEditorScreen::EditAction(action));
    });
    let submit_action = Callback::new(move |configuration: CmdPaletteActionConfiguration| {
        let label =
            custom_action_display_label(configuration.label(), configuration.icon().as_ref());
        match screen.get_untracked() {
            KeybarEditorScreen::CreateAction => {
                pending_created_action_label.set(Some(label));
                create_action.dispatch_local(configuration);
            }
            KeybarEditorScreen::EditAction(action) => {
                pending_updated_action_label.set(Some(label));
                update_action.dispatch_local(UpdateCommandPaletteAction {
                    action_id: action.id(),
                    configuration,
                });
            }
            KeybarEditorScreen::Actions => {}
        }
    });
    let retry_profile_id = profile_id;
    let profile_context_name = profile_name.as_str().to_owned();

    view! {
        <Screen>
            {move || {
                let current_screen = screen.get();
                let title = match &current_screen {
                    KeybarEditorScreen::Actions => t_string!(i18n, keybar.title).to_owned(),
                    KeybarEditorScreen::CreateAction => {
                        t_string!(i18n, command_palette.new_action).to_owned()
                    }
                    KeybarEditorScreen::EditAction(_) => {
                        t_string!(i18n, command_palette.edit_shared_action).to_owned()
                    }
                };
                let back_label = if current_screen == KeybarEditorScreen::Actions {
                    t_string!(i18n, keybar.back_to_profile).to_owned()
                } else {
                    t_string!(i18n, common.back).to_owned()
                };
                let header_action = (current_screen == KeybarEditorScreen::Actions)
                    .then(|| {
                        view! {
                            <Button
                                size=ButtonSize::Compact
                                test_id=test_ids::PROFILE_KEYBAR_SAVE.value()
                                disabled=save_disabled
                                loading=replace_keybar.pending()
                                on_click=save
                            >
                                {t_string!(i18n, keybar.save_keybar)}
                            </Button>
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
                            message=t_string!(i18n, keybar.loading)
                            variant=StatusStateVariant::Loading
                        />
                    </div>
                }
            }>
                {move || match keybar_resource.get() {
                    None => ().into_any(),
                    Some(Err(error)) => {
                        let detail = report_request_error(
                            "loading a profile keybar failed",
                            i18n.get_locale(),
                            &error,
                            get_profile_keybar_error_message,
                        );
                        let action: Children = Box::new({
                            let profile_id = retry_profile_id;
                            move || {
                                view! {
                                    <Button
                                        size=ButtonSize::Compact
                                        on_click=Callback::new(move |()| {
                                            invalidate_profile_keybar_query(profile_id);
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
                                    message=t_string!(i18n, keybar.load_failed)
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
                            KeybarEditorScreen::Actions => {
                                view! {
                                    <KeybarEditorBody
                                        state
                                        actions
                                        actions_resource
                                        on_create_action=begin_create
                                        on_edit_action=edit_action
                                    />
                                }
                                    .into_any()
                            }
                            KeybarEditorScreen::CreateAction => {
                                view! {
                                    <TerminalActionForm
                                        pending=create_action.pending().into()
                                        on_cancel=cancel_create
                                        on_submit=submit_action
                                    />
                                }
                                    .into_any()
                            }
                            KeybarEditorScreen::EditAction(action) => {
                                view! {
                                    <TerminalActionForm
                                        initial=action.configuration().clone()
                                        pending=update_action.pending().into()
                                        on_cancel=cancel_create
                                        on_submit=submit_action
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
                    keybar.profile_context,
                    profile_name = profile_context_name.as_str()
                            )
                        })
                }}
            </p>
        </Screen>
    }
}

#[component]
fn KeybarEditorBody(
    state: KeybarEditorState,
    actions: Signal<Vec<CmdPaletteAction>>,
    actions_resource: LocalResource<Result<Vec<CmdPaletteAction>, RequestError>>,
    on_create_action: Callback<()>,
    on_edit_action: Callback<CmdPaletteAction>,
) -> impl IntoView {
    let i18n = use_i18n();
    let full = Signal::derive(move || state.is_full());

    view! {
        <div class="flex min-h-0 flex-1 flex-col">
            <section class="shrink-0 border-b border-line bg-bg">
                <div class="flex items-center justify-between gap-3 px-3 py-2">
                    <div>
                        <p class="text-xs font-bold uppercase tracking-overline text-faint">
                            {move || t_string!(i18n, keybar.live_keybar)}
                        </p>
                        <p class="mt-0.5 text-xs text-dim">
                            {move || t_string!(i18n, keybar.preview_hint)}
                        </p>
                    </div>
                    <Show when=move || state.dirty()>
                        <Badge tone=BadgeTone::Accent>
                            {move || t_string!(i18n, keybar.unsaved)}
                        </Badge>
                    </Show>
                </div>
                <KeybarPreview state actions />
            </section>

            <div class="min-h-0 flex-1 overflow-y-auto px-3 py-3">
                <div class="mb-2 flex items-end justify-between gap-3 px-1">
                    <div>
                        <p class="text-xs font-bold uppercase tracking-overline text-faint">
                            {move || t_string!(i18n, keybar.ordered_actions)}
                        </p>
                        <p class="mt-1 text-xs text-dim">
                            {move || t_string!(i18n, keybar.ordered_actions_hint)}
                        </p>
                    </div>
                    <span class="font-mono text-xs text-faint">
                        {move || {
                            td_string!(
                                i18n.get_locale(),
                            keybar.actions_count,
                            count = state.placements().len(),
                            max = PROFILE_KEYBAR_ACTIONS_MAX
                            )
                        }}
                    </span>
                </div>

                <Card
                    presentation=CardPresentation::List
                    role="list"
                    aria_label=t_string!(i18n, keybar.ordered_actions)
                >
                    <For
                        each=move || state.placements()
                        key=|target| terminal_action_key(*target)
                        children=move |target| {
                            view! { <KeybarActionRow state actions target on_edit_action /> }
                        }
                    />
                </Card>

                <Show
                    when=move || !full.get()
                    fallback=move || {
                        view! {
                            <p class="mx-1 mt-3 text-xs text-faint">
                                {t_string!(i18n, keybar.full)}
                            </p>
                        }
                    }
                >
                    <div class="mt-3">
                        <DialogRoot>
                            <DialogTrigger
                                presentation=DialogTriggerPresentation::FullWidthDashed
                                test_id=test_ids::PROFILE_KEYBAR_ADD_ACTION.value()
                            >
                                <span class="flex items-center justify-center gap-2">
                                    <LucideIcon icon=icondata::LuPlus size=18 />
                                    {move || t_string!(i18n, keybar.add_action)}
                                </span>
                            </DialogTrigger>
                            <KeybarActionChooser state actions actions_resource on_create_action />
                        </DialogRoot>
                    </div>
                </Show>
            </div>
        </div>
    }
}

#[component]
fn KeybarPreview(
    state: KeybarEditorState,
    actions: Signal<Vec<CmdPaletteAction>>,
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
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
    }
}

#[component]
fn KeybarPreviewAction(
    state: KeybarEditorState,
    actions: Signal<Vec<CmdPaletteAction>>,
    target: TerminalActionTarget,
) -> impl IntoView {
    let i18n = use_i18n();
    let disabled = Signal::derive(move || {
        matches!(
            target,
            TerminalActionTarget::BuiltIn(TerminalBuiltInAction::BeginSelection)
        )
    });

    view! {
        {move || {
            TerminalActionSelection::resolve(target, &actions.get())
                .map(|selection| {
                    let presentation = terminal_action_presentation(i18n.get_locale(), &selection);
                    let label = presentation.label.clone();
                    let variant = match selection {
                        TerminalActionSelection::BuiltIn(TerminalBuiltInAction::Interrupt) => {
                            KeycapVariant::Danger
                        }
                        TerminalActionSelection::Custom(_) | TerminalActionSelection::BuiltIn(_) => {
                            KeycapVariant::Default
                        }
                    };
                    view! {
                        <Keycap
                            variant
                            disabled
                            aria_label=presentation.label.clone()
                            test_id=test_ids::terminal_keybar_action(&terminal_action_key(target))
                            on_click=Callback::new(move |()| {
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
                            <TerminalActionKeycapContent presentation />
                        </Keycap>
                    }
                })
        }}
    }
}

#[component]
fn KeybarActionRow(
    state: KeybarEditorState,
    actions: Signal<Vec<CmdPaletteAction>>,
    target: TerminalActionTarget,
    on_edit_action: Callback<CmdPaletteAction>,
) -> impl IntoView {
    let i18n = use_i18n();
    let presentation = Memo::new(move |_| {
        actions.with(|actions| {
            TerminalActionSelection::resolve(target, actions).map_or_else(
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
    let action_id = match target {
        TerminalActionTarget::Custom(action_id) => Some(action_id),
        TerminalActionTarget::BuiltIn(_) => None,
    };
    let edit = action_id.map(|action_id| {
        Callback::new(move |()| {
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
            td_string!(
                i18n.get_locale(),
                command_palette.edit_action,
                label = label.as_str()
            )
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
            test_id=test_ids::profile_keybar_placement(&terminal_action_key(target))
        >
            <ReorderableListItemContent on_click=edit aria_label=edit_label>
                <IconTile size=IconTileSize::Compact>
                    {move || {
                        view! { <LucideIcon icon=presentation.get().icon size=18 /> }
                    }}
                </IconTile>
                <ListItemText>
                    <span>{move || presentation.get().configured_label.unwrap_or_default()}</span>
                    <span>{move || presentation.get().detail}</span>
                </ListItemText>
                {action_id.is_some().then(|| view! { <Chevron /> })}
            </ReorderableListItemContent>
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
                    <ReorderableListItemControls
                        placement
                        on_move_up=move_up
                        on_move_down=move_down
                        on_remove=remove
                        move_up_label
                        move_down_label
                        remove_label
                    />
                }
            }}
        </ReorderableListItem>
    }
}

fn missing_action_presentation(
    locale: mimux_i18n::Locale,
    target: TerminalActionTarget,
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
        keybar_content:
            crate::entities::terminal_actions::TerminalActionKeybarContent::IconAndLabel,
    }
}

#[component]
fn KeybarActionChooser(
    state: KeybarEditorState,
    actions: Signal<Vec<CmdPaletteAction>>,
    actions_resource: LocalResource<Result<Vec<CmdPaletteAction>, RequestError>>,
    on_create_action: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let unavailable_targets = Signal::derive(move || state.placements());
    let select = Callback::new(move |(target, label): (TerminalActionTarget, String)| {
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
        <DialogSheet
            title=t_string!(i18n, keybar.add_action_title)
            description=t_string!(i18n, keybar.add_action_description)
            presentation=DialogSheetPresentation::Floating
        >
            <div class="min-h-0 flex-1 overflow-y-auto px-4 py-3">
                <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
                    {move || t_string!(i18n, command_palette.create_new)}
                </p>
                <Card>
                    <CreateSharedActionOption
                        on_click=create
                        test_id=test_ids::TERMINAL_ACTION_CREATE_TRIGGER.value()
                    />
                </Card>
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
