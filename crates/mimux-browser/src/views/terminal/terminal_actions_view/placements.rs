use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::{
    get_terminal_action_placements_error_message, list_terminal_actions_error_message,
    replace_terminal_action_placements_error_message, use_i18n,
};
use mimux_models::{TerminalAction, TerminalActionId, TerminalActionPlacements};

use super::{action_id_parameter, draft::ActionPlacementDraftState, placements_tour};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            button::{Button, ButtonSize, ButtonVariant},
            card::Card,
            checkbox::Checkbox,
            eyebrow::Eyebrow,
            list_item_text::ListItemText,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::terminal::terminal_actions::{
        action_configuration_label,
        api::{
            query::{
                invalidate_terminal_action_placement_query, use_get_terminal_action_placements,
                use_list_terminal_actions,
            },
            replace_action_placements::{
                ReplaceTerminalActionPlacements, use_replace_terminal_action_placements,
            },
        },
    },
};

#[component]
pub(crate) fn TerminalActionPlacementsView() -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let action_id = action_id_parameter();
    let back_action_id = action_id;
    RoutedAppBarController::expect().configure(RoutedAppBarConfig::new(
        t_string!(i18n, shared_actions.placements),
        t_string!(i18n, shared_actions.back_to_action),
        Callback::new(move |()| {
            if let Some(action_id) = back_action_id {
                navigation.settings.terminal_action(action_id);
            } else {
                navigation.settings.terminal_actions();
            }
        }),
    ));
    let Some(action_id) = action_id else {
        return view! {
            <StatusState
                message=t_string!(i18n, shared_actions.not_found)
                variant=StatusStateVariant::Error
            />
        }
        .into_any();
    };
    view! { <TerminalActionPlacementsRoute action_id /> }.into_any()
}

