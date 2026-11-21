//! Starts the tasks marked in the tasks sheet as one `pwf session`: a floating Start button that
//! grows into the session panel.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;

use super::{
    task_list::TaskList,
    task_marks::TaskMarks,
    task_session_panel::{SessionTask, TaskSessionPanel, TaskStart},
};
use crate::shared::ui::lucide_icon::LucideIcon;

/// The marked tasks the list shows, in its order.
fn marked_tasks(list: &TaskList, marks: &TaskMarks) -> Vec<SessionTask> {
    marks
        .listed(list)
        .into_iter()
        .map(|task| SessionTask {
            id: task.id.clone(),
            title: task.title.clone(),
        })
        .collect()
}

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
                marks.with(|marks| marked_tasks(list, marks))
            })
        })
    });
    let listed_count = Memo::new(move |_| marked_tasks.with(Vec::len));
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
            <TaskSessionPanel
                tasks=marked_tasks
                unmark=Callback::new(move |id| marks.update(|marks| marks.unmark(&id)))
                title=Signal::derive(move || {
                    t_string!(i18n, tasks.session_title, count = listed_count.get()).to_owned()
                })
                summary=Signal::derive(move || {
                    t_string!(i18n, tasks.session_tasks, count = listed_count.get()).to_owned()
                })
                start=start.clone()
                on_close=Callback::new(move |()| panel_open.set(false))
                on_started=Callback::new(move |()| {
                    marks.try_update(TaskMarks::clear);
                })
            />
        </Show>
    }
}
