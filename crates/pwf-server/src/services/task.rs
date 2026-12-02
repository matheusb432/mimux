use std::{collections::BTreeMap, pin::Pin, sync::Arc};

use futures::Stream;
use pwf_application::{
    ports::{
        confirmation::{ConfirmationClient as _, ConfirmationClientError},
        task_vault::TaskMutationError,
        user_settings::UserSettingsLoadError,
    },
    task::{
        CloseTaskError,
        activate_task::{self, ActivateTaskError},
        add_task::{self, AddTaskError},
        add_task_from_file::{self, AddTaskFromFileError},
        backlog_task::{self, BacklogTaskError},
        cancel_task::{self, CancelTaskError},
        claim_task::{self, ClaimTaskError},
        clone_task::{self, CloneTaskError},
        complete_task::{self, CompleteTaskError},
        edit_task::{self, EditTaskError},
        get_task::{self, GetTaskError},
        get_task_body_sections::{self, GetTaskBodySectionsError},
        get_task_dag::{self, GetTaskDagError},
        get_task_inspection,
        get_task_record::{self, GetTaskRecordError},
        group::ResolveTaskGroupError,
        list_tasks::{self, ListTasksError},
        remove_task::{self, RemoveTaskError},
        render_task_shorthand::{self, RenderTaskShorthandError},
        resolve_task_project::ResolveTaskProjectError,
        search_tasks::{self, SearchTasksError},
        task_claims::{ClaimGrant, ClaimOutcome, TaskClaims},
    },
};
use pwf_models::task::TaskId;
use pwf_wire::{
    change::{BoxName, ChangeSeq, TaskChangeKind, TaskRequest},
    confirmation::{ActivateTaskConfirmation, RemoveTaskConfirmation},
    pb, proto,
    task::{
        ActivateTaskOutcome, BacklogTaskOutcome, CreatedTask, DeleteTaskOutcome, EditedTask,
        GetTaskInspection, TaskMutationResult, TaskMutationSummary,
    },
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status, Streaming};

use super::{
    confirmation::{GrpcConfirmationClient, confirmation_status},
    project::get_project_status,
    run_blocking_mutation, run_blocking_read,
    task_group::read_task_grouping_status,
};
use crate::{
    AppState,
    task_changes::{self, Attribution},
};

const STREAM_BUFFER: usize = 4;

type ResponseStream<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send + 'static>>;

pub(crate) struct TaskGrpcService {
    state: AppState,
}

impl TaskGrpcService {
    pub(crate) fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl pb::task_service_server::TaskService for TaskGrpcService {
    async fn create_task(
        &self,
        request: Request<pb::CreateTaskRequest>,
    ) -> Result<Response<pb::CreateTaskResponse>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let mut message = request.into_inner();
        let task_request =
            proto::task::task_request("CreateTask", message.request_id.take(), &message)?;
        let command = proto::task::create_task_request(message)?;
        run_blocking_mutation(&self.state, move |state| async move {
            if let Some(task) = task_changes::replay(&state, task_request.as_ref()).await? {
                return Ok(proto::task::create_task_response(created(task)));
            }
            let result = add_task::execute(
                command,
                &state.store,
                &state.projects,
                &state.task_groups,
                &state.clock,
                &state.user_settings,
            )
            .await
            .map_err(create_task_status)?;
            record_created(&state, &result, box_name, task_request).await;
            Ok(proto::task::create_task_response(result))
        })
        .await?
        .map(Response::new)
    }

