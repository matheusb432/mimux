//! A project's task list as the tasks sheet draws it, which the gallery renders without a server.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use pwf_models::task::TaskId;

use super::task_list::{TaskLine, TaskList, TaskSummary};
use crate::shared::ui::lucide_icon::LucideIcon;

#[component]
pub(crate) fn TaskLines(list: TaskList, select: Callback<Option<TaskId>>) -> impl IntoView {
    let i18n = use_i18n();
    let hidden = list.hidden;
    view! {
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
                                <TaskRow task dependent select />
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
fn TaskRow(task: TaskSummary, dependent: bool, select: Callback<Option<TaskId>>) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let id = task.id.clone();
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
        <button type="button" class="task-row" on:click=move |_| select.run(Some(id.clone()))>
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
