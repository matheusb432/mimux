use std::time::Duration;

use pwf_wire::{
    change::RequestId,
    pb::{self, task_service_client::TaskServiceClient},
    proto::task::decode_get_task_dag_response,
};
pub use pwf_wire::{
    change::{ChangeSeq, TaskChange, TaskChangeEvent},
    task::{
        Task, TaskAttachments, TaskDag, TaskDagEdge, TaskDagError, TaskDagNode, TaskInspection,
        TaskInspectionMetadata, TaskInspectionOutcome,
    },
};

use crate::{
    ClientError, PolicyChannel, RequestPolicy,
    confirmation::{
        Confirmation, ConfirmationExchange, ConfirmationFrame, ConfirmationPrompt,
        ConfirmedRequestError, MutationStart, run_exchange,
    },
};

// Three missed server heartbeats mean the connection is gone even if the socket stays open.
const WATCH_IDLE_TIMEOUT: Duration = Duration::from_secs(15);
/// Covers the server's 120-second model answer plus its own reads.
pub const PROPOSAL_TIMEOUT: Duration = Duration::from_secs(150);

/// Live task changes; dropping it ends the subscription.
pub struct TaskChangeStream {
    stream: tonic::Streaming<pb::WatchTaskChangesResponse>,
}

impl TaskChangeStream {
    /// Waits for the next change or heartbeat. `None` means the server ended the stream.
    pub async fn next(&mut self) -> Result<Option<TaskChangeEvent>, ClientError> {
        let message = tokio::time::timeout(WATCH_IDLE_TIMEOUT, self.stream.message())
            .await
            .map_err(|_| {
                ClientError::Unanswered(tonic::Status::deadline_exceeded(format!(
                    "no task change or heartbeat within {} seconds",
                    WATCH_IDLE_TIMEOUT.as_secs()
                )))
            })??;
        message
            .map(TaskChangeEvent::try_from)
            .transpose()
            .map_err(Into::into)
    }
}

/// A claim held for as long as this stream lives; dropping it releases the claim.
pub struct TaskClaimStream {
    stream: tonic::Streaming<pb::ClaimTaskResponse>,
}

impl TaskClaimStream {
    /// Waits for the next claim event without a deadline, because a held claim is quiet until the
    /// server ends it. `None` means the server closed the stream.
    pub async fn next(&mut self) -> Result<Option<pb::ClaimTaskResponse>, ClientError> {
        self.stream.message().await.map_err(Into::into)
    }
}

/// Keeps a request's ID for retry guidance; the server validates the original value.
fn request_id(raw: Option<&str>) -> Option<RequestId> {
    raw.and_then(|raw| RequestId::try_new(raw).ok())
}

#[derive(Clone)]
pub struct TaskClient {
    channel: tonic::transport::Channel,
    request_policy: RequestPolicy,
}

impl TaskClient {
    pub(crate) fn new(channel: tonic::transport::Channel, request_policy: RequestPolicy) -> Self {
        Self {
            channel,
            request_policy,
        }
    }

