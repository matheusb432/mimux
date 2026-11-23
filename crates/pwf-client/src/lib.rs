//! Tonic client for the resident local `pwf-server`.

use std::{path::Path, time::Duration};

use config::{ClientConfig, ClientConfigError};
use mimux_local_transport::LocalEndpoint;
pub use mimux_local_transport::{ConfiguredServerPort, instance};
use pwf_wire::change::{BOX_NAME_METADATA_KEY, BoxName, RequestId};
pub use pwf_wire::proto::task::{
    DecodeGetTaskDagResponseError, DecodeGetTaskInspectionResponseError,
    DecodeGetTaskResponseError, DecodeTaskChangeError,
};
use tonic::{
    Request,
    service::{Interceptor, interceptor::InterceptedService},
    transport::Channel,
};
use tonic_health::pb::{HealthCheckRequest, health_client::HealthClient};

pub mod agent_session;
pub mod config;
pub mod confirmation;
mod error;
pub mod key_bindings;
pub use error::ClientError;
pub mod note;
pub mod project;
mod release;
pub mod session_dispatcher_state;
pub mod settings;
pub mod task;
pub mod view_state;

pub use pwf_wire::{change, doctor, pb};
pub use tonic::{Code, Status};

/// Resolves the endpoint `connect_local` uses, without connecting.
pub fn local_endpoint_path() -> Result<std::path::PathBuf, ConnectError> {
    Ok(local_endpoint(&ClientConfig::load()?)?.path().to_path_buf())
}

/// Generates a fresh ID for one mutation attempt; reuse it only to retry that attempt.
pub fn generate_request_id() -> Result<RequestId, change::AttributionValueError> {
    RequestId::try_new(uuid::Uuid::new_v4().simple().to_string())
}

/// Resolves the endpoint of the instance this process selects on this box, ignoring a configured
/// `socket_path`.
pub fn resident_endpoint_path() -> Result<std::path::PathBuf, ConnectError> {
    Ok(resident_endpoint()?.path().to_path_buf())
}

const CONNECT_TIMEOUT: Duration = Duration::from_secs(1);
const HEALTH_TIMEOUT: Duration = Duration::from_secs(5);
// Bounds unary calls and stream setup; stream bodies are not limited by it.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(20);
const MAX_REQUEST_MESSAGE_SIZE: usize = 64 * 1024;
const MAX_RESPONSE_MESSAGE_SIZE: usize = 4 * 1024 * 1024;

pub(crate) type PolicyChannel = InterceptedService<release::ReleaseChannel, RequestPolicy>;

