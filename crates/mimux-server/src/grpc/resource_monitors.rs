use std::time::Duration;

use mimux_application::{
    ports::ResourceReadError,
    resource_monitors::{
        get_resource_monitor::{self, GetResourceMonitorError},
        get_resource_monitor_report::{
            self, GetResourceMonitorReport, GetResourceMonitorReportError,
        },
        get_resource_snapshot::{self, GetResourceSnapshot},
        list_resource_monitors::{self, ListResourceMonitors},
        resource_monitor_store::ResourceMonitorStoreError,
        start_resource_monitor::StartResourceMonitorError,
        stop_resource_monitor::StopResourceMonitorError,
    },
};
use mimux_models::resource_monitors::{
    ResourceMonitorId, ResourceMonitorLabel, ResourceMonitorSchedule, report::ReportTopCount,
};
use mimux_wire::pb::{self, ErrorReason, resource_monitor_service_server::ResourceMonitorService};
use prost::Message as _;
use tonic::{Code, Request, Response, Status};

use crate::{
    grpc::{error_detail, invalid_argument, logged_status, status},
    resource_monitors::{MonitorsUnavailable, Recorder, StartError, StopError},
    state::AppState,
};

#[derive(Clone)]
pub(super) struct ResourceMonitorApi {
    state: AppState,
}

impl ResourceMonitorApi {
    pub(super) const fn new(state: AppState) -> Self {
        Self { state }
    }

    fn recorder(&self) -> Result<&Recorder, Status> {
        self.state
            .resource_monitors
            .recorder()
            .map_err(|unavailable| monitors_unavailable(unavailable.message()))
    }
}

#[tonic::async_trait]
impl ResourceMonitorService for ResourceMonitorApi {
    async fn start_resource_monitor(
        &self,
        request: Request<pb::StartResourceMonitorRequest>,
    ) -> Result<Response<pb::StartResourceMonitorResponse>, Status> {
        let request = request.into_inner();
        let schedule = ResourceMonitorSchedule::try_new(
            Duration::from_secs(request.duration_seconds.into()),
            request
                .interval_seconds
                .map(|seconds| Duration::from_secs(seconds.into())),
        )
        .map_err(|error| {
            Status::with_details(
                Code::InvalidArgument,
                error.to_string(),
                error_detail(ErrorReason::InvalidArgument)
                    .encode_to_vec()
                    .into(),
            )
        })?;
        let label = request
            .label
            .map(ResourceMonitorLabel::try_new)
            .transpose()
            .map_err(|_| invalid_argument("label"))?;
        let plan = self
            .state
            .resource_monitors
            .start(label, schedule)
            .await
            .map_err(|error| match error {
                StartError::Unavailable(unavailable) => monitors_unavailable(unavailable.message()),
                StartError::ShuttingDown => monitors_unavailable(
                    "the server is shutting down; start the resource monitor once it runs again",
                ),
                StartError::Start(error @ StartResourceMonitorError::LimitReached { .. }) => {
                    described_status(
                        Code::ResourceExhausted,
                        format!(
                            "{error}; find them with `mimux monitor list`, and stop one with \
                             `mimux monitor stop ID` to free a slot"
                        ),
                        ErrorReason::ResourceMonitorLimitReached,
                    )
                }
                StartError::Start(StartResourceMonitorError::Store(error)) => store_failed(&error),
                StartError::Identity(error) => logged_status(
                    "starting a resource monitor failed",
                    &format!("{error:#}"),
                    Code::Internal,
                    "the resource monitor could not start",
                    error_detail(ErrorReason::Unexpected),
                ),
            })?;
        Ok(Response::new(pb::StartResourceMonitorResponse {
            monitor_id: plan.id.to_string(),
        }))
    }

    async fn get_resource_monitor(
        &self,
        request: Request<pb::GetResourceMonitorRequest>,
    ) -> Result<Response<pb::GetResourceMonitorResponse>, Status> {
        let id = decode_id(request.into_inner().monitor_id)?;
        let monitor = get_resource_monitor::execute(&id, &self.recorder()?.store)
            .await
            .map_err(|error| match error {
                GetResourceMonitorError::NotFound => not_found(),
                GetResourceMonitorError::Store(error) => store_failed(&error),
            })?;
        Ok(Response::new(pb::GetResourceMonitorResponse {
            monitor: Some((&monitor).into()),
        }))
    }

