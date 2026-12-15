//! Native gRPC and browser gRPC-Web clients for Mimux services.

pub mod client_events;
#[cfg(any(test, all(target_arch = "wasm32", feature = "grpc-web")))]
mod deadline;
#[cfg(all(target_os = "linux", feature = "desktop-bus"))]
pub mod desktop_bus;
pub mod gateway_route;
#[cfg(all(not(target_arch = "wasm32"), feature = "local-server"))]
pub mod local_server;
pub mod profiles;
pub mod projects;
pub mod resumable_upload;
pub mod streamed_upload;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-streaming"))]
pub mod streaming;

use std::time::Duration;

use mimux_models::{connections::ConnectionAuthentication, file_preview::FilePreviewKind};
use mimux_wire::pb::{
    AnswerAgentRequest, CaptureTerminalSessionRequest, CreateProjectTerminalSessionsRequest,
    DeleteTerminalSessionRequest, EnsureTerminalSessionRequest, EnsureTerminalToolSessionRequest,
    ErrorDetail, ErrorReason, GetActiveProfileRequest, GetConnectionAuthenticationRequest,
    ListDirectoryRequest, ListProfilesRequest, ListTerminalPanesRequest, MountAppRequest, Profile,
    ReadFileRequest, ResolveTerminalPathRequest, ResumeAgentThreadRequest,
    RunTerminalCommandRequest, SendTerminalInputRequest, StartScratchTerminalSessionRequest,
    agent_service_client::AgentServiceClient, app_service_client::AppServiceClient,
    connection_service_client::ConnectionServiceClient, file_service_client::FileServiceClient,
    phone_card_service_client::PhoneCardServiceClient,
    profile_service_client::ProfileServiceClient,
    profile_terminal_tab_service_client::ProfileTerminalTabServiceClient,
    project_service_client::ProjectServiceClient,
    push_notification_service_client::PushNotificationServiceClient,
    resource_monitor_service_client::ResourceMonitorServiceClient,
    system_settings_service_client::SystemSettingsServiceClient,
    task_tracker_service_client::TaskTrackerServiceClient,
    terminal_action_service_client::TerminalActionServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
    usage_service_client::UsageServiceClient, workspace_service_client::WorkspaceServiceClient,
};
use prost::Message as _;
use thiserror::Error;
#[cfg(not(target_arch = "wasm32"))]
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Request, Status};

#[cfg(not(target_arch = "wasm32"))]
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
/// Leaves a request that names another host time for that host's Mimux to answer, since the
/// server allows the host's command 20 seconds, its SSH connection included.
const HOST_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
/// Leaves a mount time for the app's start command and the wait for its socket, after a start
/// already running for it.
const MOUNT_APP_REQUEST_TIMEOUT: Duration = Duration::from_secs(60);
const _: () = assert!(
    MOUNT_APP_REQUEST_TIMEOUT.as_secs()
        > mimux_models::apps::APP_START_COMMAND_DURATION_MAX.as_secs()
            + mimux_models::apps::APP_START_SOCKET_WAIT_MAX.as_secs()
);
/// Leaves joining two boxes' workspaces time to pull both, back up both databases, and have the
/// other box adopt the merge, which its server bounds within five minutes of the pulls.
const WORKSPACE_JOIN_REQUEST_TIMEOUT: Duration = Duration::from_mins(10);
/// Leaves turning the phone card on or off time for the requests it sends the card service, after
/// one already under way.
const PHONE_CARD_REQUEST_TIMEOUT: Duration = Duration::from_secs(75);
/// Leaves an upload time to reach the server and answer, beyond sending its bytes.
const UPLOAD_REQUEST_TIMEOUT_BASE: Duration = Duration::from_mins(5);
/// The slowest rate a transfer still finishes at: a weak mobile link, about half a megabit per
/// second, moves 100 MB in under half an hour.
const TRANSFER_BYTES_PER_SECOND_MIN: u64 = 64 * 1024;
const UPLOAD_REQUEST_TIMEOUT_MAX: Duration = Duration::from_hours(1);
/// Leaves a resumable upload's chunk time to reach the server and answer; a chunk that takes
/// longer is resent from where the server's staged bytes end.
const UPLOAD_CHUNK_REQUEST_TIMEOUT_BASE: Duration = Duration::from_secs(30);
const MAX_REQUEST_MESSAGE_SIZE: usize = 64 * 1024;
const MAX_RESPONSE_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const MAX_FILE_MESSAGE_SIZE: usize = 101 * 1024 * 1024;
/// The most a whole file read of unknown size can return.
const READ_FILE_BYTES_MAX: u64 = MAX_FILE_MESSAGE_SIZE as u64;
const READ_FILE_REQUEST_TIMEOUT_MAX: Duration = Duration::from_hours(1);

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("gRPC request failed ({code:?}){}", message_suffix(.message))]
pub struct RpcError {
    code: Code,
    message: String,
    detail: Option<Box<ErrorDetail>>,
    malformed_detail: bool,
}

