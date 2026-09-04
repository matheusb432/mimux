use leptos::prelude::*;
use leptos_forms_rs::{
    FieldMetadata, Form, FormHandle, ValidationErrors,
    core::types::{FieldType, FieldValue},
    use_field_error, use_form,
};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, list_files_error_message, use_i18n};
use mimux_models::{
    Project, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName, ProjectPath,
    ViewableFileExtensions,
};
use mimux_ui_contracts::test_ids;
use serde::{Deserialize, Serialize};

use crate::{
    entities::projects::{
        ProjectMetadata,
        api::{ProjectDirectory, list_project_directory},
    },
    shared::{
        grpc::report_request_error,
        ui::{
            button::{Button, ButtonType},
            checkbox::Checkbox,
            field_label::FieldLabel,
            folder_picker::{
                FolderPicker, FolderPickerDirectory, FolderPickerLabels, FolderPickerState,
            },
            list_item_text::ListItemText,
            text_input::{TextInput, TextInputSurface},
        },
    },
};

const PROJECT_ID_FIELD: &str = "project_id";
const DISPLAY_NAME_FIELD: &str = "display_name";
const DIRECTORY_FIELD: &str = "directory";
const MUX_SESSION_NAME_FIELD: &str = "mux_session_name";

const PROJECT_ID_INPUT_ID: &str = "project-form-id";
const DISPLAY_NAME_INPUT_ID: &str = "project-form-display-name";
const DIRECTORY_INPUT_ID: &str = "project-form-directory";
const MUX_SESSION_NAME_INPUT_ID: &str = "project-form-mux-session-name";
pub(super) const PROJECT_METADATA_FORM_ID: &str = "project-metadata-form";

const INVALID_PROJECT_ID: &str = "invalid_project_id";
const INVALID_DISPLAY_NAME: &str = "invalid_display_name";
const INVALID_DIRECTORY: &str = "invalid_directory";
const INVALID_MUX_SESSION_NAME: &str = "invalid_mux_session_name";

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct ProjectFormValues {
    project_id: String,
    display_name: String,
    directory: String,
    mux_session_name: String,
}

impl ProjectFormValues {
    fn from_project(project: &Project) -> Self {
        Self {
            project_id: project.id().to_string(),
            display_name: project.display_name().to_string(),
            directory: project.path().to_string(),
            mux_session_name: project.mux_session_name().to_string(),
        }
    }

    fn validated(
        &self,
        viewable_extensions: ViewableFileExtensions,
        file_ignore_mode: ProjectFileIgnoreMode,
    ) -> Result<ValidatedProjectForm, ValidationErrors> {
        let mut errors = ValidationErrors::new();
        let project_id = validate_field(
            &mut errors,
            PROJECT_ID_FIELD,
            INVALID_PROJECT_ID,
            ProjectId::try_new(self.project_id.clone()),
        );
        let display_name = validate_field(
            &mut errors,
            DISPLAY_NAME_FIELD,
            INVALID_DISPLAY_NAME,
            ProjectName::try_new(self.display_name.clone()),
        );
        let directory = validate_field(
            &mut errors,
            DIRECTORY_FIELD,
            INVALID_DIRECTORY,
            ProjectPath::try_new(self.directory.clone()),
        );
        let mux_session_name = validate_field(
            &mut errors,
            MUX_SESSION_NAME_FIELD,
            INVALID_MUX_SESSION_NAME,
            ProjectMuxSessionName::try_new(self.mux_session_name.clone()),
        );
        match (project_id, display_name, directory, mux_session_name) {
            (Some(project_id), Some(display_name), Some(directory), Some(mux_session_name)) => {
                Ok(ValidatedProjectForm {
                    project_id,
                    metadata: ProjectMetadata {
                        display_name,
                        directory,
                        mux_session_name,
                        viewable_extensions,
                        file_ignore_mode,
                    },
                })
            }
            _ => Err(errors),
        }
    }
}

fn validate_field<T, Error>(
    errors: &mut ValidationErrors,
    field_name: &str,
    error_code: &str,
    result: Result<T, Error>,
) -> Option<T> {
    if let Ok(value) = result {
        Some(value)
    } else {
        errors.add_field_error(field_name, error_code.to_owned());
        None
    }
}

