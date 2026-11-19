//! One task, read in full, with Start to run an agent on it.

use leptos::{prelude::*, task::spawn_local};
use leptos_i18n::{t_string, td_string};
use mimux_client::{MimuxClient, tasks_request};
use mimux_i18n::use_i18n;
use mimux_models::{HostSession, ProjectId};
use pwf_models::task::TaskId;
use pwf_wire::pb;

use super::{
    start_task::start_task,
    task_list::{effort, priority},
    task_markdown::task_body_html,
};
use crate::shared::{
    grpc::module_status_message,
    toast::toast_context::ToastContext,
    ui::{
        app_bar::AppBar,
        button::Button,
        dialog::{ConfirmationDialog, ConfirmationDialogContent, DialogActions},
        icon_button::{IconButton, IconButtonVariant},
        lucide_icon::LucideIcon,
        screen::Screen,
        screen_body::ScreenBody,
        status_state::{StatusState, StatusStateVariant},
    },
};

/// Where a started task runs and what opens its session.
#[derive(Clone)]
pub(super) struct TaskStart {
    pub(super) project: ProjectId,
    pub(super) context: HostSession,
    pub(super) on_started: Callback<HostSession>,
}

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

#[component]
pub(super) fn TaskDetail(
    id: TaskId,
    start: TaskStart,
    /// Counts changes to the project's tasks, so the task reads again after one.
    revision: ReadSignal<u64>,
    on_back: Callback<()>,
) -> impl IntoView {
    let i18n = use_i18n();
    let task = use_task(id.clone(), revision);
    let confirm_open = RwSignal::new(false);
    let starting = RwSignal::new(false);
    let shown_id = id.to_string();
    view! {
        <Screen>
            <AppBar
                title=shown_id.clone()
                on_back
                back_label=Signal::derive(move || t_string!(i18n, tasks.back).to_owned())
            />
            <ScreenBody>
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
                        view! { <StatusState message variant=StatusStateVariant::Error /> }
                            .into_any()
                    }
                    Some(Ok(task)) => {
                        let on_start = Callback::new(move |()| confirm_open.set(true));
                        view! { <TaskContent task starting on_start /> }.into_any()
                    }
                }}
            </ScreenBody>
            <StartTaskDialog id start open=confirm_open starting />
        </Screen>
    }
}

#[component]
fn StartTaskDialog(
    id: TaskId,
    start: TaskStart,
    open: RwSignal<bool>,
    starting: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let client = expect_context::<MimuxClient>();
    let toasts = expect_context::<ToastContext>();
    let shown_id = id.to_string();
    let run = Callback::new(move |()| {
        if starting.get_untracked() {
            return;
        }
        starting.set(true);
        let (client, start, id) = (client.clone(), start.clone(), id.clone());
        let locale = i18n.get_locale_untracked();
        spawn_local(async move {
            let started = start_task(&client, &start.context, &start.project, &id).await;
            starting.try_set(false);
            open.try_set(false);
            match started {
                Ok(session) => start.on_started.run(session),
                Err(status) => {
                    let reason = module_status_message(locale, &status);
                    toasts.error(td_string!(
                        locale,
                        tasks.start_failed,
                        id = id.to_string(),
                        reason = reason
                    ));
                }
            }
        });
    });
    view! {
        <ConfirmationDialog open trigger_test_id="start-task">
            <ConfirmationDialogContent
                title=t_string!(i18n, tasks.start_title, id = shown_id.clone())
                description=t_string!(i18n, tasks.start_description, id = shown_id.clone())
                close_label=t_string!(i18n, common.close)
                close_disabled=Signal::derive(move || starting.get())
            >
                <DialogActions slot:actions>
                    <IconButton
                        variant=IconButtonVariant::Primary
                        aria_label_signal=Signal::derive(move || t_string!(i18n, tasks.start))
                        aria_busy=Signal::derive(move || starting.get())
                        disabled=Signal::derive(move || starting.get())
                        on_click=run
                    >
                        <LucideIcon icon=icondata::LuPlay size=24 />
                    </IconButton>
                </DialogActions>
            </ConfirmationDialogContent>
        </ConfirmationDialog>
    }
}

#[component]
fn TaskContent(task: pb::Task, starting: RwSignal<bool>, on_start: Callback<()>) -> impl IntoView {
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
                    .collect_view()} <Button loading=starting disabled=starting on_click=on_start>
                    {move || t_string!(i18n, tasks.start)}
                </Button>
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