/// Reports a failure before any request was sent, so nothing was written.
#[derive(Debug, thiserror::Error)]
pub enum ConnectError {
    #[error(transparent)]
    InstanceSelection(#[from] instance::InstanceSelectionError),
    #[error("could not resolve mimux-server's local endpoint")]
    LocalEndpoint(#[from] std::io::Error),
    #[error(transparent)]
    Config(#[from] ClientConfigError),
    #[error("client configuration `socket_path` is supported only on Unix")]
    UnsupportedSocketPath,
    #[error(transparent)]
    Transport(#[from] mimux_local_transport::ConnectError),
}

/// Applies `MIMUX_RUNTIME_DIR`, then the configured `socket_path`, then the platform default; the
/// first and last select the instance by its port.
fn local_endpoint(config: &ClientConfig) -> Result<LocalEndpoint, ConnectError> {
    match &config.socket_path {
        Some(path)
            if std::env::var_os(mimux_local_transport::RUNTIME_DIRECTORY_VARIABLE).is_none() =>
        {
            configured_endpoint(path)
        }
        _ => resident_endpoint(),
    }
}

fn resident_endpoint() -> Result<LocalEndpoint, ConnectError> {
    Ok(LocalEndpoint::for_port(instance::port_from_environment(
        None,
    )?)?)
}

#[cfg(unix)]
fn configured_endpoint(path: &Path) -> Result<LocalEndpoint, ConnectError> {
    Ok(LocalEndpoint::from_socket_path(path)?)
}

#[cfg(not(unix))]
fn configured_endpoint(_path: &Path) -> Result<LocalEndpoint, ConnectError> {
    Err(ConnectError::UnsupportedSocketPath)
}

impl ConnectError {
    /// Whether no server listens at the selected endpoint, which the message then names.
    #[must_use]
    pub const fn is_server_missing(&self) -> bool {
        matches!(
            self,
            Self::Transport(
                mimux_local_transport::ConnectError::NoServerOnPort { .. }
                    | mimux_local_transport::ConnectError::NoServerAt { .. }
            )
        )
    }
}

pub struct PwfClient {
    channel: Channel,
    request_policy: RequestPolicy,
    endpoint: LocalEndpoint,
}

#[derive(Debug)]
pub struct ServerHealth {
    pub serving: bool,
    pub version: Option<String>,
}

impl PwfClient {
    /// Connects to the configured server without a health RPC and attributes requests to the
    /// configured box name.
    pub async fn connect_local() -> Result<Self, ConnectError> {
        let config = ClientConfig::load()?;
        let client = Self::connect(&local_endpoint(&config)?).await?;
        Ok(match config.box_name {
            Some(box_name) => client.with_box_name(box_name),
            None => client,
        })
    }

    /// Connects to the instance this process selects on this box for lifecycle checks, ignoring
    /// a configured `socket_path`.
    pub async fn connect_resident() -> Result<Self, ConnectError> {
        Self::connect(&resident_endpoint()?).await
    }

    pub async fn connect(endpoint: &LocalEndpoint) -> Result<Self, ConnectError> {
        let channel = endpoint.connect(CONNECT_TIMEOUT, REQUEST_TIMEOUT).await?;
        Ok(Self {
            channel,
            request_policy: RequestPolicy::default(),
            endpoint: endpoint.clone(),
        })
    }

    /// Sends this box name with every subsequent request.
    #[must_use]
    pub fn with_box_name(mut self, box_name: BoxName) -> Self {
        self.request_policy.box_name = Some(box_name);
        self
    }

    pub async fn check_health(&self) -> Result<(), ClientError> {
        let health = self.health().await?;
        if !health.serving {
            return Err(Status::unavailable("pwf-server is not serving").into());
        }
        if health.version.as_deref() != Some(env!("CARGO_PKG_VERSION")) {
            return Err(
                Status::failed_precondition("pwf-server version differs from the client").into(),
            );
        }
        Ok(())
    }

    #[must_use]
    pub fn project(&self) -> project::ProjectClient {
        project::ProjectClient::new(self.channel.clone(), self.request_policy.clone())
    }

    #[must_use]
    pub fn note(&self) -> note::NoteClient {
        note::NoteClient::new(self.channel.clone(), self.request_policy.clone())
    }

    #[must_use]
    pub fn task(&self) -> task::TaskClient {
        task::TaskClient::new(self.channel.clone(), self.request_policy.clone())
    }

    #[must_use]
    pub fn settings(&self) -> settings::SettingsClient {
        settings::SettingsClient::new(self.channel.clone(), self.request_policy.clone())
    }

    #[must_use]
    pub const fn endpoint(&self) -> &LocalEndpoint {
        &self.endpoint
    }

    pub async fn health(&self) -> Result<ServerHealth, ClientError> {
        let mut client =
            HealthClient::with_interceptor(self.channel.clone(), self.request_policy.clone())
                .max_encoding_message_size(MAX_REQUEST_MESSAGE_SIZE)
                .max_decoding_message_size(MAX_RESPONSE_MESSAGE_SIZE);
        let mut request = Request::new(HealthCheckRequest {
            service: String::new(),
        });
        request.set_timeout(HEALTH_TIMEOUT);
        let response = client.check(request).await?;
        let version = response
            .metadata()
            .get("pwf-server-version")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
        Ok(ServerHealth {
            serving: response.into_inner().status == tonic_health::ServingStatus::Serving as i32,
            version,
        })
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct RequestPolicy {
    box_name: Option<BoxName>,
}

impl Interceptor for RequestPolicy {
    fn call(&mut self, mut request: Request<()>) -> Result<Request<()>, Status> {
        request.metadata_mut().insert(
            "pwf-client-version",
            tonic::metadata::MetadataValue::from_static(env!("CARGO_PKG_VERSION")),
        );
        if let Some(box_name) = &self.box_name {
            let value = tonic::metadata::MetadataValue::try_from(box_name.as_ref())
                .map_err(|_| Status::invalid_argument("box name is not valid request metadata"))?;
            request.metadata_mut().insert(BOX_NAME_METADATA_KEY, value);
        }
        if request.metadata().get("grpc-timeout").is_none() {
            request.set_timeout(REQUEST_TIMEOUT);
        }
        Ok(request)
    }
}
