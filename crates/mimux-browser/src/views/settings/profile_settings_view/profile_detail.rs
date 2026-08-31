mod project_draft;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{
    delete_profile_error_message, list_profiles_error_message, set_active_profile_error_message,
    set_profile_file_filter_error_message, update_profile_error_message, use_i18n,
};
use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, ProjectId, ProjectMoveDirection,
};
use mimux_ui_contracts::test_ids;
use mimux_wire::v1::ErrorReason;

use self::project_draft::{ProfileProjectsDraft, ProfileProjectsDraftError};
use crate::{
    app::application_navigation::use_app_navigation,
    entities::{
        profiles::{
            add_project_dialog::AddProjectDialog,
            api::{
                delete_profile::use_delete_profile,
                query::{use_get_active_profile, use_get_profile},
                set_active_profile::use_set_active_profile,
                set_profile_file_filter::{SetProfileFileFilter, use_set_profile_file_filter},
                update_profile::{UpdateProfile, use_update_profile},
            },
            project_appearance::ProjectAppearanceMark,
        },
        projects::api::query::use_list_projects,
    },
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::AppBar,
            badge::{Badge, BadgeTone},
            button::{Button, ButtonSize, ButtonVariant},
            card::{Card, CardPresentation},
            dialog::{
                ConfirmationCancelButton, ConfirmationDialog, ConfirmationDialogContent,
                ConfirmationDialogTrigger, ConfirmationDialogTriggerPresentation, DialogActions,
            },
            eyebrow::Eyebrow,
            icon_button::{IconButton, IconButtonTone},
            icon_tile::{IconTile, IconTileSize},
            link_row::LinkRow,
            list_item_text::{ListItemText, ListItemTextPresentation},
            lucide_icon::LucideIcon,
            radio_indicator::RadioIndicator,
            reorderable_list_item::{
                ReorderableListItem, ReorderableListItemContent, ReorderableListItemControls,
                ReorderableListPlacement,
            },
            screen::Screen,
            screen_body::{ScreenBody, ScreenBodyPresentation},
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
        },
    },
};

#[derive(Clone, Copy)]
struct ProfileProjectsEditorState {
    draft: RwSignal<Option<ProfileProjectsDraft>>,
    saved: RwSignal<Option<ProfileProjectsDraft>>,
}

impl ProfileProjectsEditorState {
    fn reconcile(self, profile: &Profile) {
        let projects = ProfileProjectsDraft::from_profile(profile);
        if !self.dirty_untracked() {
            self.draft.set(Some(projects.clone()));
        }
        self.saved.set(Some(projects));
    }

    fn dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }

    fn dirty_untracked(self) -> bool {
        self.draft.get_untracked() != self.saved.get_untracked()
    }

    fn project_ids(self) -> Vec<ProjectId> {
        self.draft.with(|draft| {
            draft
                .as_ref()
                .map_or_else(Vec::new, |draft| draft.project_ids().to_vec())
        })
    }

    fn add(self, project_ids: Vec<ProjectId>) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.add(project_ids))
    }

    fn remove(self, project_id: &ProjectId) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.remove(project_id))
    }

    fn move_project(
        self,
        project_id: &ProjectId,
        direction: ProjectMoveDirection,
    ) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.move_project(project_id, direction))
    }

    fn update(self, profile_id: ProfileId) -> Option<UpdateProfile> {
        let project_ids = self
            .draft
            .with_untracked(|draft| draft.as_ref().map(|draft| draft.project_ids().to_vec()));
        let project_ids_observed = self
            .saved
            .with_untracked(|saved| saved.as_ref().map(|saved| saved.project_ids().to_vec()));
        match (project_ids, project_ids_observed) {
            (Some(project_ids), Some(project_ids_observed))
                if project_ids != project_ids_observed =>
            {
                Some(UpdateProfile {
                    profile_id,
                    project_ids,
                    project_ids_observed,
                })
            }
            _ => None,
        }
    }

    fn commit(self) {
        self.saved.set(self.draft.get_untracked());
    }

    fn discard(self) {
        self.draft.set(self.saved.get_untracked());
    }

    fn mutate(
        self,
        change: impl FnOnce(&mut ProfileProjectsDraft) -> Result<(), ProfileProjectsDraftError>,
    ) -> Result<(), ProfileProjectsDraftError> {
        let mut result = Err(ProfileProjectsDraftError::NotLoaded);
        self.draft.update(|draft| {
            result = draft
                .as_mut()
                .map_or(Err(ProfileProjectsDraftError::NotLoaded), change);
        });
        result
    }
}

