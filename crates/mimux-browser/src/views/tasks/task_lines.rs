//! A project's task list as the Tasks section draws it, which the gallery renders without a
//! server.

use leptos::prelude::*;
use leptos_i18n::t_string;
use mimux_i18n::use_i18n;
use pwf_models::task::TaskId;

use super::task_list::{TaskLine, TaskList, TaskSummary};
use crate::shared::ui::list_row::ListRow;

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
                    TaskLine::Task { task, depth } => {
                        view! {
                            <li class="task-line" style:--task-depth=depth.to_string()>
                                <TaskRow task select />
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

#[component]
fn TaskRow(task: TaskSummary, select: Callback<Option<TaskId>>) -> impl IntoView {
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
        <ListRow on_click=Callback::new(move |()| select.run(Some(id.clone())))>
            <span class="task-row">
                <span class="task-row-id">{task.id.to_string()}</span>
                <span class="task-row-title">{task.title}</span>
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
        </ListRow>
    }
}
