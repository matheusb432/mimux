//! Starts the tasks marked in the tasks sheet as one `pwf session`: a floating Start button that
//! grows into a panel listing the tasks and the command it runs, with Start to run it.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::task_session::TaskSessionTasks;

use super::{
    start_task::{session_command, session_tasks, start_session},
    task_detail::TaskStart,
    task_list::{TaskList, TaskSummary},
    task_marks::TaskMarks,
};
use crate::shared::{
    grpc::module_status_message,
    toast::toast_context::ToastContext,
    ui::{button::Button, lucide_icon::LucideIcon},
};

#[component]
pub(super) fn MarkedTasksStart(
    /// The sheet's list, which names the marked tasks and orders them.
    list: Memo<Option<TaskList>>,
    marks: RwSignal<TaskMarks>,
    start: TaskStart,
) -> impl IntoView {
    let i18n = use_i18n();
    let panel_open = RwSignal::new(false);
    let count = Memo::new(move |_| marks.with(TaskMarks::len));
    let full = Memo::new(move |_| marks.with(TaskMarks::is_full));
    let marks_max = marks.with_untracked(TaskMarks::marks_max);
    let marked_tasks = Memo::new(move |_| {
        list.with(|list| {
            list.as_ref().map_or_else(Vec::new, |list| {
                marks.with(|marks| marks.listed(list).into_iter().cloned().collect::<Vec<_>>())
            })
        })
    });
    view! {
        <Show when=move || !panel_open.get()>
            <Show when=move || full.get()>
                <p class="task-session-limit" role="status">
                    {move || t_string!(i18n, tasks.marks_full, count = marks_max)}
                </p>
            </Show>
            <button type="button" class="task-session-open" on:click=move |_| panel_open.set(true)>
                <LucideIcon icon=icondata::LuPlay size=16 />
                {move || t_string!(i18n, tasks.start_marked, count = count.get())}
            </button>
        </Show>
        <Show when=move || panel_open.get()>
            <MarkedTasksPanel marked_tasks marks start=start.clone() open=panel_open />
        </Show>
    }
}

/// The marked tasks, the command that starts them, and Start, over the bottom of the list.
#[component]
fn MarkedTasksPanel(
    marked_tasks: Memo<Vec<TaskSummary>>,
    marks: RwSignal<TaskMarks>,
    start: TaskStart,
    open: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let starting = RwSignal::new(false);
    let session = Memo::new(move |_| {
        marked_tasks.with(|tasks| {
            session_tasks(&tasks.iter().map(|task| task.id.clone()).collect::<Vec<_>>())
        })
    });
    let command = Memo::new(move |_| session.with(|tasks| tasks.as_ref().map(session_command)));
    let count = Memo::new(move |_| marked_tasks.with(Vec::len));
    let title = Signal::derive(move || t_string!(i18n, tasks.session_title, count = count.get()));
    let close = move || {
        if !starting.get_untracked() {
            open.set(false);
        }
    };
    let run = start_marked_tasks(session, marks, starting, start);
    view! {
        <div class="task-session-scrim" aria-hidden="true" on:click=move |_| close()></div>
        <section class="task-session-panel" role="dialog" aria-label=move || title.get()>
            <header class="task-session-head">
                <h3 class="task-session-title">{move || title.get()}</h3>
                <button
                    type="button"
                    class="task-session-close"
                    aria-label=move || t_string!(i18n, common.close)
                    disabled=move || starting.get()
                    on:click=move |_| close()
                >
                    <LucideIcon icon=icondata::LuX size=18 />
                </button>
            </header>
            <div class="task-session-body">
                <ul class="task-session-tasks">
                    <For
                        each=move || marked_tasks.get()
                        key=|task| task.id.clone()
                        children=move |task| view! { <MarkedTask task marks starting /> }
                    />
                </ul>
                <pre class="task-session-command">
                    <span class="task-session-prompt" aria-hidden="true">
                        "$ "
                    </span>
                    {move || command.get()}
                </pre>
            </div>
            <footer class="task-session-foot">
                <span class="task-session-summary">
                    <b>{move || t_string!(i18n, tasks.session_tasks, count = count.get())}</b>
                    <span>{move || t_string!(i18n, tasks.session_where)}</span>
                </span>
                <Button
                    loading=starting
                    disabled=Signal::derive(move || command.with(Option::is_none))
                    on_click=run
                >
                    <LucideIcon icon=icondata::LuPlay size=16 />
                    {move || t_string!(i18n, tasks.start)}
                </Button>
            </footer>
        </section>
    }
}

/// Runs the session once at a time: a started session clears the marks and opens, and a failure
/// says why while the marks stay.
fn start_marked_tasks(
    session: Memo<Option<TaskSessionTasks>>,
    marks: RwSignal<TaskMarks>,
    starting: RwSignal<bool>,
    start: TaskStart,
) -> Callback<()> {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    Callback::new(move |()| {
        if starting.get_untracked() {
            return;
        }
        let Some(tasks) = session.get_untracked() else {
            return;
        };
        starting.set(true);
        let (client, start) = (client.clone(), start.clone());
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let started = start_session(&client, &start.context, &start.project, &tasks).await;
            starting.try_set(false);
            match started {
                Ok(session) => {
                    marks.try_update(TaskMarks::clear);
                    start.on_started.run(session);
                }
                Err(status) => {
                    let ids = tasks
                        .ids()
                        .iter()
                        .map(AsRef::as_ref)
                        .collect::<Vec<&str>>()
                        .join(", ");
                    let reason = module_status_message(locale, &status);
                    toasts.error(td_string!(
                        locale,
                        tasks.start_failed,
                        id = ids,
                        reason = reason
                    ));
                }
            }
        });
    })
}

/// A marked task in the panel, with a button that unmarks it.
#[component]
fn MarkedTask(
    task: TaskSummary,
    marks: RwSignal<TaskMarks>,
    starting: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let id = task.id.clone();
    let shown_id = id.to_string();
    let label_id = shown_id.clone();
    view! {
        <li class="task-session-task">
            <span class="task-session-task-id">{shown_id}</span>
            <span class="task-session-task-title">{task.title}</span>
            <button
                type="button"
                class="task-session-unmark"
                aria-label=move || t_string!(i18n, tasks.unmark, id = label_id.clone())
                disabled=move || starting.get()
                on:click=move |_| marks.update(|marks| marks.unmark(&id))
            >
                <LucideIcon icon=icondata::LuX size=15 />
            </button>
        </li>
    }
}