/// `: message`, or nothing for a status without one, as tonic's own `UNIMPLEMENTED` is.
fn message_suffix(message: &str) -> String {
    if message.is_empty() {
        String::new()
    } else {
        format!(": {message}")
    }
}

impl RpcError {
    #[must_use]
    pub fn from_status(status: &Status) -> Self {
        let (detail, malformed_detail) = if status.details().is_empty() {
            (None, false)
        } else {
            match ErrorDetail::decode(status.details()) {
                Ok(detail) => (Some(Box::new(detail)), false),
                Err(_) => (None, true),
            }
        };
        Self {
            code: status.code(),
            message: status.message().to_owned(),
            detail,
            malformed_detail,
        }
    }

    #[must_use]
    pub fn invalid_response() -> Self {
        Self {
            code: Code::DataLoss,
            message: "the server returned an invalid response".to_owned(),
            detail: None,
            malformed_detail: true,
        }
    }

    #[must_use]
    pub const fn code(&self) -> Code {
        self.code
    }

    #[must_use]
    pub fn message(&self) -> &str {
        &self.message
    }

    #[must_use]
    pub fn detail(&self) -> Option<&ErrorDetail> {
        self.detail.as_deref()
    }

    #[must_use]
    pub fn reason(&self) -> Option<ErrorReason> {
        self.detail
            .as_ref()
            .and_then(|detail| ErrorReason::try_from(detail.reason).ok())
            .filter(|reason| *reason != ErrorReason::Unspecified)
    }

    /// Whether the server refused the call because the device must unlock with its passcode
    /// first.
    #[must_use]
    pub fn is_device_locked(&self) -> bool {
        self.reason() == Some(ErrorReason::DeviceLocked)
    }

    /// Classifies the failure by the server's reason, or by its status code when it sent none.
    #[must_use]
    pub fn kind(&self) -> RpcErrorKind {
        match self.reason() {
            Some(
                ErrorReason::ProjectNotFound
                | ErrorReason::ProfileNotFound
                | ErrorReason::ProfileProjectNotFound
                | ErrorReason::TerminalActionNotFound
                | ErrorReason::ResourceMonitorNotFound
                | ErrorReason::ProjectCheckoutMissing
                | ErrorReason::NotFound,
            ) => RpcErrorKind::NotFound,
            Some(
                ErrorReason::InvalidArgument
                | ErrorReason::PathMustBeAbsolute
                | ErrorReason::NotDirectory
                | ErrorReason::NotFile
                | ErrorReason::InvalidFileName
                | ErrorReason::FileTooLarge
                | ErrorReason::TerminalActionInvalidDefinition
                | ErrorReason::TerminalShellNotPosix
                | ErrorReason::CommandPaletteInvalidConfiguration
                | ErrorReason::InvalidSessionSelection
                | ErrorReason::PairingInvalid
                | ErrorReason::PairingOriginRequired,
            ) => RpcErrorKind::InvalidArgument,
            Some(
                ErrorReason::AlreadyExists
                | ErrorReason::ProfileAlreadyExists
                | ErrorReason::ProjectMetadataConflict
                | ErrorReason::ProjectAlreadyActive
                | ErrorReason::ProjectAlreadyPaused
                | ErrorReason::ProfileProjectLimitReached
                | ErrorReason::ProjectOrderConflict
                | ErrorReason::ProjectTerminalTabOrderConflict
                | ErrorReason::ProfileAppearanceInUse
                | ErrorReason::ProfileAppearanceConflict
                | ErrorReason::ProfileAppearancesExhausted
                | ErrorReason::ProfileLayoutConflict
                | ErrorReason::ProfileNameConflict
                | ErrorReason::ProfileTerminalSessionNotManaged
                | ErrorReason::ResourceMonitorLimitReached
                | ErrorReason::ResourceMonitorNotRunning
                | ErrorReason::ProfileTerminalCapacityReached
                | ErrorReason::TerminalActionAlreadyExists
                | ErrorReason::TerminalActionLimitReached
                | ErrorReason::TerminalActionInUse
                | ErrorReason::TerminalActionConflict
                | ErrorReason::TerminalSetupInUse
                | ErrorReason::TerminalSetupLimitReached
                | ErrorReason::TerminalControlsConflict
                | ErrorReason::PushSubscriptionsExhausted
                | ErrorReason::PairingCapacityReached
                | ErrorReason::UploadDestinationChanged
                | ErrorReason::Busy
                | ErrorReason::TailscaleConflict
                | ErrorReason::ProjectUpdateWarningsUnacknowledged
                | ErrorReason::TerminalCommandNotTyped
                | ErrorReason::TerminalSessionBusy
                | ErrorReason::HostMimuxUnsupported
                | ErrorReason::AgentDialogOpen
                | ErrorReason::AgentDialogNotShown,
            ) => RpcErrorKind::Conflict,
            Some(
                ErrorReason::AutostartUnavailable
                | ErrorReason::TerminalUnavailable
                | ErrorReason::TailscaleUnavailable
                | ErrorReason::ConnectionAddressUnavailable
                | ErrorReason::PairingAttemptsExhausted
                | ErrorReason::ResourceMonitorUnavailable
                | ErrorReason::TaskTrackerNotInstalled
                | ErrorReason::TaskTrackerUnreachable
                | ErrorReason::TaskTrackerFailed
                | ErrorReason::PhoneCardUnconfigured
                | ErrorReason::WakeUnconfigured
                | ErrorReason::WakeOtherNetwork
                | ErrorReason::WakeNetworkUnknown
                | ErrorReason::HostUnavailable,
            ) => RpcErrorKind::Unavailable,
            Some(_) => RpcErrorKind::Unexpected,
            None => match self.code {
                Code::NotFound => RpcErrorKind::NotFound,
                Code::InvalidArgument => RpcErrorKind::InvalidArgument,
                Code::AlreadyExists | Code::Aborted | Code::FailedPrecondition => {
                    RpcErrorKind::Conflict
                }
                Code::Unavailable
                | Code::DeadlineExceeded
                | Code::ResourceExhausted
                | Code::Unauthenticated => RpcErrorKind::Unavailable,
                _ => RpcErrorKind::Unexpected,
            },
        }
    }

