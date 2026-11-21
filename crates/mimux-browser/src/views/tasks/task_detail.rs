//! One task, read in full, with Start to open the panel that starts an agent on it.

use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_client::{MimuxClient, tasks_request};
use mimux_i18n::use_i18n;
use pwf_models::task::TaskId;
use pwf_wire::pb;

use super::{
    task_list::{effort, priority},
    task_markdown::task_body_html,
    task_session_panel::SessionTask,
};
use crate::shared::{
    grpc::module_status_message,
    ui::{
        button::Button,
        status_state::{StatusState, StatusStateVariant},
    },
};

/// Reads `id` again after each change the revision counts, keeping why a read failed.
fn use_task(id: TaskId, revision: ReadSignal<u64>) -> LocalResource<Result<pb::Task, String>> {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    LocalResource::new(move || {
        revision.track();
        let request = tasks_request(pb::GetTaskRequest { id: id.to_string() });
        let client = client.clone();
        let locale = i18n.get_locale_untracked();
        async move {
            let response = client
                .tasks()
                .get_task(request)
                .await
                .map_err(|status| module_status_message(locale, &status))?;
            response
                .into_inner()
                .task
                .ok_or_else(|| td_string!(locale, errors.client.invalid_response).to_owned())
        }
    })
}

/// The task's content under the head that names it.
#[component]
pub(super) fn TaskDetail(
    id: TaskId,
    /// Opens the panel that starts the task.
    on_start: Callback<SessionTask>,
    /// Counts changes to the project's tasks, so the task reads again after one.
    revision: ReadSignal<u64>,
) -> impl IntoView {
    let i18n = use_i18n();
    let task = use_task(id.clone(), revision);
    let shown_id = id.to_string();
    view! {
        {move || match task.get() {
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
                let message = t_string!(
                    i18n, tasks.read_failed, id = shown_id.clone(), reason = reason
                );
                view! { <StatusState message variant=StatusStateVariant::Error /> }.into_any()
            }
            Some(Ok(task)) => {
                let started = SessionTask {
                    id: id.clone(),
                    title: task.title.clone(),
                };
                let on_start = Callback::new(move |()| on_start.run(started.clone()));
                view! { <TaskContent task on_start /> }.into_any()
            }
        }}
    }
}

#[component]
fn TaskContent(task: pb::Task, on_start: Callback<()>) -> impl IntoView {
    let i18n = use_i18n();
    let locale = i18n.get_locale_untracked();
    let body = task.body.trim();
    let body = (!body.is_empty()).then(|| task_body_html(body));
    let chips: Vec<String> = [
        task.priority
            .and_then(priority)
            .map(|tier| td_string!(locale, tasks.priority, tier = tier.as_ref()).to_owned()),
        task.effort
            .and_then(effort)
            .map(|tier| td_string!(locale, tasks.effort, tier = tier.as_ref()).to_owned()),
    ]
    .into_iter()
    .flatten()
    .collect();
    view! {
        <article class="task-detail">
            <h2 class="task-detail-title">{task.title}</h2>
            <div class="task-detail-meta">
                {chips
                    .into_iter()
                    .map(|chip| view! { <span class="task-chip">{chip}</span> })
                    .collect_view()}
                <Button on_click=on_start>{move || t_string!(i18n, tasks.start)}</Button>
            </div>
            {match body {
                Some(html) => view! { <div class="task-body" inner_html=html></div> }.into_any(),
                None => {
                    view! {
                        <p class="task-body-empty">{move || t_string!(i18n, tasks.empty_body)}</p>
                    }
                        .into_any()
                }
            }}
        </article>
    }
}
