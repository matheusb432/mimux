use std::pin::Pin;

use futures::Stream;
use pwf_application::{
    ports::{task_grouping_advisor::GroupingAdviceError, user_settings::UserSettingsLoadError},
    task::group::{
        ReadTaskGroupingError,
        apply_task_grouping::{self, ApplyTaskGroupingError},
        delete_task_group::{self, DeleteTaskGroupError},
        list_task_groups::{self, ListTaskGroupsError},
        propose_task_grouping::{self, ProposeTaskGroupingError},
        update_task_group::{self, UpdateTaskGroupError},
    },
};
use pwf_wire::{
    pb::{self, task_group_service_server::TaskGroupService},
    proto,
};
use tokio::sync::mpsc;
use tokio_stream::wrappers::ReceiverStream;
use tonic::{Request, Response, Status};

use super::{project::get_project_status, run_blocking_mutation, run_blocking_read};
use crate::AppState;

type ResponseStream<T> = Pin<Box<dyn Stream<Item = Result<T, Status>> + Send + 'static>>;

pub(crate) struct TaskGroupGrpcService {
    state: AppState,
}

impl TaskGroupGrpcService {
    pub(crate) fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl TaskGroupService for TaskGroupGrpcService {
    async fn list_task_groups(
        &self,
        request: Request<pb::ListTaskGroupsRequest>,
    ) -> Result<Response<pb::ListTaskGroupsResponse>, Status> {
        let project_id = request.into_inner().try_into()?;
        run_blocking_read(&self.state, move |state| async move {
            list_task_groups::execute(
                project_id,
                &state.store,
                &state.projects,
                &state.task_groups,
            )
            .await
        })
        .await?
        .map(proto::task::group::list_task_groups_response)
        .map(Response::new)
        .map_err(|error| list_task_groups_status(&error))
    }

    async fn update_task_group(
        &self,
        request: Request<pb::UpdateTaskGroupRequest>,
    ) -> Result<Response<pb::UpdateTaskGroupResponse>, Status> {
        let command = request.into_inner().try_into()?;
        let _mutation_guard = self.state.mutations.lock().await;
        update_task_group::execute(command, &self.state.projects, &self.state.task_groups)
            .await
            .map(|()| Response::new(pb::UpdateTaskGroupResponse {}))
            .map_err(|error| update_task_group_status(&error))
    }

    async fn delete_task_group(
        &self,
        request: Request<pb::DeleteTaskGroupRequest>,
    ) -> Result<Response<pb::DeleteTaskGroupResponse>, Status> {
        let command = request.into_inner().try_into()?;
        let _mutation_guard = self.state.mutations.lock().await;
        delete_task_group::execute(command, &self.state.projects, &self.state.task_groups)
            .await
            .map(|()| Response::new(pb::DeleteTaskGroupResponse {}))
            .map_err(|error| delete_task_group_status(&error))
    }

    type ProposeTaskGroupingStream = ResponseStream<pb::ProposeTaskGroupingResponse>;

    async fn propose_task_grouping(
        &self,
        request: Request<pb::ProposeTaskGroupingRequest>,
    ) -> Result<Response<Self::ProposeTaskGroupingStream>, Status> {
        let project_id = request.into_inner().try_into()?;
        let state = self.state.clone();
        let (sender, receiver) = mpsc::channel(1);
        tokio::spawn(async move {
            // The blocking thread logs its own failure; the closed stream tells the frontend.
            let _ = run_blocking_read(&state, move |state| async move {
                let proposal = propose_task_grouping::execute(
                    project_id,
                    &state.store,
                    &state.projects,
                    &state.task_groups,
                    &state.user_settings,
                    &state.grouping_advisor,
                );
                // A closed stream drops the proposal, which stops the model process.
                tokio::select! {
                    result = proposal => {
                        let item = result
                            .map(Into::into)
                            .map_err(|error| propose_task_grouping_status(&error));
                        let _ = sender.send(item).await;
                    }
                    () = sender.closed() => {}
                }
            })
            .await;
        });
        Ok(Response::new(Box::pin(ReceiverStream::new(receiver))))
    }

    async fn apply_task_grouping(
        &self,
        request: Request<pb::ApplyTaskGroupingRequest>,
    ) -> Result<Response<pb::ApplyTaskGroupingResponse>, Status> {
        let command = request.into_inner().try_into()?;
        run_blocking_mutation(&self.state, move |state| async move {
            apply_task_grouping::execute(command, &state.store, &state.projects, &state.task_groups)
                .await
        })
        .await?
        .map(|()| Response::new(pb::ApplyTaskGroupingResponse {}))
        .map_err(|error| apply_task_grouping_status(&error))
    }
}

pub(super) fn read_task_grouping_status(error: &ReadTaskGroupingError) -> Status {
    match error {
        ReadTaskGroupingError::Store(_) => Status::internal(error.to_string()),
        ReadTaskGroupingError::Tree { .. } => Status::data_loss(error.to_string()),
    }
}

fn list_task_groups_status(error: &ListTaskGroupsError) -> Status {
    match error {
        ListTaskGroupsError::GetProject(error) => get_project_status(error),
        ListTaskGroupsError::ReadGroups(error) => read_task_grouping_status(error),
        ListTaskGroupsError::ReadStore(_) => Status::internal(error.to_string()),
    }
}

fn update_task_group_status(error: &UpdateTaskGroupError) -> Status {
    let message = error.to_string();
    match error {
        UpdateTaskGroupError::GetProject(error) => get_project_status(error),
        UpdateTaskGroupError::ReadGroups(error) => read_task_grouping_status(error),
        UpdateTaskGroupError::UnknownGroup { .. } | UpdateTaskGroupError::UnknownParent { .. } => {
            Status::not_found(message)
        }
        UpdateTaskGroupError::NameTaken { .. } => Status::already_exists(message),
        UpdateTaskGroupError::Cycle { .. } | UpdateTaskGroupError::TooDeep { .. } => {
            Status::failed_precondition(message)
        }
        UpdateTaskGroupError::Store(_) => Status::internal(message),
    }
}

fn delete_task_group_status(error: &DeleteTaskGroupError) -> Status {
    match error {
        DeleteTaskGroupError::GetProject(error) => get_project_status(error),
        DeleteTaskGroupError::ReadGroups(error) => read_task_grouping_status(error),
        DeleteTaskGroupError::UnknownGroup { .. } => Status::not_found(error.to_string()),
        DeleteTaskGroupError::Store(_) => Status::internal(error.to_string()),
    }
}

fn propose_task_grouping_status(error: &ProposeTaskGroupingError) -> Status {
    let message = error.to_string();
    match error {
        ProposeTaskGroupingError::GetProject(error) => get_project_status(error),
        ProposeTaskGroupingError::Settings(UserSettingsLoadError::InvalidConfiguration(_)) => {
            Status::failed_precondition(message)
        }
        ProposeTaskGroupingError::ReadGroups(error) => read_task_grouping_status(error),
        ProposeTaskGroupingError::Advice(GroupingAdviceError::Busy) => {
            Status::resource_exhausted(message)
        }
        ProposeTaskGroupingError::Advice(GroupingAdviceError::TimedOut) => {
            Status::deadline_exceeded(message)
        }
        ProposeTaskGroupingError::Advice(GroupingAdviceError::Failed(_)) => {
            Status::unavailable(message)
        }
        ProposeTaskGroupingError::Settings(UserSettingsLoadError::Adapter(_))
        | ProposeTaskGroupingError::ReadStore(_) => Status::internal(message),
    }
}

fn apply_task_grouping_status(error: &ApplyTaskGroupingError) -> Status {
    let message = error.to_string();
    match error {
        ApplyTaskGroupingError::GetProject(error) => get_project_status(error),
        ApplyTaskGroupingError::ReadGroups(error) => read_task_grouping_status(error),
        ApplyTaskGroupingError::Invalid { .. } => Status::invalid_argument(message),
        ApplyTaskGroupingError::Stale { .. } => Status::failed_precondition(message),
        ApplyTaskGroupingError::ReadStore(_) | ApplyTaskGroupingError::Store(_) => {
            Status::internal(message)
        }
    }
}