    #[must_use]
    pub const fn requires_reconciliation(&self) -> bool {
        self.malformed_detail
            || (self.detail.is_none()
                && matches!(
                    self.code,
                    Code::Cancelled
                        | Code::Unknown
                        | Code::DeadlineExceeded
                        | Code::Internal
                        | Code::Unavailable
                ))
    }
}

/// What a failed request leaves its caller to do, which each frontend phrases for its audience.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RpcErrorKind {
    /// The request names something the server does not hold.
    NotFound,
    /// The request is malformed, or its values do not fit the resource.
    InvalidArgument,
    /// The resource's current state refuses the request; read it again before choosing a retry.
    Conflict,
    /// The server, a host, or a service it relies on cannot answer now.
    Unavailable,
    Unexpected,
}

impl From<Status> for RpcError {
    fn from(status: Status) -> Self {
        Self::from_status(&status)
    }
}

/// A profile as the server sent it, with the shared identity every box gives it, which survives
/// moving between boxes where its integer ID may not.
pub fn decode_profile(profile: Profile) -> Result<mimux_models::Profile, RpcError> {
    mimux_models::Profile::try_from(profile).map_err(|_| RpcError::invalid_response())
}

#[must_use]
pub fn request<T>(message: T) -> Request<T> {
    request_with_timeout(message, REQUEST_TIMEOUT)
}

/// A request to the tasks module, which refuses one that does not name pwf's release.
#[must_use]
pub fn tasks_request<T>(message: T) -> Request<T> {
    let mut request = request(message);
    request.metadata_mut().insert(
        pwf_wire::CLIENT_VERSION_METADATA_KEY,
        tonic::metadata::MetadataValue::from_static(pwf_wire::RELEASE),
    );
    request
}

/// A request that names the configured host whose own Mimux answers it, or none for this machine.
pub trait HostRequest {
    fn host(&self) -> Option<&str>;
}

macro_rules! host_requests {
    ($($request:ty),+ $(,)?) => {
        $(impl HostRequest for $request {
            fn host(&self) -> Option<&str> {
                self.host.as_deref()
            }
        })+
    };
}

host_requests!(
    AnswerAgentRequest,
    CaptureTerminalSessionRequest,
    CreateProjectTerminalSessionsRequest,
    DeleteTerminalSessionRequest,
    EnsureTerminalSessionRequest,
    EnsureTerminalToolSessionRequest,
    ListTerminalPanesRequest,
    ResolveTerminalPathRequest,
    ResumeAgentThreadRequest,
    RunTerminalCommandRequest,
    SendTerminalInputRequest,
    StartScratchTerminalSessionRequest,
);

impl HostRequest for ListDirectoryRequest {
    fn host(&self) -> Option<&str> {
        match &self.target {
            Some(mimux_wire::pb::list_directory_request::Target::TerminalSession(directory)) => {
                directory.host.as_deref()
            }
            _ => None,
        }
    }
}

/// Bounds a request that another host's Mimux answers by [`HOST_REQUEST_TIMEOUT`], and one for
/// this machine as [`request`] does.
#[must_use]
pub fn host_request<T: HostRequest>(message: T) -> Request<T> {
    let timeout = host_request_timeout(message.host());
    request_with_timeout(message, timeout)
}

