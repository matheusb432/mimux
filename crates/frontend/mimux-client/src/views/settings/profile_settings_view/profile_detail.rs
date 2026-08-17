use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{
    Locale, delete_profile_error_message, delete_profile_project_error_message,
    move_profile_project_error_message, set_active_profile_error_message,
    set_profile_file_filter_error_message, use_i18n,
};
use mimux_models::{
    ProfileFileFilter, ProfileName, Profiles, ProjectColor, ProjectId, ProjectMoveDirection,
};

use super::{
    profile_helpers::move_command_from_profiles, project_appearance::ProjectAppearanceDialog,
};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::profiles::{
        add_project_dialog::AddProjectDialog,
        api::{
            delete_profile::{DeleteProfileRequestError, use_delete_profile},
            delete_profile_project::{
                DeleteProfileProject, DeleteProfileProjectRequestError, use_delete_profile_project,
            },
            move_profile_project::{
                MoveProfileProject, MoveProfileProjectRequestError, use_move_profile_project,
            },
            query::{GetProfilesRequestError, use_get_profiles, use_list_projects},
            set_active_profile::{SetActiveProfileRequestError, use_set_active_profile},
            set_profile_file_filter::{
                SetProfileFileFilter, SetProfileFileFilterRequestError, use_set_profile_file_filter,
            },
        },
        project_appearance::ProjectAppearanceMark,
    },
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            button::{Button, ButtonSize, ButtonVariant},
            card::{Card, CardPresentation},
            dialog::{
                ConfirmationCancelButton, ConfirmationDialog, ConfirmationDialogContent,
                ConfirmationDialogTrigger, ConfirmationDialogTriggerPresentation, DialogActions,
            },
            eyebrow::Eyebrow,
            field_label::FieldLabel,
            icon_button::{IconButton, IconButtonTone},
            icon_tile::{IconTile, IconTileSize},
            list_item_text::{ListItemText, ListItemTextPresentation},
            lucide_icon::LucideIcon,
            radio_indicator::RadioIndicator,
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
};

#[component]
pub(crate) fn ProfileDetailView() -> impl IntoView {
    let i18n = use_i18n();
    let params = use_params_map();
    let profile_name = params.with(|params| {
        params
            .get("profile_name")
            .and_then(|name| ProfileName::try_new(name.clone()).ok())
    });

    match profile_name {
        Some(profile_name) => view! { <ProfileDetail profile_name /> }.into_any(),
        None => view! {
            <Screen>
                <StatusState
                    message=t_string!(i18n, profile_detail.not_found)
                    variant=StatusStateVariant::Error
                />
            </Screen>
        }
        .into_any(),
    }
}

#[derive(Clone)]
struct ProfileProjectItem {
    project_id: ProjectId,
    path: Option<String>,
    inherited_color: ProjectColor,
}

