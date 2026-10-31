use holt_book::{story, variant};
use leptos::prelude::*;
use leptos_use_timeout_fn::use_timeout_fn;

use crate::{
    preview::ComponentPreview,
    shared::{
        toast::toast_context::{ToastContext, ToastLayer, provide_toasts},
        ui::{
            button::{Button, ButtonSize, ButtonType, ButtonVariant},
            dialog::{
                ConfirmationDialog, ConfirmationDialogContent, ConfirmationDialogTrigger,
                ConfirmationDialogTriggerPresentation, DialogActions, DialogModal, DialogModalSize,
                DialogNotificationProvider, DialogRoot, DialogTrigger, DialogTriggerPresentation,
                use_dialog_control,
            },
            field_label::FieldLabel,
            icon_button::{IconButton, IconButtonTone, IconButtonVariant},
            lucide_icon::LucideIcon,
            status_state::{StatusState, StatusStateVariant},
            text_input::TextInput,
        },
    },
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scenario {
    Form,
    LongForm,
    Error,
    Picker,
    Loading,
    Empty,
}

#[component]
fn DialogExample(scenario: Scenario) -> impl IntoView {
    provide_toasts();
    let picker = matches!(
        scenario,
        Scenario::Picker | Scenario::Loading | Scenario::Empty
    );
    view! {
        <ComponentPreview>
            <DialogNotificationProvider content=ViewFn::from(|| view! { <ToastLayer /> })>
                <div class="dialog-story-launcher">
                    <DialogRoot>
                        <DialogTrigger
                            presentation=DialogTriggerPresentation::FullWidthDashed
                            test_id="dialog-story-open"
                        >
                            {if picker { "Add projects" } else { "Edit action" }}
                        </DialogTrigger>
                        <DialogExampleContent scenario />
                    </DialogRoot>
                    <p>
                        "Open, edit, and save. The header and actions stay visible while the content scrolls."
                    </p>
                </div>
            </DialogNotificationProvider>
        </ComponentPreview>
    }
}

#[component]
fn DialogExampleContent(scenario: Scenario) -> impl IntoView {
    let dialog = use_dialog_control();
    let toasts = expect_context::<ToastContext>();
    let label = RwSignal::new("Run tests".to_owned());
    let command = RwSignal::new("just test".to_owned());
    let pending = RwSignal::new(false);
    let error = RwSignal::new(scenario == Scenario::Error);
    let finish = use_timeout_fn(
        move |()| {
            pending.set(false);
            error.set(false);
            dialog.close();
            toasts.success("Changes saved.");
        },
        600.0,
    );
    let save = Callback::new(move |()| {
        if !pending.get_untracked() {
            pending.set(true);
            (finish.start)(());
        }
    });
    let picker = matches!(
        scenario,
        Scenario::Picker | Scenario::Loading | Scenario::Empty
    );
    view! {
        <DialogModal
            title=if picker { "Add projects to work" } else { "Edit action" }
            description=if picker {
                "Choose projects for this profile."
            } else {
                "Changes apply everywhere this action is used."
            }
            size=if picker || scenario == Scenario::LongForm {
                DialogModalSize::Expanded
            } else {
                DialogModalSize::Compact
            }
            close_label="Close dialog"
            close_disabled=pending
        >
            <form
                id="dialog-story-form"
                on:submit=move |event| {
                    event.prevent_default();
                    save.run(());
                }
            >
                <fieldset disabled=move || pending.get() class="dialog-story-fields">
                    <Show when=move || error.get()>
                        <p role="alert" class="layout-story-error">
                            "Couldn't save. Your changes are still here. Try again."
                        </p>
                        <Button
                            variant=ButtonVariant::Ghost
                            size=ButtonSize::Compact
                            on_click=Callback::new(move |()| {
                                toasts.error("Couldn't save. Try again.");
                            })
                        >
                            "Show error notification"
                        </Button>
                    </Show>
                    {if picker {
                        view! { <ProjectPickerItems scenario /> }.into_any()
                    } else {
                        view! {
                            <FieldLabel for_id="dialog-story-label" label="Label" />
                            <TextInput
                                id="dialog-story-label"
                                placeholder="Run tests"
                                aria_label="Action label"
                                value=label
                                on_input=Callback::new(move |value| label.set(value))
                            />
                            <FieldLabel for_id="dialog-story-command" label="Command" />
                            <TextInput
                                id="dialog-story-command"
                                placeholder="just test"
                                aria_label="Action command"
                                value=command
                                on_input=Callback::new(move |value| command.set(value))
                            />
                            {(scenario == Scenario::LongForm)
                                .then(|| {
                                    view! {
                                        <div class="dialog-story-projects">
                                            {(1..=20)
                                                .map(|index| {
                                                    view! { <p>{format!("Used by project {index:02}")}</p> }
                                                })
                                                .collect_view()}
                                        </div>
                                    }
                                })}
                        }
                            .into_any()
                    }}
                </fieldset>
            </form>
            <DialogActions slot:actions>
                <span class="layout-story-save-label">
                    {if picker { "Add projects" } else { "Save action" }}
                </span>
                <IconButton
                    aria_label=if picker { "Add projects" } else { "Save action" }
                    variant=IconButtonVariant::Primary
                    button_type=ButtonType::Submit
                    form_id="dialog-story-form"
                    aria_busy=pending
                    disabled=matches!(scenario, Scenario::Loading | Scenario::Empty)
                >
                    <LucideIcon
                        icon=if picker { icondata::LuPlus } else { icondata::LuSave }
                        size=22
                    />
                </IconButton>
            </DialogActions>
        </DialogModal>
    }
}

#[component]
fn ProjectPickerItems(scenario: Scenario) -> impl IntoView {
    match scenario {
        Scenario::Loading => view! { <StatusState variant=StatusStateVariant::Loading message="Loading projects…" /> }
        .into_any(),
        Scenario::Empty => view! {
            <StatusState
                variant=StatusStateVariant::Empty
                message="No projects available"
                detail=Some("All your projects are already in this profile.".to_owned())
            />
        }
        .into_any(),
        _ => view! {
            <div class="dialog-story-projects">
                {(1..=40)
                    .map(|index| {
                        view! {
                            <label>
                                <input type="checkbox" />
                                <span>{format!("Project {index:02}")}</span>
                            </label>
                        }
                    })
                    .collect_view()}
            </div>
        }
        .into_any(),
    }
}

#[component]
fn ConfirmExampleContent() -> impl IntoView {
    let dialog = use_dialog_control();
    view! {
        <ConfirmationDialogTrigger
            presentation=ConfirmationDialogTriggerPresentation::DangerAction
            aria_label="Delete action"
        >
            "Delete action"
        </ConfirmationDialogTrigger>
        <ConfirmationDialogContent
            title="Delete Run tests?"
            description="This removes the action from every keybar and menu that uses it."
            close_label="Keep action"
        >
            <DialogActions slot:actions>
                <span class="layout-story-save-label">"Delete action"</span>
                <IconButton
                    aria_label="Delete action"
                    variant=IconButtonVariant::Primary
                    tone=IconButtonTone::Danger
                    on_click=Callback::new(move |()| dialog.close())
                >
                    <LucideIcon icon=icondata::LuTrash2 size=22 />
                </IconButton>
            </DialogActions>
        </ConfirmationDialogContent>
    }
}

#[variant]
fn form() -> AnyView {
    view! { <DialogExample scenario=Scenario::Form /> }.into_any()
}
#[variant]
fn long_form() -> AnyView {
    view! { <DialogExample scenario=Scenario::LongForm /> }.into_any()
}
#[variant]
fn save_error() -> AnyView {
    view! { <DialogExample scenario=Scenario::Error /> }.into_any()
}
#[variant]
fn project_picker() -> AnyView {
    view! { <DialogExample scenario=Scenario::Picker /> }.into_any()
}
#[variant]
fn confirmation() -> AnyView {
    view! {
        <ComponentPreview>
            <div class="dialog-story-launcher">
                <ConfirmationDialog>
                    <ConfirmExampleContent />
                </ConfirmationDialog>
            </div>
        </ComponentPreview>
    }
    .into_any()
}

#[variant]
fn loading_projects() -> AnyView {
    view! { <DialogExample scenario=Scenario::Loading /> }.into_any()
}

#[variant]
fn no_projects() -> AnyView {
    view! { <DialogExample scenario=Scenario::Empty /> }.into_any()
}

/// Shared modal forms, long content, recoverable errors, project selection, and confirmations.
#[story(id = "dialogs", name = "Dialogs")]
const DIALOGS: () = &[
    form,
    long_form,
    save_error,
    project_picker,
    confirmation,
    loading_projects,
    no_projects,
];