impl Form for ProjectFormValues {
    fn field_metadata() -> Vec<FieldMetadata> {
        [
            (PROJECT_ID_FIELD, true),
            (DISPLAY_NAME_FIELD, true),
            (DIRECTORY_FIELD, true),
            (MUX_SESSION_NAME_FIELD, true),
        ]
        .into_iter()
        .map(|(name, is_required)| FieldMetadata {
            name: name.to_owned(),
            field_type: FieldType::Text,
            is_required,
            ..FieldMetadata::default()
        })
        .collect()
    }

    fn validate(&self) -> Result<(), ValidationErrors> {
        self.validated(
            ViewableFileExtensions::default(),
            ProjectFileIgnoreMode::default(),
        )
        .map(|_| ())
    }

    fn default_values() -> Self {
        Self::default()
    }

    fn get_field_value(&self, field_name: &str) -> FieldValue {
        match field_name {
            PROJECT_ID_FIELD => self.project_id.clone().into(),
            DISPLAY_NAME_FIELD => self.display_name.clone().into(),
            DIRECTORY_FIELD => self.directory.clone().into(),
            MUX_SESSION_NAME_FIELD => self.mux_session_name.clone().into(),
            _ => FieldValue::Null,
        }
    }

    fn set_field_value(&mut self, field_name: &str, value: FieldValue) {
        let FieldValue::String(value) = value else {
            return;
        };
        match field_name {
            PROJECT_ID_FIELD => self.project_id = value,
            DISPLAY_NAME_FIELD => self.display_name = value,
            DIRECTORY_FIELD => self.directory = value,
            MUX_SESSION_NAME_FIELD => self.mux_session_name = value,
            _ => {}
        }
    }
}

