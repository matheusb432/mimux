use holt_book::{story, variant};
use leptos::prelude::*;

use crate::{
    preview::ComponentPreview,
    shared::{
        field_errors::FieldErrors,
        ui::{
            button::{Button, ButtonType},
            field_label::FieldLabel,
            select::{Select, SelectOption},
            text_input::{TextInput, TextInputSurface, TextInputType},
        },
    },
};

const PROJECT_NAME_FIELD: &str = "project_name";
const WORKING_DIRECTORY_FIELD: &str = "working_directory";
const PROJECT_STATUS_FIELD: &str = "project_status";
const REQUIRED_MESSAGE: &str = "This field is required";

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StoryField {
    ProjectName,
    WorkingDirectory,
    ProjectStatus,
}

type StoryFormErrors = FieldErrors<StoryField, &'static str>;

#[derive(Clone, Debug, Default, PartialEq)]
struct TextInputStoryForm {
    project_name: String,
    working_directory: String,
    project_status: String,
}

impl TextInputStoryForm {
    fn validation_errors(&self) -> StoryFormErrors {
        let mut errors = FieldErrors::new();
        add_text_errors(&mut errors, StoryField::ProjectName, &self.project_name);
        add_text_errors(
            &mut errors,
            StoryField::WorkingDirectory,
            &self.working_directory,
        );
        if self.project_status.is_empty() {
            errors.add(StoryField::ProjectStatus, REQUIRED_MESSAGE);
        } else if !matches!(self.project_status.as_str(), "active" | "paused") {
            errors.add(
                StoryField::ProjectStatus,
                "Choose one of the available project statuses",
            );
        }
        errors
    }
}

fn add_text_errors(errors: &mut StoryFormErrors, field: StoryField, value: &str) {
    if value.is_empty() {
        errors.add(field, REQUIRED_MESSAGE);
    } else if value.trim().is_empty() {
        errors.add(field, "Whitespace is not a value");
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
    errors: Memo<StoryFormErrors>,
    field: StoryField,
) -> Signal<Option<String>> {
    Signal::derive(move || {
        if !submission_attempted.get() {
            return None;
        }

        errors.with(|errors| {
            errors
                .for_field(field)
                .next()
                .map(|&error| error.to_owned())
        })
    })
}

#[variant]
fn submission_validation() -> AnyView {
    let values = RwSignal::new(TextInputStoryForm::default());
    let errors = Memo::new(move |_| values.with(TextInputStoryForm::validation_errors));
    let project_name = Signal::derive(move || values.with(|values| values.project_name.clone()));
    let working_directory =
        Signal::derive(move || values.with(|values| values.working_directory.clone()));
    let project_status =
        Signal::derive(move || values.with(|values| values.project_status.clone()));
    let submission_attempted = RwSignal::new(false);
    let submission_succeeded = RwSignal::new(false);

    let project_name_error =
        visible_field_error(submission_attempted, errors, StoryField::ProjectName);
    let working_directory_error =
        visible_field_error(submission_attempted, errors, StoryField::WorkingDirectory);
    let project_status_error =
        visible_field_error(submission_attempted, errors, StoryField::ProjectStatus);

    let submit = Callback::new(move |()| {
        submission_attempted.set(true);
        submission_succeeded.set(errors.with_untracked(StoryFormErrors::is_empty));
    });
    let submit_from_form = submit;

    view! {
        <ComponentPreview>
            <div class="form-story">
                <form
                    class="form-story-card"
                    novalidate
                    on:submit=move |event| {
                        event.prevent_default();
                        submit_from_form.run(());
                    }
                >
                    <h2 class="form-story-title">"Add a project"</h2>
                    <p class="form-story-description">
                        "Every value is validated as one form. Errors appear beside only the field that needs attention."
                    </p>

                    <div class="form-story-fields">
                        <div class="form-story-field">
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
                                    values.update(|values| values.project_name = value);
                                })
                            />
                        </div>

                        <div class="form-story-field">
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
                                    values.update(|values| values.working_directory = value);
                                })
                            />
                        </div>

                        <div class="form-story-field">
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
                                    values.update(|values| values.project_status = value);
                                })
                            />
                        </div>
                    </div>

                    <div class="form-story-actions">
                        <Button button_type=ButtonType::Submit>"Add project"</Button>
                    </div>

                    <Show when=move || submission_succeeded.get()>
                        <p class="form-story-success" role="status">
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
            <div class="form-story">
                <div class="form-story-field">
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
                <p class="form-story-search-status" aria-live="polite">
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
    fn custom_validation_rejects_whitespace_and_unknown_statuses() {
        let form = TextInputStoryForm {
            project_name: "   ".to_owned(),
            working_directory: "/home/developer".to_owned(),
            project_status: "unknown".to_owned(),
        };

        let errors = form.validation_errors();
        assert!(errors.has(StoryField::ProjectName));
        assert!(errors.has(StoryField::ProjectStatus));
        assert!(!errors.has(StoryField::WorkingDirectory));
        assert!(
            TextInputStoryForm::default()
                .validation_errors()
                .has(StoryField::WorkingDirectory),
            "empty fields are required"
        );
    }
}
