use leptos::prelude::*;
use leptos_router::hooks::use_params_map;
use mimux_models::{ProfileName, Profiles, ProjectColor, ProjectId, ProjectMoveDirection};

use super::{
    profile_helpers::move_command_from_profiles, project_appearance::ProjectAppearanceDialog,
};
use crate::{
    app::use_app_navigation,
    entities::profiles::{
        DeleteProfileProject, GetProfilesRequestError, MoveProfileProject, ProjectAppearanceMark,
        SetProfileFileAccess, use_delete_profile, use_delete_profile_project, use_get_profiles,
        use_list_projects, use_move_profile_project, use_set_active_profile,
        use_set_profile_file_access,
    },
    shared::{
        http::ClientApiError,
        toast::ToastContext,
        ui::{
            AppBar, Button, ButtonSize, ButtonVariant, Card, CardPresentation,
            ConfirmationCancelButton, ConfirmationDialog, ConfirmationDialogContent,
            ConfirmationDialogTrigger, ConfirmationDialogTriggerPresentation, DialogActions,
            Eyebrow, FieldLabel, IconButton, IconButtonTone, IconTile, IconTileSize, ListItemText,
            ListItemTextPresentation, LucideIcon, RadioIndicator, Screen, ScreenBody,
            ScreenBodyPresentation, SettingsRow, StatusState, StatusStateVariant,
        },
    },
    views::settings::add_project_dialog::AddProjectDialog,
};

#[component]
pub fn ProfileDetailView() -> impl IntoView {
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
                <StatusState message="Profile not found" variant=StatusStateVariant::Error />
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
    let profile_name_for_file_access = profile_name.clone();
    let all_files_enabled = Signal::derive(move || {
        profiles_resource.with(|profiles_result| {
            profiles_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(|profiles| profiles.profile(&profile_name_for_file_access))
                .is_some_and(mimux_models::Profile::all_files_enabled)
        })
    });
    let toasts = expect_context::<ToastContext>();
    let active_profile_name_success = profile_name.as_str().to_owned();
    let set_active_profile =
        use_set_active_profile(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => toasts.success(format!("Switched to \"{active_profile_name_success}\"")),
            Err(error) => toasts.error(error.to_string()),
        });
    let file_access_profile_name_success = profile_name.as_str().to_owned();
    let set_profile_file_access =
        use_set_profile_file_access(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => toasts.success(format!(
                "Updated file access for \"{file_access_profile_name_success}\""
            )),
            Err(error) => toasts.error(error.to_string()),
        });
    let update_pending = set_profile_file_access.pending();
    let active_profile_name = profile_name.clone();
    let file_access_profile_name = profile_name.clone();
    let row_profile_name = profile_name.clone();
    let profile_name_label = profile_name.as_str().to_owned();
    let file_access_label = format!("Allow all files for {profile_name_label}");
    let active_profile_label = format!("Set {profile_name_label} active");
    let edit_profile_name = profile_name.clone();

    view! {
        <Screen>
            <AppBar
                title=profile_name.as_str().to_owned()
                on_back=Callback::new(move |()| app_navigation.settings.profiles())
                back_label="Back to profiles"
            >
                <Button
                    size=ButtonSize::Compact
                    variant=ButtonVariant::AccentSubtle
                    aria_pressed=editing
                    on_click=Callback::new(move |()| editing.update(|value| *value = !*value))
                >
                    {move || if editing.get() { "Done" } else { "Edit" }}
                </Button>
            </AppBar>
            <ScreenBody presentation=ScreenBodyPresentation::Settings>
                <Eyebrow>"profile"</Eyebrow>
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
                            <span>"Active profile"</span>
                            <span>
                                {move || {
                                    if is_active.get() {
                                        "Used by Terminal and Files"
                                    } else {
                                        "Tap to use this profile"
                                    }
                                }}
                            </span>
                        </ListItemText>
                        <RadioIndicator active=is_active />
                    </SettingsRow>
                    <SettingsRow
                        aria_label=file_access_label
                        aria_pressed=all_files_enabled
                        aria_busy=update_pending
                        disabled=update_pending
                        on_click=Callback::new(move |()| {
                            set_profile_file_access
                                .dispatch_local(SetProfileFileAccess {
                                    profile_name: file_access_profile_name.clone(),
                                    all_files_enabled: !all_files_enabled.get_untracked(),
                                });
                        })
                    >
                        <IconTile size=IconTileSize::Compact>
                            <LucideIcon icon=icondata::LuFolderOpen size=18 />
                        </IconTile>
                        <FieldLabel
                            label="All files"
                            hint="Allow files outside this profile's project folders"
                        />
                        <RadioIndicator active=all_files_enabled />
                    </SettingsRow>
                </Card>

                <Eyebrow>"projects"</Eyebrow>
                {move || {
                    let catalog = catalog.get().and_then(Result::ok).unwrap_or_default();
                    let items = project_ids
                        .get()
                        .into_iter()
                        .map(|project_id| {
                            let project = catalog
                                .iter()
                                .find(|project| project.id() == &project_id);
                            let path = project.map(|project| project.path().display().to_string());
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
                                message="No projects yet."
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
    let delete_profile_project =
        use_delete_profile_project(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                toasts.success(format!("Removed \"{removed_project_id}\""));
            }
            Err(error) => toasts.error(error.to_string()),
        });
    let on_remove = Callback::new(move |()| {
        delete_profile_project.dispatch_local(DeleteProfileProject {
            profile_name: remove_profile_name.clone(),
            project_id: remove_project_id.clone(),
        });
    });
    let project_id = item.project_id.clone();
    let moved_project_id = project_id.clone();
    let move_profile_project =
        use_move_profile_project(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => toasts.success(format!("Moved \"{moved_project_id}\"")),
            Err(error) => toasts.error(error.to_string()),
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
                <span>{item.path.unwrap_or_else(|| "Project tab".to_string())}</span>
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
                                    aria_label=format!("Move {project_id} up")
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
                                    aria_label=format!("Move {project_id} down")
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
                                    aria_label=format!(
                                        "Remove {project_id} from {}",
                                        profile_name.as_str(),
                                    )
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
    let toasts = expect_context::<ToastContext>();
    let deleted_profile_name = profile_name.as_str().to_owned();
    let delete_profile =
        use_delete_profile(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                toasts.success(format!("Deleted \"{deleted_profile_name}\""));
                app_navigation.settings.profiles();
            }
            Err(error) => toasts.error(error.to_string()),
        });
    let profile_name_value = RwSignal::new(profile_name.clone());

    view! {
        <ConfirmationDialog>
            {
                let profile_name = profile_name.as_str().to_owned();
                // Each `ChildrenFn` boundary needs its own owned values.
                view! {
                    <ConfirmationDialogTrigger presentation=ConfirmationDialogTriggerPresentation::DangerAction>
                        "Delete profile"
                    </ConfirmationDialogTrigger>
                    <ConfirmationDialogContent
                        title=format!("Delete \"{profile_name}\"?")
                        description="Already-open terminal tabs stay open; the profile and its project list are removed."
                    >
                        <DialogActions>
                            <ConfirmationCancelButton>"Cancel"</ConfirmationCancelButton>
                            <Button
                                variant=ButtonVariant::Danger
                                loading=delete_profile.pending()
                                on_click=Callback::new(move |()| {
                                    delete_profile
                                        .dispatch_local(profile_name_value.get_untracked());
                                })
                            >
                                "Delete"
                            </Button>
                        </DialogActions>
                    </ConfirmationDialogContent>
                }
            }
        </ConfirmationDialog>
    }
}
