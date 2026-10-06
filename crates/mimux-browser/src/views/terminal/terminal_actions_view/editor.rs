use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{
    create_terminal_action_error_message, delete_terminal_action_error_message,
    list_terminal_actions_error_message, update_terminal_action_error_message, use_i18n,
};
use mimux_models::{
    TerminalAction, TerminalActionConfiguration, TerminalActionId, TerminalActionPlacements,
};
use mimux_ui_contracts::test_ids;

use super::{action_id_parameter, editor_tour};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{AppBar, RoutedAppBarConfig, RoutedAppBarController},
            button::{Button, ButtonVariant},
            card::Card,
            chevron::Chevron,
            dialog::{
                ConfirmationDialog, ConfirmationDialogContent, ConfirmationDialogTrigger,
                ConfirmationDialogTriggerPresentation, DialogActions,
            },
            eyebrow::Eyebrow,
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            list_item_text::ListItemText,
            loading_ping::LoadingPing,
            lucide_icon::LucideIcon,
            note::Note,
            screen::Screen,
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::terminal::{
        terminal_actions::{
            action_configuration_label,
            api::{
                create_action::use_create_terminal_action,
                delete_action::use_delete_terminal_action,
                query::{
                    invalidate_terminal_action_placement_query, use_get_terminal_action_placements,
                    use_list_terminal_actions,
                },
                update_action::{UpdateTerminalAction, use_update_terminal_action},
            },
        },
        ui::action_form::{TerminalActionForm, TerminalActionFormSubmit},
    },
};

#[component]
pub(crate) fn TerminalActionCreateView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let created_label = RwSignal::new(String::new());
    let submitted = RwSignal::new(None::<TerminalActionConfiguration>);
    let saved = RwSignal::new(None::<TerminalActionConfiguration>);
    let submit_disabled = RwSignal::new(true);
    let dirty = RwSignal::new(false);
    let create_action = use_create_terminal_action(move |result| match result {
        Ok(action_id) => {
            saved.set(submitted.get_untracked());
            let label = created_label.get_untracked();
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                shared_actions.created,
                label = label.as_str()
            ));
            navigation.settings.terminal_action_placements(action_id);
        }
        Err(error) => toasts.error(report_request_error(
            "creating a shared action from the catalog failed",
            i18n.get_locale_untracked(),
            &error,
            create_terminal_action_error_message,
        )),
    });
    let submit = Callback::new(move |configuration: TerminalActionConfiguration| {
        submitted.set(Some(configuration.clone()));
        created_label.set(action_configuration_label(
            i18n.get_locale(),
            &configuration,
        ));
        create_action.dispatch_local(configuration);
    });
    let cancel = Callback::new(move |()| navigation.settings.terminal_actions());

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, shared_actions.new_action)
                back_label=t_string!(i18n, shared_actions.back_to_actions)
                on_back=cancel
                guide=editor_tour::ACTION_EDITOR_TOUR
            >
                <TerminalActionFormSubmit
                    editing=false
                    pending=create_action.pending().into()
                    disabled=submit_disabled
                />
            </AppBar>
            <TerminalActionForm
                dirty
                saved
                pending=create_action.pending().into()
                submit_disabled
                on_submit=submit
            />
        </Screen>
    }
}

#[component]
pub(crate) fn TerminalActionEditorView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    RoutedAppBarController::expect().configure(RoutedAppBarConfig::new(
        t_string!(i18n, shared_actions.edit_action),
        t_string!(i18n, shared_actions.back_to_actions),
        Callback::new(move |()| navigation.settings.terminal_actions()),
    ));
    let Some(action_id) = action_id_parameter() else {
        return view! {
            <StatusState
                message=t_string!(i18n, shared_actions.not_found)
                variant=StatusStateVariant::Error
            />
        }
        .into_any();
    };
    view! { <TerminalActionEditorRoute action_id /> }.into_any()
}