#[component]
fn ProfileDetail(profile_name: ProfileName) -> impl IntoView {
    let app_navigation = use_app_navigation();
    let i18n = use_i18n();
    let profiles_resource = use_get_profiles();
    let editing = RwSignal::new(false);
    let catalog = use_list_projects();
    let profile_name_for_projects = profile_name.clone();
    let project_ids = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| profiles.profile(&profile_name_for_projects))
                .map(|profile| {
                    profile
                        .projects()
                        .iter()
                        .map(|project| project.id().clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        })
    });
    let profile_name_for_active = profile_name.clone();
    let is_active = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| profiles.active_profile_name().map(ProfileName::as_str))
                == Some(profile_name_for_active.as_str())
        })
    });
    let profile_name_for_file_filter = profile_name.clone();
    let all_files_selected = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| profiles.profile(&profile_name_for_file_filter))
                .is_some_and(|profile| profile.file_filter() == ProfileFileFilter::AllFiles)
        })
    });
    let toasts = expect_context::<ToastContext>();
    let active_profile_name_success = profile_name.as_str().to_owned();
    let set_active_profile = use_set_active_profile(
        move |result: Result<(), SetActiveProfileRequestError>| match result {
            Ok(()) => toasts.success(td_string!(
                i18n.get_locale_untracked(),
                profile_detail.switched_to,
                profile_name = active_profile_name_success.as_str()
            )),
            Err(error) => {
                log_request_error("setting the active profile failed", &error);
                toasts.error(set_active_profile_request_error_message(
                    i18n.get_locale_untracked(),
                    &error,
                ));
            }
        },
    );
    let file_filter_profile_name_success = profile_name.as_str().to_owned();
    let set_profile_file_filter = use_set_profile_file_filter(
        move |result: Result<(), SetProfileFileFilterRequestError>| match result {
            Ok(()) => toasts.success(td_string!(
                i18n.get_locale_untracked(),
                profile_detail.file_filter_updated,
                profile_name = file_filter_profile_name_success.as_str()
            )),
            Err(error) => {
                log_request_error("updating the profile file filter failed", &error);
                toasts.error(set_profile_file_filter_request_error_message(
                    i18n.get_locale_untracked(),
                    &error,
                ));
            }
        },
    );
    let update_pending = set_profile_file_filter.pending();
    let active_profile_name = profile_name.clone();
    let file_filter_profile_name = profile_name.clone();
    let row_profile_name = profile_name.clone();
    let profile_name_label = profile_name.as_str().to_owned();
    let file_filter_label = td_string!(
        i18n.get_locale(),
        profile_detail.show_all_files_for,
        profile_name = profile_name_label.as_str()
    );
    let active_profile_label = td_string!(
        i18n.get_locale(),
        profile_detail.set_active,
        profile_name = profile_name_label.as_str()
    );
    let edit_profile_name = profile_name.clone();

    view! {
        <Screen>
            <AppBar
                title=profile_name.as_str().to_owned()
                on_back=Callback::new(move |()| app_navigation.settings.profiles())
                back_label=t_string!(i18n, profile_detail.back_to_profiles)
            >
                <Button
                    size=ButtonSize::Compact
                    variant=ButtonVariant::AccentSubtle
                    aria_pressed=editing
                    on_click=Callback::new(move |()| editing.update(|value| *value = !*value))
                >
                    {move || {
                        if editing.get() {
                            t_string!(i18n, common.done)
                        } else {
                            t_string!(i18n, common.edit)
                        }
                    }}
                </Button>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>{move || t_string!(i18n, profile_detail.profile_eyebrow)}</Eyebrow>
                <Card>
                    <SettingsRow
                        aria_label=active_profile_label
                        aria_pressed=is_active
                        aria_busy=set_active_profile.pending()
                        disabled=Signal::derive(move || {
                            is_active.get() || set_active_profile.pending().get()
                        })
                        on_click=Callback::new(move |()| {
                            set_active_profile.dispatch_local(active_profile_name.clone());
                        })
                    >
                        <IconTile size=IconTileSize::Compact>
                            <LucideIcon icon=icondata::LuUserRound size=18 />
                        </IconTile>
                        <ListItemText>
                            <span>{move || t_string!(i18n, profile_detail.active_profile)}</span>
                            <span>
                                {move || {
                                    if is_active.get() {
                                        t_string!(i18n, profile_detail.active_hint)
                                    } else {
                                        t_string!(i18n, profile_detail.inactive_hint)
                                    }
                                }}
                            </span>
                        </ListItemText>
                        <RadioIndicator active=is_active />
                    </SettingsRow>
                    <SettingsRow
                        aria_label=file_filter_label
                        aria_pressed=all_files_selected
                        aria_busy=update_pending
                        disabled=update_pending
                        on_click=Callback::new(move |()| {
                            let file_filter = if all_files_selected.get_untracked() {
                                ProfileFileFilter::ProfileProjects
                            } else {
                                ProfileFileFilter::AllFiles
                            };
                            set_profile_file_filter
                                .dispatch_local(SetProfileFileFilter {
                                    profile_name: file_filter_profile_name.clone(),
                                    file_filter,
                                });
                        })
                    >
                        <IconTile size=IconTileSize::Compact>
                            <LucideIcon icon=icondata::LuFolderOpen size=18 />
                        </IconTile>
                        <FieldLabel
                            label=t_string!(i18n, profile_detail.all_files)
                            hint=t_string!(i18n, profile_detail.all_files_hint)
                        />
                        <RadioIndicator active=all_files_selected />
                    </SettingsRow>
                </Card>

                <Eyebrow>{move || t_string!(i18n, profile_detail.projects_eyebrow)}</Eyebrow>
                {move || {
                    let catalog = catalog.get().and_then(Result::ok).unwrap_or_default();
                    let items = project_ids
                        .get()
                        .into_iter()
                        .map(|project_id| {
                            let project = catalog
                                .iter()
                                .find(|project| project.id() == &project_id);
                            let path = project.map(|project| project.path().to_string());
                            let inherited_color = project
                                .map_or_else(ProjectColor::default, mimux_models::Project::color);
                            ProfileProjectItem {
                                project_id,
                                path,
                                inherited_color,
                            }
                        })
                        .collect::<Vec<_>>();
                    if items.is_empty() {
                        view! {
                            <StatusState
                                message=t_string!(i18n, profile_detail.no_projects)
                                variant=StatusStateVariant::Empty
                            />
                        }
                            .into_any()
                    } else {
                        let row_profile_name = row_profile_name.clone();
                        view! {
                            <Card presentation=CardPresentation::List>
                                <For
                                    each=move || items.clone()
                                    key=|item| item.project_id.clone()
                                    let:item
                                >
                                    <ProfileProjectRow
                                        profile_name=row_profile_name.clone()
                                        item=item
                                        editing=editing.into()
                                    />
                                </For>
                            </Card>
                        }
                            .into_any()
                    }
                }}
                {move || {
                    editing
                        .get()
                        .then(|| {
                            view! {
                                <div class="mt-3 flex items-center gap-2">
                                    <AddProjectDialog
                                        profile_name=edit_profile_name.clone()
                                        profile_project_ids=project_ids
                                    />
                                    <DeleteProfileDialog profile_name=edit_profile_name.clone() />
                                </div>
                            }
                        })
                }}
            </ScreenBody>
        </Screen>
    }
}

