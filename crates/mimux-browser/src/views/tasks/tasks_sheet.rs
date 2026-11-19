//! A project's open pwf tasks, live, in a glass sheet over its workspace context's terminal, and
//! the task the sheet opens.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::{MimuxClient, tasks_request};
use mimux_i18n::use_i18n;
use mimux_models::{HostSession, ProjectId};
use pwf_models::task::TaskId;

use super::{
    task_changes_feed::use_task_changes,
    task_detail::{TaskDetail, TaskStart},
    task_lines::{TaskLines, TaskListHeading},
    task_list::{TaskList, list_request},
};
use crate::shared::{
    grpc::module_status_message,
    ui::{
        glass_sheet::{GlassSheet, GlassSheetBody, GlassSheetHeader},
        lucide_icon::LucideIcon,
        status_state::{StatusState, StatusStateVariant},
    },
};

/// What a workspace context shows of its project's tasks over its terminal.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub(crate) enum TasksSheetState {
    #[default]
    Closed,
    List,
    Task(TaskId),
}

impl TasksSheetState {
    pub(crate) const fn is_open(&self) -> bool {
        !matches!(self, Self::Closed)
    }

    const fn task(&self) -> Option<&TaskId> {
        match self {
            Self::Task(task) => Some(task),
            Self::Closed | Self::List => None,
        }
    }
}

/// What the sheet reads from and asks of its context's route.
#[derive(Clone, Copy)]
pub(crate) struct TasksSheetRoute {
    pub(crate) state: Signal<TasksSheetState>,
    /// Opens a task, or goes back to the list.
    pub(crate) select: Callback<Option<TaskId>>,
    pub(crate) close: Callback<()>,
}

#[component]
pub(crate) fn TasksSheet(
    project: ProjectId,
    /// The workspace context the sheet belongs to, whose machine a started task runs on.
    context: HostSession,
    route: TasksSheetRoute,
    /// Whether the context's terminal shows, which the sheet covers.
    #[prop(into)]
    shown: Signal<bool>,
    on_started: Callback<HostSession>,
) -> impl IntoView {
    let i18n = use_i18n();
    let state = route.state;
    let open = Signal::derive(move || shown.get() && state.with(TasksSheetState::is_open));
    let expanded = Signal::derive(move || state.with(|state| state.task().is_some()));
    view! {
        <GlassSheet
            open
            label=Signal::derive(move || t_string!(i18n, navigation.tasks).to_owned())
            on_close=route.close
            expanded
        >
            <TasksSheetContent project=project.clone() context=context.clone() route on_started />
        </GlassSheet>
    }
}

#[component]
fn TasksSheetContent(
    project: ProjectId,
    context: HostSession,
    route: TasksSheetRoute,
    on_started: Callback<HostSession>,
) -> impl IntoView {
    let Ok(tasks_project) = pwf_models::project::ProjectId::try_new(project.to_string()) else {
        return ().into_any();
    };
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let revision = use_task_changes(tasks_project);
    let list_project = project.clone();
    let list = LocalResource::new(move || {
        revision.track();
        let client = client.clone();
        let request = list_request(list_project.as_ref());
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
    let selected = Memo::new(move |_| route.state.with(|state| state.task().cloned()));
    let open_count = Signal::derive(move || {
        list.get()
            .and_then(Result::ok)
            .map(|list| list.open_count())
    });
    let close_label = Signal::derive(move || t_string!(i18n, common.close).to_owned());
    view! {
        <GlassSheetHeader close_label on_close=route.close>
            {move || match selected.get() {
                Some(id) => {
                    view! {
                        <button
                            type="button"
                            class="tasks-sheet-back"
                            aria-label=move || t_string!(i18n, tasks.back)
                            on:click=move |_| route.select.run(None)
                        >
                            <LucideIcon icon=icondata::LuChevronLeft size=20 />
                        </button>
                        <h2 class="tasks-sheet-title tasks-sheet-task-id">{id.to_string()}</h2>
                    }
                        .into_any()
                }
                None => view! { <TaskListHeading open_count /> }.into_any(),
            }}
        </GlassSheetHeader>
        <GlassSheetBody>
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
                        />
                    }
                        .into_any()
                }
                None => view! { <TaskListContent list select=route.select /> }.into_any(),
            }}
        </GlassSheetBody>
    }
    .into_any()
}

#[component]
fn TaskListContent(
    list: LocalResource<Result<TaskList, String>>,
    select: Callback<Option<TaskId>>,
) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        match list.get() {
        None => {
            view! { <StatusState message=t_string!(i18n, tasks.loading) variant=StatusStateVariant::Loading /> }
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
    }
    }
}
