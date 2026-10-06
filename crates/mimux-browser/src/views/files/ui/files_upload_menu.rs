use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{Project, UploadDirectoryPath};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::ui::{
        disclosure::use_disclosure_with_initial,
        icon_dropdown::{IconDropdown, IconDropdownPresentation},
        lucide_icon::LucideIcon,
        settings_row::SettingsRow,
    },
    views::{
        files::{
            files_route::{FilesDirectory, FilesRoute, FilesRouteContext},
            upload_file::{
                UploadDestination, UploadFileAction, UploadFileControl,
                constraints::use_upload_file_constraints,
            },
        },
        projects::api::query::use_list_projects,
    },
};

#[derive(Clone, Copy)]
enum UploadTarget {
    CurrentDirectory,
    Project,
}

#[component]
pub(super) fn FilesUploadMenu(current_directory: Signal<Option<String>>) -> impl IntoView {
    let i18n = use_i18n();
    let navigation = expect_context::<FilesRouteContext>();
    let projects = use_list_projects();
    let project = Memo::new(move |_| {
        let FilesRoute::Directory(directory) = navigation.current.get()? else {
            return None;
        };
        let (project_id, _) = directory.project()?;
        projects
            .get()?
            .ok()?
            .into_iter()
            .find(|project| project.id() == project_id && project.is_active())
    });
    let project_directory = Signal::derive(move || {
        let project = project.get()?;
        let path = UploadDirectoryPath::try_new(project.upload_directory().resolve(project.path()))
            .ok()?;
        Some(UploadDestination::Project {
            project_id: project.id().clone(),
            path,
        })
    });
    let current_destination = Signal::derive(move || {
        UploadDirectoryPath::try_new(current_directory.get()?.into())
            .ok()
            .map(UploadDestination::Directory)
    });
    let target = RwSignal::new(UploadTarget::CurrentDirectory);
    let destination = Signal::derive(move || match target.get() {
        UploadTarget::CurrentDirectory => current_destination.get(),
        UploadTarget::Project => project_directory.get(),
    });
    let control = UploadFileControl::new(test_ids::FILES_UPLOAD_BUTTON.value());
    let constraints = use_upload_file_constraints();
    let loading = Signal::derive(move || constraints.get().is_none());
    let disclosure = use_disclosure_with_initial(false);
    let upload = Callback::new(move |target_value| {
        target.set(target_value);
        disclosure.close_and_focus_trigger();
        control.open();
    });
    let project_path = Signal::derive(move || {
        project.get().map_or_else(
            || t_string!(i18n, files.upload_project_unavailable).to_owned(),
            |project| project.upload_directory().as_str().to_owned(),
        )
    });
    view! {
        <IconDropdown
            icon=icondata::LuUpload
            presentation=IconDropdownPresentation::Menu
            aria_label=t_string!(i18n, files.upload)
            trigger_test_id=test_ids::FILES_UPLOAD_BUTTON.value()
            disclosure
        >
            <div class="files-upload-menu" data-testid="files-upload-menu">
                <UploadMenuAction
                    label=t_string!(i18n, files.upload_to_uploads)
                    detail=project_path
                    icon=icondata::LuFolderUp
                    disabled=Signal::derive(move || {
                        loading.get() || project_directory.get().is_none()
                    })
                    on_click=Callback::new(move |()| upload.run(UploadTarget::Project))
                />
                <UploadMenuAction
                    label=t_string!(i18n, files.upload_to_current)
                    detail=Signal::derive(move || current_directory.get().unwrap_or_default())
                    icon=icondata::LuUpload
                    disabled=Signal::derive(move || {
                        loading.get() || current_destination.get().is_none()
                    })
                    on_click=Callback::new(move |()| upload.run(UploadTarget::CurrentDirectory))
                />
                <UploadMenuAction
                    label=t_string!(i18n, files.open_uploads)
                    icon=icondata::LuFolderOpen
                    disabled=Signal::derive(move || project.get().is_none())
                    on_click=Callback::new(move |()| {
                        let Some(directory) = project
                            .get_untracked()
                            .as_ref()
                            .and_then(uploads_directory) else {
                            return;
                        };
                        disclosure.close_and_focus_trigger();
                        navigation.navigate.run(FilesRoute::Directory(directory));
                    })
                />
            </div>
        </IconDropdown>
        <UploadFileAction directory=destination constraints control />
    }
}

fn uploads_directory(project: &Project) -> Option<FilesDirectory> {
    let path = project
        .upload_directory()
        .resolve(project.path())
        .to_string_lossy()
        .into_owned();
    FilesDirectory::try_uploads(path.clone(), (project.id().clone(), path)).ok()
}

#[component]
fn UploadMenuAction(
    #[prop(into)] label: Signal<String>,
    #[prop(optional, into)] detail: Signal<String>,
    icon: icondata::Icon,
    disabled: Signal<bool>,
    on_click: Callback<()>,
) -> impl IntoView {
    view! {
        <SettingsRow disabled on_click aria_label=Signal::derive(move || Some(label.get()))>
            <span class="files-upload-menu-icon" aria-hidden="true">
                <LucideIcon icon size=22 />
            </span>
            <span class="files-upload-menu-content">
                <span class="files-upload-menu-label">{move || label.get()}</span>
                <Show when=move || !detail.get().is_empty()>
                    <span class="files-upload-menu-detail">{move || detail.get()}</span>
                </Show>
            </span>
        </SettingsRow>
    }
}