    async fn create_task_from_file(
        &self,
        request: Request<pb::CreateTaskFromFileRequest>,
    ) -> Result<Response<pb::CreateTaskFromFileResponse>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let mut message = request.into_inner();
        let task_request =
            proto::task::task_request("CreateTaskFromFile", message.request_id.take(), &message)?;
        let command = message.try_into()?;
        let permit = self
            .state
            .task_imports
            .clone()
            .try_acquire_owned()
            .map_err(|_| {
                Status::resource_exhausted("too many task source reads are in progress")
            })?;
        let source_files = self.state.task_source_files;
        let prepared = tokio::task::spawn_blocking(move || {
            let _permit = permit;
            add_task_from_file::prepare(command, &source_files)
        });
        let command = tokio::time::timeout(std::time::Duration::from_secs(5), prepared)
            .await
            .map_err(|_| Status::deadline_exceeded("task source read timed out"))?
            .map_err(|error| Status::internal(format!("task source reader failed: {error}")))?
            .map_err(create_task_from_file_status)?;
        run_blocking_mutation(&self.state, move |state| async move {
            if let Some(task) = task_changes::replay(&state, task_request.as_ref()).await? {
                return Ok(created(task).into());
            }
            let result = add_task_from_file::execute(
                command,
                &state.store,
                &state.projects,
                &state.task_groups,
                &state.clock,
                &state.user_settings,
            )
            .await
            .map_err(create_task_from_file_status)?;
            record_created(&state, &result, box_name, task_request).await;
            Ok(result.into())
        })
        .await?
        .map(Response::new)
    }

    async fn clone_task(
        &self,
        request: Request<pb::CloneTaskRequest>,
    ) -> Result<Response<pb::CloneTaskResponse>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let mut message = request.into_inner();
        let task_request =
            proto::task::task_request("CloneTask", message.request_id.take(), &message)?;
        let command = message.try_into()?;
        run_blocking_mutation(&self.state, move |state| async move {
            if let Some(task) = task_changes::replay(&state, task_request.as_ref()).await? {
                return Ok(Response::new(created(task).into()));
            }
            let result = clone_task::execute(
                command,
                &state.store,
                &state.projects,
                &state.task_groups,
                &state.clock,
                &state.user_settings,
            )
            .await
            .map_err(|error| match error {
                CloneTaskError::GetTask(error) => get_task_status(&error),
                CloneTaskError::ReadGroups(error) => read_task_grouping_status(&error),
                CloneTaskError::AddTask(error) => create_task_status(error),
            })?;
            record_created(&state, &result, box_name, task_request).await;
            Ok(Response::new(result.into()))
        })
        .await?
    }

    async fn cancel_task(
        &self,
        request: Request<pb::CancelTaskRequest>,
    ) -> Result<Response<pb::CancelTaskResponse>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let command = proto::task::cancel_task_request(request.into_inner())?;
        run_blocking_mutation(&self.state, move |state| async move {
            let result =
                cancel_task::execute(&command, &state.store, &state.projects, &state.clock)
                    .await
                    .map_err(cancel_task_status)?;
            record_updated(&state, result.task.as_ref(), box_name).await;
            Ok(Response::new(proto::task::cancel_task_response(result)))
        })
        .await?
    }

    async fn backlog_task(
        &self,
        request: Request<pb::BacklogTaskRequest>,
    ) -> Result<Response<pb::BacklogTaskResponse>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let command = request.into_inner().try_into()?;
        run_blocking_mutation(&self.state, move |state| async move {
            let result = backlog_task::execute(&command, &state.store, &state.projects)
                .await
                .map_err(backlog_task_status)?;
            if result.outcome == BacklogTaskOutcome::Backlogged {
                record_updated(&state, result.task.as_ref(), box_name).await;
            }
            Ok(Response::new(result.into()))
        })
        .await?
    }

    async fn complete_task(
        &self,
        request: Request<pb::CompleteTaskRequest>,
    ) -> Result<Response<pb::CompleteTaskResponse>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let command = proto::task::complete_task_request(request.into_inner())?;
        run_blocking_mutation(&self.state, move |state| async move {
            let result =
                complete_task::execute(&command, &state.store, &state.projects, &state.clock)
                    .await
                    .map_err(complete_task_status)?;
            record_updated(&state, result.task.as_ref(), box_name).await;
            Ok(Response::new(proto::task::complete_task_response(result)))
        })
        .await?
    }

    async fn update_task(
        &self,
        request: Request<pb::UpdateTaskRequest>,
    ) -> Result<Response<pb::UpdateTaskResponse>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let mut message = request.into_inner();
        let task_request =
            proto::task::task_request("UpdateTask", message.request_id.take(), &message)?;
        let command = proto::task::update_task_request(message)?;
        run_blocking_mutation(&self.state, move |state| async move {
            if let Some(task) = task_changes::replay(&state, task_request.as_ref()).await? {
                return Ok(Response::new(proto::task::update_task_response(
                    TaskMutationResult {
                        outcome: EditedTask::default(),
                        task: Some(task),
                    },
                )));
            }
            let result = edit_task::execute(
                command,
                &state.store,
                &state.projects,
                &state.task_groups,
                &state.user_settings,
            )
            .await
            .map_err(|error| edit_task_status(&error))?;
            task_changes::record(
                &state,
                result.task.as_ref(),
                TaskChangeKind::Updated,
                Attribution {
                    box_name,
                    request: task_request,
                },
            )
            .await;
            Ok(Response::new(proto::task::update_task_response(result)))
        })
        .await?
    }

    async fn get_task(
        &self,
        request: Request<pb::GetTaskRequest>,
    ) -> Result<Response<pb::GetTaskResponse>, Status> {
        let query = request.into_inner().try_into()?;
        run_blocking_read(&self.state, move |state| async move {
            get_task::execute(&query, &state.store, &state.projects)
                .await
                .map(Into::into)
                .map(Response::new)
                .map_err(|error| get_task_status(&error))
        })
        .await?
    }

    async fn get_task_record(
        &self,
        request: Request<pb::GetTaskRecordRequest>,
    ) -> Result<Response<pb::GetTaskRecordResponse>, Status> {
        let id: TaskId = request.into_inner().try_into()?;
        let record = run_blocking_read(&self.state, {
            let id = id.clone();
            move |state| async move {
                get_task_record::execute(&id, &state.store, &state.projects, &state.task_groups)
                    .await
            }
        })
        .await?
        .map_err(|error| get_task_record_status(&error))?;
        let mut response = pb::GetTaskRecordResponse::from(record);
        response.claim = self.state.task_claims.get(&id).map(Into::into);
        Ok(Response::new(response))
    }

    async fn get_task_inspection(
        &self,
        request: Request<pb::GetTaskInspectionRequest>,
    ) -> Result<Response<pb::GetTaskInspectionResponse>, Status> {
        let query: GetTaskInspection = request.into_inner().try_into()?;
        let id = query.id.clone();
        let mut inspection = run_blocking_read(&self.state, move |state| async move {
            get_task_inspection::execute(&query, &state.store, &state.projects, &state.task_groups)
                .await
        })
        .await?
        .map_err(|error| get_task_record_status(&error))?;
        inspection.claim = self.state.task_claims.get(&id);
        Ok(Response::new(inspection.into()))
    }

    async fn get_task_dag(
        &self,
        request: Request<pb::GetTaskDagRequest>,
    ) -> Result<Response<pb::GetTaskDagResponse>, Status> {
        let query = proto::task::get_task_dag_request(request.into_inner())?;
        let graph = run_blocking_read(&self.state, move |state| async move {
            get_task_dag::execute(&query, &state.store, &state.projects).await
        })
        .await?
        .map_err(|error| get_task_dag_status(&error))?;
        Ok(Response::new(proto::task::get_task_dag_response(graph)))
    }

    async fn get_task_body_sections(
        &self,
        request: Request<pb::GetTaskBodySectionsRequest>,
    ) -> Result<Response<pb::GetTaskBodySectionsResponse>, Status> {
        let query = request.into_inner().try_into()?;
        run_blocking_read(&self.state, move |state| async move {
            get_task_body_sections::execute(query, &state.user_settings, &state.projects).await
        })
        .await?
        .map(Into::into)
        .map(Response::new)
        .map_err(get_task_body_sections_status)
    }

    async fn render_task_shorthand(
        &self,
        request: Request<pb::RenderTaskShorthandRequest>,
    ) -> Result<Response<pb::RenderTaskShorthandResponse>, Status> {
        let query = request.into_inner().try_into()?;
        run_blocking_read(&self.state, move |state| async move {
            render_task_shorthand::execute(query, &state.projects, &state.user_settings).await
        })
        .await?
        .map(Into::into)
        .map(Response::new)
        .map_err(|error| render_task_shorthand_status(&error))
    }

    async fn list_tasks(
        &self,
        request: Request<pb::ListTasksRequest>,
    ) -> Result<Response<pb::ListTasksResponse>, Status> {
        let request = request.into_inner();
        let claimed = request.claimed;
        let mut query = proto::task::list_tasks_request(request)?;
        if claimed {
            query.task_ids = Some(self.state.task_claims.task_ids());
        }
        let listed = run_blocking_read(&self.state, move |state| async move {
            list_tasks::execute(
                &query,
                &state.store,
                &state.projects,
                &state.task_groups,
                &state.task_list_snapshots,
                &state.user_settings,
                &state.task_claims,
            )
            .await
        })
        .await?
        .map_err(list_tasks_status)?;
        let mut response = proto::task::list_tasks_response(listed);
        if !response.tasks.is_empty() || !response.rows.is_empty() {
            let claims = claims_by_task(&self.state.task_claims);
            attach_claims(response.tasks.iter_mut(), &claims);
            attach_row_claims(&mut response.rows, &claims);
        }
        Ok(Response::new(response))
    }

    type ClaimTaskStream = ResponseStream<pb::ClaimTaskResponse>;

    type SearchTasksStream = ResponseStream<pb::SearchTasksResponse>;

    async fn search_tasks(
        &self,
        request: Request<pb::SearchTasksRequest>,
    ) -> Result<Response<Self::SearchTasksStream>, Status> {
        let request = request.into_inner();
        let claimed = request.claimed;
        let mut query: pwf_wire::task::SearchTasks = request.try_into()?;
        if claimed {
            query.task_ids = Some(self.state.task_claims.task_ids());
        }
        let results = run_blocking_read(&self.state, move |state| async move {
            search_tasks::execute(
                query,
                &state.store,
                &state.projects,
                &state.task_groups,
                &state.user_settings,
                &state.search_ranker,
                &state.search_cache,
            )
            .await
        })
        .await?
        .map_err(search_tasks_status)?;
        let mut response: pb::SearchTasksResponse = results.into();
        if !response.found.is_empty() {
            attach_claims(
                response
                    .found
                    .iter_mut()
                    .filter_map(|found| found.task.as_mut()),
                &claims_by_task(&self.state.task_claims),
            );
        }
        Ok(Response::new(search_batches(response)))
    }

    async fn claim_task(
        &self,
        request: Request<pb::ClaimTaskRequest>,
    ) -> Result<Response<Self::ClaimTaskStream>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let command = proto::task::claim_task_request(request.into_inner(), box_name)?;
        let outcome = run_blocking_mutation(&self.state, move |state| async move {
            claim_task::execute(
                command,
                &state.store,
                &state.projects,
                &state.clock,
                &state.task_claims,
            )
            .await
        })
        .await?
        .map_err(|error| claim_task_status(&error))?;
        let (sender, receiver) = mpsc::channel(STREAM_BUFFER);
        match outcome {
            ClaimOutcome::Held(holder) => {
                let _ = sender.try_send(Ok(proto::task::claim_held(holder)));
            }
            ClaimOutcome::Granted(grant) => {
                let _ = sender.try_send(Ok(proto::task::claim_granted(grant.claim.clone())));
                tokio::spawn(hold_claim(self.state.task_claims.clone(), grant, sender));
            }
        }
        Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
    }

    async fn list_task_claims(
        &self,
        _request: Request<pb::ListTaskClaimsRequest>,
    ) -> Result<Response<pb::ListTaskClaimsResponse>, Status> {
        Ok(Response::new(pb::ListTaskClaimsResponse {
            claims: self
                .state
                .task_claims
                .list()
                .into_iter()
                .map(Into::into)
                .collect(),
        }))
    }

    type DeleteTaskStream = ResponseStream<pb::DeleteTaskResponse>;

    async fn delete_task(
        &self,
        request: Request<Streaming<pb::DeleteTaskRequest>>,
    ) -> Result<Response<Self::DeleteTaskStream>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let mut inbound = request.into_inner();
        let start = next_delete_start(&mut inbound).await?;
        let command = proto::task::delete_task_start(start)?;
        let (outbound, receiver) = mpsc::channel(STREAM_BUFFER);
        let mut confirmation = GrpcConfirmationClient::new(
            &self.state,
            inbound,
            outbound.clone(),
            |confirmation: RemoveTaskConfirmation| pb::DeleteTaskResponse {
                value: Some(pb::delete_task_response::Value::Preflight(
                    proto::task::delete_task_preflight(&confirmation),
                )),
            },
            |message| match message.value {
                Some(pb::delete_task_request::Value::Decision(decision)) => Ok(decision.confirmed),
                Some(pb::delete_task_request::Value::Start(_)) | None => {
                    Err(ConfirmationClientError::UnexpectedMessage)
                }
            },
        );
        let state = self.state.clone();
        self.state.confirmation_streams.spawn(async move {
            let item = run_blocking_read(&state, move |state| async move {
                let result = remove_task::execute(
                    &command,
                    &state.store,
                    &state.projects,
                    &mut confirmation,
                )
                .await;
                if let Ok(result) = &result
                    && result.outcome == DeleteTaskOutcome::Deleted
                {
                    task_changes::record(
                        &state,
                        result.task.as_ref(),
                        TaskChangeKind::Deleted,
                        Attribution::from_box(box_name),
                    )
                    .await;
                }
                drop(confirmation);
                result
                    .map(proto::task::delete_task_result)
                    .map(|result| pb::DeleteTaskResponse {
                        value: Some(pb::delete_task_response::Value::Result(result)),
                    })
                    .map_err(delete_task_status)
            })
            .await
            .and_then(std::convert::identity);
            let _ = outbound.send(item).await;
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
    }

    type WatchTaskChangesStream = ResponseStream<pb::WatchTaskChangesResponse>;

    async fn watch_task_changes(
        &self,
        request: Request<pb::WatchTaskChangesRequest>,
    ) -> Result<Response<Self::WatchTaskChangesStream>, Status> {
        let after = request.into_inner().after_seq.map(ChangeSeq::new);
        let receiver = task_changes::watch(&self.state, after).await?;
        Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
    }

    type ActivateTaskStream = ResponseStream<pb::ActivateTaskResponse>;

    async fn activate_task(
        &self,
        request: Request<Streaming<pb::ActivateTaskRequest>>,
    ) -> Result<Response<Self::ActivateTaskStream>, Status> {
        let box_name = task_changes::request_box_name(request.metadata())?;
        let mut inbound = request.into_inner();
        let start = next_activate_start(&mut inbound).await?;
        let command = proto::task::activate_task_start(start)?;
        let (outbound, receiver) = mpsc::channel(STREAM_BUFFER);
        let mut confirmation = GrpcConfirmationClient::new(
            &self.state,
            inbound,
            outbound.clone(),
            |confirmation: ActivateTaskConfirmation| pb::ActivateTaskResponse {
                value: Some(pb::activate_task_response::Value::Preflight(
                    proto::task::activate_task_preflight(&confirmation),
                )),
            },
            |message| match message.value {
                Some(pb::activate_task_request::Value::Decision(decision)) => {
                    Ok(decision.confirmed)
                }
                Some(pb::activate_task_request::Value::Start(_)) | None => {
                    Err(ConfirmationClientError::UnexpectedMessage)
                }
            },
        );
        let state = self.state.clone();
        self.state.confirmation_streams.spawn(async move {
            // Immediate backlog activation is protected from the load onward; a closed task's
            // confirmation releases the guard while it waits.
            let writers_locked = confirmation.lock_task_writers().await;
            let item = run_blocking_read(&state, move |state| async move {
                let result = match writers_locked {
                    Ok(()) => {
                        activate_task::execute(
                            &command,
                            &state.store,
                            &state.projects,
                            &mut confirmation,
                        )
                        .await
                    }
                    Err(error) => Err(error.into()),
                };
                if let Ok(result) = &result
                    && result.outcome == ActivateTaskOutcome::Activated
                {
                    record_updated(&state, result.task.as_ref(), box_name).await;
                }
                drop(confirmation);
                result
                    .map(proto::task::activate_task_result)
                    .map(|result| pb::ActivateTaskResponse {
                        value: Some(pb::activate_task_response::Value::Result(result)),
                    })
                    .map_err(activate_task_status)
            })
            .await
            .and_then(std::convert::identity);
            let _ = outbound.send(item).await;
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
    }
}

fn created(task: TaskMutationSummary) -> TaskMutationResult<CreatedTask> {
    TaskMutationResult {
        outcome: CreatedTask::new(task.id.clone()),
        task: Some(task),
    }
}

async fn record_created(
    state: &AppState,
    result: &TaskMutationResult<CreatedTask>,
    box_name: Option<BoxName>,
    request: Option<TaskRequest>,
) {
    task_changes::record(
        state,
        result.task.as_ref(),
        TaskChangeKind::Created,
        Attribution { box_name, request },
    )
    .await;
}

async fn record_updated(
    state: &AppState,
    task: Option<&TaskMutationSummary>,
    box_name: Option<BoxName>,
) {
    task_changes::record(
        state,
        task,
        TaskChangeKind::Updated,
        Attribution::from_box(box_name),
    )
    .await;
}

async fn next_delete_start(
    inbound: &mut Streaming<pb::DeleteTaskRequest>,
) -> Result<pb::DeleteTaskStart, Status> {
    let message = inbound
        .message()
        .await?
        .ok_or_else(|| Status::invalid_argument("delete stream requires a start message"))?;
    match message.value {
        Some(pb::delete_task_request::Value::Start(start)) => Ok(start),
        Some(pb::delete_task_request::Value::Decision(_)) | None => Err(Status::invalid_argument(
            "delete stream must start with start",
        )),
    }
}

async fn next_activate_start(
    inbound: &mut Streaming<pb::ActivateTaskRequest>,
) -> Result<pb::ActivateTaskStart, Status> {
    let message = inbound
        .message()
        .await?
        .ok_or_else(|| Status::invalid_argument("activate stream requires a start message"))?;
    match message.value {
        Some(pb::activate_task_request::Value::Start(start)) => Ok(start),
        Some(pb::activate_task_request::Value::Decision(_)) | None => Err(
            Status::invalid_argument("activate stream must start with start"),
        ),
    }
}

fn create_task_status(error: AddTaskError) -> Status {
    let message = error.to_string();
    match error {
        AddTaskError::GetProject(error) => get_project_status(&error),
        AddTaskError::UnknownBlockedByIds { .. }
        | AddTaskError::SelfBlockedBy { .. }
        | AddTaskError::BlockedByCycle { .. }
        | AddTaskError::Group { .. } => Status::failed_precondition(message),
        AddTaskError::InvalidTitle(_) => Status::invalid_argument(message),
        AddTaskError::TaskBodyPresets(error) => task_body_presets_status(&error),
        AddTaskError::MalformedBlockedBy { .. } => Status::data_loss(message),

        AddTaskError::ReadGroups(error) => read_task_grouping_status(&error),
        AddTaskError::WriteStore { .. }
        | AddTaskError::ReadBlockedBy { .. }
        | AddTaskError::QueryProject(_)
        | AddTaskError::AllocateTaskId { .. }
        | AddTaskError::Clock(_)
        | AddTaskError::SaveGrouping { .. } => Status::internal(message),
    }
}

fn create_task_from_file_status(error: AddTaskFromFileError) -> Status {
    let message = error.to_string();
    match error {
        AddTaskFromFileError::InvalidSourceFileName { .. }
        | AddTaskFromFileError::InvalidTitle(_) => Status::invalid_argument(message),
        AddTaskFromFileError::ReadSourceFile { source, .. } => match source.kind() {
            std::io::ErrorKind::NotFound => Status::not_found(message),
            std::io::ErrorKind::InvalidData => Status::invalid_argument(message),
            _ => Status::internal(message),
        },
        AddTaskFromFileError::AddTask(error) => create_task_status(error),
    }
}

pub(super) fn resolve_task_project_status(error: &ResolveTaskProjectError) -> Status {
    match error {
        ResolveTaskProjectError::UnknownProjectId { .. } => Status::not_found(error.to_string()),
        ResolveTaskProjectError::ProjectNotActive { .. } => {
            Status::failed_precondition(error.to_string())
        }
        ResolveTaskProjectError::QueryProject(_) => Status::internal(error.to_string()),
    }
}

fn close_task_status(error: CloseTaskError) -> Status {
    let message = error.to_string();
    match error {
        CloseTaskError::TaskNotFound { .. } | CloseTaskError::UnknownProjectId { .. } => {
            Status::not_found(message)
        }
        CloseTaskError::AlreadyClosed { .. } | CloseTaskError::Backlogged { .. } => {
            Status::failed_precondition(message)
        }
        CloseTaskError::Revision(_) => Status::aborted(message),
        CloseTaskError::Mutation(error) => task_mutation_status(&error),
        CloseTaskError::WriteStore(_) => Status::internal(message),
    }
}

fn cancel_task_status(error: CancelTaskError) -> Status {
    match error {
        CancelTaskError::ResolveProject(error) => resolve_task_project_status(&error),
        CancelTaskError::Close(error) => close_task_status(error),
        CancelTaskError::Clock(_) => Status::internal(error.to_string()),
    }
}

fn complete_task_status(error: CompleteTaskError) -> Status {
    match error {
        CompleteTaskError::ResolveProject(error) => resolve_task_project_status(&error),
        CompleteTaskError::Close(error) => close_task_status(error),
        CompleteTaskError::Clock(_) => Status::internal(error.to_string()),
    }
}

fn edit_task_status(error: &EditTaskError) -> Status {
    let message = error.to_string();
    match error {
        EditTaskError::TaskNotFound { .. } => Status::not_found(message),
        EditTaskError::Revision(_) => Status::aborted(message),
        EditTaskError::Mutation(error) => task_mutation_status(error),

        EditTaskError::InvalidTitle(_) => Status::invalid_argument(message),
        EditTaskError::TaskBodyPresets(error) => task_body_presets_status(error),
        EditTaskError::ClosedTask { .. }
        | EditTaskError::ProjectNotActive { .. }
        | EditTaskError::ReportOnOpenTask { .. }
        | EditTaskError::InvalidPersistedTitle { .. }
        | EditTaskError::UnknownBlockedByIds { .. }
        | EditTaskError::SelfBlockedBy { .. }
        | EditTaskError::BlockedByCycle { .. }
        | EditTaskError::Group { .. } => Status::failed_precondition(message),
        EditTaskError::InvalidTagsFrontmatter { .. } | EditTaskError::MalformedBlockedBy { .. } => {
            Status::data_loss(message)
        }
        EditTaskError::ReadGroups(error) => read_task_grouping_status(error),
        EditTaskError::ReadBlockedBy { .. }
        | EditTaskError::WriteStore(_)
        | EditTaskError::QueryProject(_)
        | EditTaskError::SaveGrouping { .. } => Status::internal(message),
    }
}

fn task_body_presets_status(error: &UserSettingsLoadError) -> Status {
    match error {
        UserSettingsLoadError::InvalidConfiguration(_) => {
            Status::failed_precondition(error.to_string())
        }
        UserSettingsLoadError::Adapter(_) => Status::internal(error.to_string()),
    }
}

fn get_task_body_sections_status(error: GetTaskBodySectionsError) -> Status {
    match error {
        GetTaskBodySectionsError::ProjectNotFound { .. } => Status::not_found(error.to_string()),
        GetTaskBodySectionsError::Settings(error) => task_body_presets_status(&error),
        GetTaskBodySectionsError::QueryProject { .. } => Status::internal(error.to_string()),
    }
}

fn render_task_shorthand_status(error: &RenderTaskShorthandError) -> Status {
    match error {
        RenderTaskShorthandError::GetProject(error) => get_project_status(error),
        RenderTaskShorthandError::InvalidTitle(_) => Status::invalid_argument(error.to_string()),
        RenderTaskShorthandError::TaskBodyPresets(error) => task_body_presets_status(error),
    }
}

pub(super) fn task_mutation_status<E: std::fmt::Display>(error: &TaskMutationError<E>) -> Status {
    match error {
        TaskMutationError::StaleTask { .. } | TaskMutationError::SourceChanged => {
            Status::aborted(error.to_string())
        }
        TaskMutationError::Store(_) => Status::internal(error.to_string()),
    }
}

fn get_task_status(error: &GetTaskError) -> Status {
    match error {
        GetTaskError::Read(error) => get_task_record_status(error),
        GetTaskError::Parse(_) => Status::data_loss(error.to_string()),
    }
}

/// Keeps a granted claim until its claimant closes the stream or the server ends the claim.
async fn hold_claim(
    claims: Arc<TaskClaims>,
    grant: ClaimGrant,
    sender: mpsc::Sender<Result<pb::ClaimTaskResponse, Status>>,
) {
    let ClaimGrant {
        claim,
        token,
        released,
    } = grant;
    tokio::select! {
        () = sender.closed() => claims.release(&claim.task_id, token),
        release = released => {
            if let Ok(release) = release {
                let _ = sender.send(Ok(proto::task::claim_released(release))).await;
            }
        }
    }
}

/// The live claims, keyed by task ID, that list and search responses attach to their tasks.
fn claims_by_task(claims: &TaskClaims) -> BTreeMap<String, pb::TaskClaim> {
    claims
        .list()
        .into_iter()
        .map(|claim| (claim.task_id.to_string(), claim.into()))
        .collect()
}

fn attach_claims<'task>(
    tasks: impl IntoIterator<Item = &'task mut pb::ListedTask>,
    claims: &BTreeMap<String, pb::TaskClaim>,
) {
    if claims.is_empty() {
        return;
    }
    for task in tasks {
        task.claim = claims.get(&task.id).cloned();
    }
}

/// Attaches live claims to every task in folded rows, representatives and members included.
fn attach_row_claims(rows: &mut [pb::TaskListRow], claims: &BTreeMap<String, pb::TaskClaim>) {
    if rows.is_empty() || claims.is_empty() {
        return;
    }
    let mut pending: Vec<&mut pb::TaskListRow> = rows.iter_mut().collect();
    let mut tasks: Vec<&mut pb::TaskListTaskRow> = Vec::new();
    while let Some(row) = pending.pop() {
        match row.row.as_mut() {
            Some(pb::task_list_row::Row::Task(task)) => tasks.push(task),
            Some(pb::task_list_row::Row::Group(group)) => {
                if let Some(representative) = group.representative.as_mut() {
                    representative.claim = claims.get(&representative.id).cloned();
                }
                pending.extend(group.members.iter_mut());
            }
            None => {}
        }
    }
    while let Some(row) = tasks.pop() {
        if let Some(task) = row.task.as_mut() {
            task.claim = claims.get(&task.id).cloned();
        }
        tasks.extend(row.dependents.iter_mut());
    }
}

fn claim_task_status(error: &ClaimTaskError) -> Status {
    match error {
        ClaimTaskError::NotActive { .. } => Status::failed_precondition(error.to_string()),
        ClaimTaskError::Read(error) => get_task_record_status(error),
        ClaimTaskError::Clock(_) => Status::internal(error.to_string()),
        ClaimTaskError::Stopped(_) => Status::unavailable(error.to_string()),
    }
}

fn get_task_record_status(error: &GetTaskRecordError) -> Status {
    match error {
        GetTaskRecordError::TaskNotFound { .. } => Status::not_found(error.to_string()),
        GetTaskRecordError::ProjectNotActive { .. } => {
            Status::failed_precondition(error.to_string())
        }
        GetTaskRecordError::ReadGroups(error) => read_task_grouping_status(error),
        GetTaskRecordError::ReadStore(_) | GetTaskRecordError::QueryProject(_) => {
            Status::internal(error.to_string())
        }
    }
}

fn get_task_dag_status(error: &GetTaskDagError) -> Status {
    let message = error.to_string();
    match error {
        GetTaskDagError::UnknownProjectId { .. } | GetTaskDagError::TaskNotFound { .. } => {
            Status::not_found(message)
        }
        GetTaskDagError::Cycle { .. } => Status::data_loss(message),
        GetTaskDagError::NodeLimit { .. } | GetTaskDagError::EdgeLimit { .. } => {
            Status::resource_exhausted(message)
        }
        GetTaskDagError::QueryProject(_)
        | GetTaskDagError::ReadRoot { .. }
        | GetTaskDagError::ListProjectTasks { .. }
        | GetTaskDagError::InvalidGraph(_) => Status::internal(message),
    }
}

fn list_tasks_status(error: ListTasksError) -> Status {
    match error {
        ListTasksError::GetProject(error) => get_project_status(&error),
        ListTasksError::Settings(UserSettingsLoadError::InvalidConfiguration(error)) => {
            Status::failed_precondition(error.to_string())
        }
        ListTasksError::InvalidPageToken { .. } | ListTasksError::GroupWithoutProject => {
            Status::invalid_argument(error.to_string())
        }
        ListTasksError::Group(error) => resolve_task_group_status(&error),
        ListTasksError::Grouping(error) => read_task_grouping_status(&error),
        error => Status::internal(error.to_string()),
    }
}

fn search_tasks_status(error: SearchTasksError) -> Status {
    match error {
        SearchTasksError::Project(error) => get_project_status(&error),
        SearchTasksError::Settings(UserSettingsLoadError::InvalidConfiguration(error)) => {
            Status::failed_precondition(error.to_string())
        }
        SearchTasksError::Projection(error) => Status::data_loss(error.to_string()),
        SearchTasksError::Group(error) => resolve_task_group_status(&error),
        SearchTasksError::Grouping(error) => read_task_grouping_status(&error),
        error => Status::internal(error.to_string()),
    }
}

fn resolve_task_group_status(error: &ResolveTaskGroupError) -> Status {
    match error {
        ResolveTaskGroupError::Unknown { .. } => Status::not_found(error.to_string()),
        ResolveTaskGroupError::ParentMismatch { .. } | ResolveTaskGroupError::TooDeep { .. } => {
            Status::failed_precondition(error.to_string())
        }
    }
}

fn delete_task_status(error: RemoveTaskError) -> Status {
    let message = error.to_string();
    match error {
        RemoveTaskError::TaskNotFound { .. } => Status::not_found(message),
        RemoveTaskError::ResolveProject(error) => resolve_task_project_status(&error),
        RemoveTaskError::Confirmation(error) => confirmation_status(&error),
        RemoveTaskError::Revision(_) | RemoveTaskError::DeletionChanged => Status::aborted(message),
        RemoveTaskError::Mutation(error) => task_mutation_status(&error),

        RemoveTaskError::HasDependents { .. } => Status::failed_precondition(message),
        RemoveTaskError::InvalidTitle { .. } | RemoveTaskError::MalformedBlockedBy { .. } => {
            Status::data_loss(message)
        }
        RemoveTaskError::ReadDependents(_) | RemoveTaskError::WriteStore(_) => {
            Status::internal(message)
        }
    }
}

fn backlog_task_status(error: BacklogTaskError) -> Status {
    match error {
        BacklogTaskError::ClosedTask { .. } => Status::failed_precondition(error.to_string()),
        BacklogTaskError::Read(error) => get_task_record_status(&error),
        BacklogTaskError::Mutation(error) => task_mutation_status(&error),
    }
}

fn activate_task_status(error: ActivateTaskError) -> Status {
    match error {
        ActivateTaskError::Read(error) => get_task_record_status(&error),
        ActivateTaskError::Confirmation(error) => confirmation_status(&error),
        ActivateTaskError::Mutation(error) => task_mutation_status(&error),
    }
}

fn search_batches(response: pb::SearchTasksResponse) -> ResponseStream<pb::SearchTasksResponse> {
    use prost::Message as _;
    let mut results = response.found.into_iter().peekable();
    let mut hidden = response.hidden;
    let mut finished = false;
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
    Box::pin(futures::stream::iter(std::iter::from_fn(move || {
        if finished {
            return None;
        }
        if tokio::time::Instant::now() >= deadline {
            finished = true;
            return Some(Err(Status::deadline_exceeded(
                "task search delivery exceeded 20 seconds",
            )));
        }
        let mut batch = pb::SearchTasksResponse {
            hidden: std::mem::take(&mut hidden),
            ..Default::default()
        };
        let mut bytes = batch.encoded_len() + 2;
        while let Some(found) = results.peek() {
            let item_bytes = found.encoded_len() + 8;
            if !batch.found.is_empty()
                && (bytes + item_bytes > 2 * 1024 * 1024 || batch.found.len() == 256)
            {
                break;
            }
            bytes += item_bytes;
            if let Some(found) = results.next() {
                batch.found.push(found);
            }
        }
        batch.complete = results.peek().is_none();
        finished = batch.complete;
        Some(Ok(batch))
    })))
}

#[cfg(test)]
mod tests;
