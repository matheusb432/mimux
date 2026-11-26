use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use mimux_models::{
    ProjectPath,
    project::upload_directory::{
        ProjectUploadDirectory, ProjectUploadDirectoryError, ProjectUploadDirectoryKind,
    },
};

use crate::shared::ui::{
    field_label::FieldLabel,
    folder_picker::FolderPicker,
    select::{Select, SelectOption},
    text_input::{TextInput, TextInputSurface},
};

#[component]
#[expect(
    clippy::needless_pass_by_value,
    reason = "Leptos components own their props"
)]
pub(super) fn UploadDirectoryField(
    initial: ProjectUploadDirectory,
    value: RwSignal<Result<ProjectUploadDirectory, ProjectUploadDirectoryError>>,
    project_directory: RwSignal<String>,
    disabled: Signal<bool>,
    submission_attempted: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let kind = RwSignal::new(initial.kind());
    let relative = RwSignal::new(if initial.kind() == ProjectUploadDirectoryKind::Relative {
        initial.as_str().to_owned()
    } else {
        ProjectUploadDirectory::default().as_str().to_owned()
    });
    let absolute = RwSignal::new(if initial.kind() == ProjectUploadDirectoryKind::Absolute {
        initial.as_str().to_owned()
    } else {
        String::new()
    });
    let path = Signal::derive(move || match kind.get() {
        ProjectUploadDirectoryKind::Relative => relative.get(),
        ProjectUploadDirectoryKind::Absolute => absolute.get(),
    });
    let update = Callback::new(move |()| {
        value.set(ProjectUploadDirectory::try_new(
            kind.get_untracked(),
            path.get_untracked(),
        ));
    });
    let error = Signal::derive(move || {
        (submission_attempted.get() && value.get().is_err())
            .then(|| t_string!(i18n, project_form.upload_directory_invalid).to_owned())
    });
    view! {
        <fieldset class="project-upload-directory-field" disabled=move || disabled.get()>
            <FieldLabel
                for_id="project-upload-kind"
                label=t_string!(i18n, project_form.upload_directory)
            />
            <Select
                id="project-upload-kind"
                options=Signal::derive(move || {
                    vec![
                        SelectOption::new(
                            "relative",
                            t_string!(i18n, project_form.upload_relative),
                            false,
                        ),
                        SelectOption::new(
                            "absolute",
                            t_string!(i18n, project_form.upload_absolute),
                            false,
                        ),
                    ]
                })
                selected_value=Signal::derive(move || kind.get().as_str().to_owned())
                aria_label=t_string!(i18n, project_form.upload_directory)
                disabled
                on_change=Callback::new(move |raw: String| {
                    if let Ok(selected) = ProjectUploadDirectoryKind::try_from(raw.as_str()) {
                        kind.set(selected);
                        update.run(());
                    }
                })
            />
            <FieldLabel
                for_id="project-upload-path"
                label=t_string!(i18n, project_form.upload_path)
            />
            <TextInput
                id="project-upload-path"
                placeholder=t_string!(i18n, project_form.upload_path)
                value=path
                surface=TextInputSurface::Raised
                aria_label=t_string!(i18n, project_form.upload_path)
                required=true
                disabled
                error
                on_input=Callback::new(move |path: String| {
                    match kind.get_untracked() {
                        ProjectUploadDirectoryKind::Relative => relative.set(path),
                        ProjectUploadDirectoryKind::Absolute => absolute.set(path),
                    }
                    update.run(());
                })
            />
            <p class="project-upload-directory-path">
                {move || {
                    value
                        .get()
                        .ok()
                        .and_then(|destination| {
                            ProjectPath::try_new(project_directory.get().into())
                                .ok()
                                .map(|project| {
                                    destination.resolve(&project).to_string_lossy().into_owned()
                                })
                        })
                }}
            </p>
            <Show when=move || kind.get() == ProjectUploadDirectoryKind::Absolute>
                <AbsoluteUploadFolderPicker absolute update />
            </Show>
        </fieldset>
    }
}

#[component]
fn AbsoluteUploadFolderPicker(absolute: RwSignal<String>, update: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let listing = super::folder_listing::FolderListing::new("loading an upload folder failed");
    view! {
        <FolderPicker
            state=listing.state.into()
            labels=super::folder_picker_labels(i18n.get_locale())
            trigger_test_id="project-upload-folder-picker"
            on_open=Callback::new(move |()| {
                listing.show(ProjectPath::try_new(absolute.get_untracked().into()).ok());
            })
            on_navigate=Callback::new(move |path: String| {
                listing.show(ProjectPath::try_new(path.into()).ok());
            })
            on_select=Callback::new(move |path: String| {
                absolute.set(path);
                update.run(());
            })
        />
    }
}
