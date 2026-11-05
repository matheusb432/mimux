use leptos::prelude::*;
use leptos_i18n::{t_string, td_string};
use mimux_client::MimuxClient;
use mimux_i18n::use_i18n;
use mimux_models::agents::AgentTaskId;

use super::api::get_agent_task::get_agent_task;
use crate::shared::{
    grpc::report_request_error,
    ui::{
        dialog::{DialogModal, DialogModalSize, DialogRoot},
        status_state::{StatusState, StatusStateVariant},
    },
};

/// Shows a linked task's status and description from the server's pwf.
#[component]
pub(crate) fn AgentTaskDialog(
    task: RwSignal<Option<AgentTaskId>>,
    open: RwSignal<bool>,
) -> impl IntoView {
    let i18n = use_i18n();
    let grpc_client = expect_context::<MimuxClient>();
    let details = LocalResource::new(move || {
        let task = task.get();
        let grpc_client = grpc_client.clone();
        async move {
            let task = task?;
            Some(get_agent_task(&grpc_client, &task).await)
        }
    });
    let title = Signal::derive(move || {
        let id = task.get().map(|task| task.to_string()).unwrap_or_default();
        match details.get().flatten() {
            Some(Ok(details)) => format!("{id} {}", details.title),
            Some(Err(_)) | None => id,
        }
    });
    view! {
        <DialogRoot open>
            <DialogModal
                title
                description=t_string!(i18n, agents.task_description)
                close_label=t_string!(i18n, common.close)
                size=DialogModalSize::Expanded
            >
                {move || match details.get().flatten() {
                    None => {
                        view! {
                            <StatusState
                                message=t_string!(i18n, agents.task_loading)
                                variant=StatusStateVariant::Loading
                            />
                        }
                            .into_any()
                    }
                    Some(Ok(details)) => {
                        view! {
                            <div class="agents-task">
                                <span class="agents-task-status">{details.status}</span>
                                <p class="agents-task-body">{details.body}</p>
                            </div>
                        }
                            .into_any()
                    }
                    Some(Err(error)) => {
                        let message = report_request_error(
                            "loading an agent's task failed",
                            i18n.get_locale_untracked(),
                            &error,
                            |locale, _| td_string!(locale, agents.task_failed).to_owned(),
                        );
                        view! { <StatusState message variant=StatusStateVariant::Error /> }
                            .into_any()
                    }
                }}
            </DialogModal>
        </DialogRoot>
    }
}