#[derive(Debug)]
pub(super) struct ValidatedProjectForm {
    pub(super) project_id: ProjectId,
    pub(super) metadata: ProjectMetadata,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum ProjectFormMode {
    Create,
    Update,
}

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the shared form keeps all project metadata bindings and their submission contract together"
)]
pub(super) fn ProjectForm(
    mode: ProjectFormMode,
    project: Option<Project>,
    pending: Signal<bool>,
    dirty: RwSignal<bool>,
    #[prop(into)] submit_label: String,
    on_submit: Callback<ValidatedProjectForm>,
) -> impl IntoView {
    let i18n = use_i18n();
    let viewable_extensions = StoredValue::new(
        project
            .as_ref()
            .map_or_else(ViewableFileExtensions::default, |project| {
                project.viewable_extensions().clone()
            }),
    );
    let initial_file_ignore_mode = project
        .as_ref()
        .map_or_else(ProjectFileIgnoreMode::default, Project::file_ignore_mode);
    let file_ignore_mode = RwSignal::new(initial_file_ignore_mode);
    let initial_values = project.map_or_else(ProjectFormValues::default, |project| {
        ProjectFormValues::from_project(&project)
    });
    let saved_values = StoredValue::new(initial_values.clone());
    let (form, _, _) = use_form(initial_values.clone());
    let project_id = RwSignal::new(initial_values.project_id);
    let display_name = RwSignal::new(initial_values.display_name);
    let directory = RwSignal::new(initial_values.directory);
    let mux_session_name = RwSignal::new(initial_values.mux_session_name);
    let submission_attempted = RwSignal::new(false);
    let locale = Signal::derive(move || i18n.get_locale());

    let project_id_error = visible_field_error(
        submission_attempted,
        use_field_error(&form, PROJECT_ID_FIELD),
        locale,
    );
    let display_name_error = visible_field_error(
        submission_attempted,
        use_field_error(&form, DISPLAY_NAME_FIELD),
        locale,
    );
    let directory_error = visible_field_error(
        submission_attempted,
        use_field_error(&form, DIRECTORY_FIELD),
        locale,
    );
    let mux_session_name_error = visible_field_error(
        submission_attempted,
        use_field_error(&form, MUX_SESSION_NAME_FIELD),
        locale,
    );
    let project_id_form = form.clone();
    let display_name_form = form.clone();
    let directory_form = form.clone();
    let mux_session_name_form = form.clone();
    let submit_form = form.clone();
    let submit = Callback::new(move |()| {
        submission_attempted.set(true);
        let Ok(values) = submit_form.submit() else {
            return;
        };
        let Ok(validated) = values.validated(
            viewable_extensions.get_value(),
            file_ignore_mode.get_untracked(),
        ) else {
            submit_form.mark_not_submitting();
            return;
        };
        submit_form.mark_not_submitting();
        on_submit.run(validated);
    });

    let grpc_client = expect_context::<MimuxClient>();
    let current_directory = RwSignal::new("/".to_owned());
    let directory_resource = LocalResource::new(move || {
        let grpc_client = grpc_client.clone();
        let path = current_directory.get();
        async move { list_project_directory(&grpc_client, path).await }
    });
    let picker_state = Signal::derive(move || match directory_resource.get() {
        None => FolderPickerState::Loading,
        Some(Ok(directory)) => FolderPickerState::Ready(folder_picker_directory(directory)),
        Some(Err(error)) => FolderPickerState::Error(report_request_error(
            "loading a project folder failed",
            locale.get(),
            &error,
            list_files_error_message,
        )),
    });
    let directory_form_for_picker = form.clone();

    Effect::new(move |_| {
        let initial_values = saved_values.get_value();
        dirty.set(
            project_id.get() != initial_values.project_id
                || display_name.get() != initial_values.display_name
                || directory.get() != initial_values.directory
                || mux_session_name.get() != initial_values.mux_session_name
                || file_ignore_mode.get() != initial_file_ignore_mode,
        );
    });

    view! {
        <form
            id=PROJECT_METADATA_FORM_ID
            novalidate
            on:submit=move |event| {
                event.prevent_default();
                submit.run(());
            }
        >
            <div class="flex flex-col gap-4 rounded-lg border border-line bg-surface p-4">
                <ProjectTextField
                    id=PROJECT_ID_INPUT_ID
                    name=PROJECT_ID_FIELD
                    label=t_string!(i18n, project_form.project_id)
                    hint=t_string!(i18n, project_form.project_id_hint)
                    placeholder=t_string!(i18n, project_form.project_id_placeholder)
                    value=project_id
                    error=project_id_error
                    disabled=Signal::derive(move || {
                        mode == ProjectFormMode::Update || pending.get()
                    })
                    required=true
                    on_input=Callback::new(move |value| {
                        set_form_field(&project_id_form, PROJECT_ID_FIELD, value);
                    })
                />
                <ProjectTextField
                    id=DISPLAY_NAME_INPUT_ID
                    name=DISPLAY_NAME_FIELD
                    label=t_string!(i18n, project_form.display_name)
                    placeholder=t_string!(i18n, project_form.display_name_placeholder)
                    value=display_name
                    error=display_name_error
                    disabled=pending
                    required=true
                    on_input=Callback::new(move |value| {
                        set_form_field(&display_name_form, DISPLAY_NAME_FIELD, value);
                    })
                />
                <div class="flex flex-col gap-1.5">
                    <FieldLabel
                        for_id=DIRECTORY_INPUT_ID
                        label=t_string!(i18n, project_form.directory)
                    />
                    <TextInput
                        id=DIRECTORY_INPUT_ID
                        name=DIRECTORY_FIELD
                        value=directory
                        surface=TextInputSurface::Raised
                        placeholder=t_string!(i18n, project_form.directory_placeholder)
                        aria_label=t_string!(i18n, project_form.directory)
                        error=directory_error
                        disabled=pending
                        required=true
                        on_input=Callback::new(move |value: String| {
                            directory.set(value.clone());
                            set_form_field(&directory_form, DIRECTORY_FIELD, value);
                        })
                    />
                    <FolderPicker
                        state=picker_state
                        labels=folder_picker_labels(i18n.get_locale())
                        trigger_test_id=test_ids::PROJECT_FOLDER_PICKER.value()
                        on_navigate=Callback::new(move |path| current_directory.set(path))
                        on_select=Callback::new(move |path: String| {
                            directory.set(path.clone());
                            set_form_field(&directory_form_for_picker, DIRECTORY_FIELD, path);
                        })
                    />
                </div>
                <ProjectTextField
                    id=MUX_SESSION_NAME_INPUT_ID
                    name=MUX_SESSION_NAME_FIELD
                    label=t_string!(i18n, project_form.mux_session_name)
                    hint=t_string!(i18n, project_form.mux_session_name_hint)
                    placeholder=t_string!(i18n, project_form.mux_session_name_placeholder)
                    value=mux_session_name
                    error=mux_session_name_error
                    disabled=pending
                    required=true
                    on_input=Callback::new(move |value| {
                        set_form_field(&mux_session_name_form, MUX_SESSION_NAME_FIELD, value);
                    })
                />
                <Checkbox
                    checked=Signal::derive(move || {
                        file_ignore_mode.get() == ProjectFileIgnoreMode::GitIgnore
                    })
                    disabled=pending
                    aria_label=t_string!(i18n, project_form.hide_git_ignored_files)
                    on_change=Callback::new(move |enabled| {
                        file_ignore_mode
                            .set(
                                if enabled {
                                    ProjectFileIgnoreMode::GitIgnore
                                } else {
                                    ProjectFileIgnoreMode::ShowAll
                                },
                            );
                    })
                >
                    <ListItemText>
                        <span>{t_string!(i18n, project_form.hide_git_ignored_files)}</span>
                        <span>{t_string!(i18n, project_form.hide_git_ignored_files_hint)}</span>
                    </ListItemText>
                </Checkbox>
            </div>

            {(mode == ProjectFormMode::Update)
                .then(|| {
                    view! {
                        <div
                            class="mt-3 rounded-lg border border-warning/40 bg-warning/10 px-3 py-2.5 text-xs leading-relaxed text-text"
                            role="note"
                        >
                            <span class="font-semibold">
                                {t_string!(i18n, project_form.update_warning_title)}
                            </span>
                            " "
                            {t_string!(i18n, project_form.update_warning)}
                        </div>
                    }
                })}

            {(mode == ProjectFormMode::Create)
                .then(|| {
                    view! {
                        <div class="mt-4 flex justify-end">
                            <Button button_type=ButtonType::Submit loading=pending>
                                {submit_label.clone()}
                            </Button>
                        </div>
                    }
                })}
        </form>
    }
}

