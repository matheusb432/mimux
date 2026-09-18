use leptos::prelude::*;
use leptos_i18n::t_string;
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
            button::{Button, ButtonSize, ButtonType, ButtonVariant},
            card::{Card, CardPresentation},
            chevron::Chevron,
            dialog::{
                DialogActions, DialogModal, DialogRoot, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            eyebrow::Eyebrow,
            field_label::FieldLabel,
            icon_button::{IconButton, IconButtonVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
            text_input::{TextInput, TextInputSurface},
        },
    },
    views::profiles::{
        api::{
            create_profile::use_create_profile,
            query::{invalidate_profile_queries, use_get_active_profile, use_list_profiles},
        },
        profile_appearance::ProfileAppearanceMark,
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
                                        profile.appearance(),
                                        profile.projects().len(),
                                        active_profile_id == Some(profile.id()),
                                    )
                                })
                                .collect::<Vec<_>>();
                            view! {
                                <Card presentation=CardPresentation::List>
                                    <For
                                        each=move || rows.clone()
                                        key=|(_, profile_id, _, appearance, _, is_active)| {
                                            (*profile_id, *appearance, *is_active)
                                        }
                                        let:row
                                    >
                                        {
                                            let (
                                                _,
                                                profile_id,
                                                profile_name,
                                                appearance,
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
                                                    <ProfileAppearanceMark appearance />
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
    let profile_name_input = RwSignal::new(String::new());
    crate::shared::unsaved_changes::use_unsaved_changes(move || {
        profile_name_input.with(|name| !name.is_empty())
    });

    view! {
        <DialogRoot>
            <DialogTrigger
                presentation=DialogTriggerPresentation::FullWidthDashed
                test_id=test_ids::PROFILE_CREATE_TRIGGER.value()
            >
                {move || t_string!(i18n, profile_overview.new_profile_trigger)}
            </DialogTrigger>
            <AddProfileForm profile_name_input />
        </DialogRoot>
    }
}

#[component]
fn AddProfileForm(profile_name_input: RwSignal<String>) -> impl IntoView {
    let profiles_resource = use_list_profiles();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let dialog = use_dialog_control();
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

    let attempted = RwSignal::new(false);
    Effect::new(move |previous| {
        let open = dialog.is_open();
        if open && previous != Some(true) {
            attempted.set(false);
        }
        open
    });
    let validation = move || {
        let profiles = profiles_resource
            .get()
            .and_then(Result::ok)
            .unwrap_or_default();
        validate_profile_name(&profiles, &profile_name_input.get())
    };
    let error = Signal::derive(move || {
        if !attempted.get() {
            return None;
        }
        match validation() {
            Ok(_) => None,
            Err(ProfileNameInputError::Invalid(ProfileNameError::Blank)) => {
                Some(t_string!(i18n, profile_overview.blank_name).to_owned())
            }
            Err(ProfileNameInputError::Duplicate(existing)) => Some(
                profile_overview_duplicate_name(i18n.get_locale(), existing.as_str()),
            ),
        }
    });
    let submit = move || {
        if create_profile.pending().get_untracked() {
            return;
        }
        attempted.set(true);
        if let Ok(profile_name) = untrack(validation) {
            submitted_profile_name.set(Some(profile_name.clone()));
            create_profile.dispatch_local(profile_name);
        }
    };

    view! {
        <DialogModal
            close_label=t_string!(i18n, common.close)
            close_disabled=create_profile.pending()
            title=t_string!(i18n, profile_overview.new_profile_title)
            description=t_string!(i18n, profile_overview.new_profile_description)
        >
            <form
                id="profile-create-form"
                novalidate
                on:submit=move |event| {
                    event.prevent_default();
                    submit();
                }
            >
                <div class="flex flex-col gap-1.5">
                    <FieldLabel
                        for_id="profile-name"
                        label=t_string!(i18n, profile_overview.name)
                    />
                    <TextInput
                        id="profile-name"
                        name="name"
                        value=profile_name_input
                        surface=TextInputSurface::Raised
                        required=true
                        error
                        on_input=Callback::new(move |value| profile_name_input.set(value))
                        test_id=test_ids::PROFILE_NAME_INPUT.value()
                        placeholder=t_string!(i18n, profile_overview.name_placeholder)
                        aria_label=t_string!(i18n, profile_overview.name_aria_label)
                        autofocus=true
                        disabled=create_profile.pending()
                    />
                </div>
            </form>
            <DialogActions slot:actions>
                <IconButton
                    variant=IconButtonVariant::Primary
                    aria_label_signal=Signal::derive(move || t_string!(i18n, profile_overview.add))
                    test_id=test_ids::PROFILE_CREATE_SUBMIT.value()
                    aria_busy=create_profile.pending()
                    button_type=ButtonType::Submit
                    form_id="profile-create-form"
                >
                    <LucideIcon icon=icondata::LuPlus size=24 />
                </IconButton>
            </DialogActions>
        </DialogModal>
    }
}
