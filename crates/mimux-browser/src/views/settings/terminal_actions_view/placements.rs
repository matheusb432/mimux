use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{
    get_command_palette_action_placements_error_message,
    list_command_palette_actions_error_message,
    replace_command_palette_action_placements_error_message, use_i18n,
};
use mimux_models::{
    CmdPaletteAction, CmdPaletteActionId, CmdPaletteMenuPlacementOption, ProfileId,
};
use mimux_ui_contracts::test_ids;

use super::{action_id_parameter, draft::ActionPlacementDraftState};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        cmd_pallete::api::{
            query::{
                invalidate_command_palette_action_placement_query,
                use_get_command_palette_action_placements, use_list_command_palette_actions,
            },
            replace_action_placements::{
                ReplaceCommandPaletteActionPlacements,
                use_replace_command_palette_action_placements,
            },
        },
        terminal_actions::custom_action_display_label,
    },
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            button::{Button, ButtonSize, ButtonVariant},
            card::Card,
            checkbox::Checkbox,
            chevron::Chevron,
            eyebrow::Eyebrow,
            list_item_text::ListItemText,
            note::Note,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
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
fn TerminalActionPlacementsRoute(action_id: CmdPaletteActionId) -> impl IntoView {
    let i18n = use_i18n();
    let actions_resource = use_list_command_palette_actions();
    let placements_resource = use_get_command_palette_action_placements(action_id);

    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, shared_actions.loading_placements)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match (actions_resource.get(), placements_resource.get()) {
                (None, _) | (_, None) => ().into_any(),
                (Some(Err(error)), _) => {
                    view! { <PlacementLoadError action_id error action_error=true /> }.into_any()
                }
                (_, Some(Err(error))) => {
                    view! { <PlacementLoadError action_id error action_error=false /> }.into_any()
                }
                (Some(Ok(actions)), Some(Ok(profiles))) => {
                    match actions.into_iter().find(|action| action.id() == action_id) {
                        Some(action) => {
                            view! { <LoadedActionPlacements action profiles /> }.into_any()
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
    action_id: CmdPaletteActionId,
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
                list_command_palette_actions_error_message(locale, detail)
            } else {
                get_command_palette_action_placements_error_message(locale, detail)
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
                        crate::entities::cmd_pallete::api::query::invalidate_command_palette_action_queries();
                    } else {
                        invalidate_command_palette_action_placement_query(action_id);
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
    action: CmdPaletteAction,
    profiles: Vec<mimux_models::CmdPaletteActionProfilePlacement>,
) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = use_app_navigation();
    let toasts = expect_context::<ToastContext>();
    let action_id = action.id();
    let action_label = StoredValue::new(custom_action_display_label(
        action.label(),
        action.icon().as_ref(),
    ));
    let state = ActionPlacementDraftState::new();
    state.load(&profiles);
    let expanded_profile_id = RwSignal::new(None::<ProfileId>);
    let replace = use_replace_command_palette_action_placements(move |result| match result {
        Ok(()) => {
            state.commit();
            let label = action_label.get_value();
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                shared_actions.placements_saved,
                label = label.as_str()
            ));
        }
        Err(error) => {
            let message = placement_save_error(i18n.get_locale_untracked(), state, &error);
            toasts.error(message);
        }
    });
    let save = Callback::new(move |()| {
        replace.dispatch_local(ReplaceCommandPaletteActionPlacements {
            action_id,
            placements: state.placements(),
        });
    });
    let save_disabled = Signal::derive(move || !state.dirty() || replace.pending().get());
    let app_bar_action = ViewFn::from(move || {
        view! {
            <Button
                size=ButtonSize::Compact
                test_id=test_ids::TERMINAL_ACTION_PLACEMENTS_SAVE.value()
                disabled=save_disabled
                loading=replace.pending()
                on_click=save
            >
                {move || t_string!(i18n, common.save)}
            </Button>
        }
    });
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            t_string!(i18n, shared_actions.placements),
            t_string!(i18n, shared_actions.back_to_action),
            Callback::new(move |()| navigation.settings.terminal_action(action_id)),
        )
        .with_action(app_bar_action),
    );

    view! {
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <Eyebrow>{move || t_string!(i18n, shared_actions.profiles)}</Eyebrow>
            {move || {
                let profiles = state.profiles();
                if profiles.is_empty() {
                    view! {
                        <StatusState
                            message=t_string!(i18n, shared_actions.no_profiles)
                            detail=Some(t_string!(i18n, shared_actions.no_profiles_hint).to_owned())
                            variant=StatusStateVariant::Empty
                        />
                    }
                        .into_any()
                } else {
                    profiles
                        .into_iter()
                        .map(|profile| {
                            let profile_id = profile.profile_id();
                            let profile_name = profile.profile_name().to_string();
                            let menu_options = profile.menu_options().to_vec();
                            view! {
                                <ProfilePlacementCard
                                    state
                                    profile_id
                                    profile_name
                                    menu_options
                                    expanded_profile_id
                                />
                            }
                        })
                        .collect_view()
                        .into_any()
                }
            }}
            <Note>{move || t_string!(i18n, shared_actions.append_hint)}</Note>
        </ScreenBody>
    }
}

