use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{
    delete_profile_error_message, rename_profile_error_message, set_active_profile_error_message,
    set_profile_file_filter_error_message, use_i18n,
};
use mimux_models::{
    Profile, ProfileFileFilter, ProfileId, ProfileName, profiles::update::ObservedChange,
};
use mimux_ui_contracts::test_ids;

use crate::{
    app::application_navigation::use_app_navigation,
    shared::{
        grpc::report_request_error,
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            button::{Button, ButtonVariant},
            checkbox::Checkbox,
            dialog::{
                ConfirmationDialog, ConfirmationDialogContent, ConfirmationDialogTrigger,
                ConfirmationDialogTriggerPresentation, DialogActions,
            },
            eyebrow::Eyebrow,
            field_label::FieldLabel,
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            text_input::{TextInput, TextInputSurface},
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::profiles::{
        api::{
            delete_profile::use_delete_profile,
            query::{ProfilesResource, use_get_active_profile, use_list_profiles},
            save_profile_details::{
                ProfileDetailChange, SaveProfileDetails, use_save_profile_details,
            },
            set_active_profile::use_set_active_profile,
        },
        profile_name_input::{
            ProfileNameInputError, profile_name_input_error, validate_profile_name,
        },
    },
};

const PROFILE_NAME_INPUT_ID: &str = "profile-details-name";

/// Each field keeps its own draft, so a change another client saves reaches the fields left
/// unedited here.
#[derive(Clone, Copy)]
pub(super) struct ProfileDetailsEditorState {
    profile_id: ProfileId,
    profiles: ProfilesResource,
    name_saved: RwSignal<Option<ProfileName>>,
    name_draft: RwSignal<String>,
    file_filter_saved: RwSignal<Option<ProfileFileFilter>>,
    file_filter_draft: RwSignal<Option<ProfileFileFilter>>,
    save: Action<SaveProfileDetails, ()>,
}

impl ProfileDetailsEditorState {
    pub(super) fn new(profile_id: ProfileId) -> Self {
        let name_saved = RwSignal::new(None);
        let file_filter_saved = RwSignal::new(None);
        let i18n = use_i18n();
        let toasts = expect_context::<ToastContext>();
        let save = use_save_profile_details(move |result| {
            for change in &result.saved {
                mark_saved(change, name_saved, file_filter_saved);
            }
            let locale = i18n.get_locale_untracked();
            match &result.failed {
                None => toasts.success(td_string!(locale, profile_detail.details_saved)),
                Some((ProfileDetailChange::Name(_), error)) => toasts.error(report_request_error(
                    "renaming a profile failed",
                    locale,
                    error,
                    rename_profile_error_message,
                )),
                Some((ProfileDetailChange::FileFilter(_), error)) => {
                    toasts.error(report_request_error(
                        "saving profile file visibility failed",
                        locale,
                        error,
                        set_profile_file_filter_error_message,
                    ));
                }
            }
        });
        let state = Self {
            profile_id,
            profiles: use_list_profiles(),
            name_saved,
            name_draft: RwSignal::new(String::new()),
            file_filter_saved,
            file_filter_draft: RwSignal::new(None),
            save,
        };
        use_unsaved_changes(move || state.dirty());
        state
    }

    pub(super) fn reconcile(self, profile: &Profile) {
        if !untrack(move || self.name_dirty()) {
            self.name_draft.set(profile.name().to_string());
        }
        self.name_saved.set(Some(profile.name().clone()));
        if !untrack(move || self.file_filter_dirty()) {
            self.file_filter_draft.set(Some(profile.file_filter()));
        }
        self.file_filter_saved.set(Some(profile.file_filter()));
    }

    pub(super) fn discard(self) {
        self.name_draft.set(self.name_saved.with_untracked(|name| {
            name.as_ref()
                .map_or_else(String::new, |name| name.as_str().to_owned())
        }));
        self.file_filter_draft
            .set(self.file_filter_saved.get_untracked());
    }

    fn name_dirty(self) -> bool {
        self.name_saved.with(|saved| {
            self.name_draft.with(|draft| {
                saved
                    .as_ref()
                    .is_some_and(|saved| saved.as_str() != draft.trim())
            })
        })
    }

    fn file_filter_dirty(self) -> bool {
        self.file_filter_draft.get() != self.file_filter_saved.get()
    }

    fn dirty(self) -> bool {
        self.name_dirty() || self.file_filter_dirty()
    }

    fn name_validation(self) -> Result<ProfileName, ProfileNameInputError> {
        let others: Vec<_> = self
            .profiles
            .get()
            .and_then(Result::ok)
            .unwrap_or_default()
            .into_iter()
            .filter(|profile| profile.id() != self.profile_id)
            .collect();
        self.name_draft
            .with(|draft| validate_profile_name(&others, draft))
    }

    /// The edited fields to save, or none while an edited name is unusable.
    fn changes(self) -> Vec<ProfileDetailChange> {
        let mut changes = Vec::new();
        if self.name_dirty() {
            let (Some(observed), Ok(replacement)) = (self.name_saved.get(), self.name_validation())
            else {
                return Vec::new();
            };
            changes.push(ProfileDetailChange::Name(ObservedChange {
                observed,
                replacement,
            }));
        }
        if self.file_filter_dirty()
            && let Some(file_filter) = self.file_filter_draft.get()
        {
            changes.push(ProfileDetailChange::FileFilter(file_filter));
        }
        changes
    }
}

/// The page may be gone by the time a save answers.
fn mark_saved(
    change: &ProfileDetailChange,
    name_saved: RwSignal<Option<ProfileName>>,
    file_filter_saved: RwSignal<Option<ProfileFileFilter>>,
) {
    match change {
        ProfileDetailChange::Name(name) => {
            name_saved.try_set(Some(name.replacement.clone()));
        }
        ProfileDetailChange::FileFilter(file_filter) => {
            file_filter_saved.try_set(Some(*file_filter));
        }
    }
}

#[component]
pub(super) fn ProfileDetailsSave(state: ProfileDetailsEditorState) -> impl IntoView {
    let i18n = use_i18n();
    let disabled = Signal::derive(move || state.changes().is_empty() || state.save.pending().get());
    view! {
        <IconButton
            variant=IconButtonVariant::Primary
            aria_label=t_string!(i18n, common.save)
            disabled
            aria_busy=state.save.pending()
            on_click=Callback::new(move |()| {
                if disabled.get_untracked() {
                    return;
                }
                state
                    .save
                    .dispatch_local(SaveProfileDetails {
                        profile_id: state.profile_id,
                        changes: untrack(move || state.changes()),
                    });
            })
        >
            <LucideIcon icon=icondata::LuSave size=18 />
        </IconButton>
    }
}

#[component]
pub(super) fn ProfileDetailsEditor(
    profile_id: ProfileId,
    profile_name: ProfileName,
    state: ProfileDetailsEditorState,
    on_deleted: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let filter_label = td_string!(
        i18n.get_locale(),
        profile_detail.show_all_files_for,
        profile_name = profile_name.as_str()
    );
    let name_error = Signal::derive(move || {
        if !state.name_dirty() {
            return None;
        }
        state
            .name_validation()
            .err()
            .map(|error| profile_name_input_error(i18n.get_locale(), &error))
    });
    view! {
        <div class="profile-details-heading">
            <Eyebrow>{t_string!(i18n, profile_detail.profile_eyebrow)}</Eyebrow>
            <Show when=move || state.dirty()>
                <Badge tone=BadgeTone::Accent>
                    {t_string!(i18n, profile_detail.projects_unsaved)}
                </Badge>
            </Show>
        </div>
        <div class="ui-form-panel">
            <div class="profile-details-name">
                <FieldLabel
                    for_id=PROFILE_NAME_INPUT_ID
                    label=t_string!(i18n, profile_create.name)
                />
                <TextInput
                    id=PROFILE_NAME_INPUT_ID
                    name="name"
                    value=state.name_draft
                    surface=TextInputSurface::Raised
                    required=true
                    error=name_error
                    on_input=Callback::new(move |value| state.name_draft.set(value))
                    test_id=test_ids::PROFILE_DETAILS_NAME_INPUT.value()
                    placeholder=t_string!(i18n, profile_create.name_placeholder)
                    aria_label=t_string!(i18n, profile_create.name_aria_label)
                    disabled=state.save.pending()
                />
            </div>
            <Checkbox
                checked=Signal::derive(move || {
                    state.file_filter_draft.get() == Some(ProfileFileFilter::AllFiles)
                })
                aria_label=filter_label
                disabled=state.save.pending()
                on_change=Callback::new(move |all| {
                    state
                        .file_filter_draft
                        .set(
                            Some(
                                if all {
                                    ProfileFileFilter::AllFiles
                                } else {
                                    ProfileFileFilter::ProfileProjects
                                },
                            ),
                        );
                })
            >
                <ListItemText>
                    <span>{t_string!(i18n, profile_detail.all_files)}</span>
                    <span>{t_string!(i18n, profile_detail.all_files_hint)}</span>
                </ListItemText>
            </Checkbox>
        </div>
        <ProfileActivation profile_id profile_name=profile_name.clone() />
        <div class="profile-details-danger">
            <Eyebrow>{t_string!(i18n, project_detail.danger_zone)}</Eyebrow>
            <div class="ui-danger-zone">
                <p class="profile-details-danger-hint">
                    {t_string!(i18n, profile_detail.delete_description)}
                </p>
                <DeleteProfileDialog profile_id profile_name on_deleted />
            </div>
        </div>
    }
}

#[component]
fn ProfileActivation(profile_id: ProfileId, profile_name: ProfileName) -> impl IntoView {
    let i18n = use_i18n();
    let toasts = expect_context::<ToastContext>();
    let active_profile = use_get_active_profile();
    let active = Signal::derive(move || {
        active_profile.with(|result| {
            result
                .as_ref()
                .and_then(|result| result.as_ref().ok())
                .and_then(Option::as_ref)
                .is_some_and(|profile| profile.id() == profile_id)
        })
    });
    let activate = use_set_active_profile(move |result| {
        if let Err(error) = result {
            toasts.error(report_request_error(
                "setting the active profile failed",
                i18n.get_locale_untracked(),
                &error,
                set_active_profile_error_message,
            ));
        }
    });
    let activate_label = td_string!(
        i18n.get_locale(),
        profile_detail.set_active,
        profile_name = profile_name.as_str()
    );
    view! {
        <div class="profile-details-footer">
            <ListItemText>
                <span>{t_string!(i18n, profile_detail.active_profile)}</span>
                <span>
                    {move || {
                        if active.get() {
                            t_string!(i18n, profile_detail.active_hint)
                        } else {
                            t_string!(i18n, profile_detail.inactive_hint)
                        }
                    }}
                </span>
            </ListItemText>
            <Button
                variant=ButtonVariant::Secondary
                disabled=Signal::derive(move || active.get() || activate.pending().get())
                loading=activate.pending()
                aria_label=activate_label
                on_click=Callback::new(move |()| {
                    activate.dispatch_local(profile_id);
                })
            >
                {t_string!(i18n, profile_detail.activate)}
            </Button>
        </div>
    }
}

/// Confirms removal of a profile and all of its saved projects.
#[component]
fn DeleteProfileDialog(
    profile_id: ProfileId,
    profile_name: ProfileName,
    on_deleted: Callback<()>,
) -> impl IntoView {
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
            on_deleted.run(());
            app_navigation.terminal.picker();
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
                        close_label=t_string!(i18n, common.close)
                        close_disabled=delete_profile.pending()
                        title=td_string!(
                            i18n.get_locale(),
                               profile_detail.delete_title,
                               profile_name = profile_name.as_str()
                        )
                        description=t_string!(i18n, profile_detail.delete_description)
                    >
                        <DialogActions slot:actions>
                            <IconButton
                                variant=IconButtonVariant::Primary
                                aria_label_signal=Signal::derive(move || {
                                    t_string!(i18n, common.delete)
                                })
                                tone=IconButtonTone::Danger
                                aria_busy=delete_profile.pending()
                                on_click=Callback::new(move |()| {
                                    delete_profile.dispatch_local(profile_id_value);
                                })
                            >
                                <LucideIcon icon=icondata::LuTrash2 size=24 />
                            </IconButton>
                        </DialogActions>
                    </ConfirmationDialogContent>
                }
            }
        </ConfirmationDialog>
    }
}