    async fn list_resource_monitors(
        &self,
        _: Request<pb::ListResourceMonitorsRequest>,
    ) -> Result<Response<pb::ListResourceMonitorsResponse>, Status> {
        let monitors =
            list_resource_monitors::execute(ListResourceMonitors, &self.recorder()?.store)
                .await
                .map_err(|error| store_failed(&error))?;
        Ok(Response::new(pb::ListResourceMonitorsResponse {
            monitors: monitors.iter().map(Into::into).collect(),
        }))
    }

    async fn get_resource_monitor_report(
        &self,
        request: Request<pb::GetResourceMonitorReportRequest>,
    ) -> Result<Response<pb::GetResourceMonitorReportResponse>, Status> {
        let request = request.into_inner();
        let query = GetResourceMonitorReport {
            id: decode_id(request.monitor_id)?,
            top: decode_top_count(request.top_count)?,
        };
        let report = get_resource_monitor_report::execute(query, &self.recorder()?.store)
            .await
            .map_err(|error| match error {
                GetResourceMonitorReportError::NotFound => not_found(),
                GetResourceMonitorReportError::Store(error) => store_failed(&error),
            })?;
        Ok(Response::new(pb::GetResourceMonitorReportResponse {
            report: Some((&report).into()),
            text: report.to_string(),
        }))
    }

    async fn stop_resource_monitor(
        &self,
        request: Request<pb::StopResourceMonitorRequest>,
    ) -> Result<Response<pb::StopResourceMonitorResponse>, Status> {
        let id = decode_id(request.into_inner().monitor_id)?;
        self.state
            .resource_monitors
            .stop(id)
            .await
            .map_err(|error| match error {
                StopError::Unavailable(unavailable) => monitors_unavailable(unavailable.message()),
                StopError::Stop(StopResourceMonitorError::NotFound) => not_found(),
                StopError::Stop(StopResourceMonitorError::NotRunning) => status(
                    Code::FailedPrecondition,
                    "the resource monitor is not running",
                    error_detail(ErrorReason::ResourceMonitorNotRunning),
                ),
                StopError::Stop(StopResourceMonitorError::Store(error)) => store_failed(&error),
            })?;
        Ok(Response::new(pb::StopResourceMonitorResponse {}))
    }

    async fn get_resource_snapshot(
        &self,
        request: Request<pb::GetResourceSnapshotRequest>,
    ) -> Result<Response<pb::GetResourceSnapshotResponse>, Status> {
        let query = GetResourceSnapshot {
            top: decode_top_count(request.into_inner().top_count)?,
        };
        let recorder = self.recorder()?;
        let snapshot = get_resource_snapshot::execute(query, &recorder.reader, &recorder.traffic)
            .await
            .map_err(|error| match error {
                ResourceReadError::Unsupported => {
                    monitors_unavailable(MonitorsUnavailable::Unsupported.message())
                }
                ResourceReadError::Failed(error) => logged_status(
                    "reading resource usage failed",
                    &format!("{error:#}"),
                    Code::Unavailable,
                    "resource usage could not be read",
                    error_detail(ErrorReason::ResourceMonitorUnavailable),
                ),
            })?;
        Ok(Response::new(pb::GetResourceSnapshotResponse {
            snapshot: Some((&snapshot).into()),
            text: snapshot.to_string(),
        }))
    }
}

fn decode_id(value: String) -> Result<ResourceMonitorId, Status> {
    ResourceMonitorId::try_new(value).map_err(|_| invalid_argument("monitor_id"))
}

fn decode_top_count(value: Option<u32>) -> Result<ReportTopCount, Status> {
    value
        .map(ReportTopCount::try_new)
        .transpose()
        .map(Option::unwrap_or_default)
        .map_err(|_| invalid_argument("top_count"))
}

fn monitors_unavailable(message: impl Into<String>) -> Status {
    described_status(
        Code::Unavailable,
        message,
        ErrorReason::ResourceMonitorUnavailable,
    )
}

/// A status whose message the request's circumstances compose.
fn described_status(code: Code, message: impl Into<String>, reason: ErrorReason) -> Status {
    Status::with_details(code, message, error_detail(reason).encode_to_vec().into())
}

fn not_found() -> Status {
    status(
        Code::NotFound,
        "resource monitor was not found",
        error_detail(ErrorReason::ResourceMonitorNotFound),
    )
}

fn store_failed(error: &ResourceMonitorStoreError) -> Status {
    logged_status(
        "resource monitor storage failed",
        &format!("{:#}", error.0),
        Code::Internal,
        "resource monitor storage failed",
        error_detail(ErrorReason::Unexpected),
    )
}