const fn host_request_timeout(host: Option<&str>) -> Duration {
    match host {
        Some(_) => HOST_REQUEST_TIMEOUT,
        None => REQUEST_TIMEOUT,
    }
}

/// Bounds a mount by the time the app takes to start when its socket does not answer.
#[must_use]
pub fn mount_app_request(message: MountAppRequest) -> Request<MountAppRequest> {
    request_with_timeout(message, MOUNT_APP_REQUEST_TIMEOUT)
}

/// Bounds a file read by the time a slow link takes to bring what it can return: a preview of
/// text its start, and any other read the whole file, which some image previews also return, no
/// more than `file_size_bytes` when the caller knows the size.
#[must_use]
pub fn read_file_request(
    message: ReadFileRequest,
    file_size_bytes: Option<u64>,
) -> Request<ReadFileRequest> {
    let timeout = read_file_request_timeout(&message, file_size_bytes);
    request_with_timeout(message, timeout)
}

#[must_use]
pub fn read_file_request_timeout(
    message: &ReadFileRequest,
    file_size_bytes: Option<u64>,
) -> Duration {
    let returned_bytes_max = match message.preview {
        Some(bounds) if FilePreviewKind::from_path(&message.path) != FilePreviewKind::Image => {
            bounds.text_bytes_max
        }
        Some(_) | None => READ_FILE_BYTES_MAX,
    };
    let returned_bytes =
        file_size_bytes.map_or(returned_bytes_max, |size| size.min(returned_bytes_max));
    let transfer = Duration::from_secs(returned_bytes.div_ceil(TRANSFER_BYTES_PER_SECOND_MIN));
    host_request_timeout(message.host.as_deref())
        .saturating_add(transfer)
        .min(READ_FILE_REQUEST_TIMEOUT_MAX)
}

/// A request that joins or adopts a workspace, which waits for the other box.
#[must_use]
pub fn workspace_join_request<T>(message: T) -> Request<T> {
    request_with_timeout(message, WORKSPACE_JOIN_REQUEST_TIMEOUT)
}

/// A request to turn the phone card on or off, which answers once the card service has.
#[must_use]
pub fn phone_card_request<T>(message: T) -> Request<T> {
    request_with_timeout(message, PHONE_CARD_REQUEST_TIMEOUT)
}

/// Bounds an upload of `data_size_bytes` by the time a slow uplink takes to send it, since a
/// request that times out cannot resume.
#[must_use]
pub fn upload_request<T>(message: T, data_size_bytes: u64) -> Request<T> {
    request_with_timeout(message, upload_request_timeout(data_size_bytes))
}

#[must_use]
pub fn upload_request_timeout(data_size_bytes: u64) -> Duration {
    let send = Duration::from_secs(data_size_bytes.div_ceil(TRANSFER_BYTES_PER_SECOND_MIN));
    UPLOAD_REQUEST_TIMEOUT_BASE
        .saturating_add(send)
        .min(UPLOAD_REQUEST_TIMEOUT_MAX)
}

/// Bounds one chunk of a resumable upload by the time a slow uplink takes to send it.
#[must_use]
pub fn upload_chunk_request_timeout(data_size_bytes: u64) -> Duration {
    let send = Duration::from_secs(data_size_bytes.div_ceil(TRANSFER_BYTES_PER_SECOND_MIN));
    UPLOAD_CHUNK_REQUEST_TIMEOUT_BASE.saturating_add(send)
}

/// Bounds a resumable upload chunk of `data_size_bytes` sent by a native client.
#[must_use]
pub fn upload_chunk_request<T>(message: T, data_size_bytes: u64) -> Request<T> {
    request_with_timeout(message, upload_chunk_request_timeout(data_size_bytes))
}

fn request_with_timeout<T>(message: T, timeout: Duration) -> Request<T> {
    let mut request = Request::new(message);
    request.set_timeout(timeout);
    request
}

/// Tonic's channel ends a request that gets no answer by its `grpc-timeout`.
#[cfg(not(target_arch = "wasm32"))]
pub type ClientTransport =
    tonic::service::interceptor::InterceptedService<Channel, ClientAuthorization>;

#[cfg(not(target_arch = "wasm32"))]
#[derive(Clone)]
pub struct ClientAuthorization(Option<tonic::metadata::MetadataValue<tonic::metadata::Ascii>>);

#[cfg(not(target_arch = "wasm32"))]
impl tonic::service::Interceptor for ClientAuthorization {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        if let Some(authorization) = &self.0 {
            request
                .metadata_mut()
                .insert("authorization", authorization.clone());
        }
        Ok(request)
    }
}

