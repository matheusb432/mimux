use biji_ui::components::dialog;
use leptos::prelude::*;
use models::{ProfileName, Project, SessionName};

use crate::{
    entities::profiles::{
        AddProfileProjects, invalidate_profile_queries, use_add_profile_projects, use_get_projects,
    },
    shared::{
        http::ClientApiError,
        toast::ToastContext,
        ui::{Badge, DialogActionButton, DialogActions, DialogCard, DialogIntro, EmptyState},
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectChoice {
    project_session_name: String,
    path: String,
    already_added: bool,
}

fn project_choices(
    projects: &[Project],
    profile_project_session_names: &[String],
) -> Vec<ProjectChoice> {
    projects
        .iter()
        .map(|project| {
            let project_session_name = project.session_name().as_ref().to_string();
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
        || choice.project_session_name.to_lowercase().contains(&filter)
        || choice.path.to_lowercase().contains(&filter)
}

#[component]
pub(super) fn AddProjectDialog(
    profile_name: String,
    profile_project_session_names: Signal<Vec<String>>,
) -> impl IntoView {
    let profile_name = RwSignal::new(
        ProfileName::try_new(profile_name).expect("profile data contains a valid name"),
    );

    view! {
        <dialog::Root class="flex-1">
            <dialog::Trigger class="w-full text-center bg-transparent border border-dashed border-line rounded-[7px] text-accent cursor-pointer text-[11px] font-semibold py-1.5 px-2.5 hover:border-accent">
                "+ Add project"
            </dialog::Trigger>
            <dialog::Overlay class="fixed inset-0 bg-[rgba(4,8,20,0.6)] z-20" />
            <dialog::Content class="fixed inset-0 z-[21] flex items-center justify-center p-5">
                <DialogCard>
                    <AddProjectForm profile_name profile_project_session_names />
                </DialogCard>
            </dialog::Content>
        </dialog::Root>
    }
}

#[component]
fn AddProjectForm(
    profile_name: RwSignal<ProfileName>,
    profile_project_session_names: Signal<Vec<String>>,
) -> impl IntoView {
    let dialog = dialog::use_dialog();
    let toasts = expect_context::<ToastContext>();
    let projects_resource = use_get_projects();
    let filter = RwSignal::new(String::new());
    let project_session_names_selected = RwSignal::new(Vec::<String>::new());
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
        let project_session_names = project_session_names_selected
            .get_untracked()
            .into_iter()
            .map(|project_session_name| {
                SessionName::try_new(project_session_name)
                    .expect("tracked projects have valid session names")
            })
            .collect::<Vec<_>>();
        if project_session_names.is_empty() {
            return;
        }
        add_projects.dispatch_local(AddProfileProjects {
            profile_name: profile_name.get_untracked(),
            project_session_names,
        });
    });

    view! {
        <DialogIntro
            title=format!("Add projects to \"{}\"", profile_name.get_untracked().as_str())
            description="Each tracked project opens as a terminal tab in its project directory."
        />
        <Transition fallback=move || {
            view! { <EmptyState>"loading..."</EmptyState> }
        }>
            {move || match projects_resource.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    view! {
                        <PickerMessage
                            title="Couldn't load tracked projects"
                            detail=error.to_string()
                        />
                        <RetryActions on_retry=Callback::new(move |()| {
                            invalidate_profile_queries();
                        }) />
                    }
                        .into_any()
                }
                Some(Ok(projects)) if projects.is_empty() => {
                    view! {
                        <PickerMessage
                            title="No tracked projects"
                            detail="Projects come from the project tracker on the host. Ad-hoc shells stay available from the New shell button in the terminal header."
                        />
                        <CloseActions />
                    }
                        .into_any()
                }
                Some(Ok(projects)) => {
                    let choices = project_choices(&projects, &profile_project_session_names.get());
                    view! {
                        <label class="block mb-2.5">
                            <span class="sr-only">"Filter projects"</span>
                            <input
                                class="w-full bg-bg border border-line rounded-[9px] text-text text-[15px] py-[11px] px-3 focus:outline-none focus:border-accent"
                                placeholder="Filter projects"
                                autofocus
                                prop:value=move || filter.get()
                                on:input=move |event| filter.set(event_target_value(&event))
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
                                        <div class="text-center text-faint text-[13px] py-7 px-3 border border-dashed border-line rounded-[9px]">
                                            "No projects match this filter."
                                        </div>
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
                            <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                                "Cancel"
                            </dialog::Close>
                            <DialogActionButton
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
                            </DialogActionButton>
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
    project_session_names_selected: RwSignal<Vec<String>>,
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
        <button
            type="button"
            class="flex items-center gap-2.5 w-full text-left border border-line bg-bg rounded-[9px] py-[9px] px-2.5 enabled:cursor-pointer disabled:opacity-55 disabled:cursor-default"
            class:border-accent=move || selected.get()
            prop:disabled=already_added
            aria-pressed=move || selected.get().to_string()
            on:click=move |_| {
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
            }
        >
            <span class="flex-1 min-w-0">
                <span class="block font-mono text-[12.5px] font-semibold">
                    {choice.project_session_name}
                </span>
                <span class="block text-[11px] text-faint overflow-hidden text-ellipsis whitespace-nowrap">
                    {choice.path}
                </span>
            </span>
            {if already_added {
                view! { <Badge>"added"</Badge> }.into_any()
            } else {
                view! {
                    <span class=move || {
                        if selected.get() {
                            "w-5 h-5 flex-none grid place-items-center rounded-full border-2 border-accent bg-accent text-bg text-xs font-bold"
                        } else {
                            "w-5 h-5 flex-none grid place-items-center rounded-full border-2 border-faint bg-transparent text-transparent text-xs font-bold"
                        }
                    }>"\u{2713}"</span>
                }
                    .into_any()
            }}
        </button>
    }
}

#[component]
fn PickerMessage(#[prop(into)] title: String, #[prop(into)] detail: String) -> impl IntoView {
    view! {
        <div class="text-center text-faint text-[13px] py-7 px-3 border border-dashed border-line rounded-[9px] mb-3.5">
            <p>{title}</p>
            <p class="text-[11.5px] mt-1.5">{detail}</p>
        </div>
    }
}

#[component]
fn CloseActions() -> impl IntoView {
    view! {
        <DialogActions>
            <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                "Close"
            </dialog::Close>
        </DialogActions>
    }
}

#[component]
fn RetryActions(on_retry: Callback<()>) -> impl IntoView {
    view! {
        <DialogActions>
            <dialog::Close class="rounded-[9px] border text-[13px] font-semibold py-[9px] px-3.5 cursor-pointer bg-bg border-line text-text">
                "Cancel"
            </dialog::Close>
            <DialogActionButton on_click=on_retry>"Retry"</DialogActionButton>
        </DialogActions>
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(project_session_name: &str, path: &str) -> ProjectChoice {
        ProjectChoice {
            project_session_name: project_session_name.into(),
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
            project_choices(&projects, &["mimux".into()]),
            vec![
                ProjectChoice {
                    project_session_name: "loom".into(),
                    path: "/home/user/projects/loom".into(),
                    already_added: false,
                },
                ProjectChoice {
                    project_session_name: "mimux".into(),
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