#[component]
fn ProfileProjectRow(
    profile_name: ProfileName,
    item: ProfileProjectItem,
    editing: Signal<bool>,
) -> impl IntoView {
    let profiles_resource = use_get_profiles();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let appearance_profile_name = profile_name.clone();
    let appearance_project_id = item.project_id.clone();
    let appearance = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            let profiles = profiles_result.as_ref()?.as_ref().ok()?;
            let profile = profiles.profile(&appearance_profile_name)?;
            profile.project_appearance(&appearance_project_id).cloned()
        })
    });
    let remove_profile_name = profile_name.clone();
    let remove_project_id = item.project_id.clone();
    let removed_project_id = item.project_id.clone();
    let delete_profile_project = use_delete_profile_project(
        move |result: Result<(), DeleteProfileProjectRequestError>| match result {
            Ok(()) => {
                toasts.success(td_string!(
                    i18n.get_locale_untracked(),
                    profile_detail.removed_project,
                    project_id = removed_project_id.as_ref()
                ));
            }
            Err(error) => {
                log_request_error("removing a project from a profile failed", &error);
                toasts.error(delete_profile_project_request_error_message(
                    i18n.get_locale_untracked(),
                    &error,
                ));
            }
        },
    );
    let on_remove = Callback::new(move |()| {
        delete_profile_project.dispatch_local(DeleteProfileProject {
            profile_name: remove_profile_name.clone(),
            project_id: remove_project_id.clone(),
        });
    });
    let project_id = item.project_id.clone();
    let moved_project_id = project_id.clone();
    let move_profile_project =
        use_move_profile_project(move |result: Result<(), MoveProfileProjectRequestError>| {
            match result {
                Ok(()) => toasts.success(td_string!(
                    i18n.get_locale_untracked(),
                    profile_detail.moved_project,
                    project_id = moved_project_id.as_ref()
                )),
                Err(error) => {
                    log_request_error("moving a profile project failed", &error);
                    toasts.error(move_profile_project_request_error_message(
                        i18n.get_locale_untracked(),
                        &error,
                    ));
                }
            }
        });
    let can_move_up = can_move_signal(
        profiles_resource,
        profile_name.clone(),
        project_id.clone(),
        ProjectMoveDirection::Up,
    );
    let can_move_down = can_move_signal(
        profiles_resource,
        profile_name.clone(),
        project_id.clone(),
        ProjectMoveDirection::Down,
    );
    let move_up = move_callback(
        profiles_resource,
        move_profile_project,
        profile_name.clone(),
        project_id.clone(),
        ProjectMoveDirection::Up,
    );
    let move_down = move_callback(
        profiles_resource,
        move_profile_project,
        profile_name.clone(),
        project_id.clone(),
        ProjectMoveDirection::Down,
    );
    let move_up_label = td_string!(
        i18n.get_locale(),
        profile_detail.move_up,
        project_id = project_id.as_ref()
    );
    let move_down_label = td_string!(
        i18n.get_locale(),
        profile_detail.move_down,
        project_id = project_id.as_ref()
    );
    let remove_label = td_string!(
        i18n.get_locale(),
        profile_detail.remove_from,
        project_id = project_id.as_ref(),
        profile_name = profile_name.as_str()
    );

    view! {
        <SettingsRow>
            {move || {
                appearance
                    .get()
                    .map(|appearance| {
                        view! { <ProjectAppearanceMark appearance=appearance size=20 /> }.into_any()
                    })
            }} <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                <span>{item.project_id.to_string()}</span>
                <span>
                    {item
                        .path
                        .unwrap_or_else(|| {
                            t_string!(i18n, profile_detail.project_tab).to_owned()
                        })}
                </span>
            </ListItemText>
            {move || {
                editing
                    .get()
                    .then(|| {
                        view! {
                            <div class="flex items-center gap-1">
                                <ProjectAppearanceDialog
                                    profile_name=profile_name.clone()
                                    project_id=project_id.clone()
                                    appearance=appearance
                                    inherited_color=item.inherited_color
                                />
                                <IconButton
                                    compact=true
                                    aria_label=move_up_label.clone()
                                    aria_busy=move_profile_project.pending()
                                    disabled=Signal::derive(move || {
                                        !can_move_up.get() || move_profile_project.pending().get()
                                    })
                                    on_click=move_up
                                >
                                    <LucideIcon icon=icondata::LuChevronUp size=16 />
                                </IconButton>
                                <IconButton
                                    compact=true
                                    aria_label=move_down_label.clone()
                                    aria_busy=move_profile_project.pending()
                                    disabled=Signal::derive(move || {
                                        !can_move_down.get() || move_profile_project.pending().get()
                                    })
                                    on_click=move_down
                                >
                                    <LucideIcon icon=icondata::LuChevronDown size=16 />
                                </IconButton>
                                <IconButton
                                    compact=true
                                    tone=IconButtonTone::Danger
                                    aria_label=remove_label.clone()
                                    aria_busy=delete_profile_project.pending()
                                    disabled=delete_profile_project.pending()
                                    on_click=on_remove
                                >
                                    <LucideIcon icon=icondata::LuTrash2 size=16 />
                                </IconButton>
                            </div>
                        }
                    })
            }}
        </SettingsRow>
    }
}