#[component]
fn ProjectTextField(
    #[prop(into)] id: String,
    #[prop(into)] name: String,
    #[prop(into)] label: String,
    #[prop(optional, into)] hint: Option<String>,
    #[prop(into)] placeholder: String,
    value: RwSignal<String>,
    error: Signal<Option<String>>,
    disabled: Signal<bool>,
    #[prop(optional)] required: bool,
    on_input: Callback<String>,
) -> impl IntoView {
    let update_value = Callback::new(move |next_value: String| {
        value.set(next_value.clone());
        on_input.run(next_value);
    });

    view! {
        <div class="flex flex-col gap-1.5">
            {hint
                .map_or_else(
                    || view! { <FieldLabel for_id=id.clone() label=label.clone() /> }.into_any(),
                    |hint| {
                        view! { <FieldLabel for_id=id.clone() label=label.clone() hint=hint /> }
                            .into_any()
                    },
                )}
            <TextInput
                id
                name
                value
                surface=TextInputSurface::Raised
                placeholder
                aria_label=label
                error
                disabled
                required
                on_input=update_value
            />
        </div>
    }
}

fn set_form_field(form: &FormHandle<ProjectFormValues>, field_name: &str, value: String) {
    form.set_field_value(field_name, value.into());
    let _ = form.validate();
}

fn visible_field_error(
    submission_attempted: RwSignal<bool>,
    field_errors: Memo<Vec<String>>,
    locale: Signal<Locale>,
) -> Signal<Option<String>> {
    Signal::derive(move || {
        if !submission_attempted.get() {
            return None;
        }
        field_errors.with(|errors| {
            errors
                .first()
                .map(|error| validation_error_message(locale.get(), error))
        })
    })
}