#[component]
pub(crate) fn ProfileDetailView() -> impl IntoView {
    let i18n = use_i18n();
    let params = use_params_map();
    let profile_id = params.with(|params| {
        params
            .get("profile_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| ProfileId::try_new(value).ok())
    });

    match profile_id {
        Some(profile_id) => view! { <ProfileDetail profile_id /> }.into_any(),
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

#[component]
fn ProfileDetail(profile_id: ProfileId) -> impl IntoView {
    let i18n = use_i18n();
    let profile_resource = use_get_profile(profile_id);
    let editing = RwSignal::new(false);
    let projects_state = ProfileProjectsEditorState {
        draft: RwSignal::new(None),
        saved: RwSignal::new(None),
    };
    Effect::new(move |_| {
        let Some(Ok(profile)) = profile_resource.get() else {
            return;
        };
        projects_state.reconcile(&profile);
    });
    view! {
        <Transition fallback=move || {
            view! {
                <Screen>
                    <StatusState
                        message=t_string!(i18n, profile_overview.loading)
                        variant=StatusStateVariant::Loading
                    />
                </Screen>
            }
        }>
            {move || match profile_resource.get() {
                None => ().into_any(),
                Some(Err(error)) if error.has_api_reason(ErrorReason::ProfileNotFound) => {
                    view! {
                        <Screen>
                            <StatusState
                                message=t_string!(i18n, profile_detail.not_found)
                                variant=StatusStateVariant::Error
                            />
                        </Screen>
                    }
                        .into_any()
                }
                Some(Err(error)) => {
                    view! {
                        <Screen>
                            <StatusState
                                message=report_request_error(
                                    "loading profile detail failed",
                                    i18n.get_locale(),
                                    &error,
                                    list_profiles_error_message,
                                )
                                variant=StatusStateVariant::Error
                            />
                        </Screen>
                    }
                        .into_any()
                }
                Some(Ok(profile)) => {
                    view! { <ProfileDetailContent profile editing projects_state /> }.into_any()
                }
            }}
        </Transition>
    }
}

#[component]
fn ProfileDetailContent(
    profile: Profile,
    editing: RwSignal<bool>,
    projects_state: ProfileProjectsEditorState,
) -> impl IntoView {
    let app_navigation = use_app_navigation();
    let i18n = use_i18n();
    let profile_id = profile.id();
    let profile_name = profile.name().clone();
    let profile_resource = use_get_profile(profile_id);
    let active_profile_resource = use_get_active_profile();
    let catalog = use_list_projects();
    let project_ids = Signal::derive(move || projects_state.project_ids());
    let is_active = Signal::derive(move || {
        active_profile_resource.with(|profile_result| {
            profile_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(Option::as_ref)
                .is_some_and(|profile| profile.id() == profile_id)
        })
    });
    let all_files_selected = Signal::derive(move || {
        profile_resource.with(|profile_result| {
            profile_result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .is_some_and(|profile| profile.file_filter() == ProfileFileFilter::AllFiles)
        })
    });
    let toasts = expect_context::<ToastContext>();
    let active_profile_name_success = profile_name.as_str().to_owned();
    let set_active_profile = use_set_active_profile(move |result| match result {
        Ok(()) => toasts.success(td_string!(
            i18n.get_locale_untracked(),
            profile_detail.switched_to,
            profile_name = active_profile_name_success.as_str()
        )),
        Err(error) => {
            toasts.error(report_request_error(
                "setting the active profile failed",
                i18n.get_locale_untracked(),
                &error,
                set_active_profile_error_message,
            ));
        }
    });
    let file_filter_profile_name_success = profile_name.as_str().to_owned();
    let set_profile_file_filter = use_set_profile_file_filter(move |result| match result {
        Ok(()) => toasts.success(td_string!(
            i18n.get_locale_untracked(),
            profile_detail.file_filter_updated,
            profile_name = file_filter_profile_name_success.as_str()
        )),
        Err(error) => {
            toasts.error(report_request_error(
                "updating the profile file filter failed",
                i18n.get_locale_untracked(),
                &error,
                set_profile_file_filter_error_message,
            ));
        }
    });
    let file_filter_pending = set_profile_file_filter.pending();
    let projects_profile_name_success = profile_name.as_str().to_owned();
    let update_profile = use_update_profile(move |result| match result {
        Ok(()) => {
            projects_state.commit();
            editing.set(false);
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                profile_detail.projects_saved,
                profile_name = projects_profile_name_success.as_str()
            ));
        }
        Err(error) => {
            toasts.error(report_request_error(
                "saving profile projects failed",
                i18n.get_locale_untracked(),
                &error,
                update_profile_error_message,
            ));
        }
    });
    let save_profile_id = profile_id;
    let save_projects = Callback::new(move |()| {
        if let Some(command) = projects_state.update(save_profile_id) {
            update_profile.dispatch_local(command);
        }
    });
    let save_projects_disabled =
        Signal::derive(move || !projects_state.dirty() || update_profile.pending().get());
    let projects_update_pending = update_profile.pending();
    let active_profile_id = profile_id;
    let file_filter_profile_id = profile_id;
    let row_profile_name = StoredValue::new(profile_name.clone());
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
    let command_palette_profile_id = profile_id;
    let keybar_profile_id = profile_id;
    let add_projects = Callback::new(move |project_ids| {
        let _ = projects_state.add(project_ids);
    });

    view! {
        <Screen>
            <AppBar
                title=profile_name.as_str().to_owned()
                on_back=Callback::new(move |()| app_navigation.settings.profiles())
                back_label=t_string!(i18n, profile_detail.back_to_profiles)
            >
                {move || {
                    if editing.get() {
                        view! {
                            <Button
                                variant=ButtonVariant::Ghost
                                size=ButtonSize::Compact
                                disabled=projects_update_pending
                                on_click=Callback::new(move |()| {
                                    projects_state.discard();
                                    editing.set(false);
                                })
                            >
                                {t_string!(i18n, common.cancel)}
                            </Button>
                            <Button
                                size=ButtonSize::Compact
                                disabled=save_projects_disabled
                                loading=projects_update_pending
                                on_click=save_projects
                            >
                                {t_string!(i18n, profile_detail.save_projects)}
                            </Button>
                        }
                            .into_any()
                    } else {
                        view! {
                            <IconButton
                                tone=IconButtonTone::Accent
                                aria_label=t_string!(i18n, common.edit)
                                on_click=Callback::new(move |()| editing.set(true))
                            >
                                <LucideIcon icon=icondata::LuPencil size=18 />
                            </IconButton>
                        }
                            .into_any()
                    }
                }}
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
                            set_active_profile.dispatch_local(active_profile_id);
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
                        aria_busy=file_filter_pending
                        disabled=file_filter_pending
                        on_click=Callback::new(move |()| {
                            let file_filter = if all_files_selected.get_untracked() {
                                ProfileFileFilter::ProfileProjects
                            } else {
                                ProfileFileFilter::AllFiles
                            };
                            set_profile_file_filter
                                .dispatch_local(SetProfileFileFilter {
                                    profile_id: file_filter_profile_id,
                                    file_filter,
                                });
                        })
                    >
                        <IconTile size=IconTileSize::Compact>
                            <LucideIcon icon=icondata::LuFolderOpen size=18 />
                        </IconTile>
                        <ListItemText>
                            <span>{t_string!(i18n, profile_detail.all_files)}</span>
                            <span>{t_string!(i18n, profile_detail.all_files_hint)}</span>
                        </ListItemText>
                        <RadioIndicator active=all_files_selected />
                    </SettingsRow>
                </Card>

                <Eyebrow>{move || t_string!(i18n, profile_detail.command_palette_eyebrow)}</Eyebrow>
                <Card>
                    <LinkRow
                        label=t_string!(i18n, profile_detail.command_palette)
                        hint=t_string!(i18n, profile_detail.command_palette_hint)
                        test_id=test_ids::PROFILE_COMMAND_PALETTE_ROW.value()
                        on_click=Callback::new(move |()| {
                            app_navigation
                                .settings
                                .profile_command_palette(command_palette_profile_id);
                        })
                    />
                    <LinkRow
                        label=t_string!(i18n, profile_detail.keybar)
                        hint=t_string!(i18n, profile_detail.keybar_hint)
                        test_id=test_ids::PROFILE_KEYBAR_ROW.value()
                        on_click=Callback::new(move |()| {
                            app_navigation.settings.profile_keybar(keybar_profile_id);
                        })
                    />
                </Card>

                <div class="flex items-center justify-between gap-3">
                    <Eyebrow>{move || t_string!(i18n, profile_detail.projects_eyebrow)}</Eyebrow>
                    <Show when=move || projects_state.dirty()>
                        <Badge tone=BadgeTone::Accent>
                            {move || t_string!(i18n, profile_detail.projects_unsaved)}
                        </Badge>
                    </Show>
                </div>
                <Show
                    when=move || !project_ids.with(Vec::is_empty)
                    fallback=move || {
                        view! {
                            <StatusState
                                message=t_string!(i18n, profile_detail.no_projects)
                                variant=StatusStateVariant::Empty
                            />
                        }
                    }
                >
                    <Card
                        presentation=CardPresentation::List
                        role="list"
                        aria_label=t_string!(i18n, profile_detail.projects_eyebrow)
                    >
                        <For
                            each=move || project_ids.get()
                            key=ProjectId::clone
                            children=move |project_id| {
                                let path_project_id = project_id.clone();
                                let path = Signal::derive(move || {
                                    catalog
                                        .with(|projects_result| {
                                            projects_result
                                                .as_ref()?
                                                .as_ref()
                                                .ok()?
                                                .iter()
                                                .find(|project| project.id() == &path_project_id)
                                                .map(|project| project.path().to_string())
                                        })
                                });
                                view! {
                                    <ProfileProjectRow
                                        state=projects_state
                                        profile_name=row_profile_name.get_value()
                                        project_id
                                        path
                                        editing=editing.into()
                                        pending=projects_update_pending.into()
                                    />
                                }
                            }
                        />
                    </Card>
                </Show>
                {move || {
                    (editing.get() && !projects_update_pending.get())
                        .then(|| {
                            view! {
                                <div class="mt-3 flex items-center gap-2">
                                    <AddProjectDialog
                                        profile_name=edit_profile_name.clone()
                                        profile_project_ids=project_ids
                                        projects_resource=catalog
                                        on_add=add_projects
                                    />
                                    <DeleteProfileDialog
                                        profile_id
                                        profile_name=edit_profile_name.clone()
                                    />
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
    state: ProfileProjectsEditorState,
    profile_name: ProfileName,
    project_id: ProjectId,
    path: Signal<Option<String>>,
    editing: Signal<bool>,
    pending: Signal<bool>,
) -> impl IntoView {
    let catalog = use_list_projects();
    let i18n = use_i18n();
    let appearance_project_id = project_id.clone();
    let appearance = Signal::derive(move || {
        catalog.with(|projects_result| {
            projects_result
                .as_ref()?
                .as_ref()
                .ok()?
                .iter()
                .find(|project| project.id() == &appearance_project_id)
                .map(|project| project.appearance().clone())
        })
    });
    let remove_project_id = project_id.clone();
    let on_remove = Callback::new(move |()| {
        let _ = state.remove(&remove_project_id);
    });
    let order_controls = profile_project_order_controls(state, project_id.clone());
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
        <ReorderableListItem placement=order_controls.placement>
            <ReorderableListItemContent>
                {move || {
                    appearance
                        .get()
                        .map(|appearance| {
                            view! { <ProjectAppearanceMark appearance=appearance size=20 /> }
                                .into_any()
                        })
                }} <ListItemText presentation=ListItemTextPresentation::MonospaceDetail>
                    <span>{project_id.to_string()}</span>
                    <span>
                        {move || {
                            path.get()
                                .unwrap_or_else(|| {
                                    t_string!(i18n, profile_detail.project_tab).to_owned()
                                })
                        }}
                    </span>
                </ListItemText>
            </ReorderableListItemContent>
            {move || {
                editing
                    .get()
                    .then(|| {
                        view! {
                            <ReorderableListItemControls
                                placement=order_controls.placement
                                on_move_up=order_controls.move_up
                                on_move_down=order_controls.move_down
                                on_remove
                                move_up_label=move_up_label.clone()
                                move_down_label=move_down_label.clone()
                                remove_label=remove_label.clone()
                                move_pending=pending
                                remove_pending=pending
                            />
                        }
                    })
            }}
        </ReorderableListItem>
    }
}

#[derive(Clone, Copy)]
struct ProfileProjectOrderControls {
    placement: Signal<Option<ReorderableListPlacement>>,
    move_up: Callback<()>,
    move_down: Callback<()>,
}

fn profile_project_order_controls(
    state: ProfileProjectsEditorState,
    project_id: ProjectId,
) -> ProfileProjectOrderControls {
    let placement_project_id = project_id.clone();
    let placement = Signal::derive(move || {
        let project_ids = state.project_ids();
        let index = project_ids
            .iter()
            .position(|project_id| project_id == &placement_project_id)?;
        ReorderableListPlacement::try_new(index, project_ids.len())
    });
    let move_direction = Callback::new(move |direction| {
        let _ = state.move_project(&project_id, direction);
    });

    ProfileProjectOrderControls {
        placement,
        move_up: Callback::new(move |()| move_direction.run(ProjectMoveDirection::Up)),
        move_down: Callback::new(move |()| move_direction.run(ProjectMoveDirection::Down)),
    }
}

/// Confirms removal of a profile and all of its saved projects.
#[component]
fn DeleteProfileDialog(profile_id: ProfileId, profile_name: ProfileName) -> impl IntoView {
    let app_navigation = use_app_navigation();
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let deleted_profile_name = profile_name.as_str().to_owned();
    let delete_profile = use_delete_profile(move |result| match result {
        Ok(()) => {
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                profile_detail.deleted_profile,
                profile_name = deleted_profile_name.as_str()
            ));
            app_navigation.settings.profiles();
        }
        Err(error) => {
            toasts.error(report_request_error(
                "deleting a profile failed",
                i18n.get_locale_untracked(),
                &error,
                delete_profile_error_message,
            ));
        }
    });
    let profile_id_value = profile_id;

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
                                    delete_profile.dispatch_local(profile_id_value);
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