#[cfg(all(target_arch = "wasm32", feature = "grpc-web"))]
pub type ClientTransport = deadline::Deadlines;

#[cfg(any(
    not(target_arch = "wasm32"),
    all(target_arch = "wasm32", feature = "grpc-web")
))]
#[derive(Clone)]
pub struct MimuxClient {
    agents: AgentServiceClient<ClientTransport>,
    apps: AppServiceClient<ClientTransport>,
    connections: ConnectionServiceClient<ClientTransport>,
    files: FileServiceClient<ClientTransport>,
    terminal_actions: TerminalActionServiceClient<ClientTransport>,
    /// Boxed, since every client holds one and few use it.
    phone_card: Box<PhoneCardServiceClient<ClientTransport>>,
    profiles: ProfileServiceClient<ClientTransport>,
    profile_terminal_tabs: ProfileTerminalTabServiceClient<ClientTransport>,
    projects: ProjectServiceClient<ClientTransport>,
    push_notifications: PushNotificationServiceClient<ClientTransport>,
    resource_monitors: ResourceMonitorServiceClient<ClientTransport>,
    system_settings: SystemSettingsServiceClient<ClientTransport>,
    task_tracker: TaskTrackerServiceClient<ClientTransport>,
    terminal_sessions: TerminalSessionServiceClient<ClientTransport>,
    usage: UsageServiceClient<ClientTransport>,
    /// Boxed, since every client holds one and only the CLI uses it.
    workspace: Box<WorkspaceServiceClient<ClientTransport>>,
    /// The git module's project service, which the native terminal's Agents sidebar and the
    /// browser's Branches follow.
    git_projects: gtl_wire::v1::project_service_client::ProjectServiceClient<ClientTransport>,
    /// Where the browser transport sends each call, which browser uploads, sent apart from the
    /// transport, follow too; a native client's channel stays on the endpoint it names.
    route: gateway_route::GatewayRoute,
    /// The tasks module's task service, whose requests [`tasks_request`] builds.
    tasks: pwf_wire::pb::task_service_client::TaskServiceClient<ClientTransport>,
}

