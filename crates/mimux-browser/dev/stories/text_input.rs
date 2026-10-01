use holt_book::{story, variant};
use leptos::prelude::*;
use leptos_forms_rs::{
    FieldMetadata, Form, FormHandle, ValidationErrors,
    core::types::{FieldType, FieldValue},
    use_field_error, use_form,
    validation::Validator,
};
use serde::{Deserialize, Serialize};

use crate::{
    preview::ComponentPreview,
    shared::ui::{
        button::{Button, ButtonType},
        field_label::FieldLabel,
        select::{Select, SelectOption},
        text_input::{TextInput, TextInputSurface, TextInputType},
    },
};

const PROJECT_NAME_FIELD: &str = "project_name";
const WORKING_DIRECTORY_FIELD: &str = "working_directory";
const PROJECT_STATUS_FIELD: &str = "project_status";

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Serialize)]
struct TextInputStoryForm {
    project_name: String,
    working_directory: String,
    project_status: String,
}

impl Form for TextInputStoryForm {
    fn field_metadata() -> Vec<FieldMetadata> {
        vec![
            required_text_field(PROJECT_NAME_FIELD),
            required_text_field(WORKING_DIRECTORY_FIELD),
            required_status_field(),
        ]
    }

    fn validate(&self) -> Result<(), ValidationErrors> {
        let mut errors = ValidationErrors::new();
        add_whitespace_only_error(&mut errors, PROJECT_NAME_FIELD, &self.project_name);
        add_whitespace_only_error(
            &mut errors,
            WORKING_DIRECTORY_FIELD,
            &self.working_directory,
        );
        if !self.project_status.is_empty()
            && !matches!(self.project_status.as_str(), "active" | "paused")
        {
            errors.add_field_error(
                PROJECT_STATUS_FIELD,
                "Choose one of the available project statuses".to_owned(),
            );
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }

    fn default_values() -> Self {
        Self::default()
    }

    fn get_field_value(&self, field_name: &str) -> FieldValue {
        match field_name {
            PROJECT_NAME_FIELD => self.project_name.clone().into(),
            WORKING_DIRECTORY_FIELD => self.working_directory.clone().into(),
            PROJECT_STATUS_FIELD => self.project_status.clone().into(),
            _ => FieldValue::Null,
        }
    }

    fn set_field_value(&mut self, field_name: &str, value: FieldValue) {
        let FieldValue::String(value) = value else {
            return;
        };
        match field_name {
            PROJECT_NAME_FIELD => self.project_name = value,
            WORKING_DIRECTORY_FIELD => self.working_directory = value,
            PROJECT_STATUS_FIELD => self.project_status = value,
            _ => {}
        }
    }
}

fn add_whitespace_only_error(errors: &mut ValidationErrors, field_name: &str, value: &str) {
    if !value.is_empty() && value.trim().is_empty() {
        errors.add_field_error(field_name, "Whitespace is not a value".to_owned());
    }
}

fn required_text_field(name: &str) -> FieldMetadata {
    FieldMetadata {
        name: name.to_owned(),
        field_type: FieldType::Text,
        is_required: true,
        validators: vec![Validator::required()],
        ..FieldMetadata::default()
    }
}

fn required_status_field() -> FieldMetadata {
    FieldMetadata {
        name: PROJECT_STATUS_FIELD.to_owned(),
        field_type: FieldType::Select(vec![
            leptos_forms_rs::core::types::SelectOption::new("active", "Active"),
            leptos_forms_rs::core::types::SelectOption::new("paused", "Paused"),
        ]),
        is_required: true,
        validators: vec![Validator::required()],
        ..FieldMetadata::default()
    }
}

fn status_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("", "Choose a status", true),
        SelectOption::new("active", "Active", false),
        SelectOption::new("paused", "Paused", false),
    ]
}

fn visible_field_error(
    submission_attempted: RwSignal<bool>,
    field_errors: Memo<Vec<String>>,
) -> Signal<Option<String>> {
    Signal::derive(move || {
        if !submission_attempted.get() {
            return None;
        }

        field_errors.with(|errors| errors.first().cloned())
    })
}

fn set_form_field(form: &FormHandle<TextInputStoryForm>, field_name: &str, value: String) {
    form.set_field_value(field_name, value.into());
    let _ = form.validate();
}

