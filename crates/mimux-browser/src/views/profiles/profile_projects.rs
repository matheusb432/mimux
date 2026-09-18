use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{add_profile_projects_error_message, list_projects_error_message, use_i18n};
use mimux_models::{ProfileId, ProfileName, Project, ProjectId};
use mimux_ui_contracts::test_ids;

use crate::{
    shared::{
        grpc::{RequestError, report_request_error},
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            checkbox::Checkbox,
            dialog::{
                DialogActions, DialogModal, DialogModalSize, DialogRoot, DialogRootPresentation,
                DialogTrigger, DialogTriggerPresentation, use_dialog_control,
            },
            icon_button::{IconButton, IconButtonVariant},
            list_item_text::ListItemText,
            lucide_icon::LucideIcon,
            notice_panel::NoticePanel,
            selection_list::SelectionList,
            status_state::{StatusState, StatusStateVariant},
            text_input::TextInput,
        },
    },
    views::{
        profiles::api::{
            add_profile_projects::{AddProfileProjects, use_add_profile_projects},
            query::invalidate_profile_queries,
        },
        projects::api::query::invalidate_project_queries,
    },
};

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProjectChoice {
    project_id: ProjectId,
    path: String,
    already_added: bool,
}

#[derive(Clone, Copy)]
enum AddProjectSubmission {
    Persisted {
        profile_id: ProfileId,
        profile_name: RwSignal<ProfileName>,
    },
    Draft(Callback<Vec<ProjectId>>),
}

