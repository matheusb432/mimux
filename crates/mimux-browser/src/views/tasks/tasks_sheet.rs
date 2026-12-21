//! A project's open pwf tasks, live, in a glass sheet over its workspace context's terminal, and
//! the task the sheet opens.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_client::{MimuxClient, tasks_request};
use mimux_i18n::{Locale, use_i18n};
use mimux_models::{HostSession, ProjectId, task_session::SESSION_TASKS_MAX};
use pwf_models::task::TaskId;
use tonic::{Code, Status};

use super::{
    task_changes_feed::use_task_changes,
    task_detail::TaskDetail,
    task_lines::{MarkedTasksHeading, TaskLines, TaskListHeading},
    task_list::{TaskList, list_request},
    task_marks::TaskMarks,
    task_session_panel::{SessionTask, TaskSessionPanel, TaskStart},
    task_session_start::MarkedTasksStart,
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

/// Why the sheet shows no list of tasks.
#[derive(Clone, Debug, Eq, PartialEq)]
enum TaskListFailure {
    /// pwf has no project with the workspace project's ID.
    ProjectUnknown,
    Unavailable {
        reason: String,
    },
}

impl TaskListFailure {
    /// The project is the only record a listing names, so nothing else can be missing.
    fn from_status(locale: Locale, status: &Status) -> Self {
        if status.code() == Code::NotFound {
            Self::ProjectUnknown
        } else {
            Self::Unavailable {
                reason: module_status_message(locale, status),
            }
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
    let marks = RwSignal::new(TaskMarks::new(SESSION_TASKS_MAX));
    let marking = Memo::new(move |_| !marks.with(TaskMarks::is_empty));
    Effect::new(move |_| {
        if !open.get() && marks.with_untracked(|marks| !marks.is_empty()) {
            marks.update(TaskMarks::clear);
        }
    });
    let expanded =
        Signal::derive(move || state.with(|state| state.task().is_some()) || marking.get());
    view! {
        <GlassSheet
            open
            label=Signal::derive(move || t_string!(i18n, navigation.tasks).to_owned())
            on_close=route.close
            expanded
        >
            <TasksSheetContent
                project=project.clone()
                context=context.clone()
                route
                marks
                on_started
            />
        </GlassSheet>
    }
}

#[component]
fn TasksSheetContent(
    project: ProjectId,
    context: HostSession,
    route: TasksSheetRoute,
    /// The tasks marked for one session, which taps on rows toggle while any is marked.
    marks: RwSignal<TaskMarks>,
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
                .map_err(|status| TaskListFailure::from_status(locale, &status))?;
            TaskList::from_response(response.into_inner()).map_err(|error| {
                TaskListFailure::Unavailable {
                    reason: error.to_string(),
                }
            })
        }
    });
    let selected = Memo::new(move |_| route.state.with(|state| state.task().cloned()));
    // A read that returns what the sheet already shows keeps its rows, and a press held on one.
    let read = Memo::new(move |_| list.get());
    let listed = Memo::new(move |_| read.get().and_then(Result::ok));
    Effect::new(move |_| {
        listed.with(|listed| {
            if let Some(listed) = listed
                && marks.with_untracked(|marks| marks.listed(listed).len() != marks.len())
            {
                marks.update(|marks| marks.retain_listed(listed));
            }
        });
    });
    let open_count =
        Signal::derive(move || listed.with(|list| list.as_ref().map(TaskList::open_count)));
    let marking = Memo::new(move |_| !marks.with(TaskMarks::is_empty));
    let close_label = Signal::derive(move || t_string!(i18n, common.close).to_owned());
    let start = TaskStart {
        project,
        context,
        on_started,
        session_options: RwSignal::new(None),
    };
    // The task whose Start panel shows over its view.
    let task_start = RwSignal::new(None::<SessionTask>);
    Effect::new(move |_| {
        let selected = selected.get();
        if task_start.with_untracked(|shown| {
            shown
                .as_ref()
                .is_some_and(|shown| Some(&shown.id) != selected.as_ref())
        }) {
            task_start.set(None);
        }
    });
    let detail_start = start.clone();
    let marked_start = start.clone();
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
                None if marking.get() => view! { <MarkedTasksHeading marks /> }.into_any(),
                None => view! { <TaskListHeading open_count /> }.into_any(),
            }}
        </GlassSheetHeader>
        <GlassSheetBody>
            {move || match selected.get() {
                Some(id) => {
                    view! {
                        <TaskDetail
                            id
                            on_start=Callback::new(move |task| task_start.set(Some(task)))
                            revision
                        />
                    }
                        .into_any()
                }
                None => view! { <TaskListContent list=read select=route.select marks /> }.into_any(),
            }}
        </GlassSheetBody>
        <Show when=move || selected.with(Option::is_none) && marking.get()>
            <MarkedTasksStart list=listed marks start=marked_start.clone() />
        </Show>
        {move || {
            task_start
                .get()
                .map(|task| {
                    let id = task.id.to_string();
                    view! {
                        <TaskSessionPanel
                            tasks=Signal::stored(vec![task])
                            title=t_string!(i18n, tasks.single_title, id = id.clone()).to_owned()
                            summary=id
                            start=detail_start.clone()
                            on_close=Callback::new(move |()| task_start.set(None))
                        />
                    }
                })
        }}
    }
    .into_any()
}

#[component]
fn TaskListContent(
    list: Memo<Option<Result<TaskList, TaskListFailure>>>,
    select: Callback<Option<TaskId>>,
    marks: RwSignal<TaskMarks>,
) -> impl IntoView {
    let i18n = use_i18n();
    move || {
        match list.get() {
        None => {
            view! { <StatusState message=t_string!(i18n, tasks.loading) variant=StatusStateVariant::Loading /> }
                .into_any()
        }
        Some(Err(TaskListFailure::ProjectUnknown)) => {
            view! { <StatusState message=t_string!(i18n, tasks.project_unknown) /> }.into_any()
        }
        Some(Err(TaskListFailure::Unavailable { reason })) => {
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
        Some(Ok(list)) => view! { <TaskLines list select marks /> }.into_any(),
    }
    }
}

#[cfg(test)]
mod tests {
    use mimux_i18n::Locale;
    use tonic::Status;

    use super::TaskListFailure;

    #[test]
    fn a_project_pwf_does_not_know_is_no_failed_read() {
        assert_eq!(
            TaskListFailure::from_status(Locale::en, &Status::not_found("project not found: QLL")),
            TaskListFailure::ProjectUnknown
        );
        assert_eq!(
            TaskListFailure::from_status(Locale::en, &Status::internal("database is locked")),
            TaskListFailure::Unavailable {
                reason: "database is locked".to_owned()
            }
        );
    }
}
