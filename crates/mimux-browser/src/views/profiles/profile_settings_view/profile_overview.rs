use leptos::{ev::KeyboardEvent, prelude::*};
use leptos_i18n::{t_string, tu_string};
use mimux_i18n::{
    create_profile_error_message, list_profiles_error_message, profile_overview_added,
    profile_overview_duplicate_name, profile_overview_project_count, use_i18n,
};
use mimux_models::{ProfileName, ProfileNameError};
use mimux_ui_contracts::test_ids;

use super::profile_helpers::{ProfileNameInputError, validate_profile_name};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize, ButtonVariant},
            card::{Card, CardPresentation},
            chevron::Chevron,
            dialog::{
                DialogActions, DialogModal, DialogRoot, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            eyebrow::{Eyebrow, Overline},
            icon_button::{IconButton, IconButtonVariant},
            icon_tile::IconTile,
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
            text_input::TextInput,
        },
    },
    views::profiles::api::{
        create_profile::use_create_profile,
        query::{invalidate_profile_queries, use_get_active_profile, use_list_profiles},
    },
};

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the overview keeps its resource states and list-row rendering in one view boundary"
)]
pub(crate) fn ProfileOverview() -> impl IntoView {
    let app_navigation = use_app_navigation();
    let profiles_resource = use_list_profiles();
    let active_profile_resource = use_get_active_profile();
    let i18n = use_i18n();

    view! {
        <Screen>
            <AppBar
                title=t_string!(i18n, profile_overview.title)
                on_back=Callback::new(move |()| app_navigation.settings.application())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>{move || t_string!(i18n, profile_overview.profiles_eyebrow)}</Eyebrow>
                <Transition fallback=move || {
                    view! {
                        <StatusState
                            message=t_string!(i18n, profile_overview.loading)
                            variant=StatusStateVariant::Loading
                        />
                    }
                }>
                    {move || match (profiles_resource.get(), active_profile_resource.get()) {
                        (None, _) | (_, None) => ().into_any(),
                        (Some(Err(error)), _) | (_, Some(Err(error))) => {
                            let message = report_request_error(
                                "loading profiles failed",
                                i18n.get_locale(),
                                &error,
                                list_profiles_error_message,
                            );
                            let action: Children = Box::new(move || {
                                view! {
                                    <Button
                                        variant=ButtonVariant::AccentSubtle
                                        size=ButtonSize::Compact
                                        on_click=Callback::new(move |()| {
                                            invalidate_profile_queries();
                                        })
                                    >
                                        {t_string!(i18n, profile_overview.retry)}
                                    </Button>
                                }
                                    .into_any()
                            });
                            view! {
                                <StatusState
                                    message=message
                                    action=Some(action)
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                        (Some(Ok(profiles)), Some(Ok(_))) if profiles.is_empty() => {
                            view! {
                                <StatusState
                                    message=t_string!(i18n, profile_overview.empty)
                                    variant=StatusStateVariant::Empty
                                />
                            }
                                .into_any()
                        }
                        (Some(Ok(profiles)), Some(Ok(active_profile))) => {
                            let active_profile_id = active_profile
                                .as_ref()
                                .map(mimux_models::Profile::id);
                            let rows = profiles
                                .iter()
                                .enumerate()
                                .map(|(index, profile)| {
                                    (
                                        index,
                                        profile.id(),
                                        profile.name().clone(),
                                        profile.projects().len(),
                                        active_profile_id == Some(profile.id()),
                                    )
                                })
                                .collect::<Vec<_>>();
                            view! {
                                <Card presentation=CardPresentation::List>
                                    <For
                                        each=move || rows.clone()
                                        key=|(_, profile_id, _, _, is_active)| {
                                            (*profile_id, *is_active)
                                        }
                                        let:row
                                    >
                                        {
                                            let (
                                                _,
                                                profile_id,
                                                profile_name,
                                                project_count,
                                                is_active,
                                            ) = row;
                                            let profile_name_label = profile_name.as_str().to_owned();
                                            let test_id = test_ids::profile_row(&profile_name_label);
                                            let project_label = profile_overview_project_count(
                                                i18n.get_locale(),
                                                project_count,
                                            );
                                            view! {
                                                <SettingsRow
                                                    test_id=test_id
                                                    on_click=Callback::new(move |()| {
                                                        app_navigation.settings.profile(profile_id);
                                                    })
                                                >
                                                    <IconTile>
                                                        <LucideIcon icon=icondata::LuUserRound size=20 />
                                                    </IconTile>
                                                    <ListItemText>
                                                        <span>{profile_name_label}</span>
                                                        <span>{project_label}</span>
                                                    </ListItemText>
                                                    {is_active
                                                        .then(|| {
                                                            view! {
                                                                <Badge tone=BadgeTone::Accent>
                                                                    {t_string!(i18n, profile_overview.active)}
                                                                </Badge>
                                                            }
                                                        })}
                                                    <Chevron />
                                                </SettingsRow>
                                            }
                                        }
                                    </For>
                                </Card>
                            }
                                .into_any()
                        }
                    }}
                </Transition>
                <Eyebrow>{move || t_string!(i18n, profile_overview.new_profile_eyebrow)}</Eyebrow>
                <AddProfileDialog />
            </ScreenBody>
        </Screen>
    }
}

/// Adds a profile from a dialog.
#[component]
fn AddProfileDialog() -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <DialogRoot>
            <DialogTrigger
                presentation=DialogTriggerPresentation::FullWidthDashed
                test_id=test_ids::PROFILE_CREATE_TRIGGER.value()
            >
                {move || t_string!(i18n, profile_overview.new_profile_trigger)}
            </DialogTrigger>
            <DialogModal
                close_label=t_string!(i18n, common.close)
                title=t_string!(i18n, profile_overview.new_profile_title)
                description=t_string!(i18n, profile_overview.new_profile_description)
            >
                <AddProfileForm />
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn AddProfileForm() -> impl IntoView {
    let profiles_resource = use_list_profiles();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let dialog = use_dialog_control();
    let profile_name_input = RwSignal::new(String::new());
    let submitted_profile_name = RwSignal::new(None::<ProfileName>);
    let create_profile = use_create_profile(move |result| match result {
        Ok(_) => {
            if let Some(submitted_profile_name_value) = submitted_profile_name.get_untracked() {
                toasts.success(profile_overview_added(
                    i18n.get_locale_untracked(),
                    submitted_profile_name_value.as_str(),
                ));
            }
            submitted_profile_name.set(None);
            profile_name_input.set(String::new());
            dialog.close();
        }
        Err(error) => {
            submitted_profile_name.set(None);
            toasts.error(report_request_error(
                "creating a profile failed",
                i18n.get_locale_untracked(),
                &error,
                create_profile_error_message,
            ));
        }
    });

    let submit = move || {
        let profiles = profiles_resource
            .get_untracked()
            .and_then(Result::ok)
            .unwrap_or_default();
        match validate_profile_name(&profiles, &profile_name_input.get_untracked()) {
            Ok(profile_name) => {
                submitted_profile_name.set(Some(profile_name.clone()));
                create_profile.dispatch_local(profile_name);
            }
            Err(ProfileNameInputError::Invalid(ProfileNameError::Blank)) => {
                toasts.warning(tu_string!(i18n, profile_overview.blank_name));
            }
            Err(ProfileNameInputError::Duplicate(existing)) => {
                toasts.warning(profile_overview_duplicate_name(
                    i18n.get_locale_untracked(),
                    existing.as_str(),
                ));
            }
        }
    };

    view! {
        <label class="block mb-4">
            <span class="mb-2 block">
                <Overline>{move || t_string!(i18n, profile_overview.name)}</Overline>
            </span>
            <TextInput
                value=profile_name_input
                on_input=Callback::new(move |value| profile_name_input.set(value))
                test_id=test_ids::PROFILE_NAME_INPUT.value()
                placeholder=t_string!(i18n, profile_overview.name_placeholder)
                aria_label=t_string!(i18n, profile_overview.name_aria_label)
                autofocus=true
                disabled=move || create_profile.pending().get()
                on_keydown=Callback::new(move |ev: KeyboardEvent| {
                    if ev.key() == "Enter" {
                        submit();
                    }
                })
            />
        </label>
        <DialogActions>
            <IconButton
                variant=IconButtonVariant::Primary
                aria_label_signal=Signal::derive(move || t_string!(i18n, profile_overview.add))
                test_id=test_ids::PROFILE_CREATE_SUBMIT.value()
                aria_busy=create_profile.pending()
                on_click=Callback::new(move |()| submit())
            >
                <LucideIcon icon=icondata::LuPlus size=24 />
            </IconButton>
        </DialogActions>
    }
}
