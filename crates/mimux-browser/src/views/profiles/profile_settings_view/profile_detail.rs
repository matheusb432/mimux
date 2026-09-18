mod details;
mod project_draft;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use leptos_router::hooks::use_params_map;
use mimux_i18n::{list_profiles_error_message, update_profile_error_message, use_i18n};
use mimux_models::{Profile, ProfileId, ProfileName, ProjectId, ProjectMoveDirection};
use mimux_wire::pb::ErrorReason;

use self::{
    details::{ProfileDetailsEditor, ProfileDetailsEditorState, ProfileDetailsSave},
    project_draft::{ProfileProjectsDraft, ProfileProjectsDraftError},
};
use super::profile_appearance_editor::{
    ProfileAppearanceEditor, ProfileAppearanceEditorState, ProfileAppearanceSave,
};
use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            app_bar::{RoutedAppBarConfig, RoutedAppBarController},
            badge::{Badge, BadgeTone},
            card::{Card, CardPresentation},
            eyebrow::Eyebrow,
            icon_button::{IconButton, IconButtonVariant},
            list_item_text::{ListItemText, ListItemTextPresentation},
            lucide_icon::LucideIcon,
            reorderable_list_item::{
                ReorderableListItem, ReorderableListItemContent, ReorderableListItemControls,
                ReorderableListPlacement,
            },
            screen_body::{ScreenBody, ScreenBodyPresentation},
            status_state::{StatusState, StatusStateVariant},
            tab_rail::{
                TabRail, TabRailItem, TabRailItemTrigger, TabRailLabel, TabRailPresentation,
            },
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::{
        profiles::{
            api::{
                query::use_get_profile,
                update_profile::{UpdateProfile, use_update_profile},
            },
            profile_projects::AddProjectDialog,
        },
        projects::{api::query::use_list_projects, project_appearance::ProjectAppearanceMark},
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum ProfileEditorTab {
    Details,
    Projects,
    Appearance,
}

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

    fn discard(self) {
        self.draft.set(self.saved.get_untracked());
    }

    fn commit(self) {
        if let Some(draft) = self.draft.try_get_untracked() {
            self.saved.try_set(draft);
        }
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
    let app_navigation = use_app_navigation();
    let params = use_params_map();
    let profile_id = params.with(|params| {
        params
            .get("profile_id")
            .and_then(|value| value.parse::<i64>().ok())
            .and_then(|value| ProfileId::try_new(value).ok())
    });
    RoutedAppBarController::expect().configure(RoutedAppBarConfig::new(
        t_string!(i18n, profile_overview.title),
        t_string!(i18n, profile_detail.back_to_profiles),
        Callback::new(move |()| app_navigation.settings.profiles()),
    ));

    match profile_id {
        Some(profile_id) => view! { <ProfileDetail profile_id /> }.into_any(),
        None => view! {
            <StatusState
                message=t_string!(i18n, profile_detail.not_found)
                variant=StatusStateVariant::Error
            />
        }
        .into_any(),
    }
}

#[component]
fn ProfileDetail(profile_id: ProfileId) -> impl IntoView {
    let i18n = use_i18n();
    let profile_resource = use_get_profile(profile_id);
    let active_tab = RwSignal::new(ProfileEditorTab::Details);
    let details_state = ProfileDetailsEditorState::new(profile_id);
    let appearance_state = ProfileAppearanceEditorState::new(profile_id);
    let projects_state = ProfileProjectsEditorState {
        draft: RwSignal::new(None),
        saved: RwSignal::new(None),
    };
    use_unsaved_changes(move || projects_state.dirty());
    Effect::new(move |_| {
        let Some(Ok(profile)) = profile_resource.get() else {
            return;
        };
        projects_state.reconcile(&profile);
        details_state.reconcile(&profile);
        appearance_state.reconcile(&profile);
    });
    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message=t_string!(i18n, profile_overview.loading)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match profile_resource.get() {
                None => ().into_any(),
                Some(Err(error)) if error.has_api_reason(ErrorReason::ProfileNotFound) => {
                    view! {
                        <StatusState
                            message=t_string!(i18n, profile_detail.not_found)
                            variant=StatusStateVariant::Error
                        />
                    }
                        .into_any()
                }
                Some(Err(error)) => {
                    view! {
                        <StatusState
                            message=report_request_error(
                                "loading profile detail failed",
                                i18n.get_locale(),
                                &error,
                                list_profiles_error_message,
                            )
                            variant=StatusStateVariant::Error
                        />
                    }
                        .into_any()
                }
                Some(Ok(profile)) => {
                    view! {
                        <ProfileDetailContent
                            profile
                            active_tab
                            details_state
                            projects_state
                            appearance_state
                        />
                    }
                        .into_any()
                }
            }}
        </Transition>
    }
}