#[component]
fn TerminalActionEditorRoute(action_id: TerminalActionId) -> impl IntoView {
    let i18n = use_i18n();
    let actions_resource = use_list_terminal_actions();
    let action_resource = Memo::new(move |_| {
        actions_resource.get().map(|result| {
            result.map(|actions| actions.into_iter().find(|action| action.id() == action_id))
        })
    });

    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, shared_actions.loading_action)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match action_resource.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    view! {
                        <StatusState
                            message=report_request_error(
                                "loading a shared action editor failed",
                                i18n.get_locale(),
                                &error,
                                list_terminal_actions_error_message,
                            )
                            variant=StatusStateVariant::Error
                        />
                    }
                        .into_any()
                }
                Some(Ok(action)) => {
                    match action {
                        Some(action) => view! { <LoadedTerminalActionEditor action /> }.into_any(),
                        None => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, shared_actions.not_found)
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                    }
                }
            }}
        </Transition>
    }
}

#[component]
fn LoadedTerminalActionEditor(action: TerminalAction) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let action_id = action.id();
    let built_in = matches!(
        action.definition(),
        mimux_models::TerminalActionDefinition::BuiltIn(_)
    );
    let observed = RwSignal::new(action.configuration().clone());
    let submitted = RwSignal::new(None::<TerminalActionConfiguration>);
    let saved = RwSignal::new(None::<TerminalActionConfiguration>);
    let submit_disabled = RwSignal::new(true);
    let dirty = RwSignal::new(false);
    let action_label = RwSignal::new(action_configuration_label(
        i18n.get_locale(),
        action.configuration(),
    ));
    let update_action = use_update_terminal_action(move |result| match result {
        Ok(()) => {
            saved.set(submitted.get_untracked());
            if let Some(configuration) = submitted.get_untracked() {
                observed.set(configuration);
            }
            let label = action_label.get_untracked();
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                command_palette.action_updated,
                label = label.as_str()
            ));
        }
        Err(error) => toasts.error(report_request_error(
            "updating a catalog shared action failed",
            i18n.get_locale_untracked(),
            &error,
            update_terminal_action_error_message,
        )),
    });
    let submit = Callback::new(move |configuration: TerminalActionConfiguration| {
        submitted.set(Some(configuration.clone()));
        action_label.set(action_configuration_label(
            i18n.get_locale(),
            &configuration,
        ));
        update_action.dispatch_local(UpdateTerminalAction {
            action_id,
            configuration_observed: observed.get_untracked(),
            configuration,
        });
    });
    let cancel = Callback::new(move |()| navigation.settings.terminal_actions());

    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            t_string!(i18n, shared_actions.edit_action),
            t_string!(i18n, shared_actions.back_to_actions),
            cancel,
        )
        .with_guide(editor_tour::ACTION_EDITOR_TOUR)
        .with_action(ViewFn::from(move || {
            view! {
                <TerminalActionFormSubmit
                    editing=true
                    pending=update_action.pending().into()
                    disabled=submit_disabled
                />
            }
        })),
    );

    view! {
        <TerminalActionForm
            dirty
            saved
            initial=Some(action.configuration().clone())
            pending=update_action.pending().into()
            submit_disabled
            on_submit=submit
        >
            <ActionManagement action_id built_in />
        </TerminalActionForm>
    }
}

fn usage_count(placements: &TerminalActionPlacements) -> usize {
    placements.placement().command_palette_menu_ids().len()
        + placements.placement().keybar_ids().len()
}