fn validation_error_message(locale: Locale, error: &str) -> String {
    let message = match error {
        INVALID_PROJECT_ID => td_string!(locale, project_form.validation.project_id),
        INVALID_DISPLAY_NAME => td_string!(locale, project_form.validation.display_name),
        INVALID_DIRECTORY => td_string!(locale, project_form.validation.directory),
        INVALID_MUX_SESSION_NAME => td_string!(locale, project_form.validation.mux_session_name),
        _ => td_string!(locale, errors.client.invalid_response),
    };
    message.to_owned()
}

fn folder_picker_directory(directory: ProjectDirectory) -> FolderPickerDirectory {
    FolderPickerDirectory::new(
        directory.path,
        directory.parent,
        directory.child_directories,
    )
}

fn folder_picker_labels(locale: Locale) -> FolderPickerLabels {
    FolderPickerLabels {
        trigger: td_string!(locale, project_form.folder_picker.trigger).to_owned(),
        title: td_string!(locale, project_form.folder_picker.title).to_owned(),
        description: td_string!(locale, project_form.folder_picker.description).to_owned(),
        choose: td_string!(locale, project_form.folder_picker.choose).to_owned(),
        cancel: td_string!(locale, common.cancel).to_owned(),
        parent_directory: td_string!(locale, project_form.folder_picker.parent).to_owned(),
        folder: td_string!(locale, files.folder).to_owned(),
        empty: td_string!(locale, project_form.folder_picker.empty).to_owned(),
        loading: td_string!(locale, project_form.folder_picker.loading).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ViewableFileExtension;

    use super::*;

    #[test]
    fn form_adapter_reads_and_writes_every_control() {
        let mut form = ProjectFormValues::default_values();
        for (field, value) in [
            (PROJECT_ID_FIELD, " mux "),
            (DISPLAY_NAME_FIELD, " Mimux "),
            (DIRECTORY_FIELD, "/srv/mimux"),
            (MUX_SESSION_NAME_FIELD, "mimux-work"),
        ] {
            form.set_field_value(field, value.to_owned().into());
            assert_eq!(
                form.get_field_value(field),
                FieldValue::String(value.to_owned())
            );
        }
    }

    #[test]
    fn validation_uses_domain_newtypes_and_normalizes_values() {
        let form = ProjectFormValues {
            project_id: " mux ".to_owned(),
            display_name: " Mimux ".to_owned(),
            directory: "/srv/mimux".to_owned(),
            mux_session_name: "mimux-work".to_owned(),
        };
        let viewable_extensions = ViewableFileExtensions::try_new([".MD", "rs", "md"]).unwrap();

        let validated = form
            .validated(viewable_extensions, ProjectFileIgnoreMode::ShowAll)
            .unwrap();

        assert_eq!(validated.project_id.as_ref(), "MUX");
        assert_eq!(validated.metadata.display_name.as_ref(), "Mimux");
        assert_eq!(validated.metadata.directory.to_string(), "/srv/mimux");
        assert_eq!(validated.metadata.mux_session_name.as_ref(), "mimux-work");
        assert_eq!(
            validated
                .metadata
                .viewable_extensions
                .as_slice()
                .iter()
                .map(ViewableFileExtension::as_str)
                .collect::<Vec<_>>(),
            ["md", "rs"]
        );
        assert_eq!(
            validated.metadata.file_ignore_mode,
            ProjectFileIgnoreMode::ShowAll
        );
    }

    #[test]
    fn validation_assigns_each_failure_to_its_field() {
        let errors = ProjectFormValues::default()
            .validated(
                ViewableFileExtensions::default(),
                ProjectFileIgnoreMode::default(),
            )
            .unwrap_err();

        for field in [
            PROJECT_ID_FIELD,
            DISPLAY_NAME_FIELD,
            DIRECTORY_FIELD,
            MUX_SESSION_NAME_FIELD,
        ] {
            assert!(errors.has_field_error(field), "missing error for {field}");
        }
    }
}
