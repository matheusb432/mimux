//! Reads this machine's pwf tasks and `pwf session` choices, and adds tasks through its pwf.

use mimux_application::{
    ports::TaskTrackerError,
    task_tracker::{
        add_tracked_task::{self, AddTrackedTask},
        draft_tracked_task::{self, DraftTrackedTask},
        get_task_session_options::{self, GetTaskSessionOptions},
        list_tracked_tasks::{self, ListTrackedTasks},
    },
};
use mimux_models::{
    ProjectId,
    task_tracker::{TrackedTaskRequestId, TrackedTaskShorthand},
};
use mimux_wire::pb::{self, ErrorReason, task_tracker_service_server::TaskTrackerService};
use prost::Message as _;
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{error_detail, invalid_argument},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct TaskTrackerApi {
    state: AppState,
}

impl TaskTrackerApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }
}

#[tonic::async_trait]
impl TaskTrackerService for TaskTrackerApi {
    async fn list_tracked_tasks(
        &self,
        _request: Request<pb::ListTrackedTasksRequest>,
    ) -> Result<Response<pb::ListTrackedTasksResponse>, Status> {
        let listing = list_tracked_tasks::execute(ListTrackedTasks, &self.state.task_tracker)
            .await
            .map_err(|error| task_tracker_status("listing pwf tasks failed", &error))?;
        Ok(Response::new(pb::ListTrackedTasksResponse::from(&listing)))
    }

    async fn get_task_session_options(
        &self,
        _request: Request<pb::GetTaskSessionOptionsRequest>,
    ) -> Result<Response<pb::GetTaskSessionOptionsResponse>, Status> {
        let options =
            get_task_session_options::execute(GetTaskSessionOptions, &self.state.task_tracker)
                .await
                .map_err(|error| {
                    task_tracker_status("reading pwf session options failed", &error)
                })?;
        Ok(Response::new(pb::GetTaskSessionOptionsResponse::from(
            &options,
        )))
    }

    async fn add_tracked_task(
        &self,
        request: Request<pb::AddTrackedTaskRequest>,
    ) -> Result<Response<pb::AddTrackedTaskResponse>, Status> {
        let request = request.into_inner();
        let request = AddTrackedTask {
            project_id: project_id(request.project_id)?,
            shorthand: shorthand(request.shorthand)?,
            request_id: TrackedTaskRequestId::try_new(request.request_id)
                .map_err(|_| invalid_argument("request_id"))?,
        };
        let task = add_tracked_task::execute(request, &self.state.task_tracker)
            .await
            .map_err(|error| task_tracker_status("adding a pwf task failed", &error))?;
        Ok(Response::new(pb::AddTrackedTaskResponse::from(&task)))
    }

    async fn draft_tracked_task(
        &self,
        request: Request<pb::DraftTrackedTaskRequest>,
    ) -> Result<Response<pb::DraftTrackedTaskResponse>, Status> {
        let request = request.into_inner();
        let request = DraftTrackedTask {
            project_id: project_id(request.project_id)?,
            shorthand: shorthand(request.shorthand)?,
        };
        let draft = draft_tracked_task::execute(request, &self.state.task_tracker)
            .await
            .map_err(|error| task_tracker_status("drafting a pwf task failed", &error))?;
        Ok(Response::new(pb::DraftTrackedTaskResponse::from(&draft)))
    }
}

fn project_id(id: String) -> Result<ProjectId, Status> {
    ProjectId::try_new(id).map_err(|_| invalid_argument("project_id"))
}

fn shorthand(text: String) -> Result<TrackedTaskShorthand, Status> {
    TrackedTaskShorthand::try_new(text).map_err(|_| invalid_argument("shorthand"))
}

/// The status `error` answers with, whose message is the error's own; the log adds its causes.
fn task_tracker_status(context: &str, error: &TaskTrackerError) -> Status {
    let (code, reason) = match error {
        TaskTrackerError::NotInstalled => (
            Code::FailedPrecondition,
            ErrorReason::TaskTrackerNotInstalled,
        ),
        TaskTrackerError::Unreachable { .. } => {
            (Code::Unavailable, ErrorReason::TaskTrackerUnreachable)
        }
        TaskTrackerError::Failed { .. } => {
            (Code::FailedPrecondition, ErrorReason::TaskTrackerFailed)
        }
        TaskTrackerError::TimedOut { .. } | TaskTrackerError::AddUnconfirmed { .. } => {
            (Code::Unavailable, ErrorReason::TaskTrackerFailed)
        }
        TaskTrackerError::OutputTooLarge { .. } => {
            (Code::ResourceExhausted, ErrorReason::TaskTrackerFailed)
        }
        TaskTrackerError::Undecodable(_) => (Code::DataLoss, ErrorReason::TaskTrackerFailed),
        TaskTrackerError::Process(_) => (Code::Internal, ErrorReason::TaskTrackerFailed),
    };
    let mut causes = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        causes.push_str(": ");
        causes.push_str(&cause.to_string());
        source = cause.source();
    }
    tracing::warn!(context, error = %causes, grpc_code = ?code, "gRPC request failed");
    Status::with_details(
        code,
        error.to_string(),
        error_detail(reason).encode_to_vec().into(),
    )
}