#[component]
fn ActionManagement(action_id: TerminalActionId, built_in: bool) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let placements_resource = use_get_terminal_action_placements(action_id);
    let usage_count = Signal::derive(move || {
        placements_resource.with(|result| {
            result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .map(usage_count)
        })
    });
    let placement_hint = Signal::derive(move || match usage_count.get() {
        Some(0) => t_string!(i18n, shared_actions.unused).to_owned(),
        Some(count) => td_string!(i18n.get_locale(), shared_actions.usage_count, count = count),
        None => String::new(),
    });

    view! {
        <div
            class="terminal-action-editor-section"
            data-tour=editor_tour::PLACEMENTS_ANCHOR.value()
        >
            <Eyebrow>{move || t_string!(i18n, shared_actions.placement_eyebrow)}</Eyebrow>
            <Card>
                <SettingsRow
                    test_id=test_ids::TERMINAL_ACTION_PLACEMENTS.value()
                    attr:data-placement-count=move || {
                        usage_count.get().map(|count| count.to_string())
                    }
                    on_click=Callback::new(move |()| {
                        navigation.settings.terminal_action_placements(action_id);
                    })
                >
                    <ListItemText>
                        <span>{move || t_string!(i18n, shared_actions.placements)}</span>
                        <span>
                            {move || placement_hint.get()}
                            <LoadingPing
                                active=Signal::derive(move || placements_resource.get().is_none())
                                label=t_string!(i18n, shared_actions.loading_placements)
                            />
                        </span>
                    </ListItemText>
                    <Chevron />
                </SettingsRow>
            </Card>
            {move || match placements_resource.get() {
                Some(Err(error)) => {
                    let detail = report_request_error(
                        "loading shared action usages failed",
                        i18n.get_locale(),
                        &error,
                        mimux_i18n::get_terminal_action_placements_error_message,
                    );
                    view! {
                        <div class="terminal-action-placement-error terminal-action-placement-status">
                            <span>{detail}</span>
                            <Button
                                variant=ButtonVariant::Ghost
                                on_click=Callback::new(move |()| {
                                    invalidate_terminal_action_placement_query(action_id);
                                })
                            >
                                {t_string!(i18n, common.retry)}
                            </Button>
                        </div>
                    }
                        .into_any()
                }
                Some(Ok(_)) | None => ().into_any(),
            }}
            {(!built_in).then(|| view! { <DeleteAction action_id usage_count /> })}
        </div>
    }
}

#[component]
fn DeleteAction(action_id: TerminalActionId, usage_count: Signal<Option<usize>>) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let delete_action = use_delete_terminal_action(move |result| match result {
        Ok(()) => {
            toasts.success(t_string!(i18n, shared_actions.deleted));
            navigation.settings.terminal_actions();
        }
        Err(error) => toasts.error(report_request_error(
            "deleting a catalog shared action failed",
            i18n.get_locale_untracked(),
            &error,
            delete_terminal_action_error_message,
        )),
    });

    view! {
        <div class="terminal-action-editor-section" data-tour=editor_tour::DELETE_ANCHOR.value()>
            <Eyebrow>{move || t_string!(i18n, shared_actions.danger_eyebrow)}</Eyebrow>
            {move || match usage_count.get() {
                Some(0) => {
                    view! {
                        <ConfirmationDialog>
                            <ConfirmationDialogTrigger presentation=ConfirmationDialogTriggerPresentation::DangerAction>
                                {move || t_string!(i18n, shared_actions.delete_action)}
                            </ConfirmationDialogTrigger>
                            <ConfirmationDialogContent
                                close_label=t_string!(i18n, common.close)
                                close_disabled=delete_action.pending()
                                title=t_string!(i18n, shared_actions.delete_title)
                                description=t_string!(i18n, shared_actions.delete_description)
                            >
                                <DialogActions slot:actions>
                                    <IconButton
                                        variant=IconButtonVariant::Primary
                                        aria_label_signal=Signal::derive(move || {
                                            t_string!(i18n, common.delete)
                                        })
                                        tone=IconButtonTone::Danger
                                        test_id=test_ids::TERMINAL_ACTION_DELETE.value()
                                        aria_busy=delete_action.pending()
                                        on_click=Callback::new(move |()| {
                                            delete_action.dispatch_local(action_id);
                                        })
                                    >
                                        <LucideIcon icon=icondata::LuTrash2 size=24 />
                                    </IconButton>
                                </DialogActions>
                            </ConfirmationDialogContent>
                        </ConfirmationDialog>
                    }
                        .into_any()
                }
                Some(_) => {
                    view! {
                        <Button variant=ButtonVariant::Danger disabled=true>
                            {move || t_string!(i18n, shared_actions.delete_action)}
                        </Button>
                        <Note>{move || t_string!(i18n, shared_actions.delete_in_use)}</Note>
                    }
                        .into_any()
                }
                None => {
                    view! {
                        <Button variant=ButtonVariant::Danger disabled=true>
                            {move || t_string!(i18n, shared_actions.delete_action)}
                        </Button>
                    }
                        .into_any()
                }
            }}
        </div>
    }
}