fn placement_save_error(
    locale: mimux_i18n::Locale,
    state: ActionPlacementDraftState,
    error: &RequestError,
) -> String {
    if let RequestError::Api { detail } = error
        && let Some(profile_id) = detail.profile_id
        && let Ok(profile_id) = ProfileId::try_new(profile_id)
        && let Some(profile_name) = state.profile_name(profile_id)
    {
        return td_string!(
            locale,
            shared_actions.placements_save_failed_profile,
            profile_name = profile_name.as_str()
        );
    }
    report_request_error(
        "saving shared action placements failed",
        locale,
        error,
        replace_command_palette_action_placements_error_message,
    )
}

#[component]
fn ProfilePlacementCard(
    state: ActionPlacementDraftState,
    profile_id: ProfileId,
    profile_name: String,
    menu_options: Vec<CmdPaletteMenuPlacementOption>,
    expanded_profile_id: RwSignal<Option<ProfileId>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let profile_name = StoredValue::new(profile_name);
    let menu_options = StoredValue::new(menu_options);
    let expanded = Signal::derive(move || expanded_profile_id.get() == Some(profile_id));
    let summary = Signal::derive(move || {
        state.profile(profile_id).map_or_else(
            || t_string!(i18n, shared_actions.unused).to_owned(),
            |profile| placement_summary(i18n.get_locale(), &profile),
        )
    });

    view! {
        <div class="mb-2">
            <Card>
                <SettingsRow
                    test_id=test_ids::terminal_action_placement_profile(*profile_id.as_ref())
                    aria_pressed=expanded
                    on_click=Callback::new(move |()| {
                        expanded_profile_id
                            .update(|expanded_id| {
                                *expanded_id = if *expanded_id == Some(profile_id) {
                                    None
                                } else {
                                    Some(profile_id)
                                };
                            });
                    })
                >
                    <ListItemText>
                        <span>{profile_name.get_value()}</span>
                        <span>{move || summary.get()}</span>
                    </ListItemText>
                    <Chevron />
                </SettingsRow>
                <Show when=move || expanded.get()>
                    <div class="border-t border-line bg-surface2 px-3 py-3">
                        <p class="mb-2 text-xs font-bold uppercase tracking-overline text-faint">
                            {move || t_string!(i18n, shared_actions.command_palette)}
                        </p>
                        <div class="space-y-2">
                            {menu_options
                                .get_value()
                                .into_iter()
                                .map(|option| {
                                    view! { <MenuPlacementCheckbox state profile_id option /> }
                                })
                                .collect_view()}
                        </div>
                        <p class="mb-2 mt-4 text-xs font-bold uppercase tracking-overline text-faint">
                            {move || t_string!(i18n, shared_actions.keybar)}
                        </p>
                        <div data-testid=test_ids::terminal_action_placement_keybar(
                            *profile_id.as_ref(),
                        )>
                            <Checkbox
                                checked=Signal::derive(move || {
                                    state
                                        .profile(profile_id)
                                        .is_some_and(|profile| profile.keybar())
                                })
                                aria_label=t_string!(i18n, shared_actions.place_in_keybar)
                                on_change=Callback::new(move |selected| {
                                    state.set_keybar(profile_id, selected);
                                })
                            >
                                <ListItemText>
                                    <span>{move || t_string!(i18n, shared_actions.keybar)}</span>
                                    <span>
                                        {move || {
                                            t_string!(i18n, shared_actions.keybar_destination_hint)
                                        }}
                                    </span>
                                </ListItemText>
                            </Checkbox>
                        </div>
                    </div>
                </Show>
            </Card>
        </div>
    }
}

#[component]
fn MenuPlacementCheckbox(
    state: ActionPlacementDraftState,
    profile_id: ProfileId,
    option: CmdPaletteMenuPlacementOption,
) -> impl IntoView {
    let i18n = use_i18n();
    let menu_id = option.menu_id();
    let test_id = if option.root() {
        test_ids::terminal_action_placement_palette_root(*profile_id.as_ref())
    } else {
        test_ids::terminal_action_placement_menu(*profile_id.as_ref(), *menu_id.as_ref())
    };
    let selected = Signal::derive(move || {
        state
            .profile(profile_id)
            .is_some_and(|profile| profile.selected_menu_ids().contains(&menu_id))
    });
    let label = option.label().to_string();
    let hint = if option.root() {
        t_string!(i18n, shared_actions.root_menu).to_owned()
    } else {
        t_string!(i18n, shared_actions.submenu).to_owned()
    };

    view! {
        <div data-testid=test_id>
            <Checkbox
                checked=selected
                aria_label=td_string!(
                    i18n.get_locale(),
                    shared_actions.place_in_menu,
                    menu = label.as_str()
                )
                on_change=Callback::new(move |selected| {
                    state.set_menu(profile_id, menu_id, selected);
                })
            >
                <ListItemText>
                    <span>{label}</span>
                    <span>{hint}</span>
                </ListItemText>
            </Checkbox>
        </div>
    }
}

fn placement_summary(
    locale: mimux_i18n::Locale,
    profile: &super::draft::ActionPlacementProfileDraft,
) -> String {
    let mut destinations = profile
        .menu_options()
        .iter()
        .filter(|option| profile.selected_menu_ids().contains(&option.menu_id()))
        .map(|option| option.label().to_string())
        .collect::<Vec<_>>();
    if profile.keybar() {
        destinations.push(td_string!(locale, shared_actions.keybar).to_owned());
    }
    if destinations.is_empty() {
        td_string!(locale, shared_actions.unused).to_owned()
    } else {
        destinations.join(" · ")
    }
}
