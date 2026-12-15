//! Private local gRPC client for `gtl-server`.

mod authorization;
mod request_failure;
pub mod terminal_diff;
mod viewer;

use std::time::Duration;

pub use authorization::ChannelAuthorization;
use gtl_wire::v1::{
    self, diff_service_client::DiffServiceClient, project_service_client::ProjectServiceClient,
    repository_service_client::RepositoryServiceClient,
    settings_service_client::SettingsServiceClient, tag_service_client::TagServiceClient,
    viewer_service_client::ViewerServiceClient,
};
pub use mimux_local_transport::{ConfiguredServerPort, LocalEndpoint, instance};
pub use request_failure::RequestFailure;
use tonic::{Request, Status, transport::Channel};
use tonic_health::pb::{HealthCheckRequest, health_client::HealthClient};
pub use viewer::{ViewerClient, ViewerClientError, ViewerRowStream, ViewerVersionStream};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);
const OPERATION_TIMEOUT: Duration = Duration::from_mins(30);
const MAX_REQUEST_MESSAGE_SIZE: usize = 64 * 1024;
const MAX_RESPONSE_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error(transparent)]
    InstanceSelection(#[from] instance::InstanceSelectionError),
    #[error("could not connect to the git module on gtl's local endpoint")]
    Transport(#[from] mimux_local_transport::ConnectError),
    #[error("the git module's health check failed")]
    Health(#[source] Status),
}

impl ConnectError {
    /// Returns the gRPC status when the server rejected its health check.
    #[must_use]
    pub const fn status(&self) -> Option<&Status> {
        match self {
            Self::Health(status) => Some(status),
            Self::InstanceSelection(_) | Self::Transport(_) => None,
        }
    }

    /// Decodes why the connection could not be used.
    #[must_use]
    pub fn failure(&self) -> RequestFailure {
        match self {
            Self::Health(status) => RequestFailure::from_status(status),
            Self::InstanceSelection(_) | Self::Transport(_) => RequestFailure::Disconnected,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ClientError {
    #[error("{}", .0.message())]
    Rpc(#[from] Status),
}

#[derive(Debug, thiserror::Error)]
pub enum ViewerServerInfoError {
    #[error("{}", .0.message())]
    Rpc(#[from] Status),
    #[error("the git module returned an invalid instance ID")]
    InvalidInstanceId,
    #[error("the git module returned an invalid viewer protocol version")]
    InvalidProtocolVersion,
}

impl ViewerServerInfoError {
    /// Decodes the server's failure; `None` means the server answered with invalid values.
    #[must_use]
    pub fn failure(&self) -> Option<RequestFailure> {
        match self {
            Self::Rpc(status) => Some(RequestFailure::from_status(status)),
            Self::InvalidInstanceId | Self::InvalidProtocolVersion => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ViewerServerInfo {
    server_instance_id: String,
    protocol_version: u32,
    server_version: String,
}

impl ViewerServerInfo {
    fn try_from_response(
        response: &v1::GetViewerServerInfoResponse,
    ) -> Result<Self, ViewerServerInfoError> {
        let server_instance_id = uuid::Uuid::parse_str(&response.server_instance_id)
            .map_err(|_| ViewerServerInfoError::InvalidInstanceId)?
            .to_string();
        if response.protocol_version == 0 {
            return Err(ViewerServerInfoError::InvalidProtocolVersion);
        }
        Ok(Self {
            server_instance_id,
            protocol_version: response.protocol_version,
            server_version: response.server_version.clone(),
        })
    }

    #[must_use]
    pub fn server_instance_id(&self) -> &str {
        &self.server_instance_id
    }

    #[must_use]
    pub fn server_version(&self) -> &str {
        &self.server_version
    }

    #[must_use]
    pub const fn protocol_version(&self) -> u32 {
        self.protocol_version
    }
}

impl ClientError {
    /// Returns the gRPC status received for the failed request.
    #[must_use]
    pub const fn status(&self) -> &Status {
        match self {
            Self::Rpc(status) => status,
        }
    }

    /// Decodes the typed failure the server reported, or a lost connection.
    #[must_use]
    pub fn failure(&self) -> RequestFailure {
        RequestFailure::from_status(self.status())
    }
}

/// Defines one `GtlClient` method per unary RPC, each sending its request through the named
/// service client and returning the response message.
macro_rules! unary_methods {
    ($($service:ident.$rpc:ident($request:ty) -> $response:ty;)+) => {
        $(
            pub async fn $rpc(&self, request: $request) -> Result<$response, ClientError> {
                self.$service()
                    .$rpc(request)
                    .await
                    .map(tonic::Response::into_inner)
                    .map_err(ClientError::from)
            }
        )+
    };
}

#[derive(Debug, Clone)]
pub struct GtlClient {
    channel: Channel,
    endpoint: LocalEndpoint,
}

impl GtlClient {
    /// Connects to the instance this process selects, as [`instance::port_from_environment`]
    /// selects it.
    pub async fn connect_local() -> Result<Self, ConnectError> {
        let port = instance::port_from_environment(None)?;
        let endpoint =
            LocalEndpoint::for_port(port).map_err(mimux_local_transport::ConnectError::from)?;
        Self::connect(&endpoint).await
    }

    /// Connects to an explicitly resolved local endpoint.
    pub async fn connect(endpoint: &LocalEndpoint) -> Result<Self, ConnectError> {
        gtl_stage_trace::mark!("connect.start");
        let channel = endpoint
            .connect(CONNECT_TIMEOUT, OPERATION_TIMEOUT)
            .await
            .map_err(ConnectError::Transport)?;
        gtl_stage_trace::mark!("connect.transport.end");
        let client = Self {
            channel,
            endpoint: endpoint.clone(),
        };
        client
            .check_health_inner()
            .await
            .map_err(ConnectError::Health)?;
        gtl_stage_trace::mark!("connect.health.end");
        Ok(client)
    }

    pub async fn check_health(&self) -> Result<(), ClientError> {
        self.check_health_inner().await.map_err(ClientError::from)
    }

    unary_methods! {
        diff_client.render_diff(v1::RenderDiffRequest) -> v1::RenderDiffResponse;
        diff_client.render_text_diff(v1::RenderTextDiffRequest) -> v1::RenderTextDiffResponse;
        diff_client.present_text_diff(v1::PresentTextDiffRequest) -> v1::PresentTextDiffResponse;
        diff_client.resolve_remote_diff(v1::ResolveRemoteDiffRequest) -> v1::ResolveRemoteDiffResponse;
        diff_client.present_diff(v1::PresentDiffRequest) -> v1::PresentDiffResponse;
        diff_client.present_merge_diff(v1::PresentMergeDiffRequest) -> v1::PresentMergeDiffResponse;
        diff_client.present_subrepository_diffs(v1::PresentSubrepositoryDiffsRequest) -> v1::PresentSubrepositoryDiffsResponse;
        diff_client.present_project_repository_diffs(v1::PresentProjectRepositoryDiffsRequest) -> v1::PresentProjectRepositoryDiffsResponse;
        diff_client.render_merge_diff(v1::RenderMergeDiffRequest) -> v1::RenderMergeDiffResponse;
        diff_client.render_subrepository_diffs(v1::RenderSubrepositoryDiffsRequest) -> v1::RenderSubrepositoryDiffsResponse;
        diff_client.render_project_repository_diffs(v1::RenderProjectRepositoryDiffsRequest) -> v1::RenderProjectRepositoryDiffsResponse;
        project_client.push_project_repositories(v1::PushProjectRepositoriesRequest) -> v1::PushProjectRepositoriesResponse;
        project_client.pull_project_repositories(v1::PullProjectRepositoriesRequest) -> v1::PullProjectRepositoriesResponse;
        project_client.get_project_repository_statuses(v1::GetProjectRepositoryStatusesRequest) -> v1::GetProjectRepositoryStatusesResponse;
        project_client.get_project_repository(v1::GetProjectRepositoryRequest) -> v1::GetProjectRepositoryResponse;
        project_client.create_project(v1::CreateProjectRequest) -> v1::CreateProjectResponse;
        project_client.get_project(v1::GetProjectRequest) -> v1::GetProjectResponse;
        project_client.get_project_settings(v1::GetProjectSettingsRequest) -> v1::GetProjectSettingsResponse;
        project_client.update_project_settings(v1::UpdateProjectSettingsRequest) -> v1::UpdateProjectSettingsResponse;
        project_client.update_project_box_sync(v1::UpdateProjectBoxSyncRequest) -> v1::UpdateProjectBoxSyncResponse;
        project_client.list_active_projects(v1::ListActiveProjectsRequest) -> v1::ListActiveProjectsResponse;
        project_client.update_project_scope(v1::UpdateProjectScopeRequest) -> v1::UpdateProjectScopeResponse;
        project_client.pause_project(v1::PauseProjectRequest) -> v1::PauseProjectResponse;
        project_client.resume_project(v1::ResumeProjectRequest) -> v1::ResumeProjectResponse;
        project_client.manage_projects(v1::ManageProjectsRequest) -> v1::ManageProjectsResponse;
        project_client.unmanage_projects(v1::UnmanageProjectsRequest) -> v1::UnmanageProjectsResponse;
        repository_client.plan_repository_push(v1::PlanRepositoryPushRequest) -> v1::PlanRepositoryPushResponse;
        repository_client.execute_repository_push(v1::ExecuteRepositoryPushRequest) -> v1::ExecuteRepositoryPushResponse;
        repository_client.plan_recursive_repository_push(v1::PlanRecursiveRepositoryPushRequest) -> v1::PlanRecursiveRepositoryPushResponse;
        repository_client.execute_recursive_repository_push(v1::ExecuteRecursiveRepositoryPushRequest) -> v1::ExecuteRecursiveRepositoryPushResponse;
        repository_client.pull_repository(v1::PullRepositoryRequest) -> v1::PullRepositoryResponse;
        repository_client.get_repository_status(v1::GetRepositoryStatusRequest) -> v1::GetRepositoryStatusResponse;
        repository_client.get_worktree_statuses(v1::GetWorktreeStatusesRequest) -> v1::GetWorktreeStatusesResponse;
        repository_client.get_recursive_repository_statuses(v1::GetRecursiveRepositoryStatusesRequest) -> v1::GetRecursiveRepositoryStatusesResponse;
        settings_client.set_viewer_theme(v1::SetViewerThemeRequest) -> v1::SetViewerThemeResponse;
        tag_client.plan_tag_bump(v1::PlanTagBumpRequest) -> v1::PlanTagBumpResponse;
        tag_client.execute_tag_bump(v1::ExecuteTagBumpRequest) -> v1::ExecuteTagBumpResponse;
        tag_client.list_tags(v1::ListTagsRequest) -> v1::ListTagsResponse;
        tag_client.add_tag(v1::AddTagRequest) -> v1::AddTagResponse;
        tag_client.push_tags(v1::PushTagsRequest) -> v1::PushTagsResponse;
        tag_client.add_and_push_tag(v1::AddAndPushTagRequest) -> v1::AddAndPushTagResponse;
        tag_client.label_tag(v1::LabelTagRequest) -> v1::LabelTagResponse;
    }
    /// Uploads `text` in bounded pieces and returns the identity the server stored it under.
    pub async fn store_diff_text(
        &self,
        text: &gtl_models::diffs::DiffText,
    ) -> Result<v1::StoreDiffTextResponse, ClientError> {
        let chunks = text
            .as_str()
            .as_bytes()
            .chunks(gtl_wire::diff_text::CHUNK_BYTES_MAX)
            .map(|chunk| v1::StoreDiffTextRequest {
                chunk: chunk.to_vec(),
            })
            .collect::<Vec<_>>();
        self.diff_client()
            .store_diff_text(tokio_stream::iter(chunks))
            .await
            .map(tonic::Response::into_inner)
            .map_err(ClientError::from)
    }

    /// Uploads GitHub's answer in bounded pieces after its `head`.
    pub async fn store_remote_diff(
        &self,
        head: v1::GitHubApiResponseHead,
        body: &[u8],
    ) -> Result<v1::StoreRemoteDiffResponse, ClientError> {
        use v1::store_remote_diff_request::Part;
        let parts = std::iter::once(Part::Head(head))
            .chain(
                body.chunks(gtl_wire::diff_text::CHUNK_BYTES_MAX)
                    .map(|chunk| Part::BodyChunk(chunk.to_vec())),
            )
            .map(|part| v1::StoreRemoteDiffRequest { part: Some(part) })
            .collect::<Vec<_>>();
        self.diff_client()
            .store_remote_diff(tokio_stream::iter(parts))
            .await
            .map(tonic::Response::into_inner)
            .map_err(ClientError::from)
    }

    pub async fn get_push_confirmation_requirement(
        &self,
    ) -> Result<v1::GetPushConfirmationRequirementResponse, ClientError> {
        self.settings_client()
            .get_push_confirmation_requirement(v1::GetPushConfirmationRequirementRequest {})
            .await
            .map(tonic::Response::into_inner)
            .map_err(ClientError::from)
    }

    #[must_use]
    pub const fn endpoint(&self) -> &LocalEndpoint {
        &self.endpoint
    }

    pub async fn get_viewer_server_info(&self) -> Result<ViewerServerInfo, ViewerServerInfoError> {
        let mut request = Request::new(v1::GetViewerServerInfoRequest {});
        request.set_timeout(HEALTH_TIMEOUT);
        let response = ViewerServiceClient::new(self.channel.clone())
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
            .get_viewer_server_info(request)
            .await?
            .into_inner();
        ViewerServerInfo::try_from_response(&response)
    }

    fn diff_client(&self) -> DiffServiceClient<Channel> {
        DiffServiceClient::new(self.channel.clone())
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
    }

    pub async fn get_project_scope(&self) -> Result<v1::GetProjectScopeResponse, ClientError> {
        self.project_client()
            .get_project_scope(v1::GetProjectScopeRequest {})
            .await
            .map(tonic::Response::into_inner)
            .map_err(ClientError::from)
    }

    fn project_client(&self) -> ProjectServiceClient<Channel> {
        ProjectServiceClient::new(self.channel.clone())
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
    }

    fn repository_client(&self) -> RepositoryServiceClient<Channel> {
        RepositoryServiceClient::new(self.channel.clone())
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
    }

    fn settings_client(&self) -> SettingsServiceClient<Channel> {
        SettingsServiceClient::new(self.channel.clone())
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
    }

    fn tag_client(&self) -> TagServiceClient<Channel> {
        TagServiceClient::new(self.channel.clone())
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
    }

    fn health_client(&self) -> HealthClient<Channel> {
        HealthClient::new(self.channel.clone())
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE)
    }

    async fn check_health_inner(&self) -> Result<(), Status> {
        let mut client = self.health_client();
        let mut request = Request::new(HealthCheckRequest {
            service: String::new(),
        });
        request.set_timeout(HEALTH_TIMEOUT);
        let response = client.check(request).await?.into_inner();
        if response.status != tonic_health::ServingStatus::Serving as i32 {
            return Err(Status::unavailable("the git module is not serving"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{error::Error, time::Duration};

    use gtl_wire::v1::{
        DiffTarget, Empty, PresentDiffRequest, PresentDiffResponse, PresentMergeDiffRequest,
        PresentMergeDiffResponse, PresentProjectRepositoryDiffsRequest,
        PresentProjectRepositoryDiffsResponse, PresentSubrepositoryDiffsRequest,
        PresentSubrepositoryDiffsResponse, RenderDiffRequest, RenderDiffResponse,
        RenderMergeDiffRequest, RenderMergeDiffResponse, RenderProjectRepositoryDiffsRequest,
        RenderProjectRepositoryDiffsResponse, RenderSubrepositoryDiffsRequest,
        RenderSubrepositoryDiffsResponse,
        diff_service_server::{DiffService, DiffServiceServer},
        diff_target, render_diff_response,
    };
    use mimux_local_transport::{LocalEndpoint, LocalListener};
    use tokio::sync::oneshot;
    use tonic::{Response, transport::Server};

    use super::*;

    type TestResult<T = ()> = Result<T, Box<dyn Error>>;

    #[test]
    fn rpc_error_displays_the_public_message_and_retains_the_status_source() -> TestResult {
        let error = ClientError::from(Status::unavailable(
            "project catalogue is temporarily unavailable",
        ));

        assert_eq!(
            error.to_string(),
            "project catalogue is temporarily unavailable"
        );
        let status = error
            .source()
            .and_then(|source| source.downcast_ref::<Status>())
            .ok_or("RPC error omitted its Tonic status source")?;
        assert_eq!(status.code(), tonic::Code::Unavailable);
        Ok(())
    }

    #[test]
    fn viewer_server_info_rejects_invalid_wire_values() {
        let invalid_instance =
            ViewerServerInfo::try_from_response(&v1::GetViewerServerInfoResponse {
                server_instance_id: "not-a-uuid".to_owned(),
                protocol_version: 1,
                server_version: "0.1.0".into(),
            })
            .unwrap_err();
        assert!(matches!(
            invalid_instance,
            ViewerServerInfoError::InvalidInstanceId
        ));

        let invalid_protocol =
            ViewerServerInfo::try_from_response(&v1::GetViewerServerInfoResponse {
                server_instance_id: uuid::Uuid::new_v4().to_string(),
                protocol_version: 0,
                server_version: "0.1.0".into(),
            })
            .unwrap_err();
        assert!(matches!(
            invalid_protocol,
            ViewerServerInfoError::InvalidProtocolVersion
        ));
    }

    #[tokio::test]
    async fn connects_through_the_private_local_transport() -> TestResult {
        let harness = TestHarness::start().await?;

        let client = GtlClient::connect(&harness.endpoint).await?;

        client.check_health().await?;
        assert_eq!(client.endpoint(), &harness.endpoint);
        harness.stop().await?;
        Ok(())
    }

    #[tokio::test]
    async fn sends_an_application_request_over_the_local_transport() -> TestResult {
        let harness = TestHarness::start().await?;
        let client = GtlClient::connect(&harness.endpoint).await?;

        let response = client
            .render_diff(RenderDiffRequest {
                working_directory: "/repo".into(),
                target: Some(DiffTarget {
                    selection: Some(diff_target::Selection::Unpushed(Empty {})),
                }),
                name: None,
            })
            .await?;

        assert!(matches!(
            response.outcome,
            Some(render_diff_response::Outcome::Empty(_))
        ));
        harness.stop().await?;
        Ok(())
    }

    #[derive(Clone)]
    struct TestDiff;

    #[tonic::async_trait]
    impl DiffService for TestDiff {
        async fn store_diff_text(
            &self,
            _request: Request<tonic::Streaming<v1::StoreDiffTextRequest>>,
        ) -> Result<Response<v1::StoreDiffTextResponse>, Status> {
            Err(Status::unimplemented("store_diff_text"))
        }

        async fn render_text_diff(
            &self,
            _request: Request<v1::RenderTextDiffRequest>,
        ) -> Result<Response<v1::RenderTextDiffResponse>, Status> {
            Err(Status::unimplemented("render_text_diff"))
        }

        async fn present_text_diff(
            &self,
            _request: Request<v1::PresentTextDiffRequest>,
        ) -> Result<Response<v1::PresentTextDiffResponse>, Status> {
            Err(Status::unimplemented("present_text_diff"))
        }

        async fn resolve_remote_diff(
            &self,
            _request: Request<v1::ResolveRemoteDiffRequest>,
        ) -> Result<Response<v1::ResolveRemoteDiffResponse>, Status> {
            Err(Status::unimplemented("resolve_remote_diff"))
        }

        async fn store_remote_diff(
            &self,
            _request: Request<tonic::Streaming<v1::StoreRemoteDiffRequest>>,
        ) -> Result<Response<v1::StoreRemoteDiffResponse>, Status> {
            Err(Status::unimplemented("store_remote_diff"))
        }

        async fn present_diff(
            &self,
            _request: Request<PresentDiffRequest>,
        ) -> Result<Response<PresentDiffResponse>, Status> {
            Ok(Response::new(PresentDiffResponse::default()))
        }

        async fn present_merge_diff(
            &self,
            _request: Request<PresentMergeDiffRequest>,
        ) -> Result<Response<PresentMergeDiffResponse>, Status> {
            Ok(Response::new(PresentMergeDiffResponse::default()))
        }

        async fn present_subrepository_diffs(
            &self,
            _request: Request<PresentSubrepositoryDiffsRequest>,
        ) -> Result<Response<PresentSubrepositoryDiffsResponse>, Status> {
            Ok(Response::new(PresentSubrepositoryDiffsResponse::default()))
        }

        async fn present_project_repository_diffs(
            &self,
            _request: Request<PresentProjectRepositoryDiffsRequest>,
        ) -> Result<Response<PresentProjectRepositoryDiffsResponse>, Status> {
            Ok(Response::new(
                PresentProjectRepositoryDiffsResponse::default(),
            ))
        }

        async fn render_diff(
            &self,
            _request: Request<RenderDiffRequest>,
        ) -> Result<Response<RenderDiffResponse>, Status> {
            Ok(Response::new(empty_diff_response()))
        }

        async fn render_merge_diff(
            &self,
            _request: Request<RenderMergeDiffRequest>,
        ) -> Result<Response<RenderMergeDiffResponse>, Status> {
            Ok(Response::new(RenderMergeDiffResponse::default()))
        }

        async fn render_subrepository_diffs(
            &self,
            _request: Request<RenderSubrepositoryDiffsRequest>,
        ) -> Result<Response<RenderSubrepositoryDiffsResponse>, Status> {
            Ok(Response::new(RenderSubrepositoryDiffsResponse::default()))
        }

        async fn render_project_repository_diffs(
            &self,
            _request: Request<RenderProjectRepositoryDiffsRequest>,
        ) -> Result<Response<RenderProjectRepositoryDiffsResponse>, Status> {
            Ok(Response::new(
                RenderProjectRepositoryDiffsResponse::default(),
            ))
        }
    }

    fn empty_diff_response() -> RenderDiffResponse {
        RenderDiffResponse {
            notes: Vec::new(),
            outcome: Some(render_diff_response::Outcome::Empty(Empty {})),
        }
    }

    struct TestHarness {
        _directory: tempfile::TempDir,
        endpoint: LocalEndpoint,
        shutdown: oneshot::Sender<()>,
        task: tokio::task::JoinHandle<Result<(), tonic::transport::Error>>,
    }

    async fn run_test_server(
        listener: LocalListener,
        shutdown_receiver: oneshot::Receiver<()>,
        ready: oneshot::Sender<()>,
    ) -> Result<(), tonic::transport::Error> {
        let (incoming, _ownership) = listener.into_parts();
        let (health_reporter, health_service) = tonic_health::server::health_reporter();
        health_reporter
            .set_service_status("", tonic_health::ServingStatus::Serving)
            .await;
        let _ = ready.send(());
        Server::builder()
            .add_service(health_service)
            .add_service(DiffServiceServer::new(TestDiff))
            .serve_with_incoming_shutdown(incoming, async move {
                let _ = shutdown_receiver.await;
            })
            .await
    }

    impl TestHarness {
        async fn start() -> TestResult<Self> {
            let directory = tempfile::tempdir()?;
            let endpoint = LocalEndpoint::from_root(directory.path().join("runtime"))?;
            let listener = LocalListener::bind(&endpoint, Duration::from_secs(1)).await?;
            let (shutdown, shutdown_receiver) = oneshot::channel();
            let (ready, ready_receiver) = oneshot::channel();
            let task = tokio::spawn(run_test_server(listener, shutdown_receiver, ready));
            ready_receiver
                .await
                .map_err(|_| "test server stopped before readiness")?;

            Ok(Self {
                _directory: directory,
                endpoint,
                shutdown,
                task,
            })
        }

        async fn stop(self) -> TestResult {
            self.shutdown
                .send(())
                .map_err(|()| "test server stopped before shutdown")?;
            tokio::time::timeout(Duration::from_secs(1), self.task).await???;
            Ok(())
        }
    }
}
