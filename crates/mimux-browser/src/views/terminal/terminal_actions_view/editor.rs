use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{
    create_command_palette_action_error_message, delete_command_palette_action_error_message,
    list_command_palette_actions_error_message, update_command_palette_action_error_message,
    use_i18n,
};
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionConfiguration, CmdPaletteActionId,
    CmdPaletteActionProfilePlacement,
};
use mimux_ui_contracts::test_ids;

use super::action_id_parameter;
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
            lucide_icon::LucideIcon,
            note::Note,
            screen::Screen,
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
    views::terminal::{
        cmd_pallete::api::{
            create_action::use_create_command_palette_action,
            delete_action::use_delete_command_palette_action,
            query::{
                invalidate_command_palette_action_placement_query,
                use_get_command_palette_action_placements, use_list_command_palette_actions,
            },
            update_action::{UpdateCommandPaletteAction, use_update_command_palette_action},
        },
        terminal_actions::custom_action_display_label,
        ui::action_form::TerminalActionForm,
    },
};

#[component]
pub(crate) fn TerminalActionCreateView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let created_label = RwSignal::new(String::new());
    let create_action = use_create_command_palette_action(move |result| match result {
        Ok(action_id) => {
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
            create_command_palette_action_error_message,
        )),
    });
    let submit = Callback::new(move |configuration: CmdPaletteActionConfiguration| {
        created_label.set(custom_action_display_label(
            configuration.label(),
            configuration.icon().as_ref(),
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
            />
            <TerminalActionForm
                pending=create_action.pending().into()
                on_cancel=cancel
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
fn TerminalActionEditorRoute(action_id: CmdPaletteActionId) -> impl IntoView {
    let i18n = use_i18n();
    let actions_resource = use_list_command_palette_actions();

    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, shared_actions.loading_action)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match actions_resource.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    view! {
                        <StatusState
                            message=report_request_error(
                                "loading a shared action editor failed",
                                i18n.get_locale(),
                                &error,
                                list_command_palette_actions_error_message,
                            )
                            variant=StatusStateVariant::Error
                        />
                    }
                        .into_any()
                }
                Some(Ok(actions)) => {
                    let action = actions.into_iter().find(|action| action.id() == action_id);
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
fn LoadedTerminalActionEditor(action: CmdPaletteAction) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let action_id = action.id();
    let action_label = RwSignal::new(custom_action_display_label(
        action.label(),
        action.icon().as_ref(),
    ));
    let update_action = use_update_command_palette_action(move |result| match result {
        Ok(()) => {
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
            update_command_palette_action_error_message,
        )),
    });
    let submit = Callback::new(move |configuration: CmdPaletteActionConfiguration| {
        action_label.set(custom_action_display_label(
            configuration.label(),
            configuration.icon().as_ref(),
        ));
        update_action.dispatch_local(UpdateCommandPaletteAction {
            action_id,
            configuration,
        });
    });
    let cancel = Callback::new(move |()| navigation.settings.terminal_actions());

    view! {
        <TerminalActionForm
            initial=action.configuration().clone()
            pending=update_action.pending().into()
            on_cancel=cancel
            on_submit=submit
        >
            <ActionManagement action_id />
        </TerminalActionForm>
    }
}

fn usage_count(profiles: &[CmdPaletteActionProfilePlacement]) -> usize {
    profiles
        .iter()
        .map(|profile| {
            profile.placement().command_palette_menu_ids().len()
                + usize::from(profile.placement().keybar())
        })
        .sum()
}

#[component]
fn ActionManagement(action_id: CmdPaletteActionId) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let placements_resource = use_get_command_palette_action_placements(action_id);
    let usage_count = Signal::derive(move || {
        placements_resource.with(|result| {
            result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .map(|profiles| usage_count(profiles))
        })
    });
    let placement_hint = Signal::derive(move || match usage_count.get() {
        Some(0) => t_string!(i18n, shared_actions.unused).to_owned(),
        Some(count) => td_string!(i18n.get_locale(), shared_actions.usage_count, count = count),
        None => t_string!(i18n, shared_actions.loading_placements).to_owned(),
    });

    view! {
        <div class="mt-5">
            <Eyebrow>{move || t_string!(i18n, shared_actions.placement_eyebrow)}</Eyebrow>
            <Card>
                <SettingsRow
                    test_id=test_ids::TERMINAL_ACTION_PLACEMENTS.value()
                    on_click=Callback::new(move |()| {
                        navigation.settings.terminal_action_placements(action_id);
                    })
                >
                    <ListItemText>
                        <span>{move || t_string!(i18n, shared_actions.placements)}</span>
                        <span>{move || placement_hint.get()}</span>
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
                        mimux_i18n::get_command_palette_action_placements_error_message,
                    );
                    view! {
                        <div class="mt-2 terminal-action-placement-error">
                            <span>{detail}</span>
                            <Button
                                variant=ButtonVariant::Ghost
                                on_click=Callback::new(move |()| {
                                    invalidate_command_palette_action_placement_query(action_id);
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
            <DeleteAction action_id usage_count />
        </div>
    }
}

#[component]
fn DeleteAction(
    action_id: CmdPaletteActionId,
    usage_count: Signal<Option<usize>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let delete_action = use_delete_command_palette_action(move |result| match result {
        Ok(()) => {
            toasts.success(t_string!(i18n, shared_actions.deleted));
            navigation.settings.terminal_actions();
        }
        Err(error) => toasts.error(report_request_error(
            "deleting a catalog shared action failed",
            i18n.get_locale_untracked(),
            &error,
            delete_command_palette_action_error_message,
        )),
    });

    view! {
        <div class="mt-5">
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
                                title=t_string!(i18n, shared_actions.delete_title)
                                description=t_string!(i18n, shared_actions.delete_description)
                            >
                                <DialogActions>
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