/// Tracks whether the project currently has a neighbor in the given direction.
fn can_move_signal(
    profiles_resource: LocalResource<Result<Profiles, GetProfilesRequestError>>,
    profile_name: ProfileName,
    project_id: ProjectId,
    direction: ProjectMoveDirection,
) -> Signal<bool> {
    Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| {
                    move_command_from_profiles(profiles, &profile_name, &project_id, direction)
                })
                .is_some()
        })
    })
}

/// Issues the move built from the profiles current at click time.
fn move_callback(
    profiles_resource: LocalResource<Result<Profiles, GetProfilesRequestError>>,
    move_profile_project: Action<MoveProfileProject, ()>,
    profile_name: ProfileName,
    project_id: ProjectId,
    direction: ProjectMoveDirection,
) -> Callback<()> {
    Callback::new(move |()| {
        let command = profiles_resource.with_untracked(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| {
                    move_command_from_profiles(profiles, &profile_name, &project_id, direction)
                })
        });
        if let Some(command) = command {
            move_profile_project.dispatch_local(command);
        }
    })
}

/// Confirms removal of a profile and all of its saved projects.
#[component]
fn DeleteProfileDialog(profile_name: ProfileName) -> impl IntoView {
    let app_navigation = use_app_navigation();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let deleted_profile_name = profile_name.as_str().to_owned();
    let delete_profile = use_delete_profile(
        move |result: Result<(), DeleteProfileRequestError>| match result {
            Ok(()) => {
                toasts.success(td_string!(
                    i18n.get_locale_untracked(),
                    profile_detail.deleted_profile,
                    profile_name = deleted_profile_name.as_str()
                ));
                app_navigation.settings.profiles();
            }
            Err(error) => {
                log_request_error("deleting a profile failed", &error);
                toasts.error(delete_profile_request_error_message(
                    i18n.get_locale_untracked(),
                    &error,
                ));
            }
        },
    );
    let profile_name_value = RwSignal::new(profile_name.clone());

    view! {
        <ConfirmationDialog>
            {
                let profile_name = profile_name.as_str().to_owned();
                // Each `ChildrenFn` boundary needs its own owned values.
                view! {
                    <ConfirmationDialogTrigger presentation=ConfirmationDialogTriggerPresentation::DangerAction>
                        {move || t_string!(i18n, profile_detail.delete_profile)}
                    </ConfirmationDialogTrigger>
                    <ConfirmationDialogContent
                        title=td_string!(
                            i18n.get_locale(),
                            profile_detail.delete_title,
                            profile_name = profile_name.as_str()
                        )
                        description=t_string!(i18n, profile_detail.delete_description)
                    >
                        <DialogActions>
                            <ConfirmationCancelButton>
                                {move || t_string!(i18n, common.cancel)}
                            </ConfirmationCancelButton>
                            <Button
                                variant=ButtonVariant::Danger
                                loading=delete_profile.pending()
                                on_click=Callback::new(move |()| {
                                    delete_profile
                                        .dispatch_local(profile_name_value.get_untracked());
                                })
                            >
                                {move || t_string!(i18n, common.delete)}
                            </Button>
                        </DialogActions>
                    </ConfirmationDialogContent>
                }
            }
        </ConfirmationDialog>
    }
}

fn set_active_profile_request_error_message(
    locale: Locale,
    error: &SetActiveProfileRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => set_active_profile_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn set_profile_file_filter_request_error_message(
    locale: Locale,
    error: &SetProfileFileFilterRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => set_profile_file_filter_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn delete_profile_project_request_error_message(
    locale: Locale,
    error: &DeleteProfileProjectRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => delete_profile_project_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn move_profile_project_request_error_message(
    locale: Locale,
    error: &MoveProfileProjectRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => move_profile_project_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn delete_profile_request_error_message(
    locale: Locale,
    error: &DeleteProfileRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => delete_profile_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    let message = match error {
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request)
        }
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout),
        ClientApiError::Transport => td_string!(locale, errors.client.transport),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response)
        }
    };
    message.to_owned()
}