#[cfg(not(target_arch = "wasm32"))]
#[derive(Debug, Error)]
pub enum AuthenticatedConnectError {
    #[error("Mimux requires an HTTPS or loopback HTTP origin")]
    InvalidOrigin(#[from] mimux_models::connections::ConnectionValueError),
    #[error(transparent)]
    Transport(#[from] tonic::transport::Error),
}

#[cfg(not(target_arch = "wasm32"))]
impl MimuxClient {
    /// Connects to a native gRPC endpoint.
    pub async fn connect(endpoint: String) -> Result<Self, tonic::transport::Error> {
        let channel = Endpoint::from_shared(endpoint.clone())?
            .connect_timeout(CONNECT_TIMEOUT)
            .connect()
            .await?;
        Ok(Self::new(
            ClientTransport::new(channel, ClientAuthorization(None)),
            native_route(endpoint),
        ))
    }

    pub async fn connect_authenticated(
        endpoint: String,
        authorization: tonic::metadata::MetadataValue<tonic::metadata::Ascii>,
    ) -> Result<Self, AuthenticatedConnectError> {
        let origin = mimux_models::connections::ConnectionOrigin::parse(&endpoint)?;
        let endpoint = origin.as_str().to_owned();
        let channel = Endpoint::from_shared(endpoint.clone())?
            .connect_timeout(CONNECT_TIMEOUT)
            .connect()
            .await?;
        Ok(Self::new(
            ClientTransport::new(channel, ClientAuthorization(Some(authorization))),
            native_route(endpoint),
        ))
    }

    /// Creates a native client whose channel connects on the first request.
    pub fn connect_lazy(endpoint: String) -> Result<Self, tonic::transport::Error> {
        let channel = Endpoint::from_shared(endpoint.clone())?.connect_lazy();
        Ok(Self::new(
            ClientTransport::new(channel, ClientAuthorization(None)),
            native_route(endpoint),
        ))
    }
}

#[cfg(all(not(target_arch = "wasm32"), feature = "local-server"))]
impl MimuxClient {
    /// A client on `channel`, which reaches the server's local socket at `endpoint` and sends no
    /// credential.
    fn from_local_channel(
        channel: Channel,
        endpoint: &mimux_local_transport::LocalEndpoint,
    ) -> Self {
        Self::new(
            ClientTransport::new(channel, ClientAuthorization(None)),
            native_route(format!("unix:{}", endpoint.path().display())),
        )
    }
}

/// The route a native client names, which its channel keeps to.
#[cfg(not(target_arch = "wasm32"))]
fn native_route(endpoint: String) -> gateway_route::GatewayRoute {
    gateway_route::GatewayRoute::new(gateway_route::GatewayDestination::new(endpoint, None, None))
}

#[cfg(all(target_arch = "wasm32", feature = "grpc-web"))]
impl MimuxClient {
    /// Connects to a browser-accessible gRPC-Web endpoint, sending its cookies even when the
    /// endpoint is another origin of the page's site.
    #[must_use]
    pub fn connect_grpc_web(endpoint: String) -> Self {
        Self::connect_gateway(gateway_route::GatewayRoute::new(
            gateway_route::GatewayDestination::new(endpoint, None, None),
        ))
    }

    /// Connects to a gRPC-Web endpoint with `credential` alone, which requests send as
    /// `Authorization: Bearer`; they send and take no cookies, so the endpoint's answer is about
    /// the credential.
    #[must_use]
    pub fn connect_grpc_web_with_bearer_alone(
        endpoint: String,
        credential: &mimux_models::connections::ConnectionCredential,
    ) -> Self {
        Self::connect_route(
            gateway_route::GatewayRoute::new(gateway_route::GatewayDestination::new(
                endpoint,
                Some(credential),
                None,
            )),
            tonic_web_wasm_client::options::Credentials::Omit,
        )
    }

    /// Calls wherever `route` leads as each call starts, sending the page's cookies there too.
    #[must_use]
    pub fn connect_gateway(route: gateway_route::GatewayRoute) -> Self {
        Self::connect_route(route, tonic_web_wasm_client::options::Credentials::Include)
    }

    fn connect_route(
        route: gateway_route::GatewayRoute,
        cookies: tonic_web_wasm_client::options::Credentials,
    ) -> Self {
        Self::new(
            deadline::Deadlines::new(
                route.clone(),
                tonic_web_wasm_client::options::FetchOptions::new()
                    .credentials(cookies)
                    .redirect(tonic_web_wasm_client::options::Redirect::Error),
            ),
            route,
        )
    }
}

#[cfg(any(
    not(target_arch = "wasm32"),
    all(target_arch = "wasm32", feature = "grpc-web")
))]
impl MimuxClient {
    fn new(transport: ClientTransport, route: gateway_route::GatewayRoute) -> Self {
        Self {
            tasks: pwf_wire::pb::task_service_client::TaskServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            git_projects: gtl_wire::v1::project_service_client::ProjectServiceClient::new(
                transport.clone(),
            )
            .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
            .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            agents: AgentServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            apps: AppServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            connections: ConnectionServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            files: FileServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_FILE_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_FILE_MESSAGE_SIZE),
            terminal_actions: TerminalActionServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            phone_card: Box::new(
                PhoneCardServiceClient::new(transport.clone())
                    .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                    .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            ),
            profiles: ProfileServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            profile_terminal_tabs: ProfileTerminalTabServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            projects: ProjectServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            push_notifications: PushNotificationServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            resource_monitors: ResourceMonitorServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            system_settings: SystemSettingsServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            task_tracker: TaskTrackerServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            terminal_sessions: TerminalSessionServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            usage: UsageServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            route,
            workspace: Box::new(
                WorkspaceServiceClient::new(transport)
                    .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                    .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            ),
        }
    }

    /// The machine name of the box calls go to now, which an absent host in its answers names;
    /// unknown for a native client, whose server names its own sessions with no host.
    #[must_use]
    pub fn gateway_machine(&self) -> mimux_models::GatewayMachine {
        mimux_models::GatewayMachine::new(self.route.destination().machine().cloned())
    }

    /// The route every call of this client follows.
    #[must_use]
    pub const fn route(&self) -> &gateway_route::GatewayRoute {
        &self.route
    }

    #[must_use]
    pub fn agents(&self) -> AgentServiceClient<ClientTransport> {
        self.agents.clone()
    }

    /// The git module's project service on the same server.
    #[must_use]
    pub fn git_projects(
        &self,
    ) -> gtl_wire::v1::project_service_client::ProjectServiceClient<ClientTransport> {
        self.git_projects.clone()
    }

    /// The tasks module's task service on the same server; send it [`tasks_request`]s.
    #[must_use]
    pub fn tasks(&self) -> pwf_wire::pb::task_service_client::TaskServiceClient<ClientTransport> {
        self.tasks.clone()
    }

    #[must_use]
    pub fn apps(&self) -> AppServiceClient<ClientTransport> {
        self.apps.clone()
    }

    #[must_use]
    pub fn connections(&self) -> ConnectionServiceClient<ClientTransport> {
        self.connections.clone()
    }

    #[must_use]
    pub fn files(&self) -> FileServiceClient<ClientTransport> {
        self.files.clone()
    }

    #[must_use]
    pub fn terminal_actions(&self) -> TerminalActionServiceClient<ClientTransport> {
        self.terminal_actions.clone()
    }

    #[must_use]
    pub fn profiles(&self) -> ProfileServiceClient<ClientTransport> {
        self.profiles.clone()
    }

    #[must_use]
    pub fn profile_terminal_tabs(&self) -> ProfileTerminalTabServiceClient<ClientTransport> {
        self.profile_terminal_tabs.clone()
    }

    #[must_use]
    pub fn projects(&self) -> ProjectServiceClient<ClientTransport> {
        self.projects.clone()
    }

    #[must_use]
    pub fn push_notifications(&self) -> PushNotificationServiceClient<ClientTransport> {
        self.push_notifications.clone()
    }

    #[must_use]
    pub fn resource_monitors(&self) -> ResourceMonitorServiceClient<ClientTransport> {
        self.resource_monitors.clone()
    }

    #[must_use]
    pub fn system_settings(&self) -> SystemSettingsServiceClient<ClientTransport> {
        self.system_settings.clone()
    }

    /// This machine's pwf tasks and `pwf session` choices, which the server reads.
    #[must_use]
    pub fn task_tracker(&self) -> TaskTrackerServiceClient<ClientTransport> {
        self.task_tracker.clone()
    }

    #[must_use]
    pub fn terminal_sessions(&self) -> TerminalSessionServiceClient<ClientTransport> {
        self.terminal_sessions.clone()
    }

    #[must_use]
    pub fn phone_card(&self) -> PhoneCardServiceClient<ClientTransport> {
        (*self.phone_card).clone()
    }

    #[must_use]
    pub fn usage(&self) -> UsageServiceClient<ClientTransport> {
        self.usage.clone()
    }

    #[must_use]
    pub fn workspace(&self) -> WorkspaceServiceClient<ClientTransport> {
        (*self.workspace).clone()
    }

    /// What the server answers about this client's credential, and for an authenticated client,
    /// the serving machine's name.
    pub async fn connection_authentication(&self) -> Result<ConnectionAuthentication, RpcError> {
        let response = self
            .connections()
            .get_connection_authentication(request(GetConnectionAuthenticationRequest {}))
            .await?
            .into_inner();
        ConnectionAuthentication::try_from(response).map_err(|_| RpcError::invalid_response())
    }

    /// Every profile, in the workspace's order, each with its shared identity.
    pub async fn list_profiles(&self) -> Result<Vec<mimux_models::Profile>, RpcError> {
        self.profiles()
            .list_profiles(request(ListProfilesRequest {}))
            .await?
            .into_inner()
            .profiles
            .into_iter()
            .map(decode_profile)
            .collect()
    }

    /// The workspace's active profile, decoded into the profile model, or `None` when it has
    /// none, which the server reports as not found.
    pub async fn active_profile(&self) -> Result<Option<mimux_models::Profile>, RpcError> {
        match self
            .profiles()
            .get_active_profile(request(GetActiveProfileRequest {}))
            .await
        {
            Ok(response) => response
                .into_inner()
                .profile
                .map(decode_profile)
                .transpose(),
            Err(status) if status.code() == Code::NotFound => Ok(None),
            Err(status) => Err(RpcError::from(status)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_arch = "wasm32"))]
    #[tokio::test]
    async fn authenticated_connections_reject_remote_http_before_connecting() {
        let result = MimuxClient::connect_authenticated(
            "http://192.0.2.8:7682".to_owned(),
            "Bearer test".parse().unwrap(),
        )
        .await;
        assert!(matches!(
            result,
            Err(AuthenticatedConnectError::InvalidOrigin(_))
        ));
    }

    fn deadline<T>(
        request: &Request<T>,
    ) -> Option<tonic::metadata::MetadataValue<tonic::metadata::Ascii>> {
        request.metadata().get("grpc-timeout").cloned()
    }

    #[test]
    fn a_profile_decodes_with_its_shared_id() {
        let profile = Profile {
            profile_id: 3,
            name: "work".to_owned(),
            file_filter: mimux_wire::pb::ProfileFileFilter::ProfileProjects.into(),
            appearance: Some(mimux_wire::pb::ProfileAppearance {
                icon: "folder-git-2".to_owned(),
                color: "#f47700".to_owned(),
            }),
            shared_id: Some("0f".repeat(16)),
            ..Profile::default()
        };
        let decoded = decode_profile(profile.clone()).unwrap();
        assert_eq!(
            decoded.shared_id(),
            Some(&mimux_models::workspace::ProfileSharedId::try_new("0f".repeat(16)).unwrap())
        );
        assert_eq!(
            decode_profile(Profile {
                shared_id: Some("0F".repeat(16)),
                ..profile
            })
            .unwrap_err(),
            RpcError::invalid_response()
        );
    }

    #[test]
    fn a_status_without_a_message_leaves_none_dangling() {
        let bare = RpcError::from_status(&Status::unimplemented(""));
        let described = RpcError::from_status(&Status::not_found("app was not found"));

        assert_eq!(bare.to_string(), "gRPC request failed (Unimplemented)");
        assert_eq!(
            described.to_string(),
            "gRPC request failed (NotFound): app was not found"
        );
    }

    #[test]
    fn requests_for_another_host_wait_for_its_command() {
        let local = EnsureTerminalSessionRequest::default();
        let remote = EnsureTerminalSessionRequest {
            host: Some("notebook".to_owned()),
            ..Default::default()
        };
        assert_eq!(deadline(&host_request(local)), deadline(&request(())));
        assert_eq!(
            deadline(&host_request(remote)),
            deadline(&request_with_timeout((), HOST_REQUEST_TIMEOUT))
        );
        let folder = |host: Option<&str>| ListDirectoryRequest {
            target: Some(
                mimux_wire::pb::list_directory_request::Target::TerminalSession(
                    mimux_wire::pb::TerminalSessionDirectory {
                        host: host.map(str::to_owned),
                        ..Default::default()
                    },
                ),
            ),
            ..Default::default()
        };
        assert_eq!(folder(Some("notebook")).host(), Some("notebook"));
        assert_eq!(folder(None).host(), None);
        assert_eq!(ListDirectoryRequest::default().host(), None);
    }

    #[test]
    fn file_reads_wait_for_what_they_can_return_on_a_slow_link() {
        let bounds = Some(mimux_wire::pb::ReadFilePreviewBounds {
            text_bytes_max: 1024 * 1024,
            image_edge_pixels_max: 2048,
        });
        let preview = ReadFileRequest {
            path: "/notes/log.txt".to_owned(),
            preview: bounds,
            ..Default::default()
        };
        let preview_transfer = Duration::from_secs(16);
        assert_eq!(
            read_file_request_timeout(&preview, None),
            REQUEST_TIMEOUT + preview_transfer
        );
        assert_eq!(
            read_file_request_timeout(&preview, Some(100 * 1024 * 1024)),
            REQUEST_TIMEOUT + preview_transfer
        );
        assert_eq!(
            read_file_request_timeout(&preview, Some(64 * 1024)),
            REQUEST_TIMEOUT + Duration::from_secs(1)
        );
        let image = ReadFileRequest {
            path: "/photos/animation.GIF".to_owned(),
            preview: bounds,
            ..Default::default()
        };
        assert_eq!(
            read_file_request_timeout(&image, Some(4 * 1024 * 1024)),
            REQUEST_TIMEOUT + Duration::from_secs(64)
        );
        let whole = ReadFileRequest::default();
        assert_eq!(
            read_file_request_timeout(&whole, Some(100 * 1024 * 1024)),
            REQUEST_TIMEOUT + Duration::from_secs(1600)
        );
        assert_eq!(
            read_file_request_timeout(&whole, None),
            REQUEST_TIMEOUT + Duration::from_secs(1616)
        );
        let remote = ReadFileRequest {
            host: Some("notebook".to_owned()),
            ..Default::default()
        };
        assert_eq!(
            read_file_request_timeout(&remote, Some(0)),
            HOST_REQUEST_TIMEOUT
        );
        assert_eq!(
            read_file_request_timeout(&whole, Some(u64::MAX)),
            REQUEST_TIMEOUT + Duration::from_secs(1616)
        );
    }

    #[test]
    fn upload_timeouts_grow_with_size_until_their_cap() {
        assert_eq!(upload_request_timeout(0), UPLOAD_REQUEST_TIMEOUT_BASE);
        assert_eq!(
            upload_request_timeout(100 * 1024 * 1024),
            UPLOAD_REQUEST_TIMEOUT_BASE + Duration::from_secs(1600)
        );
        assert_eq!(upload_request_timeout(u64::MAX), UPLOAD_REQUEST_TIMEOUT_MAX);
    }

    #[test]
    fn typed_error_details_survive_the_tonic_status_boundary() {
        let detail = ErrorDetail {
            reason: ErrorReason::ProjectNotFound.into(),
            project_id: Some("MUX".to_owned()),
            ..Default::default()
        };
        let status = Status::with_details(
            Code::NotFound,
            "project was not found",
            detail.encode_to_vec().into(),
        );

        let error = RpcError::from_status(&status);

        assert_eq!(error.reason(), Some(ErrorReason::ProjectNotFound));
        assert_eq!(
            error
                .detail()
                .and_then(|detail| detail.project_id.as_deref()),
            Some("MUX")
        );
        assert!(!error.requires_reconciliation());
    }

    #[test]
    fn transport_like_statuses_require_reconciliation_without_server_details() {
        let error = RpcError::from_status(&Status::unavailable("connection closed"));

        assert!(error.requires_reconciliation());
    }
}
