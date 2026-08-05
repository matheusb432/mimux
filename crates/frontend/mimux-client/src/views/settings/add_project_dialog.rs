use leptos::prelude::*;
use mimux_models::{ProfileName, Project, SessionName};

use crate::{
    entities::profiles::{
        AddProfileProjects, invalidate_profile_queries, use_add_profile_projects, use_list_projects,
    },
    shared::{
        http::ClientApiError,
        toast::ToastContext,
        ui::{
            Badge, BadgeTone, Button, ButtonVariant, Card, CardPresentation, DialogActions,
            DialogCloseButton, DialogModal, DialogRoot, DialogRootPresentation, DialogTrigger,
            DialogTriggerPresentation, ListItemText, NoticePanel, RadioIndicator, SettingsRow,
            StatusState, StatusStateVariant, TextInput, use_dialog_control,
        },
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectChoice {
    project_session_name: SessionName,
    path: String,
    already_added: bool,
}

fn project_choices(
    projects: &[Project],
    profile_project_session_names: &[SessionName],
) -> Vec<ProjectChoice> {
    projects
        .iter()
        .map(|project| {
            let project_session_name = project.session_name().clone();
            ProjectChoice {
                path: project.path().display().to_string(),
                already_added: profile_project_session_names.contains(&project_session_name),
                project_session_name,
            }
        })
        .collect()
}

fn choice_matches_filter(choice: &ProjectChoice, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    filter.is_empty()
        || choice
            .project_session_name
            .as_ref()
            .to_lowercase()
            .contains(&filter)
        || choice.path.to_lowercase().contains(&filter)
}

#[component]
pub(super) fn AddProjectDialog(
    profile_name: ProfileName,
    profile_project_session_names: Signal<Vec<SessionName>>,
) -> impl IntoView {
    let profile_name = RwSignal::new(profile_name);

    view! {
        <DialogRoot presentation=DialogRootPresentation::Flexible>
            <DialogTrigger presentation=DialogTriggerPresentation::CompactDashed>
                "+ Add project"
            </DialogTrigger>
            <DialogModal
                title=format!("Add projects to \"{}\"", profile_name.get_untracked().as_str())
                description="Each tracked project opens as a terminal tab in its project directory."
            >
                <AddProjectForm profile_name profile_project_session_names />
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn AddProjectForm(
    profile_name: RwSignal<ProfileName>,
    profile_project_session_names: Signal<Vec<SessionName>>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let toasts = expect_context::<ToastContext>();
    let projects_resource = use_list_projects();
    let filter = RwSignal::new(String::new());
    let project_session_names_selected = RwSignal::new(Vec::<SessionName>::new());
    let selection_empty =
        Signal::derive(move || project_session_names_selected.with(Vec::is_empty));
    let add_projects =
        use_add_profile_projects(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                let count = project_session_names_selected.with_untracked(Vec::len);
                let noun = if count == 1 { "project" } else { "projects" };
                toasts.success(format!(
                    "Added {count} {noun} to \"{}\"",
                    profile_name.get_untracked().as_str()
                ));
                project_session_names_selected.set(Vec::new());
                dialog.close();
            }
            Err(error) => toasts.error(error.to_string()),
        });

    let submit = Callback::new(move |()| {
        let project_session_names = project_session_names_selected.get_untracked();
        if project_session_names.is_empty() {
            return;
        }
        add_projects.dispatch_local(AddProfileProjects {
            profile_name: profile_name.get_untracked(),
            project_session_names,
        });
    });

    view! {
        <Transition fallback=move || {
            view! {
                <StatusState
                    message="Loading tracked projects"
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match projects_resource.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    view! {
                        <PickerMessage
                            title="Couldn't load tracked projects"
                            detail=error.to_string()
                        />
                        <DialogActions>
                            <DialogCloseButton>"Cancel"</DialogCloseButton>
                            <Button
                                variant=ButtonVariant::Primary
                                on_click=Callback::new(move |()| invalidate_profile_queries())
                            >
                                "Retry"
                            </Button>
                        </DialogActions>
                    }
                        .into_any()
                }
                Some(Ok(projects)) if projects.is_empty() => {
                    view! {
                        <PickerMessage
                            title="No tracked projects"
                            detail="Projects come from the project tracker on the host. Ad-hoc shells stay available from the New shell button in the terminal header."
                        />
                        <DialogActions>
                            <DialogCloseButton>"Close"</DialogCloseButton>
                        </DialogActions>
                    }
                        .into_any()
                }
                Some(Ok(projects)) => {
                    let choices = project_choices(&projects, &profile_project_session_names.get());
                    view! {
                        <label class="block mb-2.5">
                            <span class="sr-only">"Filter projects"</span>
                            <TextInput
                                value=filter
                                placeholder="Filter projects"
                                aria_label="Filter projects"
                                autofocus=true
                            />
                        </label>
                        <div class="max-h-72 overflow-auto mb-3.5">
                            {move || {
                                let filter = filter.get();
                                let choices_filtered = choices
                                    .iter()
                                    .filter(|choice| choice_matches_filter(choice, &filter))
                                    .cloned()
                                    .collect::<Vec<_>>();
                                if choices_filtered.is_empty() {
                                    view! {
                                        <NoticePanel>"No projects match this filter."</NoticePanel>
                                    }
                                        .into_any()
                                } else {
                                    view! {
                                        <div class="flex flex-col gap-1.5">
                                            <For
                                                each=move || choices_filtered.clone()
                                                key=|choice| choice.project_session_name.clone()
                                                let:choice
                                            >
                                                <ProjectChoiceRow
                                                    choice=choice
                                                    project_session_names_selected
                                                />
                                            </For>
                                        </div>
                                    }
                                        .into_any()
                                }
                            }}
                        </div>
                        <DialogActions>
                            <DialogCloseButton>"Cancel"</DialogCloseButton>
                            <Button
                                variant=ButtonVariant::Primary
                                disabled=selection_empty
                                loading=add_projects.pending()
                                on_click=submit
                            >
                                {move || {
                                    let count = project_session_names_selected.with(Vec::len);
                                    match count {
                                        0 => "Add".to_string(),
                                        1 => "Add 1 project".to_string(),
                                        _ => format!("Add {count} projects"),
                                    }
                                }}
                            </Button>
                        </DialogActions>
                    }
                        .into_any()
                }
            }}
        </Transition>
    }
}

#[component]
fn ProjectChoiceRow(
    choice: ProjectChoice,
    project_session_names_selected: RwSignal<Vec<SessionName>>,
) -> impl IntoView {
    let already_added = choice.already_added;
    let project_session_name_for_selection = choice.project_session_name.clone();
    let selected = Signal::derive(move || {
        project_session_names_selected.with(|project_session_names| {
            project_session_names.contains(&project_session_name_for_selection)
        })
    });
    let project_session_name_for_toggle = choice.project_session_name.clone();

    view! {
        <Card presentation=CardPresentation::List>
            <SettingsRow
                selected=selected
                disabled=already_added
                aria_pressed=selected
                on_click=Callback::new(move |()| {
                    project_session_names_selected
                        .update(|project_session_names| {
                            if let Some(position) = project_session_names
                                .iter()
                                .position(|project_session_name| {
                                    project_session_name == &project_session_name_for_toggle
                                })
                            {
                                project_session_names.remove(position);
                            } else {
                                project_session_names.push(project_session_name_for_toggle.clone());
                            }
                        });
                })
            >
                <ListItemText>
                    <span class="font-mono">{choice.project_session_name.to_string()}</span>
                    <span>{choice.path}</span>
                </ListItemText>
                {if already_added {
                    view! { <Badge tone=BadgeTone::Muted>"added"</Badge> }.into_any()
                } else {
                    view! { <RadioIndicator active=selected /> }.into_any()
                }}
            </SettingsRow>
        </Card>
    }
}

#[component]
fn PickerMessage(#[prop(into)] title: String, #[prop(into)] detail: String) -> impl IntoView {
    view! {
        <div class="mb-3.5">
            <NoticePanel>
                <p>{title}</p>
                <p class="mt-1.5 text-xs">{detail}</p>
            </NoticePanel>
        </div>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(project_session_name: &str, path: &str) -> ProjectChoice {
        ProjectChoice {
            project_session_name: SessionName::try_new(project_session_name.to_owned()).unwrap(),
            path: path.into(),
            already_added: false,
        }
    }

    #[test]
    fn project_choices_mark_projects_already_in_the_profile() {
        let projects = vec![
            Project::try_new("/home/user/projects/loom".into(), "loom").unwrap(),
            Project::try_new("/home/user/projects/mimux".into(), "mimux").unwrap(),
        ];

        assert_eq!(
            project_choices(
                &projects,
                &[SessionName::try_new("mimux".to_owned()).unwrap()],
            ),
            vec![
                ProjectChoice {
                    project_session_name: SessionName::try_new("loom".to_owned()).unwrap(),
                    path: "/home/user/projects/loom".into(),
                    already_added: false,
                },
                ProjectChoice {
                    project_session_name: SessionName::try_new("mimux".to_owned()).unwrap(),
                    path: "/home/user/projects/mimux".into(),
                    already_added: true,
                },
            ]
        );
    }

    #[test]
    fn project_filter_matches_name_or_path_without_case_sensitivity() {
        let project_choice = choice("MIMUX", "/home/user/projects/mimux");

        assert!(choice_matches_filter(&project_choice, ""));
        assert!(choice_matches_filter(&project_choice, "mimux"));
        assert!(choice_matches_filter(&project_choice, "MIMUX"));
        assert!(!choice_matches_filter(&project_choice, "notes"));
    }
}