#[component]
fn ProfileDetailContent(
    profile: Profile,
    active_tab: RwSignal<ProfileEditorTab>,
    details_state: ProfileDetailsEditorState,
    projects_state: ProfileProjectsEditorState,
    appearance_state: ProfileAppearanceEditorState,
) -> impl IntoView {
    let navigation = use_app_navigation();
    let i18n = use_i18n();
    let profile_id = profile.id();
    let profile_name = profile.name().clone();
    let toasts = expect_context::<ToastContext>();
    let saved_name = profile_name.to_string();
    let update = use_update_profile(move |result| match result {
        Ok(()) => {
            projects_state.commit();
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                profile_detail.projects_saved,
                profile_name = saved_name.as_str()
            ));
        }
        Err(error) => toasts.error(report_request_error(
            "saving profile projects failed",
            i18n.get_locale_untracked(),
            &error,
            update_profile_error_message,
        )),
    });
    let save_projects_disabled =
        Signal::derive(move || !projects_state.dirty() || update.pending().get());
    let save_projects = Callback::new(move |()| {
        if save_projects_disabled.get_untracked() {
            return;
        }
        if let Some(command) = projects_state.update(profile_id) {
            update.dispatch_local(command);
        }
    });
    let action = ViewFn::from(move || match active_tab.get() {
        ProfileEditorTab::Details => {
            view! { <ProfileDetailsSave state=details_state /> }.into_any()
        }
        ProfileEditorTab::Projects => view! {
            <IconButton
                variant=IconButtonVariant::Primary
                aria_label=t_string!(i18n, profile_detail.save_projects)
                disabled=save_projects_disabled
                aria_busy=update.pending()
                on_click=save_projects
            >
                <LucideIcon icon=icondata::LuSave size=18 />
            </IconButton>
        }
        .into_any(),
        ProfileEditorTab::Appearance => {
            view! { <ProfileAppearanceSave profile_id state=appearance_state /> }.into_any()
        }
    });
    RoutedAppBarController::expect().configure(
        RoutedAppBarConfig::new(
            profile_name.to_string(),
            t_string!(i18n, profile_detail.back_to_profiles),
            Callback::new(move |()| navigation.settings.profiles()),
        )
        .with_action(action),
    );
    view! {
        <TabRail
            presentation=TabRailPresentation::Embedded
            aria_label=t_string!(i18n, profile_detail.editor_tabs)
        >
            <ProfileEditorTabItem
                tab=ProfileEditorTab::Details
                active_tab
                label=t_string!(i18n, project_detail.details_tab).to_owned()
            />
            <ProfileEditorTabItem
                tab=ProfileEditorTab::Projects
                active_tab
                label=t_string!(i18n, profile_detail.projects_tab).to_owned()
            />
            <ProfileEditorTabItem
                tab=ProfileEditorTab::Appearance
                active_tab
                label=t_string!(i18n, project_detail.appearance_tab).to_owned()
            />
        </TabRail>
        <ScreenBody presentation=ScreenBodyPresentation::Settings>
            <div class:hidden=move || active_tab.get() != ProfileEditorTab::Details>
                <ProfileDetailsEditor
                    profile_id
                    profile_name=profile_name.clone()
                    state=details_state
                    on_deleted=Callback::new(move |()| {
                        details_state.discard();
                        projects_state.discard();
                        appearance_state.discard();
                    })
                />
            </div>
            <div class:hidden=move || active_tab.get() != ProfileEditorTab::Projects>
                <ProfileProjectsEditor
                    profile_name
                    state=projects_state
                    pending=update.pending().into()
                />
            </div>
            <div class:hidden=move || active_tab.get() != ProfileEditorTab::Appearance>
                <ProfileAppearanceEditor profile_id state=appearance_state />
            </div>
        </ScreenBody>
    }
}

#[component]
fn ProfileEditorTabItem(
    tab: ProfileEditorTab,
    active_tab: RwSignal<ProfileEditorTab>,
    label: String,
) -> impl IntoView {
    let active = Signal::derive(move || active_tab.get() == tab);
    view! {
        <TabRailItem active available=true>
            <TabRailItemTrigger
                active
                available=true
                aria_label=label.clone()
                on_click=Callback::new(move |()| active_tab.set(tab))
            >
                <TabRailLabel>{label}</TabRailLabel>
            </TabRailItemTrigger>
        </TabRailItem>
    }
}

#[component]
fn ProfileProjectsEditor(
    profile_name: ProfileName,
    state: ProfileProjectsEditorState,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let catalog = use_list_projects();
    let project_ids = Signal::derive(move || state.project_ids());
    let row_name = StoredValue::new(profile_name.clone());
    view! {
        <div class="flex items-center justify-between gap-3 mb-4">
            <Eyebrow>{t_string!(i18n, profile_detail.projects_eyebrow)}</Eyebrow>
            <Show when=move || state.dirty()>
                <Badge tone=BadgeTone::Accent>
                    {t_string!(i18n, profile_detail.projects_unsaved)}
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
                        let path_id = project_id.clone();
                        let path = Signal::derive(move || {
                            catalog
                                .with(|result| {
                                    result
                                        .as_ref()?
                                        .as_ref()
                                        .ok()?
                                        .iter()
                                        .find(|project| project.id() == &path_id)
                                        .map(|project| project.path().to_string())
                                })
                        });
                        view! {
                            <ProfileProjectRow
                                state
                                profile_name=row_name.get_value()
                                project_id
                                path
                                pending
                            />
                        }
                    }
                />
            </Card>
        </Show>
        <fieldset disabled=move || pending.get() class="min-w-0 mt-4">
            <AddProjectDialog
                profile_name
                profile_project_ids=project_ids
                projects_resource=catalog
                on_add=Callback::new(move |ids| {
                    let _ = state.add(ids);
                })
            />
        </fieldset>
    }
}

#[component]
fn ProfileProjectRow(
    state: ProfileProjectsEditorState,
    profile_name: ProfileName,
    project_id: ProjectId,
    path: Signal<Option<String>>,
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
            <ReorderableListItemControls
                placement=order_controls.placement
                on_move_up=order_controls.move_up
                on_move_down=order_controls.move_down
                on_remove
                move_up_label
                move_down_label
                remove_label
                move_pending=pending
                remove_pending=pending
            />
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