fn project_choices(projects: &[Project], profile_project_ids: &[ProjectId]) -> Vec<ProjectChoice> {
    projects
        .iter()
        .filter(|project| project.is_enabled())
        .map(|project| {
            let project_id = project.id().clone();
            ProjectChoice {
                path: project.path().to_string(),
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
pub(crate) fn AddProjectDialog(
    profile_name: ProfileName,
    profile_project_ids: Signal<Vec<ProjectId>>,
    projects_resource: LocalResource<Result<Vec<Project>, RequestError>>,
    on_add: Callback<Vec<ProjectId>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let profile_name_label = String::from(profile_name);

    view! {
        <DialogRoot presentation=DialogRootPresentation::Flexible>
            <DialogTrigger
                presentation=DialogTriggerPresentation::CompactDashed
                test_id=test_ids::PROFILE_ADD_PROJECT_TRIGGER.value()
            >
                {move || t_string!(i18n, add_project.trigger)}
            </DialogTrigger>
            <AddProjectForm
                title=td_string!(
                    i18n.get_locale(), add_project.title, profile_name = profile_name_label.as_str()
                )
                submission=AddProjectSubmission::Draft(on_add)
                profile_project_ids
                projects_resource
            />
        </DialogRoot>
    }
}

#[component]
pub(crate) fn AddProjectDialogContent(
    profile_id: ProfileId,
    profile_name: ProfileName,
    appearance: mimux_models::profiles::appearance::ProfileAppearance,
    profile_project_ids: Signal<Vec<ProjectId>>,
    projects_resource: LocalResource<Result<Vec<Project>, RequestError>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let profile_name_label = profile_name.as_str().to_owned();
    let profile_name = RwSignal::new(profile_name);

    view! {
        <AddProjectForm
            title=td_string!(
                i18n.get_locale(), add_project.title, profile_name = profile_name_label.as_str()
            )
            title_icon=ViewFn::from(move || {
                view! { <super::profile_appearance::ProfileAppearanceMark appearance /> }
            })
            submission=AddProjectSubmission::Persisted {
                profile_id,
                profile_name,
            }
            profile_project_ids
            projects_resource
        />
    }
}

#[component]
fn AddProjectForm(
    #[prop(into)] title: String,
    #[prop(optional)] title_icon: Option<ViewFn>,
    submission: AddProjectSubmission,
    profile_project_ids: Signal<Vec<ProjectId>>,
    projects_resource: LocalResource<Result<Vec<Project>, RequestError>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let toasts = expect_context::<ToastContext>();
    let filter = RwSignal::new(String::new());
    let project_ids_selected = RwSignal::new(Vec::<ProjectId>::new());
    Effect::new(move |previous| {
        let open = dialog.is_open();
        if open && previous != Some(true) {
            filter.set(String::new());
            project_ids_selected.set(Vec::new());
        }
        open
    });
    let selection_empty = Signal::derive(move || project_ids_selected.with(Vec::is_empty));
    let add_projects = use_add_profile_projects(move |result| match result {
        Ok(()) => {
            let count = project_ids_selected.with_untracked(Vec::len);
            if let AddProjectSubmission::Persisted { profile_name, .. } = submission {
                let saved_profile_name = profile_name.get_untracked();
                toasts.success(td_string!(
                    i18n.get_locale_untracked(),
                    add_project.added,
                    count = count,
                    profile_name = saved_profile_name.as_str()
                ));
            }
            project_ids_selected.set(Vec::new());
            dialog.close();
        }
        Err(error) => {
            toasts.error(report_request_error(
                "adding projects to a profile failed",
                i18n.get_locale_untracked(),
                &error,
                add_profile_projects_error_message,
            ));
        }
    });
    let add_projects_pending = Signal::derive(move || match submission {
        AddProjectSubmission::Persisted { .. } => add_projects.pending().get(),
        AddProjectSubmission::Draft(_) => false,
    });

    let submit = Callback::new(move |()| {
        let project_ids = project_ids_selected.get_untracked();
        if project_ids.is_empty() {
            return;
        }
        match submission {
            AddProjectSubmission::Persisted { profile_id, .. } => {
                add_projects.dispatch_local(AddProfileProjects {
                    profile_id,
                    project_ids,
                });
            }
            AddProjectSubmission::Draft(on_add) => {
                on_add.run(project_ids);
                project_ids_selected.set(Vec::new());
                dialog.close();
            }
        }
    });

    view! {
        <DialogModal
            title
            description=""
            title_icon=title_icon
            size=DialogModalSize::Expanded
            close_label=t_string!(i18n, common.close)
            close_disabled=add_projects_pending
        >
            <Transition fallback=move || {
                view! {
                    <StatusState
                        message=t_string!(i18n, add_project.loading)
                        variant=StatusStateVariant::Loading
                    />
                }
            }>
                {move || match projects_resource.get() {
                    None => ().into_any(),
                    Some(Err(error)) => {
                        view! {
                            <PickerMessage
                                title=t_string!(i18n, add_project.load_failed)
                                detail=report_request_error(
                                    "loading tracked projects failed",
                                    i18n.get_locale(),
                                    &error,
                                    list_projects_error_message,
                                )
                            />
                        }
                            .into_any()
                    }
                    Some(
                        Ok(projects),
                    ) if project_choices(&projects, &profile_project_ids.get()).is_empty() => {

                        view! {
                            <PickerMessage
                                title=t_string!(i18n, add_project.no_tracked)
                                detail=t_string!(i18n, add_project.no_tracked_detail)
                            />
                        }
                            .into_any()
                    }
                    Some(Ok(projects)) => {
                        let choices = StoredValue::new(
                            project_choices(&projects, &profile_project_ids.get()),
                        );
                        let filter_control = ViewFn::from(move || {
                            view! {
                                <div class="pb-3">
                                    <TextInput
                                        disabled=add_projects_pending
                                        value=filter
                                        on_input=Callback::new(move |value| filter.set(value))
                                        placeholder=t_string!(i18n, add_project.filter)
                                        aria_label=t_string!(i18n, add_project.filter)
                                        autofocus=true
                                    />
                                </div>
                            }
                        });
                        view! {
                            <SelectionList filter=filter_control>
                                <div class="p-2.5">
                                    {move || {
                                        let filter = filter.get();
                                        let choices_filtered = choices
                                            .with_value(|choices| {
                                                choices
                                                    .iter()
                                                    .filter(|choice| { choice_matches_filter(choice, &filter) })
                                                    .cloned()
                                                    .collect::<Vec<_>>()
                                            });
                                        if choices_filtered.is_empty() {
                                            view! {
                                                <NoticePanel>
                                                    {move || t_string!(i18n, add_project.no_matches)}
                                                </NoticePanel>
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
                                                        <ProjectChoiceCheckbox
                                                            choice=choice
                                                            project_ids_selected
                                                            pending=add_projects_pending
                                                        />
                                                    </For>
                                                </div>
                                            }
                                                .into_any()
                                        }
                                    }}
                                </div>
                            </SelectionList>
                        }
                            .into_any()
                    }
                }}
            </Transition>
            <DialogActions slot:actions>
                <Show when=move || projects_resource.with(|result| matches!(result, Some(Err(_))))>

                    <IconButton
                        aria_label_signal=Signal::derive(move || { t_string!(i18n, common.retry) })
                        on_click=Callback::new(move |()| {
                            invalidate_project_queries();
                            invalidate_profile_queries();
                        })
                    >
                        <LucideIcon icon=icondata::LuRotateCw size=24 />
                    </IconButton>

                </Show>
                <Show when=move || {
                    projects_resource
                        .with(|result| {
                            result
                                .as_ref()
                                .is_some_and(|result| {
                                    result
                                        .as_ref()
                                        .is_ok_and(|projects| {
                                            !project_choices(projects, &profile_project_ids.get())
                                                .is_empty()
                                        })
                                })
                        })
                }>

                    <IconButton
                        variant=IconButtonVariant::Primary
                        aria_label_signal=Signal::derive(move || {
                            let count = project_ids_selected.with(Vec::len);
                            match count {
                                0 => t_string!(i18n, add_project.add).to_owned(),
                                _ => {
                                    td_string!(
                                        i18n.get_locale(),
                                            add_project.add_count,
                                            count = count
                                    )
                                }
                            }
                        })
                        disabled=selection_empty
                        aria_busy=add_projects_pending
                        on_click=submit
                    >
                        <LucideIcon icon=icondata::LuPlus size=24 />
                    </IconButton>

                </Show>
            </DialogActions>
        </DialogModal>
    }
}

#[component]
fn ProjectChoiceCheckbox(
    choice: ProjectChoice,
    project_ids_selected: RwSignal<Vec<ProjectId>>,
    pending: Signal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let already_added = choice.already_added;
    let accessible_label = format!("{} {}", choice.project_id, choice.path);
    let test_id = test_ids::profile_project_option(choice.project_id.as_ref());
    let project_id_for_selection = choice.project_id.clone();
    let checked = Signal::derive(move || {
        already_added
            || project_ids_selected
                .with(|project_ids| project_ids.contains(&project_id_for_selection))
    });
    let project_id_for_change = choice.project_id.clone();

    view! {
        <Checkbox
            attr:data-testid=test_id
            checked
            disabled=Signal::derive(move || already_added || pending.get())
            aria_label=accessible_label
            on_change=Callback::new(move |checked| {
                project_ids_selected
                    .update(|project_ids| {
                        if checked && !project_ids.contains(&project_id_for_change) {
                            project_ids.push(project_id_for_change.clone());
                        } else if !checked {
                            project_ids.retain(|project_id| project_id != &project_id_for_change);
                        }
                    });
            })
        >
            <ListItemText>
                <span class="font-mono">{choice.project_id.to_string()}</span>
                <span>{choice.path}</span>
            </ListItemText>
            {already_added
                .then(|| {
                    view! {
                        <Badge tone=BadgeTone::Muted>
                            {move || t_string!(i18n, add_project.already_added)}
                        </Badge>
                    }
                })}
        </Checkbox>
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
            Project::new(
                ProjectId::try_new("LOM").unwrap(),
                mimux_models::ProjectName::try_new("loom").unwrap(),
                mimux_models::ProjectMuxSessionName::try_new("loom").unwrap(),
                mimux_models::ProjectPath::try_new("/home/user/projects/loom").unwrap(),
                Some(mimux_models::ProjectColor::default()),
                mimux_models::ProjectStatus::Enabled,
            ),
            Project::new(
                ProjectId::try_new("MUX").unwrap(),
                mimux_models::ProjectName::try_new("mimux").unwrap(),
                mimux_models::ProjectMuxSessionName::try_new("mimux").unwrap(),
                mimux_models::ProjectPath::try_new("/home/user/projects/mimux").unwrap(),
                Some(mimux_models::ProjectColor::default()),
                mimux_models::ProjectStatus::Enabled,
            ),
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

    #[test]
    fn project_choices_exclude_disabled_projects() {
        let projects = [Project::new(
            ProjectId::try_new("MUX").unwrap(),
            mimux_models::ProjectName::try_new("mimux").unwrap(),
            mimux_models::ProjectMuxSessionName::try_new("mimux").unwrap(),
            mimux_models::ProjectPath::try_new("/home/user/projects/mimux").unwrap(),
            None,
            mimux_models::ProjectStatus::Disabled,
        )];

        assert!(project_choices(&projects, &[]).is_empty());
    }
}
