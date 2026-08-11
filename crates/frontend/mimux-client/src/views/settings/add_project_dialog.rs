use leptos::prelude::*;
use mimux_models::{ProfileName, Project, ProjectId};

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
    project_id: ProjectId,
    path: String,
    already_added: bool,
}

fn project_choices(projects: &[Project], profile_project_ids: &[ProjectId]) -> Vec<ProjectChoice> {
    projects
        .iter()
        .map(|project| {
            let project_id = project.id().clone();
            ProjectChoice {
                path: project.path().display().to_string(),
                already_added: profile_project_ids.contains(&project_id),
                project_id,
            }
        })
        .collect()
}

fn choice_matches_filter(choice: &ProjectChoice, filter: &str) -> bool {
    let filter = filter.trim().to_lowercase();
    filter.is_empty()
        || choice.project_id.as_ref().to_lowercase().contains(&filter)
        || choice.path.to_lowercase().contains(&filter)
}

#[component]
pub(super) fn AddProjectDialog(
    profile_name: ProfileName,
    profile_project_ids: Signal<Vec<ProjectId>>,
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
                <AddProjectForm profile_name profile_project_ids />
            </DialogModal>
        </DialogRoot>
    }
}

#[component]
fn AddProjectForm(
    profile_name: RwSignal<ProfileName>,
    profile_project_ids: Signal<Vec<ProjectId>>,
) -> impl IntoView {
    let dialog = use_dialog_control();
    let toasts = expect_context::<ToastContext>();
    let projects_resource = use_list_projects();
    let filter = RwSignal::new(String::new());
    let project_ids_selected = RwSignal::new(Vec::<ProjectId>::new());
    let selection_empty = Signal::derive(move || project_ids_selected.with(Vec::is_empty));
    let add_projects =
        use_add_profile_projects(move |result: Result<(), ClientApiError>| match result {
            Ok(()) => {
                let count = project_ids_selected.with_untracked(Vec::len);
                let noun = if count == 1 { "project" } else { "projects" };
                toasts.success(format!(
                    "Added {count} {noun} to \"{}\"",
                    profile_name.get_untracked().as_str()
                ));
                project_ids_selected.set(Vec::new());
                dialog.close();
            }
            Err(error) => toasts.error(error.to_string()),
        });

    let submit = Callback::new(move |()| {
        let project_ids = project_ids_selected.get_untracked();
        if project_ids.is_empty() {
            return;
        }
        add_projects.dispatch_local(AddProfileProjects {
            profile_name: profile_name.get_untracked(),
            project_ids,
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
                    let choices = project_choices(&projects, &profile_project_ids.get());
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
                                                key=|choice| choice.project_id.clone()
                                                let:choice
                                            >
                                                <ProjectChoiceRow choice=choice project_ids_selected />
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
                                    let count = project_ids_selected.with(Vec::len);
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
    project_ids_selected: RwSignal<Vec<ProjectId>>,
) -> impl IntoView {
    let already_added = choice.already_added;
    let project_id_for_selection = choice.project_id.clone();
    let selected = Signal::derive(move || {
        project_ids_selected.with(|project_ids| project_ids.contains(&project_id_for_selection))
    });
    let project_id_for_toggle = choice.project_id.clone();

    view! {
        <Card presentation=CardPresentation::List>
            <SettingsRow
                selected=selected
                disabled=already_added
                aria_pressed=selected
                on_click=Callback::new(move |()| {
                    project_ids_selected
                        .update(|project_ids| {
                            if let Some(position) = project_ids
                                .iter()
                                .position(|project_id| { project_id == &project_id_for_toggle })
                            {
                                project_ids.remove(position);
                            } else {
                                project_ids.push(project_id_for_toggle.clone());
                            }
                        });
                })
            >
                <ListItemText>
                    <span class="font-mono">{choice.project_id.to_string()}</span>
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

    fn choice(project_id: &str, path: &str) -> ProjectChoice {
        ProjectChoice {
            project_id: ProjectId::try_new(project_id.to_owned()).unwrap(),
            path: path.into(),
            already_added: false,
        }
    }

    #[test]
    fn project_choices_mark_projects_already_in_the_profile() {
        let projects = vec![
            Project::try_new(
                ProjectId::try_new("LOM").unwrap(),
                mimux_models::ProjectName::try_new("loom").unwrap(),
                mimux_models::ProjectMuxSessionName::try_new("loom").unwrap(),
                "/home/user/projects/loom".into(),
                mimux_models::ProjectColor::default(),
            )
            .unwrap(),
            Project::try_new(
                ProjectId::try_new("MUX").unwrap(),
                mimux_models::ProjectName::try_new("mimux").unwrap(),
                mimux_models::ProjectMuxSessionName::try_new("mimux").unwrap(),
                "/home/user/projects/mimux".into(),
                mimux_models::ProjectColor::default(),
            )
            .unwrap(),
        ];

        assert_eq!(
            project_choices(&projects, &[ProjectId::try_new("MUX").unwrap()],),
            vec![
                ProjectChoice {
                    project_id: ProjectId::try_new("LOM").unwrap(),
                    path: "/home/user/projects/loom".into(),
                    already_added: false,
                },
                ProjectChoice {
                    project_id: ProjectId::try_new("MUX").unwrap(),
                    path: "/home/user/projects/mimux".into(),
                    already_added: true,
                },
            ]
        );
    }

    #[test]
    fn project_filter_matches_name_or_path_without_case_sensitivity() {
        let project_choice = choice("MUX", "/home/user/projects/mimux");

        assert!(choice_matches_filter(&project_choice, ""));
        assert!(choice_matches_filter(&project_choice, "mimux"));
        assert!(choice_matches_filter(&project_choice, "MIMUX"));
        assert!(!choice_matches_filter(&project_choice, "notes"));
    }
}
