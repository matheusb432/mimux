use leptos::{ev::KeyboardEvent, prelude::*};
use mimux_models::ProfileName;
use mimux_ui_contracts::test_ids;

use super::profile_helpers::{ProfileNameError, validate_profile_name};
use crate::{
    app::use_app_navigation,
    entities::profiles::{invalidate_profile_queries, use_create_profile, use_get_profiles},
    shared::{
        http::ClientApiError,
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

    view! {
        <Screen>
            <AppBar
                title="Profiles"
                on_back=Callback::new(move |()| app_navigation.settings.application())
            />
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>"profiles"</Eyebrow>
                <Transition fallback=move || {
                    view! {
                        <StatusState
                            message="Loading profiles"
                            variant=StatusStateVariant::Loading
                        />
                    }
                }>
                    {move || match profiles_resource.get() {
                        None => ().into_any(),
                        Some(Err(error)) => {
                            let action: Children = Box::new(move || {
                                view! {
                                    <Button
                                        variant=ButtonVariant::AccentSubtle
                                        size=ButtonSize::Compact
                                        on_click=Callback::new(move |()| {
                                            invalidate_profile_queries();
                                        })
                                    >
                                        "Retry"
                                    </Button>
                                }
                                    .into_any()
                            });
                            view! {
                                <StatusState
                                    message=error.to_string()
                                    action=Some(action)
                                    variant=StatusStateVariant::Error
                                />
                            }
                                .into_any()
                        }
                        Some(Ok(profiles)) if profiles.profiles().is_empty() => {
                            view! {
                                <StatusState
                                    message="No profiles yet - add one below."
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
                                            let project_label = if project_count == 1 {
                                                "1 project".to_string()
                                            } else {
                                                format!("{project_count} projects")
                                            };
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
                                                            view! { <Badge tone=BadgeTone::Accent>"Active"</Badge> }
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
                <Eyebrow>"new profile"</Eyebrow>
                <AddProfileDialog />
            </ScreenBody>
        </Screen>
    }
}

/// Adds a profile from a dialog.
#[component]
fn AddProfileDialog() -> impl IntoView {
    view! {
        <DialogRoot>
            <DialogTrigger presentation=DialogTriggerPresentation::FullWidthDashed>
                "+ New profile"
            </DialogTrigger>
            <DialogModal
                title="New profile"
                description="Add projects to it from the profile list."
            >
                <AddProfileForm />
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn AddProfileForm() -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let toasts = expect_context::<ToastContext>();
    let dialog = use_dialog_control();
    let profile_name_input = RwSignal::new(String::new());
    let submitted_profile_name = RwSignal::new(None::<ProfileName>);
    let create_profile =
        use_create_profile(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                if let Some(submitted_profile_name_value) = submitted_profile_name.get_untracked() {
                    toasts.success(format!(
                        "Added \"{}\"",
                        submitted_profile_name_value.as_str()
                    ));
                }
                submitted_profile_name.set(None);
                profile_name_input.set(String::new());
                dialog.close();
            }
            Err(error) => {
                submitted_profile_name.set(None);
                toasts.error(error.to_string());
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
            Err(ProfileNameError::Blank) => toasts.warning("Enter a profile name"),
            Err(ProfileNameError::Duplicate(existing)) => {
                toasts.warning(format!("A profile named \"{existing}\" already exists"));
            }
        }
    };

    view! {
        <label class="block mb-4">
            <span class="mb-2 block">
                <Overline>"Name"</Overline>
            </span>
            <TextInput
                value=profile_name_input
                placeholder="e.g. work"
                aria_label="Profile name"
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
            <DialogCloseButton>"Cancel"</DialogCloseButton>
            <Button
                variant=ButtonVariant::Primary
                loading=create_profile.pending()
                on_click=Callback::new(move |()| submit())
            >
                "Add"
            </Button>
        </DialogActions>
    }
}
