//! Shared profile-project draft, catalog editor, and persisted dialog.

mod project_draft;
mod project_editor;
mod project_gesture;
mod project_row;
mod use_project_gesture;

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{update_profile_error_message, use_i18n};
use mimux_models::{Profile, ProfileId, ProjectId};

use self::project_draft::{PROFILE_PROJECTS_MAX, ProfileProjectsDraft, ProfileProjectsDraftError};
pub(crate) use self::project_editor::{ProfileProjectsEditor, ProfileProjectsEditorPresentation};
use crate::{
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            button::{Button, ButtonVariant},
            dialog::{DialogActions, DialogModal, DialogModalSize, use_dialog_control},
            icon_button::{IconButton, IconButtonVariant},
            lucide_icon::LucideIcon,
        },
    },
    views::profiles::{
        api::update_profile::{UpdateProfile, use_update_profile},
        profile_appearance::ProfileAppearanceMark,
    },
};

#[derive(Clone, Copy)]
pub(crate) struct ProfileProjectsEditorState {
    draft: RwSignal<Option<ProfileProjectsDraft>>,
    saved: RwSignal<Option<ProfileProjectsDraft>>,
    reset_revision: RwSignal<u64>,
}

impl ProfileProjectsEditorState {
    pub(crate) fn new() -> Self {
        Self {
            draft: RwSignal::new(None),
            saved: RwSignal::new(None),
            reset_revision: RwSignal::new(0),
        }
    }

    fn from_profile(profile: &Profile) -> Self {
        let projects = ProfileProjectsDraft::from_profile(profile);
        Self {
            draft: RwSignal::new(Some(projects.clone())),
            saved: RwSignal::new(Some(projects)),
            reset_revision: RwSignal::new(0),
        }
    }

    pub(crate) fn reconcile(self, profile: &Profile) {
        let projects = ProfileProjectsDraft::from_profile(profile);
        if !self.dirty_untracked() {
            self.draft.set(Some(projects.clone()));
            self.advance_reset_revision();
        }
        self.saved.set(Some(projects));
    }

    pub(crate) fn dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }

    fn dirty_untracked(self) -> bool {
        self.draft.get_untracked() != self.saved.get_untracked()
    }

    pub(super) fn project_ids(self) -> Vec<ProjectId> {
        self.draft.with(|draft| {
            draft
                .as_ref()
                .map_or_else(Vec::new, |draft| draft.project_ids().to_vec())
        })
    }

    pub(super) fn project_position(self, project_id: &ProjectId) -> Option<usize> {
        self.draft.with(|draft| {
            draft
                .as_ref()?
                .project_ids()
                .iter()
                .position(|candidate| candidate == project_id)
        })
    }

    pub(super) fn can_add(self) -> bool {
        self.draft.with(|draft| {
            draft
                .as_ref()
                .is_some_and(|draft| draft.project_ids().len() < PROFILE_PROJECTS_MAX)
        })
    }

    pub(super) fn add(self, project_id: ProjectId) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.add(project_id))
    }

    pub(super) fn remove(self, project_id: &ProjectId) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.remove(project_id))
    }

    pub(super) fn move_to_start(
        self,
        project_id: &ProjectId,
    ) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.move_to_start(project_id))
    }

    pub(super) fn move_to_end(
        self,
        project_id: &ProjectId,
    ) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.move_to_end(project_id))
    }

    pub(super) fn move_to(
        self,
        project_id: &ProjectId,
        destination: usize,
    ) -> Result<(), ProfileProjectsDraftError> {
        self.mutate(|draft| draft.move_to(project_id, destination))
    }

    pub(crate) fn update(self, profile_id: ProfileId) -> Option<UpdateProfile> {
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

    pub(crate) fn discard(self) {
        self.draft.set(self.saved.get_untracked());
        self.advance_reset_revision();
    }

    pub(crate) fn commit(self) {
        if let Some(draft) = self.draft.try_get_untracked() {
            self.saved.try_set(draft);
        }
    }

    pub(super) fn reset_revision(self) -> u64 {
        self.reset_revision.get()
    }

    fn advance_reset_revision(self) {
        self.reset_revision
            .update(|revision| *revision = revision.wrapping_add(1));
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
#[expect(
    clippy::needless_pass_by_value,
    reason = "Leptos component props own the profile for the dialog lifetime"
)]
pub(crate) fn ManageProfileProjectsDialogContent(profile: Profile) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = crate::app::application_navigation::use_app_navigation();
    let dialog = use_dialog_control();
    let toasts = expect_context::<ToastContext>();
    let profile_id = profile.id();
    let profile_name = profile.name().clone();
    let profile_name_label = profile_name.to_string();
    let title = td_string!(
        i18n.get_locale(),
        profile_projects.title,
        profile_name = profile_name.as_str()
    );
    let profile_name = StoredValue::new(profile_name);
    let appearance = profile.appearance();
    let state = ProfileProjectsEditorState::from_profile(&profile);
    let update = use_update_profile(move |result| match result {
        Ok(()) => {
            state.commit();
            toasts.success(td_string!(
                i18n.get_locale_untracked(),
                profile_detail.projects_saved,
                profile_name = profile_name_label.as_str()
            ));
            dialog.close();
        }
        Err(error) => toasts.error(report_request_error(
            "saving profile projects failed",
            i18n.get_locale_untracked(),
            &error,
            update_profile_error_message,
        )),
    });
    let save_disabled = Signal::derive(move || !state.dirty() || update.pending().get());
    let save = Callback::new(move |()| {
        if save_disabled.get_untracked() {
            return;
        }
        if let Some(command) = state.update(profile_id) {
            update.dispatch_local(command);
        }
    });

    view! {
        <DialogModal
            title
            description=""
            title_icon=Some(
                ViewFn::from(move || {
                    view! { <ProfileAppearanceMark appearance /> }
                }),
            )
            size=DialogModalSize::Expanded
            close_label=t_string!(i18n, common.close)
            close_disabled=update.pending()
            on_close=Callback::new(move |()| state.discard())
        >
            <ProfileProjectsEditor
                profile_name=profile_name.get_value()
                state
                pending=update.pending().into()
                presentation=ProfileProjectsEditorPresentation::Dialog
            />
            <DialogActions slot:actions>
                <Button
                    variant=ButtonVariant::Ghost
                    disabled=Signal::derive(move || state.dirty() || update.pending().get())
                    on_click=Callback::new(move |()| navigation.settings.projects())
                >
                    {t_string!(i18n, project_overview.title)}
                </Button>
                <span class="profile-projects-save-label">
                    {move || {
                        if state.dirty() {
                            t_string!(i18n, profile_detail.projects_unsaved).to_owned()
                        } else {
                            t_string!(i18n, profile_projects.no_changes).to_owned()
                        }
                    }}
                </span>
                <IconButton
                    variant=IconButtonVariant::Primary
                    aria_label=t_string!(i18n, profile_detail.save_projects)
                    disabled=save_disabled
                    aria_busy=update.pending()
                    on_click=save
                >
                    <LucideIcon icon=icondata::LuSave size=22 />
                </IconButton>
            </DialogActions>
        </DialogModal>
    }
}
