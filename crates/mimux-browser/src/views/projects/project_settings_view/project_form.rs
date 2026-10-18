mod quick_read_field;
mod upload_directory_field;

use leptos::{html, prelude::*};
use leptos_forms_rs::{
    FieldMetadata, Form, FormHandle, ValidationErrors,
    core::types::{FieldType, FieldValue},
    use_field_error, use_form,
};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::{Locale, list_files_error_message, use_i18n};
use mimux_models::{
    Project, ProjectChanges, ProjectFileIgnoreMode, ProjectId, ProjectMuxSessionName, ProjectName,
    ProjectPath, ProjectPushNotifications, ViewableFileExtensions,
    project::upload_directory::ProjectUploadDirectory,
};
use mimux_ui_contracts::test_ids;
use serde::{Deserialize, Serialize};
use upload_directory_field::UploadDirectoryField;

use crate::{
    shared::{
        grpc::report_request_error,
        ui::{
            button::ButtonType,
            checkbox::Checkbox,
            field_label::FieldLabel,
            folder_picker::{
                FolderPicker, FolderPickerDirectory, FolderPickerLabels, FolderPickerState,
            },
            guided_tour::GuidedTourAnchor,
            icon_button::{IconButton, IconButtonVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            text_input::{TextInput, TextInputSurface},
        },
    },
    views::{
        projects::{
            ProjectMetadata,
            api::{ProjectDirectory, list_project_directory},
        },
        settings::push_device::{self, PushDeviceState},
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

pub(super) const DIRECTORY_TOUR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("project-form-directory");
pub(super) const DISPLAY_NAME_TOUR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("project-form-display-name");
pub(super) const ADVANCED_TOUR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("project-form-advanced");
pub(super) const CREATE_TOUR_ANCHOR: GuidedTourAnchor =
    GuidedTourAnchor::new("project-form-create");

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

    fn suggested_from_directory(directory: &ProjectPath) -> Self {
        let name = directory
            .as_ref()
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default();
        let letters = name
            .chars()
            .filter(char::is_ascii_alphabetic)
            .map(|letter| letter.to_ascii_uppercase());
        let is_vowel = |letter: &char| matches!(letter, 'A' | 'E' | 'I' | 'O' | 'U' | 'Y');
        let candidate: String = letters
            .clone()
            .filter(|letter| !is_vowel(letter))
            .chain(letters.filter(is_vowel))
            .take(4)
            .collect();
        let project_id = ProjectId::try_new(candidate)
            .map(|id| id.to_string())
            .unwrap_or_default();
        Self {
            mux_session_name: project_id.to_ascii_lowercase(),
            project_id,
            display_name: ProjectName::try_new(name.to_owned())
                .map(|name| name.to_string())
                .unwrap_or_default(),
            directory: directory.to_string(),
        }
    }

    fn suggested_from_directory_text(directory: String) -> Self {
        ProjectPath::try_new(directory.into())
            .map(|path| Self::suggested_from_directory(&path))
            .unwrap_or_default()
    }

    fn with_directory(&self, directory: String, suggest: bool) -> Self {
        let mut next = self.clone();
        next.directory.clone_from(&directory);
        if !suggest {
            return next;
        }
        let previous = Self::suggested_from_directory_text(self.directory.clone());
        let suggested = Self::suggested_from_directory_text(directory);
        for (current, old, suggestion) in [
            (
                &mut next.project_id,
                previous.project_id,
                suggested.project_id,
            ),
            (
                &mut next.display_name,
                previous.display_name,
                suggested.display_name,
            ),
            (
                &mut next.mux_session_name,
                previous.mux_session_name,
                suggested.mux_session_name,
            ),
        ] {
            if current.is_empty() || *current == old {
                *current = suggestion;
            }
        }
        next
    }

    fn validated(
        &self,
        quick_read_mode: mimux_models::ProjectQuickReadMode,
        viewable_extensions: ViewableFileExtensions,
        file_ignore_mode: ProjectFileIgnoreMode,
        upload_directory: ProjectUploadDirectory,
        push_notifications: ProjectPushNotifications,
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
            ProjectPath::try_new(self.directory.clone().into()),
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
                        quick_read_mode,
                        file_ignore_mode,
                        upload_directory,
                        push_notifications,
                        terminal_layout:
                            mimux_models::terminal_layout::ProjectTerminalLayout::default(),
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
            mimux_models::ProjectQuickReadMode::default(),
            ViewableFileExtensions::default(),
            ProjectFileIgnoreMode::default(),
            ProjectUploadDirectory::default(),
            ProjectPushNotifications::default(),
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

/// Selects whether the form creates a project or patches the stored one.
#[derive(Clone)]
pub(super) enum ProjectFormMode {
    Create {
        on_submit: Callback<ValidatedProjectForm>,
    },
    Update {
        project: Project,
        on_submit: Callback<ProjectChanges>,
    },
}

#[component]
#[expect(
    clippy::too_many_lines,
    reason = "the shared form keeps all project metadata bindings and their submission contract together"
)]
pub(super) fn ProjectForm(
    mode: ProjectFormMode,
    pending: Signal<bool>,
    dirty: RwSignal<bool>,
    #[prop(optional)] terminal_only: Signal<bool>,
    #[prop(into)] submit_label: String,
) -> impl IntoView {
    let i18n = use_i18n();
    let (project, creating) = match &mode {
        ProjectFormMode::Create { .. } => (None, true),
        ProjectFormMode::Update { project, .. } => (Some(project.clone()), false),
    };
    let mode = StoredValue::new(mode);
    let current_directory = RwSignal::new(project.as_ref().map(|project| project.path().clone()));
    let viewable_extensions = RwSignal::new(
        project
            .as_ref()
            .map_or_else(ViewableFileExtensions::default, |project| {
                project.viewable_extensions().clone()
            }),
    );
    let initial_extensions = StoredValue::new(viewable_extensions.get_untracked());
    let initial_quick_read_mode = project.as_ref().map_or_else(
        mimux_models::ProjectQuickReadMode::default,
        Project::quick_read_mode,
    );
    let quick_read_mode = RwSignal::new(initial_quick_read_mode);
    let initial_file_ignore_mode = project
        .as_ref()
        .map_or_else(ProjectFileIgnoreMode::default, Project::file_ignore_mode);
    let file_ignore_mode = RwSignal::new(initial_file_ignore_mode);
    let initial_upload_directory = StoredValue::new(
        project
            .as_ref()
            .map_or_else(ProjectUploadDirectory::default, |project| {
                project.upload_directory().clone()
            }),
    );
    let upload_directory = RwSignal::new(Ok(initial_upload_directory.get_value()));
    let initial_push_notifications = project.as_ref().map_or_else(
        ProjectPushNotifications::default,
        Project::push_notifications,
    );
    let initial_terminal_layout = project
        .as_ref()
        .map(Project::terminal_layout)
        .unwrap_or_default();
    let terminal_layout = RwSignal::new(initial_terminal_layout);
    let push_notifications_enabled = RwSignal::new(initial_push_notifications.is_enabled());
    let push_device_state = LocalResource::new(push_device::current_state);
    let push_device_subscribed =
        Signal::derive(move || push_device_state.get() == Some(PushDeviceState::Subscribed));
    let initial_values = project.map_or_else(ProjectFormValues::default, |project| {
        ProjectFormValues::from_project(&project)
    });
    let saved_values = StoredValue::new(initial_values.clone());
    let (form, _, _) = use_form(initial_values.clone());
    let project_id = RwSignal::new(initial_values.project_id);
    let display_name = RwSignal::new(initial_values.display_name);
    let directory = RwSignal::new(initial_values.directory);
    let directory_input = NodeRef::<html::Input>::new();
    let directory_picker_open = RwSignal::new(false);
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
    let mux_session_name_form = form.clone();
    let submit_form = form.clone();
    let submit = Callback::new(move |()| {
        if pending.get_untracked() {
            return;
        }
        submission_attempted.set(true);
        let Ok(values) = submit_form.submit() else {
            return;
        };
        let Ok(upload_directory) = upload_directory.get_untracked() else {
            submit_form.mark_not_submitting();
            return;
        };
        let Ok(mut validated) = values.validated(
            quick_read_mode.get_untracked(),
            viewable_extensions.get_untracked(),
            file_ignore_mode.get_untracked(),
            upload_directory,
            initial_push_notifications.with_enabled(push_notifications_enabled.get_untracked()),
        ) else {
            submit_form.mark_not_submitting();
            return;
        };
        submit_form.mark_not_submitting();
        validated.metadata.terminal_layout = terminal_layout.get_untracked();
        mode.with_value(|mode| match mode {
            ProjectFormMode::Create { on_submit } => on_submit.run(validated),
            ProjectFormMode::Update { project, on_submit } => {
                on_submit.run(validated.metadata.changes_from(project));
            }
        });
    });

    let grpc_client = expect_context::<MimuxClient>();
    let directory_resource = LocalResource::new(move || {
        let grpc_client = grpc_client.clone();
        let path = current_directory.get();
        async move {
            let result = list_project_directory(&grpc_client, path.clone()).await;
            (path, result)
        }
    });
    let picker_state = Signal::derive(move || {
        let Some((loaded_path, result)) = directory_resource.get() else {
            return FolderPickerState::Loading;
        };
        if loaded_path != current_directory.get() {
            return FolderPickerState::Loading;
        }
        match result {
            Ok(directory) => FolderPickerState::Ready(folder_picker_directory(directory)),
            Err(error) => FolderPickerState::Error(report_request_error(
                "loading a project folder failed",
                locale.get(),
                &error,
                list_files_error_message,
            )),
        }
    });
    let fields_disabled = pending;
    let directory_form_for_picker = form.clone();
    let select_directory = Callback::new(move |path: String| {
        let values = ProjectFormValues {
            project_id: project_id.get_untracked(),
            display_name: display_name.get_untracked(),
            directory: directory.get_untracked(),
            mux_session_name: mux_session_name.get_untracked(),
        }
        .with_directory(path, creating);
        for (field, signal, value) in [
            (DIRECTORY_FIELD, directory, values.directory),
            (PROJECT_ID_FIELD, project_id, values.project_id),
            (DISPLAY_NAME_FIELD, display_name, values.display_name),
            (
                MUX_SESSION_NAME_FIELD,
                mux_session_name,
                values.mux_session_name,
            ),
        ] {
            signal.set(value.clone());
            set_form_field(&directory_form_for_picker, field, value);
        }
    });

    Effect::new(move |_| {
        let initial_values = saved_values.get_value();
        dirty.set(
            project_id.get() != initial_values.project_id
                || display_name.get() != initial_values.display_name
                || directory.get() != initial_values.directory
                || mux_session_name.get() != initial_values.mux_session_name
                || quick_read_mode.get() != initial_quick_read_mode
                || viewable_extensions.get() != initial_extensions.get_value()
                || file_ignore_mode.get() != initial_file_ignore_mode
                || upload_directory.get() != Ok(initial_upload_directory.get_value())
                || push_notifications_enabled.get() != initial_push_notifications.is_enabled()
                || terminal_layout.get() != initial_terminal_layout,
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
            <div class="ui-form-panel" hidden=move || !terminal_only.get()>
                <crate::views::terminal::terminal_layouts::layout_selector::ProjectTerminalLayoutField value=terminal_layout />
            </div>
            <div class="ui-form-panel project-form-fields" hidden=move || terminal_only.get()>
                <fieldset
                    class="project-name-field"
                    data-tour=DIRECTORY_TOUR_ANCHOR.value()
                    disabled=move || pending.get()
                >
                    <FieldLabel
                        for_id=DIRECTORY_INPUT_ID
                        label=t_string!(i18n, project_form.directory)
                        hint=t_string!(i18n, project_form.directory_hint)
                    />
                    <div
                        on:click=move |_| {
                            if !pending.get_untracked() {
                                directory_picker_open.set(true);
                            }
                        }
                        on:beforeinput=move |event| event.prevent_default()
                        on:paste=move |event: web_sys::ClipboardEvent| {
                            event.prevent_default();
                            if !pending.get_untracked()
                                && let Some(clipboard) = event.clipboard_data()
                                && let Ok(path) = clipboard.get_data("text/plain")
                            {
                                select_directory.run(path.trim().to_owned());
                            }
                        }
                    >
                        <TextInput
                            id=DIRECTORY_INPUT_ID
                            name=DIRECTORY_FIELD
                            node_ref=directory_input
                            value=directory
                            surface=TextInputSurface::Raised
                            placeholder=t_string!(i18n, project_form.directory_placeholder)
                            aria_label=t_string!(i18n, project_form.directory)
                            error=directory_error
                            required=true
                            input_mode="none"
                            autocomplete="off"
                            test_id=test_ids::PROJECT_FOLDER_PICKER.value()
                            on_input=Callback::new(move |_| {
                                if let Some(input) = directory_input.get_untracked() {
                                    input.set_value(&directory.get_untracked());
                                }
                            })
                            on_keydown=Callback::new(move |event: leptos::ev::KeyboardEvent| {
                                if event.key() == "Enter" {
                                    event.prevent_default();
                                    directory_picker_open.set(true);
                                }
                            })
                        />
                    </div>
                    <FolderPicker
                        state=picker_state
                        labels=folder_picker_labels(i18n.get_locale())
                        open=directory_picker_open
                        on_open=Callback::new(move |()| {
                            current_directory
                                .set(ProjectPath::try_new(directory.get_untracked().into()).ok());
                        })
                        on_navigate=Callback::new(move |path: String| {
                            if let Ok(path) = ProjectPath::try_new(path.into()) {
                                current_directory.set(Some(path));
                            }
                        })
                        on_select=select_directory
                    />
                </fieldset>
                <ProjectTextField
                    attr:data-tour=DISPLAY_NAME_TOUR_ANCHOR.value()
                    id=DISPLAY_NAME_INPUT_ID
                    name=DISPLAY_NAME_FIELD
                    label=t_string!(i18n, project_form.display_name)
                    placeholder=t_string!(i18n, project_form.display_name_placeholder)
                    value=display_name
                    error=display_name_error
                    disabled=fields_disabled
                    required=true
                    on_input=Callback::new(move |value| {
                        set_form_field(&display_name_form, DISPLAY_NAME_FIELD, value);
                    })
                />
                <quick_read_field::QuickReadField
                    mode=quick_read_mode
                    extensions=viewable_extensions
                    disabled=fields_disabled
                />
                <details
                    class="project-form-advanced"
                    open=move || !creating || submission_attempted.get()
                >
                    <summary data-tour=ADVANCED_TOUR_ANCHOR
                        .value()>{t_string!(i18n, project_form.advanced)}</summary>
                    <div class="project-form-fields project-advanced-fields">
                        <ProjectTextField
                            id=PROJECT_ID_INPUT_ID
                            name=PROJECT_ID_FIELD
                            label=t_string!(i18n, project_form.project_id)
                            hint=t_string!(i18n, project_form.project_id_hint)
                            placeholder=t_string!(i18n, project_form.project_id_placeholder)
                            value=project_id
                            error=project_id_error
                            disabled=Signal::derive(move || !creating || fields_disabled.get())
                            required=true
                            on_input=Callback::new(move |value: String| {
                                if creating {
                                    let session = value.trim().to_ascii_lowercase();
                                    mux_session_name.set(session.clone());
                                    set_form_field(
                                        &project_id_form,
                                        MUX_SESSION_NAME_FIELD,
                                        session,
                                    );
                                }
                                set_form_field(&project_id_form, PROJECT_ID_FIELD, value);
                            })
                        />
                        <ProjectTextField
                            id=MUX_SESSION_NAME_INPUT_ID
                            name=MUX_SESSION_NAME_FIELD
                            label=t_string!(i18n, project_form.mux_session_name)
                            hint=t_string!(i18n, project_form.mux_session_name_hint)
                            placeholder=t_string!(i18n, project_form.mux_session_name_placeholder)
                            value=mux_session_name
                            error=mux_session_name_error
                            disabled=fields_disabled
                            required=true
                            on_input=Callback::new(move |value| {
                                set_form_field(
                                    &mux_session_name_form,
                                    MUX_SESSION_NAME_FIELD,
                                    value,
                                );
                            })
                        />
                        <UploadDirectoryField
                            initial=initial_upload_directory.get_value()
                            value=upload_directory
                            project_directory=directory
                            disabled=fields_disabled
                            submission_attempted
                        />
                        <Checkbox
                            checked=Signal::derive(move || {
                                file_ignore_mode.get() == ProjectFileIgnoreMode::GitIgnore
                            })
                            disabled=fields_disabled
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
                                <span>
                                    {t_string!(i18n, project_form.hide_git_ignored_files_hint)}
                                </span>
                            </ListItemText>
                        </Checkbox>
                        <Show when=move || push_device_subscribed.get()>
                            <Checkbox
                                checked=Signal::from(push_notifications_enabled)
                                disabled=fields_disabled
                                aria_label=t_string!(i18n, project_form.push_notifications)
                                on_change=Callback::new(move |enabled| {
                                    push_notifications_enabled.set(enabled);
                                })
                            >
                                <ListItemText>
                                    <span>{t_string!(i18n, project_form.push_notifications)}</span>
                                    <span>
                                        {t_string!(i18n, project_form.push_notifications_hint)}
                                    </span>
                                </ListItemText>
                            </Checkbox>
                        </Show>
                    </div>
                </details>
            </div>

            {creating
                .then(|| {
                    view! {
                        <div class="project-create-actions" data-tour=CREATE_TOUR_ANCHOR.value()>
                            <IconButton
                                variant=IconButtonVariant::Primary
                                button_type=ButtonType::Submit
                                aria_label=submit_label
                                aria_busy=pending
                                disabled=fields_disabled
                            >
                                <LucideIcon icon=icondata::LuPlus size=24 />
                            </IconButton>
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
        <div class="project-text-field">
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
        close: td_string!(locale, common.close).to_owned(),
        parent_directory: td_string!(locale, project_form.folder_picker.parent).to_owned(),
        folder: td_string!(locale, files.folder).to_owned(),
        empty: td_string!(locale, project_form.folder_picker.empty).to_owned(),
        loading: td_string!(locale, project_form.folder_picker.loading).to_owned(),
        search: td_string!(locale, project_form.folder_picker.search).to_owned(),
        search_placeholder: td_string!(locale, project_form.folder_picker.search_placeholder)
            .to_owned(),
        clear_search: td_string!(locale, project_form.folder_picker.clear_search).to_owned(),
        no_matches: td_string!(locale, project_form.folder_picker.no_matches).to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use mimux_models::ViewableFileExtension;

    use super::*;

    #[test]
    fn directory_suggestions_use_the_basename_and_a_deterministic_id() {
        let values = ProjectFormValues::suggested_from_directory(
            &ProjectPath::try_new("/any/path/my-project".into()).unwrap(),
        );
        assert_eq!(values.display_name, "my-project");
        assert_eq!(values.project_id, "MPRJ");
        assert_eq!(values.mux_session_name, "mprj");
    }

    #[test]
    fn directory_edits_update_suggestions_without_overwriting_custom_fields() {
        let suggested = ProjectFormValues::default().with_directory("/srv/mobile".to_owned(), true);
        let mut customized = suggested.clone();
        customized.display_name = "My workspace".to_owned();
        customized.mux_session_name = "custom-session".to_owned();
        let changed = customized.with_directory("/srv/terminal".to_owned(), true);
        assert_eq!(changed.project_id, "TRMN");
        assert_eq!(changed.display_name, "My workspace");
        assert_eq!(changed.mux_session_name, "custom-session");
        assert_eq!(changed.directory, "/srv/terminal");

        let updated = suggested.with_directory("/srv/terminal".to_owned(), false);
        assert_eq!(updated.project_id, suggested.project_id);
        assert_eq!(updated.display_name, suggested.display_name);
        assert_eq!(updated.mux_session_name, suggested.mux_session_name);
        let invalid = customized.with_directory("relative/path".to_owned(), true);
        assert_eq!(invalid.directory, "relative/path");
        assert_eq!(invalid.project_id, "");
        assert_eq!(invalid.display_name, "My workspace");
        assert_eq!(invalid.mux_session_name, "custom-session");

        let cleared = suggested.with_directory(String::new(), true);
        assert_eq!(cleared.project_id, "");
        assert_eq!(cleared.display_name, "");
        assert_eq!(cleared.mux_session_name, "");
        let replaced = cleared.with_directory("/srv/terminal".to_owned(), true);
        assert_eq!(replaced.project_id, "TRMN");
        assert_eq!(replaced.display_name, "terminal");
        assert_eq!(replaced.mux_session_name, "trmn");
    }

    #[test]
    fn directory_suggestions_fill_short_ids_with_remaining_letters() {
        for (directory, expected) in [
            ("/src/api/", "PAI"),
            ("/src/ae", "AE"),
            ("/src/rust2", "RSTU"),
        ] {
            let values = ProjectFormValues::suggested_from_directory(
                &ProjectPath::try_new(directory.into()).unwrap(),
            );
            assert_eq!(values.project_id, expected);
            assert_eq!(values.mux_session_name, expected.to_ascii_lowercase());
        }
    }

    #[test]
    fn directory_suggestions_leave_unparseable_fields_empty() {
        for directory in ["/", "/src/x", "/src/123", "/src/日本語"] {
            let values = ProjectFormValues::suggested_from_directory(
                &ProjectPath::try_new(directory.into()).unwrap(),
            );
            assert!(
                values.project_id.is_empty(),
                "unexpected ID for {directory}"
            );
            assert_eq!(values.mux_session_name, "");
        }
        let root =
            ProjectFormValues::suggested_from_directory(&ProjectPath::try_new("/".into()).unwrap());
        assert_eq!(root.display_name, "");
    }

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
        let viewable_extensions =
            ViewableFileExtensions::try_new([".MD", "rs", "md"].map(str::to_owned).to_vec())
                .unwrap();

        let validated = form
            .validated(
                mimux_models::ProjectQuickReadMode::Include,
                viewable_extensions,
                ProjectFileIgnoreMode::ShowAll,
                ProjectUploadDirectory::default(),
                ProjectPushNotifications::Disabled,
            )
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
        assert_eq!(
            validated.metadata.push_notifications,
            ProjectPushNotifications::Disabled
        );
    }

    #[test]
    fn validation_assigns_each_failure_to_its_field() {
        let errors = ProjectFormValues::default()
            .validated(
                mimux_models::ProjectQuickReadMode::default(),
                ViewableFileExtensions::default(),
                ProjectFileIgnoreMode::default(),
                ProjectUploadDirectory::default(),
                ProjectPushNotifications::default(),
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
