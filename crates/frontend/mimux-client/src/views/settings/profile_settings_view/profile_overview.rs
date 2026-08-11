use leptos::{ev::KeyboardEvent, prelude::*};
use mimux_i18n::{
    ClientErrorText, Locale, ProfileOverviewText, client_error_text, create_profile_error_message,
    get_profiles_error_message, profile_overview_added, profile_overview_duplicate_name,
    profile_overview_project_count, profile_overview_text, use_i18n,
};
use mimux_models::ProfileName;
use mimux_ui_contracts::test_ids;

use super::profile_helpers::{ProfileNameInputError, validate_profile_name};
use crate::{
    app::use_app_navigation,
    entities::profiles::{
        CreateProfileRequestError, GetProfilesRequestError, invalidate_profile_queries,
        use_create_profile, use_get_profiles,
    },
    shared::{
        http::{ClientApiError, EndpointApiError},
        toast::ToastContext,
        ui::{
            AppBar, Badge, BadgeTone, Button, ButtonSize, ButtonVariant, Card, CardPresentation,
            Chevron, DialogActions, DialogCloseButton, DialogModal, DialogRoot, DialogTrigger,
            DialogTriggerPresentation, Eyebrow, IconTile, ListItemText, LucideIcon, Overline,
            Screen, ScreenBody, ScreenBodyPresentation, SettingsRow, StatusState,
            StatusStateVariant, TextInput, use_dialog_control,
        },
    },
};

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the overview keeps its resource states and list-row rendering in one view boundary"
)]
pub fn ProfileOverview() -> impl IntoView {
    let app_navigation = use_app_navigation();
    let profiles_resource = use_get_profiles();
    let i18n = use_i18n();

    view! {
        <Screen>
            <AppBar
                title=profile_overview_text(i18n.get_locale(), ProfileOverviewText::Title)
                on_back=Callback::new(move |()| app_navigation.settings.application())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>
                    {move || profile_overview_text(
                        i18n.get_locale(),
                        ProfileOverviewText::ProfilesEyebrow,
                    )}
                </Eyebrow>
                <Transition fallback=move || {
                    view! {
                        <StatusState
                            message=profile_overview_text(
                                i18n.get_locale(),
                                ProfileOverviewText::Loading,
                            )
                            variant=StatusStateVariant::Loading
                        />
                    }
                }>
                    {move || match profiles_resource.get() {
                        None => ().into_any(),
                        Some(Err(error)) => {
                            let message = get_profiles_request_error_message(
                                i18n.get_locale(),
                                &error,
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
                                        {profile_overview_text(
                                            i18n.get_locale(),
                                            ProfileOverviewText::Retry,
                                        )}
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
                        Some(Ok(profiles)) if profiles.profiles().is_empty() => {
                            view! {
                                <StatusState
                                    message=profile_overview_text(
                                        i18n.get_locale(),
                                        ProfileOverviewText::Empty,
                                    )
                                    variant=StatusStateVariant::Empty
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(profiles)) => {
                            let active_profile_name = profiles.active_profile_name();
                            let rows = profiles
                                .profiles()
                                .iter()
                                .enumerate()
                                .map(|(index, profile)| {
                                    (
                                        index,
                                        profile.name().clone(),
                                        profile.projects().len(),
                                        active_profile_name == Some(profile.name()),
                                    )
                                })
                                .collect::<Vec<_>>();
                            view! {
                                <Card presentation=CardPresentation::List>
                                    <For
                                        each=move || rows.clone()
                                        key=|(_, profile_name, _, is_active)| {
                                            (profile_name.as_str().to_owned(), *is_active)
                                        }
                                        let:row
                                    >
                                        {
                                            let (_, profile_name, project_count, is_active) = row;
                                            let selected_profile_name_value = profile_name.clone();
                                            let profile_name_label = profile_name.as_str().to_owned();
                                            let project_label = profile_overview_project_count(
                                                i18n.get_locale(),
                                                project_count,
                                            );
                                            view! {
                                                <SettingsRow
                                                    test_id=test_ids::PROFILE_ROW.value()
                                                    on_click=Callback::new(move |()| {
                                                        app_navigation
                                                            .settings
                                                            .profile(selected_profile_name_value.clone());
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
                                                                    {profile_overview_text(
                                                                        i18n.get_locale(),
                                                                        ProfileOverviewText::Active,
                                                                    )}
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
                <Eyebrow>
                    {move || profile_overview_text(
                        i18n.get_locale(),
                        ProfileOverviewText::NewProfileEyebrow,
                    )}
                </Eyebrow>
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
            <DialogTrigger presentation=DialogTriggerPresentation::FullWidthDashed>
                {move || profile_overview_text(
                    i18n.get_locale(),
                    ProfileOverviewText::NewProfileTrigger,
                )}
            </DialogTrigger>
            <DialogModal
                title=profile_overview_text(i18n.get_locale(), ProfileOverviewText::NewProfileTitle)
                description=profile_overview_text(
                    i18n.get_locale(),
                    ProfileOverviewText::NewProfileDescription,
                )
            >
                <AddProfileForm />
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn AddProfileForm() -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let dialog = use_dialog_control();
    let profile_name_input = RwSignal::new(String::new());
    let submitted_profile_name = RwSignal::new(None::<ProfileName>);
    let create_profile = use_create_profile(
        move |result: Result<(), CreateProfileRequestError>| match result {
            Ok(()) => {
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
                toasts.error(create_profile_request_error_message(
                    i18n.get_locale_untracked(),
                    &error,
                ));
            }
        },
    );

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
            Err(ProfileNameInputError::Blank) => toasts.warning(profile_overview_text(
                i18n.get_locale_untracked(),
                ProfileOverviewText::BlankName,
            )),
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
                <Overline>
                    {move || profile_overview_text(i18n.get_locale(), ProfileOverviewText::Name)}
                </Overline>
            </span>
            <TextInput
                value=profile_name_input
                placeholder=profile_overview_text(
                    i18n.get_locale(),
                    ProfileOverviewText::NamePlaceholder,
                )
                aria_label=profile_overview_text(
                    i18n.get_locale(),
                    ProfileOverviewText::NameAriaLabel,
                )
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
            <DialogCloseButton>
                {move || profile_overview_text(i18n.get_locale(), ProfileOverviewText::Cancel)}
            </DialogCloseButton>
            <Button
                variant=ButtonVariant::Primary
                loading=create_profile.pending()
                on_click=Callback::new(move |()| submit())
            >
                {move || profile_overview_text(i18n.get_locale(), ProfileOverviewText::Add)}
            </Button>
        </DialogActions>
    }
}

fn get_profiles_request_error_message(locale: Locale, error: &GetProfilesRequestError) -> String {
    match error {
        EndpointApiError::Api { error, .. } => get_profiles_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn create_profile_request_error_message(
    locale: Locale,
    error: &CreateProfileRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => create_profile_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    let text = match error {
        ClientApiError::InvalidRequest { .. } => ClientErrorText::InvalidRequest,
        ClientApiError::Timeout => ClientErrorText::Timeout,
        ClientApiError::Transport => ClientErrorText::Transport,
        ClientApiError::Server { .. } | ClientApiError::InvalidResponse => {
            ClientErrorText::InvalidResponse
        }
    };
    client_error_text(locale, text).to_owned()
}