#[variant]
fn submission_validation() -> AnyView {
    let (form, _, _) = use_form(TextInputStoryForm::default_values());
    let project_name_values = form.values();
    let project_name =
        Signal::derive(move || project_name_values.with(|values| values.project_name.clone()));
    let working_directory_values = form.values();
    let working_directory = Signal::derive(move || {
        working_directory_values.with(|values| values.working_directory.clone())
    });
    let project_status_values = form.values();
    let project_status =
        Signal::derive(move || project_status_values.with(|values| values.project_status.clone()));
    let submission_attempted = RwSignal::new(false);
    let submission_succeeded = RwSignal::new(false);

    let project_name_error = visible_field_error(
        submission_attempted,
        use_field_error(&form, PROJECT_NAME_FIELD),
    );
    let working_directory_error = visible_field_error(
        submission_attempted,
        use_field_error(&form, WORKING_DIRECTORY_FIELD),
    );
    let project_status_error = visible_field_error(
        submission_attempted,
        use_field_error(&form, PROJECT_STATUS_FIELD),
    );

    let form_for_project_name = form.clone();
    let form_for_working_directory = form.clone();
    let form_for_project_status = form.clone();
    let form_for_submission = form.clone();
    let submit = Callback::new(move |()| {
        submission_attempted.set(true);
        let succeeded = form_for_submission.submit().is_ok();
        submission_succeeded.set(succeeded);
        if succeeded {
            form_for_submission.mark_not_submitting();
        }
    });
    let submit_from_form = submit;

    view! {
        <ComponentPreview>
            <div class="w-full max-w-sm p-4">
                <form
                    class="rounded-2xl border border-line bg-surface/60 p-4"
                    novalidate
                    on:submit=move |event| {
                        event.prevent_default();
                        submit_from_form.run(());
                    }
                >
                    <h2 class="text-base font-bold text-text">"Add a project"</h2>
                    <p class="mt-1 text-xs leading-relaxed text-dim">
                        "Every value is bound to leptos-forms-rs. Errors appear beside only the field that needs attention."
                    </p>

                    <div class="mt-4 flex flex-col gap-4">
                        <div class="flex flex-col gap-1.5">
                            <FieldLabel
                                for_id="text-input-story-project-name"
                                label="Project name"
                            />
                            <TextInput
                                id="text-input-story-project-name"
                                name=PROJECT_NAME_FIELD
                                value=project_name
                                surface=TextInputSurface::Raised
                                placeholder="Mimux main"
                                aria_label="Project name"
                                error=project_name_error
                                required=true
                                on_input=Callback::new(move |value: String| {
                                    submission_succeeded.set(false);
                                    set_form_field(
                                        &form_for_project_name,
                                        PROJECT_NAME_FIELD,
                                        value,
                                    );
                                })
                            />
                        </div>

                        <div class="flex flex-col gap-1.5">
                            <FieldLabel
                                for_id="text-input-story-working-directory"
                                label="Working directory"
                            />
                            <TextInput
                                id="text-input-story-working-directory"
                                name=WORKING_DIRECTORY_FIELD
                                value=working_directory
                                surface=TextInputSurface::Raised
                                placeholder="/home/developer/projects/mimux"
                                aria_label="Working directory"
                                error=working_directory_error
                                required=true
                                on_input=Callback::new(move |value: String| {
                                    submission_succeeded.set(false);
                                    set_form_field(
                                        &form_for_working_directory,
                                        WORKING_DIRECTORY_FIELD,
                                        value,
                                    );
                                })
                            />
                        </div>

                        <div class="flex flex-col gap-1.5">
                            <FieldLabel
                                for_id="text-input-story-project-status"
                                label="Project status"
                            />
                            <Select
                                id="text-input-story-project-status"
                                name=PROJECT_STATUS_FIELD
                                options=Signal::derive(status_options)
                                selected_value=project_status
                                aria_label=Signal::derive(|| "Project status".to_owned())
                                error=project_status_error
                                required=true
                                on_change=Callback::new(move |value: String| {
                                    submission_succeeded.set(false);
                                    set_form_field(
                                        &form_for_project_status,
                                        PROJECT_STATUS_FIELD,
                                        value,
                                    );
                                })
                            />
                        </div>
                    </div>

                    <div class="mt-4 flex justify-end">
                        <Button button_type=ButtonType::Submit>"Add project"</Button>
                    </div>

                    <Show when=move || submission_succeeded.get()>
                        <p
                            class="mt-3 rounded-lg border border-accent/30 bg-accent/10 px-3 py-2 text-xs font-medium text-accent"
                            role="status"
                        >
                            "Ready. This project can now be added."
                        </p>
                    </Show>
                </form>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn search() -> AnyView {
    let query = RwSignal::new(String::new());

    view! {
        <ComponentPreview>
            <div class="w-full max-w-sm p-4">
                <div class="flex flex-col gap-1.5">
                    <FieldLabel for_id="text-input-story-search" label="Search projects" />
                    <TextInput
                        id="text-input-story-search"
                        name="project_query"
                        value=query
                        on_input=Callback::new(move |value| query.set(value))
                        input_type=TextInputType::Search
                        placeholder="Try mimux"
                        aria_label="Search projects"
                    />
                </div>
                <p class="mx-1 mt-2 text-xs text-faint" aria-live="polite">
                    {move || {
                        let query = query.get();
                        if query.is_empty() {
                            "Type to filter the project list.".to_owned()
                        } else {
                            format!("Filtering projects by: {query}")
                        }
                    }}
                </p>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

/// Controlled text fields with submission-gated, per-field validation feedback.
#[story(id = "text-input", name = "Text Input")]
const TEXT_INPUT: () = &[submission_validation, search];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn form_adapter_reads_and_writes_every_control() {
        let mut form = TextInputStoryForm::default_values();

        form.set_field_value(PROJECT_NAME_FIELD, "Mimux".to_owned().into());
        form.set_field_value(
            WORKING_DIRECTORY_FIELD,
            "/home/developer/projects/mimux".to_owned().into(),
        );
        form.set_field_value(PROJECT_STATUS_FIELD, "active".to_owned().into());

        assert_eq!(
            form.get_field_value(PROJECT_NAME_FIELD),
            FieldValue::String("Mimux".to_owned())
        );
        assert_eq!(
            form.get_field_value(WORKING_DIRECTORY_FIELD),
            FieldValue::String("/home/developer/projects/mimux".to_owned())
        );
        assert_eq!(
            form.get_field_value(PROJECT_STATUS_FIELD),
            FieldValue::String("active".to_owned())
        );
    }

    #[test]
    fn custom_validation_rejects_whitespace_and_unknown_statuses() {
        let form = TextInputStoryForm {
            project_name: "   ".to_owned(),
            working_directory: "/home/developer".to_owned(),
            project_status: "unknown".to_owned(),
        };

        let errors = form.validate().unwrap_err();
        assert!(errors.get_field_error(PROJECT_NAME_FIELD).is_some());
        assert!(errors.get_field_error(PROJECT_STATUS_FIELD).is_some());
        assert!(errors.get_field_error(WORKING_DIRECTORY_FIELD).is_none());
    }
}