    pub async fn create_task(
        &self,
        request: pb::CreateTaskRequest,
    ) -> Result<pb::CreateTaskResponse, ClientError> {
        let request_id = request_id(request.request_id.as_deref());
        self.client()
            .create_task(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, request_id))
    }

    pub async fn create_task_from_file(
        &self,
        request: pb::CreateTaskFromFileRequest,
    ) -> Result<pb::CreateTaskFromFileResponse, ClientError> {
        let request_id = request_id(request.request_id.as_deref());
        self.client()
            .create_task_from_file(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, request_id))
    }

    pub async fn clone_task(
        &self,
        request: pb::CloneTaskRequest,
    ) -> Result<pb::CloneTaskResponse, ClientError> {
        let request_id = request_id(request.request_id.as_deref());
        self.client()
            .clone_task(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, request_id))
    }

    pub async fn cancel_task(
        &self,
        request: pb::CancelTaskRequest,
    ) -> Result<pb::CancelTaskResponse, ClientError> {
        self.client()
            .cancel_task(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn backlog_task(
        &self,
        request: pb::BacklogTaskRequest,
    ) -> Result<pb::BacklogTaskResponse, ClientError> {
        self.client()
            .backlog_task(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn complete_task(
        &self,
        request: pb::CompleteTaskRequest,
    ) -> Result<pb::CompleteTaskResponse, ClientError> {
        self.client()
            .complete_task(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn update_task(
        &self,
        request: pb::UpdateTaskRequest,
    ) -> Result<pb::UpdateTaskResponse, ClientError> {
        let request_id = request_id(request.request_id.as_deref());
        self.client()
            .update_task(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, request_id))
    }

    pub async fn get_task(&self, request: pb::GetTaskRequest) -> Result<Task, ClientError> {
        let response = self
            .client()
            .get_task(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(ClientError::from)?;
        Task::try_from(response).map_err(Into::into)
    }

    pub async fn get_task_record(
        &self,
        request: pb::GetTaskRecordRequest,
    ) -> Result<pb::GetTaskRecordResponse, ClientError> {
        self.client()
            .get_task_record(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn get_task_inspection(
        &self,
        request: pb::GetTaskInspectionRequest,
    ) -> Result<TaskInspection, ClientError> {
        let response = self
            .client()
            .get_task_inspection(request)
            .await?
            .into_inner();
        TaskInspection::try_from(response).map_err(Into::into)
    }

    pub async fn get_task_body_sections(
        &self,
        request: pb::GetTaskBodySectionsRequest,
    ) -> Result<pb::GetTaskBodySectionsResponse, ClientError> {
        self.client()
            .get_task_body_sections(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn render_task_shorthand(
        &self,
        request: pb::RenderTaskShorthandRequest,
    ) -> Result<pb::RenderTaskShorthandResponse, ClientError> {
        self.client()
            .render_task_shorthand(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn get_task_dag(
        &self,
        request: pb::GetTaskDagRequest,
    ) -> Result<TaskDag, ClientError> {
        let response = self
            .client()
            .get_task_dag(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(ClientError::from)?;
        decode_get_task_dag_response(response).map_err(Into::into)
    }

    pub async fn list_tasks(
        &self,
        request: pb::ListTasksRequest,
    ) -> Result<pb::ListTasksResponse, ClientError> {
        self.client()
            .list_tasks(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn search_tasks(
        &self,
        request: pb::SearchTasksRequest,
    ) -> Result<pb::SearchTasksResponse, ClientError> {
        tokio::time::timeout(crate::REQUEST_TIMEOUT, async {
            let stream = self.client().search_tasks(request).await?.into_inner();
            collect_search(stream).await
        })
        .await
        .map_err(|_| {
            ClientError::Unanswered(tonic::Status::deadline_exceeded(
                "task search exceeded 20 seconds",
            ))
        })?
    }

    pub async fn plan_session(
        &self,
        request: pb::PlanSessionRequest,
    ) -> Result<pb::PlanSessionResponse, ClientError> {
        self.session_client()
            .plan_session(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn delete_task<Prompt>(
        &self,
        request: pb::DeleteTaskStart,
        prompt: Prompt,
    ) -> Result<pb::DeleteTaskResult, ConfirmedRequestError<Prompt::Error>>
    where
        Prompt: ConfirmationPrompt,
    {
        let mut client = self.client();
        run_exchange(
            ConfirmationExchange {
                mutation_start: MutationStart::AfterAcceptance,
                decision_request: |decision| pb::DeleteTaskRequest {
                    value: Some(pb::delete_task_request::Value::Decision(decision)),
                },
                decode_response: decode_delete_task_response,
            },
            pb::DeleteTaskRequest {
                value: Some(pb::delete_task_request::Value::Start(request)),
            },
            |requests| async move { client.delete_task(requests).await },
            prompt,
        )
        .await
    }

    pub async fn activate_task<Prompt>(
        &self,
        request: pb::ActivateTaskStart,
        prompt: Prompt,
    ) -> Result<pb::ActivateTaskResult, ConfirmedRequestError<Prompt::Error>>
    where
        Prompt: ConfirmationPrompt,
    {
        let mut client = self.client();
        run_exchange(
            ConfirmationExchange {
                // Backlogged tasks activate without a preflight.
                mutation_start: MutationStart::OnStart,
                decision_request: |decision| pb::ActivateTaskRequest {
                    value: Some(pb::activate_task_request::Value::Decision(decision)),
                },
                decode_response: decode_activate_task_response,
            },
            pb::ActivateTaskRequest {
                value: Some(pb::activate_task_request::Value::Start(request)),
            },
            |requests| async move { client.activate_task(requests).await },
            prompt,
        )
        .await
    }

    pub async fn dispatch_session<Prompt>(
        &self,
        request: pb::DispatchSessionStart,
        prompt: Prompt,
    ) -> Result<pb::DispatchedSession, ConfirmedRequestError<Prompt::Error>>
    where
        Prompt: ConfirmationPrompt<pb::SessionDispatchPreflight>,
    {
        let mut client = self.session_client();
        run_exchange(
            ConfirmationExchange {
                mutation_start: MutationStart::AfterAcceptance,
                decision_request: |decision| pb::DispatchSessionRequest {
                    value: Some(pb::dispatch_session_request::Value::Decision(decision)),
                },
                decode_response: decode_dispatch_session_response,
            },
            pb::DispatchSessionRequest {
                value: Some(pb::dispatch_session_request::Value::Start(request)),
            },
            |requests| async move { client.dispatch_session(requests).await },
            prompt,
        )
        .await
    }

    /// Replays retained changes after `after`, or starts at the head, then follows live ones.
    /// A pruned or future cursor fails with [`ClientError::is_out_of_range`].
    pub async fn watch_task_changes(
        &self,
        after: Option<ChangeSeq>,
    ) -> Result<TaskChangeStream, ClientError> {
        let stream = self
            .client()
            .watch_task_changes(pb::WatchTaskChangesRequest {
                after_seq: after.map(ChangeSeq::get),
            })
            .await?
            .into_inner();
        Ok(TaskChangeStream { stream })
    }

    /// Requests a claim; read the first event to learn whether it was granted or is held.
    pub async fn claim_task(
        &self,
        request: pb::ClaimTaskRequest,
    ) -> Result<TaskClaimStream, ClientError> {
        let stream = self.client().claim_task(request).await?.into_inner();
        Ok(TaskClaimStream { stream })
    }

    pub async fn get_session_setup(
        &self,
        request: pb::GetSessionSetupRequest,
    ) -> Result<pb::GetSessionSetupResponse, ClientError> {
        self.session_client()
            .get_session_setup(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn report_session_setup_started(
        &self,
        request: pb::ReportSessionSetupStartedRequest,
    ) -> Result<pb::ReportSessionSetupStartedResponse, ClientError> {
        self.session_client()
            .report_session_setup_started(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn report_session_setup_finished(
        &self,
        request: pb::ReportSessionSetupFinishedRequest,
    ) -> Result<(), ClientError> {
        self.session_client()
            .report_session_setup_finished(request)
            .await
            .map(drop)
            .map_err(Into::into)
    }

    pub async fn list_task_claims(&self) -> Result<pb::ListTaskClaimsResponse, ClientError> {
        self.client()
            .list_task_claims(pb::ListTaskClaimsRequest {})
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    fn client(&self) -> TaskServiceClient<PolicyChannel> {
        TaskServiceClient::with_interceptor(
            crate::release::ReleaseChannel(self.channel.clone()),
            self.request_policy.clone(),
        )
        .max_encoding_message_size(super::MAX_REQUEST_MESSAGE_SIZE)
        .max_decoding_message_size(super::MAX_RESPONSE_MESSAGE_SIZE)
    }

    pub async fn list_task_groups(
        &self,
        request: pb::ListTaskGroupsRequest,
    ) -> Result<pb::ListTaskGroupsResponse, ClientError> {
        self.group_client()
            .list_task_groups(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(Into::into)
    }

    pub async fn update_task_group(
        &self,
        request: pb::UpdateTaskGroupRequest,
    ) -> Result<pb::UpdateTaskGroupResponse, ClientError> {
        self.group_client()
            .update_task_group(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    pub async fn delete_task_group(
        &self,
        request: pb::DeleteTaskGroupRequest,
    ) -> Result<pb::DeleteTaskGroupResponse, ClientError> {
        self.group_client()
            .delete_task_group(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    /// Waits up to [`PROPOSAL_TIMEOUT`] for the grouping model's proposals.
    pub async fn propose_task_grouping(
        &self,
        request: pb::ProposeTaskGroupingRequest,
    ) -> Result<pb::ProposeTaskGroupingResponse, ClientError> {
        tokio::time::timeout(PROPOSAL_TIMEOUT, async {
            let mut stream = self
                .group_client()
                .propose_task_grouping(request)
                .await?
                .into_inner();
            stream.message().await?.ok_or_else(|| {
                ClientError::Rpc(tonic::Status::internal(
                    "task grouping proposal ended without an answer",
                ))
            })
        })
        .await
        .map_err(|_| {
            ClientError::Unanswered(tonic::Status::deadline_exceeded(format!(
                "task grouping proposal exceeded {} seconds",
                PROPOSAL_TIMEOUT.as_secs()
            )))
        })?
    }

    pub async fn apply_task_grouping(
        &self,
        request: pb::ApplyTaskGroupingRequest,
    ) -> Result<pb::ApplyTaskGroupingResponse, ClientError> {
        self.group_client()
            .apply_task_grouping(request)
            .await
            .map(tonic::Response::into_inner)
            .map_err(|status| ClientError::from_mutation(status, None))
    }

    fn group_client(&self) -> pb::task_group_service_client::TaskGroupServiceClient<PolicyChannel> {
        pb::task_group_service_client::TaskGroupServiceClient::with_interceptor(
            crate::release::ReleaseChannel(self.channel.clone()),
            self.request_policy.clone(),
        )
        .max_encoding_message_size(super::MAX_REQUEST_MESSAGE_SIZE)
        .max_decoding_message_size(super::MAX_RESPONSE_MESSAGE_SIZE)
    }

    fn session_client(&self) -> pb::session_service_client::SessionServiceClient<PolicyChannel> {
        pb::session_service_client::SessionServiceClient::with_interceptor(
            crate::release::ReleaseChannel(self.channel.clone()),
            self.request_policy.clone(),
        )
        .max_encoding_message_size(super::MAX_REQUEST_MESSAGE_SIZE)
        .max_decoding_message_size(super::MAX_RESPONSE_MESSAGE_SIZE)
    }
}

async fn collect_search(
    mut stream: tonic::Streaming<pb::SearchTasksResponse>,
) -> Result<pb::SearchTasksResponse, ClientError> {
    let mut result = pb::SearchTasksResponse::default();
    while let Some(mut batch) = stream.message().await? {
        if result.complete
            || result.found.len().saturating_add(batch.found.len()) > 100_000
            || batch.found.iter().any(|found| found.task.is_none())
        {
            return Err(ClientError::Rpc(tonic::Status::internal(
                "invalid task search response",
            )));
        }
        result.hidden = result.hidden.saturating_add(batch.hidden);
        result.found.append(&mut batch.found);
        result.complete = batch.complete;
    }
    if !result.complete {
        return Err(ClientError::Rpc(tonic::Status::internal(
            "task search ended before completion",
        )));
    }
    Ok(result)
}

fn decode_delete_task_response(
    response: pb::DeleteTaskResponse,
) -> Result<ConfirmationFrame<Confirmation, pb::DeleteTaskResult>, &'static str> {
    match response.value {
        Some(pb::delete_task_response::Value::Preflight(preflight)) => preflight
            .confirmation
            .map(|confirmation| {
                ConfirmationFrame::Preflight(Box::new(Confirmation::DeleteTask(confirmation)))
            })
            .ok_or("the delete preflight is missing its confirmation"),
        Some(pb::delete_task_response::Value::Result(result)) => {
            Ok(ConfirmationFrame::Result(result))
        }
        None => Err("the delete response is empty"),
    }
}

fn decode_activate_task_response(
    response: pb::ActivateTaskResponse,
) -> Result<ConfirmationFrame<Confirmation, pb::ActivateTaskResult>, &'static str> {
    match response.value {
        Some(pb::activate_task_response::Value::Preflight(preflight)) => preflight
            .confirmation
            .map(|confirmation| {
                ConfirmationFrame::Preflight(Box::new(Confirmation::ActivateTask(confirmation)))
            })
            .ok_or("the activate preflight is missing its confirmation"),
        Some(pb::activate_task_response::Value::Result(result)) => {
            Ok(ConfirmationFrame::Result(result))
        }
        None => Err("the activate response is empty"),
    }
}

fn decode_dispatch_session_response(
    response: pb::DispatchSessionResponse,
) -> Result<ConfirmationFrame<pb::SessionDispatchPreflight, pb::DispatchedSession>, &'static str> {
    match response.value {
        Some(pb::dispatch_session_response::Value::Preflight(preflight)) => {
            if preflight.confirmation.is_none() {
                return Err("the session preflight is missing its confirmation");
            }
            Ok(ConfirmationFrame::Preflight(Box::new(preflight)))
        }
        Some(pb::dispatch_session_response::Value::Result(result)) => {
            Ok(ConfirmationFrame::Result(result))
        }
        None => Err("the session response is empty"),
    }
}
