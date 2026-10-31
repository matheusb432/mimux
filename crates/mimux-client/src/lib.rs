//! Native gRPC and browser gRPC-Web clients for Mimux services.

#[cfg(all(not(target_arch = "wasm32"), feature = "local-server"))]
pub mod local_server;
pub mod streamed_upload;
#[cfg(all(not(target_arch = "wasm32"), feature = "native-streaming"))]
pub mod streaming;

use std::time::Duration;

use mimux_wire::pb::{
    ErrorDetail, ErrorReason, GetActiveProfileRequest, Profile,
    agent_service_client::AgentServiceClient, connection_service_client::ConnectionServiceClient,
    file_service_client::FileServiceClient, profile_service_client::ProfileServiceClient,
    profile_terminal_tab_service_client::ProfileTerminalTabServiceClient,
    project_service_client::ProjectServiceClient,
    push_notification_service_client::PushNotificationServiceClient,
    system_settings_service_client::SystemSettingsServiceClient,
    terminal_action_service_client::TerminalActionServiceClient,
    terminal_session_service_client::TerminalSessionServiceClient,
    usage_service_client::UsageServiceClient,
};
use prost::Message as _;
use thiserror::Error;
#[cfg(not(target_arch = "wasm32"))]
use tonic::transport::{Channel, Endpoint};
use tonic::{Code, Request, Status};

#[cfg(not(target_arch = "wasm32"))]
const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const REQUEST_TIMEOUT: Duration = Duration::from_secs(15);
const UPLOAD_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);
const MAX_REQUEST_MESSAGE_SIZE: usize = 64 * 1024;
const MAX_RESPONSE_MESSAGE_SIZE: usize = 4 * 1024 * 1024;
const MAX_FILE_MESSAGE_SIZE: usize = 101 * 1024 * 1024;

#[derive(Clone, Debug, Error, Eq, PartialEq)]
#[error("gRPC request failed ({code:?}): {message}")]
pub struct RpcError {
    code: Code,
    message: String,
    detail: Option<Box<ErrorDetail>>,
    malformed_detail: bool,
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

impl From<Status> for RpcError {
    fn from(status: Status) -> Self {
        Self::from_status(&status)
    }
}

#[must_use]
pub fn request<T>(message: T) -> Request<T> {
    request_with_timeout(message, REQUEST_TIMEOUT)
}

#[must_use]
pub fn upload_request<T>(message: T) -> Request<T> {
    request_with_timeout(message, UPLOAD_REQUEST_TIMEOUT)
}

fn request_with_timeout<T>(message: T, timeout: Duration) -> Request<T> {
    let mut request = Request::new(message);
    request.set_timeout(timeout);
    request
}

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
pub type ClientTransport = tonic_web_wasm_client::Client;

#[cfg(any(
    not(target_arch = "wasm32"),
    all(target_arch = "wasm32", feature = "grpc-web")
))]
#[derive(Clone)]
pub struct MimuxClient {
    agents: AgentServiceClient<ClientTransport>,
    connections: ConnectionServiceClient<ClientTransport>,
    files: FileServiceClient<ClientTransport>,
    terminal_actions: TerminalActionServiceClient<ClientTransport>,
    profiles: ProfileServiceClient<ClientTransport>,
    profile_terminal_tabs: ProfileTerminalTabServiceClient<ClientTransport>,
    projects: ProjectServiceClient<ClientTransport>,
    push_notifications: PushNotificationServiceClient<ClientTransport>,
    system_settings: SystemSettingsServiceClient<ClientTransport>,
    terminal_sessions: TerminalSessionServiceClient<ClientTransport>,
    usage: UsageServiceClient<ClientTransport>,
    #[cfg_attr(
        not(feature = "grpc-web"),
        expect(
            dead_code,
            reason = "only browser uploads address the endpoint directly"
        )
    )]
    endpoint: String,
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
            endpoint,
        ))
    }

    pub async fn connect_authenticated(
        endpoint: String,
        authorization: tonic::metadata::MetadataValue<tonic::metadata::Ascii>,
    ) -> Result<Self, tonic::transport::Error> {
        let channel = Endpoint::from_shared(endpoint.clone())?
            .connect_timeout(CONNECT_TIMEOUT)
            .connect()
            .await?;
        Ok(Self::new(
            ClientTransport::new(channel, ClientAuthorization(Some(authorization))),
            endpoint,
        ))
    }

    /// Creates a native client whose channel connects on the first request.
    pub fn connect_lazy(endpoint: String) -> Result<Self, tonic::transport::Error> {
        let channel = Endpoint::from_shared(endpoint.clone())?.connect_lazy();
        Ok(Self::new(
            ClientTransport::new(channel, ClientAuthorization(None)),
            endpoint,
        ))
    }
}

#[cfg(all(target_arch = "wasm32", feature = "grpc-web"))]
impl MimuxClient {
    /// Connects to a browser-accessible gRPC-Web endpoint, sending its cookies even when the
    /// endpoint is another origin of the page's site.
    #[must_use]
    pub fn connect_grpc_web(endpoint: String) -> Self {
        Self::new(
            tonic_web_wasm_client::Client::new_with_options(
                endpoint.clone(),
                tonic_web_wasm_client::options::FetchOptions::new()
                    .credentials(tonic_web_wasm_client::options::Credentials::Include),
            ),
            endpoint,
        )
    }
}

#[cfg(any(
    not(target_arch = "wasm32"),
    all(target_arch = "wasm32", feature = "grpc-web")
))]
impl MimuxClient {
    fn new(transport: ClientTransport, endpoint: String) -> Self {
        Self {
            agents: AgentServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            connections: ConnectionServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_REQUEST_MESSAGE_SIZE),
            files: FileServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_FILE_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_FILE_MESSAGE_SIZE),
            terminal_actions: TerminalActionServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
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
            system_settings: SystemSettingsServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            terminal_sessions: TerminalSessionServiceClient::new(transport.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            usage: UsageServiceClient::new(transport)
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE),
            endpoint,
        }
    }

    #[must_use]
    pub fn agents(&self) -> AgentServiceClient<ClientTransport> {
        self.agents.clone()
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
    pub fn system_settings(&self) -> SystemSettingsServiceClient<ClientTransport> {
        self.system_settings.clone()
    }

    #[must_use]
    pub fn terminal_sessions(&self) -> TerminalSessionServiceClient<ClientTransport> {
        self.terminal_sessions.clone()
    }

    #[must_use]
    pub fn usage(&self) -> UsageServiceClient<ClientTransport> {
        self.usage.clone()
    }

    /// The workspace's active profile, or `None` when it has none, which the server reports as
    /// not found.
    pub async fn active_profile(&self) -> Result<Option<Profile>, Status> {
        match self
            .profiles()
            .get_active_profile(request(GetActiveProfileRequest {}))
            .await
        {
            Ok(response) => Ok(response.into_inner().profile),
            Err(status) if status.code() == Code::NotFound => Ok(None),
            Err(status) => Err(status),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
