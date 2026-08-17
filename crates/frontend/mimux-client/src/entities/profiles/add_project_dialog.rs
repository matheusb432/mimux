use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_i18n::{
    Locale, add_profile_projects_error_message, list_projects_error_message, use_i18n,
};
use mimux_models::{ProfileName, Project, ProjectId};

use crate::{
    entities::profiles::api::{
        add_profile_projects::{
            AddProfileProjects, AddProfileProjectsRequestError, use_add_profile_projects,
        },
        query::{ListProjectsRequestError, invalidate_profile_queries, use_list_projects},
    },
    shared::{
        http::client_api_error::{ClientApiError, EndpointApiError, log_request_error},
        toast::toast_context::ToastContext,
        ui::{
            badge::{Badge, BadgeTone},
            button::{Button, ButtonVariant},
            card::{Card, CardPresentation},
            dialog::{
                DialogActions, DialogCloseButton, DialogModal, DialogRoot, DialogRootPresentation,
                DialogTrigger, DialogTriggerPresentation, use_dialog_control,
            },
            list_item_text::ListItemText,
            notice_panel::NoticePanel,
            radio_indicator::RadioIndicator,
            settings_row::SettingsRow,
            status_state::{StatusState, StatusStateVariant},
            text_input::TextInput,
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
) -> impl IntoView {
    let i18n = use_i18n();

    view! {
        <DialogRoot presentation=DialogRootPresentation::Flexible>
            <DialogTrigger presentation=DialogTriggerPresentation::CompactDashed>
                {move || t_string!(i18n, add_project.trigger)}
            </DialogTrigger>
            <AddProjectDialogContent profile_name=profile_name.clone() profile_project_ids />
        </DialogRoot>
    }
}

#[component]
pub(crate) fn AddProjectDialogContent(
    profile_name: ProfileName,
    profile_project_ids: Signal<Vec<ProjectId>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let profile_name_label = profile_name.as_str().to_owned();
    let profile_name = RwSignal::new(profile_name);

    view! {
        <DialogModal
            title=td_string!(
                i18n.get_locale(),
                add_project.title,
                profile_name = profile_name_label.as_str()
            )
            description=t_string!(i18n, add_project.description)
        >
            <AddProjectForm profile_name profile_project_ids />
        </DialogModal>
    }
}

#[component]
fn AddProjectForm(
    profile_name: RwSignal<ProfileName>,
    profile_project_ids: Signal<Vec<ProjectId>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let dialog = use_dialog_control();
    let toasts = expect_context::<ToastContext>();
    let projects_resource = use_list_projects();
    let filter = RwSignal::new(String::new());
    let project_ids_selected = RwSignal::new(Vec::<ProjectId>::new());
    let selection_empty = Signal::derive(move || project_ids_selected.with(Vec::is_empty));
    let add_projects =
        use_add_profile_projects(move |result: Result<(), AddProfileProjectsRequestError>| {
            match result {
                Ok(()) => {
                    let count = project_ids_selected.with_untracked(Vec::len);
                    let saved_profile_name = profile_name.get_untracked();
                    toasts.success(td_string!(
                        i18n.get_locale_untracked(),
                        add_project.added,
                        count = count,
                        profile_name = saved_profile_name.as_str()
                    ));
                    project_ids_selected.set(Vec::new());
                    dialog.close();
                }
                Err(error) => {
                    log_request_error("adding projects to a profile failed", &error);
                    toasts.error(add_profile_projects_request_error_message(
                        i18n.get_locale_untracked(),
                        &error,
                    ));
                }
            }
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
                    message=t_string!(i18n, add_project.loading)
                    variant=StatusStateVariant::Loading
                />
            }
        }>
            {move || match projects_resource.get() {
                None => ().into_any(),
                Some(Err(error)) => {
                    log_request_error("loading tracked projects failed", &error);
                    view! {
                        <PickerMessage
                            title=t_string!(i18n, add_project.load_failed)
                            detail=list_projects_request_error_message(i18n.get_locale(), &error)
                        />
                        <DialogActions>
                            <DialogCloseButton>
                                {move || t_string!(i18n, common.cancel)}
                            </DialogCloseButton>
                            <Button
                                variant=ButtonVariant::Primary
                                on_click=Callback::new(move |()| invalidate_profile_queries())
                            >
                                {move || t_string!(i18n, common.retry)}
                            </Button>
                        </DialogActions>
                    }
                        .into_any()
                }
                Some(Ok(projects)) if projects.is_empty() => {
                    view! {
                        <PickerMessage
                            title=t_string!(i18n, add_project.no_tracked)
                            detail=t_string!(i18n, add_project.no_tracked_detail)
                        />
                        <DialogActions>
                            <DialogCloseButton>
                                {move || t_string!(i18n, common.close)}
                            </DialogCloseButton>
                        </DialogActions>
                    }
                        .into_any()
                }
                Some(Ok(projects)) => {
                    let choices = project_choices(&projects, &profile_project_ids.get());
                    view! {
                        <label class="block mb-2.5">
                            <span class="sr-only">
                                {move || t_string!(i18n, add_project.filter)}
                            </span>
                            <TextInput
                                value=filter
                                placeholder=t_string!(i18n, add_project.filter)
                                aria_label=t_string!(i18n, add_project.filter)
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
                                                <ProjectChoiceRow choice=choice project_ids_selected />
                                            </For>
                                        </div>
                                    }
                                        .into_any()
                                }
                            }}
                        </div>
                        <DialogActions>
                            <DialogCloseButton>
                                {move || t_string!(i18n, common.cancel)}
                            </DialogCloseButton>
                            <Button
                                variant=ButtonVariant::Primary
                                disabled=selection_empty
                                loading=add_projects.pending()
                                on_click=submit
                            >
                                {move || {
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
    let i18n = use_i18n();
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
                    view! {
                        <Badge tone=BadgeTone::Muted>
                            {move || t_string!(i18n, add_project.already_added)}
                        </Badge>
                    }
                        .into_any()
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

fn add_profile_projects_request_error_message(
    locale: Locale,
    error: &AddProfileProjectsRequestError,
) -> String {
    match error {
        EndpointApiError::Api { error, .. } => add_profile_projects_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn list_projects_request_error_message(locale: Locale, error: &ListProjectsRequestError) -> String {
    match error {
        EndpointApiError::Api { error, .. } => list_projects_error_message(locale, error),
        EndpointApiError::Client(error) => client_error_message(locale, error),
    }
}

fn client_error_message(locale: Locale, error: &ClientApiError) -> String {
    let message = match error {
        ClientApiError::InvalidRequest { .. } => {
            td_string!(locale, errors.client.invalid_request)
        }
        ClientApiError::Timeout => td_string!(locale, errors.client.timeout),
        ClientApiError::Transport => td_string!(locale, errors.client.transport),
        ClientApiError::InvalidResponse => {
            td_string!(locale, errors.client.invalid_response)
        }
    };
    message.to_owned()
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
                mimux_models::ProjectColor::default(),
            ),
            Project::new(
                ProjectId::try_new("MUX").unwrap(),
                mimux_models::ProjectName::try_new("mimux").unwrap(),
                mimux_models::ProjectMuxSessionName::try_new("mimux").unwrap(),
                mimux_models::ProjectPath::try_new("/home/user/projects/mimux").unwrap(),
                mimux_models::ProjectColor::default(),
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
}
