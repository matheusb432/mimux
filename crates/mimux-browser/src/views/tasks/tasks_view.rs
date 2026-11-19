//! A project workspace's Tasks section: the project's open pwf tasks, live, and the one the
//! route opens.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::{MimuxClient, tasks_request};
use mimux_i18n::use_i18n;
use mimux_models::{HostSession, ProjectId};
use pwf_models::task::TaskId;

use super::{
    task_changes_feed::use_task_changes,
    task_detail::{TaskDetail, TaskStart},
    task_lines::TaskLines,
    task_list::{TaskList, list_request},
};
use crate::shared::{
    grpc::module_status_message,
    ui::{
        app_bar::AppBar,
        screen::Screen,
        screen_body::ScreenBody,
        status_state::{StatusState, StatusStateVariant},
    },
};

#[component]
pub(crate) fn TasksView(
    project: ProjectId,
    /// The workspace context the section belongs to, whose machine a started task runs on.
    context: HostSession,
    /// The task the route opens.
    selected: Signal<Option<TaskId>>,
    select: Callback<Option<TaskId>>,
    on_started: Callback<HostSession>,
) -> impl IntoView {
    let Ok(tasks_project) = pwf_models::project::ProjectId::try_new(project.to_string()) else {
        return ().into_any();
    };
    let revision = use_task_changes(tasks_project);
    view! {
        {move || match selected.get() {
            Some(id) => {
                view! {
                    <TaskDetail
                        id
                        start=TaskStart {
                            project: project.clone(),
                            context: context.clone(),
                            on_started,
                        }
                        revision
                        on_back=Callback::new(move |()| select.run(None))
                    />
                }
                    .into_any()
            }
            None => view! { <TaskListScreen project=project.clone() revision select /> }.into_any(),
        }}
    }
    .into_any()
}

#[component]
fn TaskListScreen(
    project: ProjectId,
    revision: ReadSignal<u64>,
    select: Callback<Option<TaskId>>,
) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let list = LocalResource::new(move || {
        revision.track();
        let client = client.clone();
        let request = list_request(project.as_ref());
        let locale = i18n.get_locale_untracked();
        async move {
            let response = client
                .tasks()
                .list_tasks(tasks_request(request))
                .await
                .map_err(|status| module_status_message(locale, &status))?;
            TaskList::from_response(response.into_inner()).map_err(|error| error.to_string())
        }
    });
    view! {
        <Screen>
            <AppBar title=Signal::derive(move || t_string!(i18n, navigation.tasks).to_owned()) />
            <ScreenBody>
                {move || match list.get() {
                    None => {
                        view! {
                            <StatusState
                                message=t_string!(i18n, tasks.loading)
                                variant=StatusStateVariant::Loading
                            />
                        }
                            .into_any()
                    }
                    Some(Err(reason)) => {
                        view! {
                            <StatusState
                                message=t_string!(i18n, tasks.unavailable, reason = reason)
                                variant=StatusStateVariant::Error
                            />
                        }
                            .into_any()
                    }
                    Some(Ok(list)) if list.lines.is_empty() => {
                        view! { <StatusState message=t_string!(i18n, tasks.none) /> }.into_any()
                    }
                    Some(Ok(list)) => view! { <TaskLines list select /> }.into_any(),
                }}
            </ScreenBody>
        </Screen>
    }
}