#[component]
fn TerminalActionPlacementsRoute(action_id: TerminalActionId) -> impl IntoView {
    let i18n = use_i18n();
    let actions_resource = use_list_terminal_actions();
    let placements_resource = use_get_terminal_action_placements(action_id);
    let action_resource = Memo::new(move |_| {
        actions_resource
            .get()
            .map(|result| result.map(|actions| actions.find_supported(action_id).cloned()))
    });
    let placements_resource = Memo::new(move |_| placements_resource.get());

    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, shared_actions.loading_placements)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match (action_resource.get(), placements_resource.get()) {
                (None, _) | (_, None) => ().into_any(),
                (Some(Err(error)), _) => {
                    view! { <PlacementLoadError action_id error action_error=true /> }.into_any()
                }
                (_, Some(Err(error))) => {
                    view! { <PlacementLoadError action_id error action_error=false /> }.into_any()
                }
                (Some(Ok(action)), Some(Ok(placements))) => {
                    match action {
                        Some(action) => {
                            view! { <LoadedActionPlacements action placements /> }.into_any()
                        }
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
fn PlacementLoadError(
    action_id: TerminalActionId,
    error: RequestError,
    action_error: bool,
) -> impl IntoView {
    let i18n = use_i18n();
    let message = report_request_error(
        "loading the shared action placement editor failed",
        i18n.get_locale(),
        &error,
        |locale, detail| {
            if action_error {
                list_terminal_actions_error_message(locale, detail)
            } else {
                get_terminal_action_placements_error_message(locale, detail)
            }
        },
    );
    let action: Children = Box::new(move || {
        view! {
            <Button
                variant=ButtonVariant::AccentSubtle
                size=ButtonSize::Compact
                on_click=Callback::new(move |()| {
                    if action_error {
                        crate::views::terminal::terminal_actions::api::query::invalidate_terminal_action_queries();
                    } else {
                        invalidate_terminal_action_placement_query(action_id);
                    }
                })
            >
                {t_string!(i18n, common.retry)}
            </Button>
        }
            .into_any()
    });

    view! {
        <StatusState
            message=t_string!(i18n, shared_actions.placements_load_failed)
            detail=Some(message)
            action=Some(action)
            variant=StatusStateVariant::Error
        />
    }
}

#[component]
fn LoadedActionPlacements(
    action: TerminalAction,
    placements: TerminalActionPlacements,
) -> impl IntoView {
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let state = ActionPlacementDraftState::new(placements.placement().clone());
    let action_id = action.id();
    let title = action_configuration_label(i18n.get_locale(), action.configuration());
    use_unsaved_changes(move || state.dirty());
    let status = RwSignal::new(None::<String>);
    let save = use_replace_terminal_action_placements(move |command, result| match result {
        Ok(()) => {
            state.mark_saved(command.placement.clone());
            status.set(Some(t_string!(i18n, terminal_layouts.saved).to_owned()));
        }
        Err(error) => toasts.error(report_request_error(
            "saving terminal action placements failed",
            i18n.get_locale_untracked(),
            &error,
            replace_terminal_action_placements_error_message,
        )),
    });
    let pending = save.pending();
    let menu_options = StoredValue::new(placements.menu_options().to_vec());
    let keybar_options = StoredValue::new(placements.keybar_options().to_vec());
    let navigation = use_app_navigation();
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            t_string!(i18n, shared_actions.placements),
            t_string!(i18n, shared_actions.back_to_action),
            Callback::new(move |()| navigation.settings.terminal_action(action_id)),
        )
        .with_guide(placements_tour::ACTION_PLACEMENTS_TOUR)
        .with_action(ViewFn::from(move || {
            view! {
                <crate::shared::ui::icon_button::IconButton
                    variant=crate::shared::ui::icon_button::IconButtonVariant::Primary
                    attr:data-tour=placements_tour::SAVE_ANCHOR.value()
                    test_id=mimux_ui_contracts::test_ids::TERMINAL_ACTION_PLACEMENTS_SAVE.value()
                    aria_label=t_string!(i18n, common.save)
                    aria_busy=pending
                    disabled=Signal::derive(move || !state.dirty() || pending.get())
                    on_click=Callback::new(move |()| {
                        save.dispatch_local(ReplaceTerminalActionPlacements {
                            action_id,
                            placement: state.draft.get_untracked(),
                        });
                    })
                >
                    <crate::shared::ui::lucide_icon::LucideIcon icon=icondata::LuSave size=18 />
                </crate::shared::ui::icon_button::IconButton>
            }
        })),
    );
    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <Eyebrow>{title}</Eyebrow>
            <Eyebrow>{t_string!(i18n, terminal_layouts.menus)}</Eyebrow>
            <Card attr:data-tour=placements_tour::MENUS_ANCHOR.value()>
                <For each=move || menu_options.get_value() key=|menu| menu.menu_id() let:menu>
                    {
                        let id = menu.menu_id();
                        let label = menu.label().to_string();
                        let checkbox_label = label.clone();
                        view! {
                            <div data-testid=format!("terminal-action-menu-{id}")>
                                <Checkbox
                                    aria_label=checkbox_label
                                    checked=Signal::derive(move || {
                                        state.draft.get().command_palette_menu_ids().contains(&id)
                                    })
                                    disabled=pending
                                    on_change=Callback::new(move |selected| {
                                        state.set_menu(id, selected);
                                    })
                                >
                                    <ListItemText>
                                        <span>{label}</span>
                                    </ListItemText>
                                </Checkbox>
                            </div>
                        }
                    }
                </For>
            </Card>
            <Eyebrow>{t_string!(i18n, terminal_layouts.keybars)}</Eyebrow>
            <Card attr:data-tour=placements_tour::KEYBARS_ANCHOR.value()>
                <For each=move || keybar_options.get_value() key=|keybar| keybar.id() let:keybar>
                    {
                        let id = keybar.id();
                        let label = keybar.title().to_string();
                        let checkbox_label = label.clone();
                        view! {
                            <div data-testid=format!("terminal-action-keybar-{id}")>
                                <Checkbox
                                    aria_label=checkbox_label
                                    checked=Signal::derive(move || {
                                        state.draft.get().keybar_ids().contains(&id)
                                    })
                                    disabled=pending
                                    on_change=Callback::new(move |selected| {
                                        state.set_keybar(id, selected);
                                    })
                                >
                                    <ListItemText>
                                        <span>{label}</span>
                                    </ListItemText>
                                </Checkbox>
                            </div>
                        }
                    }
                </For>
            </Card>

            <p class="profile-editor-status" aria-live="polite">
                {move || status.get().unwrap_or_default()}
            </p>
        </ScreenBody>
    }
}
