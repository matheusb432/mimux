use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{ProjectUpdateWarning, ProjectUpdateWarnings};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::{
        dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
        icon_button::{IconButton, IconButtonVariant},
        lucide_icon::LucideIcon,
    },
    views::projects::ProjectMetadata,
};

#[derive(Clone, Debug, Eq, PartialEq)]
struct ProjectUpdateWarningCopy {
    title: String,
    message: String,
}

fn warning_copy(
    locale: Locale,
    warning: ProjectUpdateWarning,
    current: &ProjectMetadata,
    updated: &ProjectMetadata,
) -> ProjectUpdateWarningCopy {
    match warning {
        ProjectUpdateWarning::MuxSessionRenamed => {
            let current = current.mux_session_name.to_string();
            let updated = updated.mux_session_name.to_string();
            ProjectUpdateWarningCopy {
                title: td_string!(
                    locale,
                    project_update_warnings.mux_session_renamed_title,
                    current = current.as_str()
                ),
                message: td_string!(
                    locale,
                    project_update_warnings.mux_session_renamed,
                    current = current.as_str(),
                    updated = updated.as_str()
                ),
            }
        }
        ProjectUpdateWarning::DirectoryRenamed => {
            let current = current.directory.to_string();
            let updated = updated.directory.to_string();
            ProjectUpdateWarningCopy {
                title: td_string!(locale, project_update_warnings.directory_renamed_title)
                    .to_owned(),
                message: td_string!(
                    locale,
                    project_update_warnings.directory_renamed,
                    current = current.as_str(),
                    updated = updated.as_str()
                ),
            }
        }
    }
}

#[component]
pub(super) fn ProjectUpdateConfirmation(
    open: RwSignal<bool>,
    current: ProjectMetadata,
    updated: Signal<Option<ProjectMetadata>>,
    warnings: Signal<ProjectUpdateWarnings>,
    pending: Signal<bool>,
    on_confirm: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let current = StoredValue::new(current);
    let entries = Signal::derive(move || {
        let Some(updated) = updated.get() else {
            return Vec::new();
        };
        let locale = i18n.get_locale();
        current.with_value(|current| {
            warnings
                .get()
                .as_slice()
                .iter()
                .map(|warning| warning_copy(locale, *warning, current, &updated))
                .collect::<Vec<_>>()
        })
    });

    view! {
        <ConfirmationDialog open trigger_test_id=test_ids::PROJECT_SAVE.value()>
            <ConfirmationDialogContent
                close_label=t_string!(i18n, common.close)
                close_disabled=pending
                title=t_string!(i18n, project_detail.confirm_update_title)
                description=t_string!(i18n, project_detail.confirm_update_description)
            >
                <ul class="project-update-warnings">
                    {move || {
                        entries
                            .get()
                            .into_iter()
                            .map(|entry| {
                                view! {
                                    <li class="project-update-warning">
                                        <span class="project-update-warning-title">
                                            {entry.title}
                                        </span>
                                        " "
                                        {entry.message}
                                    </li>
                                }
                            })
                            .collect_view()
                    }}
                </ul>
                <DialogActions slot:actions>
                    <IconButton
                        variant=IconButtonVariant::Primary
                        aria_label=t_string!(i18n, project_detail.confirm_update)
                        disabled=pending
                        aria_busy=pending
                        on_click=on_confirm
                    >
                        <LucideIcon icon=icondata::LuSave size=24 />
                    </IconButton>
                </DialogActions>
            </ConfirmationDialogContent>
        </ConfirmationDialog>
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::{
        Project, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath, ProjectStatus,
    };

    use super::*;

    fn current() -> ProjectMetadata {
        ProjectMetadata::from(&Project::new(
            ProjectId::try_new("MUX".to_owned()).unwrap(),
            ProjectName::try_new("Mimux".to_owned()).unwrap(),
            ProjectMuxSessionName::try_new("mimux".to_owned()).unwrap(),
            ProjectPath::try_new("/srv/mimux".into()).unwrap(),
            None,
            ProjectStatus::Active,
        ))
    }

    #[test]
    fn session_rename_copy_names_both_sessions() {
        let updated = ProjectMetadata {
            mux_session_name: ProjectMuxSessionName::try_new("mimux-phone".to_owned()).unwrap(),
            ..current()
        };

        let copy = warning_copy(
            Locale::en,
            ProjectUpdateWarning::MuxSessionRenamed,
            &current(),
            &updated,
        );

        assert_eq!(copy.title, "Session \"mimux\" will not be renamed.");
        assert!(
            copy.message.contains("\"mimux\" keeps running"),
            "{}",
            copy.message
        );
        assert!(
            copy.message.ends_with("use \"mimux-phone\"."),
            "{}",
            copy.message
        );
    }

    #[test]
    fn directory_change_copy_names_both_directories_in_portuguese() {
        let updated = ProjectMetadata {
            directory: ProjectPath::try_new("/srv/mimux-phone".into()).unwrap(),
            ..current()
        };

        let copy = warning_copy(
            Locale::pt_BR,
            ProjectUpdateWarning::DirectoryRenamed,
            &current(),
            &updated,
        );

        assert_eq!(copy.title, "As sessões existentes mantêm seu diretório.");
        assert!(copy.message.contains("\"/srv/mimux\""), "{}", copy.message);
        assert!(
            copy.message.ends_with("\"/srv/mimux-phone\"."),
            "{}",
            copy.message
        );
    }
}
