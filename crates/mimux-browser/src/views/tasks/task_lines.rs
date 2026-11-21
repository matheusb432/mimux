//! A project's task list as the tasks sheet draws it, where holding a task marks it for one
//! session and, while any is marked, a tap marks or unmarks a task instead of opening it.

use leptos::{html, prelude::*};
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use pwf_models::task::TaskId;

use super::{
    task_list::{TaskLine, TaskList, TaskSummary},
    task_marks::TaskMarks,
};
use crate::shared::ui::lucide_icon::LucideIcon;

/// Fewer tasks than this leave nothing to mark together, so the list does not offer it.
const TASK_MARKS_HINT_TASKS_MIN: usize = 2;

#[component]
pub(crate) fn TaskLines(
    list: TaskList,
    select: Callback<Option<TaskId>>,
    marks: RwSignal<TaskMarks>,
) -> impl IntoView {
    let i18n = use_i18n();
    let hidden = list.hidden;
    let markable = list
        .lines
        .iter()
        .filter(|line| matches!(line, TaskLine::Task { .. }))
        .count()
        >= TASK_MARKS_HINT_TASKS_MIN;
    let marking = Memo::new(move |_| !marks.with(TaskMarks::is_empty));
    view! {
        <Show when=move || markable && !marking.get()>
            <p class="tasks-sheet-hint">
                <LucideIcon icon=icondata::LuHand size=14 />
                {move || t_string!(i18n, tasks.hold_hint)}
            </p>
        </Show>
        <ul class="task-lines">
            {list
                .lines
                .into_iter()
                .map(|line| match line {
                    TaskLine::Group { name, members, depth } => {
                        view! {
                            <li class="task-group" style:--task-depth=depth.to_string()>
                                <span class="task-group-name">{name}</span>
                                <span class="task-group-count">{members}</span>
                            </li>
                        }
                            .into_any()
                    }
                    TaskLine::Task { task, depth, dependent } => {
                        let indent = if dependent { depth.saturating_sub(1) } else { depth };
                        view! {
                            <li class="task-line" style:--task-depth=indent.to_string()>
                                <TaskRow task dependent select marks />
                            </li>
                        }
                            .into_any()
                    }
                })
                .collect_view()}
        </ul>
        <Show when=move || { hidden > 0 }>
            <p class="task-lines-hidden">{move || t_string!(i18n, tasks.hidden, count = hidden)}</p>
        </Show>
        <Show when=move || marking.get()>
            <div class="task-lines-start-room" aria-hidden="true"></div>
        </Show>
    }
}

/// The sheet head's title while tasks are marked: how many, and Cancel, which unmarks them.
#[component]
pub(crate) fn MarkedTasksHeading(marks: RwSignal<TaskMarks>) -> impl IntoView {
    let i18n = use_i18n();
    let count = Memo::new(move |_| marks.with(TaskMarks::len));
    view! {
        <h2 class="tasks-sheet-title" aria-live="polite">
            {move || t_string!(i18n, tasks.marked, count = count.get())}
        </h2>
        <button
            type="button"
            class="tasks-sheet-cancel"
            on:click=move |_| marks.update(TaskMarks::clear)
        >
            {move || t_string!(i18n, common.cancel)}
        </button>
    }
}

/// The sheet head's title while it lists tasks, with how many are open once the list arrives.
#[component]
pub(crate) fn TaskListHeading(#[prop(into)] open_count: Signal<Option<u64>>) -> impl IntoView {
    let i18n = use_i18n();
    view! {
        <h2 class="tasks-sheet-title">{move || t_string!(i18n, navigation.tasks)}</h2>
        {move || {
            open_count
                .get()
                .map(|count| {
                    view! {
                        <span
                            class="tasks-sheet-count"
                            aria-label=move || t_string!(i18n, tasks.listed, count = count)
                        >
                            {count}
                        </span>
                    }
                })
        }}
    }
}

#[component]
fn TaskRow(
    task: TaskSummary,
    dependent: bool,
    select: Callback<Option<TaskId>>,
    marks: RwSignal<TaskMarks>,
) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let id = task.id.clone();
    let marking = Memo::new(move |_| !marks.with(TaskMarks::is_empty));
    let marked_id = id.clone();
    let marked = Memo::new(move |_| marks.with(|marks| marks.contains(&marked_id)));
    let blocked = Memo::new(move |_| marks.with(TaskMarks::is_full) && !marked.get());
    let row = NodeRef::<html::Button>::new();
    let held_id = id.clone();
    let on_hold = Callback::new(move |()| marks.update(|marks| marks.mark(&held_id)));
    #[cfg(target_arch = "wasm32")]
    crate::shared::ui::long_press::install(row, Some(on_hold));
    #[cfg(not(target_arch = "wasm32"))]
    let _ = on_hold;
    let chips: Vec<(&'static str, String)> = [
        task.running.then(|| {
            (
                "running",
                leptos_i18n::td_string!(locale, tasks.running).to_owned(),
            )
        }),
        task.waiting.then(|| {
            (
                "waiting",
                leptos_i18n::td_string!(locale, tasks.waiting).to_owned(),
            )
        }),
        task.priority.map(|tier| {
            (
                "priority",
                leptos_i18n::td_string!(locale, tasks.priority, tier = tier.as_ref()).to_owned(),
            )
        }),
    ]
    .into_iter()
    .flatten()
    .collect();
    view! {
        <button
            node_ref=row
            type="button"
            class="task-row"
            aria-pressed=move || marking.get().then(|| marked.get().to_string())
            aria-disabled=move || blocked.get().then_some("true")
            data-marked=move || marked.get().then_some("true")
            on:click=move |_| {
                if marking.get_untracked() {
                    let _ = marks.try_update(|marks| marks.toggle(&id));
                } else {
                    select.run(Some(id.clone()));
                }
            }
        >
            <Show when=move || marking.get()>
                <span class="task-row-mark" aria-hidden="true">
                    <Show when=move || marked.get()>
                        <LucideIcon icon=icondata::LuCheck size=14 />
                    </Show>
                </span>
            </Show>
            {dependent
                .then(|| {
                    view! {
                        <span class="task-row-dependent" aria-hidden="true">
                            <LucideIcon icon=icondata::LuCornerDownRight size=13 />
                        </span>
                    }
                })}
            <span class="task-row-body">
                <span class="task-row-head">
                    <span class="task-row-id">{task.id.to_string()}</span>
                    <span class="task-row-chips">
                        {chips
                            .into_iter()
                            .map(|(kind, label)| {
                                view! {
                                    <span class="task-chip" data-kind=kind>
                                        {label}
                                    </span>
                                }
                            })
                            .collect_view()}
                    </span>
                </span>
                <span class="task-row-title">{task.title}</span>
            </span>
        </button>
    }
}
