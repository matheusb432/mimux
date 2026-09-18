use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{
    delete_profile_error_message, set_active_profile_error_message,
    set_profile_file_filter_error_message, use_i18n,
};
use mimux_models::{Profile, ProfileFileFilter, ProfileId, ProfileName};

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
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
        },
        unsaved_changes::use_unsaved_changes,
    },
    views::profiles::api::{
        delete_profile::use_delete_profile,
        query::use_get_active_profile,
        set_active_profile::use_set_active_profile,
        set_profile_file_filter::{SetProfileFileFilter, use_set_profile_file_filter},
    },
};

#[derive(Clone, Copy)]
pub(super) struct ProfileDetailsEditorState {
    profile_id: ProfileId,
    saved: RwSignal<Option<ProfileFileFilter>>,
    draft: RwSignal<Option<ProfileFileFilter>>,
    save: Action<SetProfileFileFilter, ()>,
}

impl ProfileDetailsEditorState {
    pub(super) fn new(profile_id: ProfileId) -> Self {
        let saved = RwSignal::new(None);
        let draft = RwSignal::new(None);
        let i18n = use_i18n();
        let toasts = expect_context::<ToastContext>();
        let save = use_set_profile_file_filter(move |result| match result {
            Ok(()) => {
                if let Some(value) = draft.try_get_untracked() {
                    saved.try_set(value);
                }
                toasts.success(t_string!(i18n, profile_detail.details_saved));
            }
            Err(error) => toasts.error(report_request_error(
                "saving profile file visibility failed",
                i18n.get_locale_untracked(),
                &error,
                set_profile_file_filter_error_message,
            )),
        });
        let state = Self {
            profile_id,
            saved,
            draft,
            save,
        };
        use_unsaved_changes(move || state.dirty());
        state
    }

    pub(super) fn reconcile(self, profile: &Profile) {
        if !untrack(move || self.dirty()) {
            self.draft.set(Some(profile.file_filter()));
        }
        self.saved.set(Some(profile.file_filter()));
    }

    pub(super) fn discard(self) {
        self.draft.set(self.saved.get_untracked());
    }

    fn dirty(self) -> bool {
        self.draft.get() != self.saved.get()
    }
}

#[component]
pub(super) fn ProfileDetailsSave(state: ProfileDetailsEditorState) -> impl IntoView {
    let i18n = use_i18n();
    let disabled = Signal::derive(move || !state.dirty() || state.save.pending().get());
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
                if let Some(file_filter) = state.draft.get_untracked() {
                    state
                        .save
                        .dispatch_local(SetProfileFileFilter {
                            profile_id: state.profile_id,
                            file_filter,
                        });
                }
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
    view! {
        <div class="flex items-center justify-between gap-3 mb-4">
            <Eyebrow>{t_string!(i18n, profile_detail.profile_eyebrow)}</Eyebrow>
            <Show when=move || state.dirty()>
                <Badge tone=BadgeTone::Accent>
                    {t_string!(i18n, profile_detail.projects_unsaved)}
                </Badge>
            </Show>
        </div>
        <div class="ui-form-panel">
            <Checkbox
                checked=Signal::derive(move || {
                    state.draft.get() == Some(ProfileFileFilter::AllFiles)
                })
                aria_label=filter_label
                disabled=state.save.pending()
                on_change=Callback::new(move |all| {
                    state
                        .draft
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
        <div class="mt-6">
            <Eyebrow>{t_string!(i18n, project_detail.danger_zone)}</Eyebrow>
            <div class="ui-danger-zone">
                <p class="text-xs text-dim mb-3">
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
        <div class="mt-6 flex flex-wrap items-center justify-between gap-3">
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
