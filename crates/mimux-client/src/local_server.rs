//! Locates this machine's Mimux configuration, port, and host credential, and connects native
//! clients to the local server the way the installed CLI does.

use std::{
    fs::File,
    io::{self, Read as _},
    path::{Path, PathBuf},
    time::Duration,
};

use directories::BaseDirs;
use mimux_local_transport::instance;
pub use mimux_local_transport::{ConnectError, LocalEndpoint, instance::InstanceSelectionError};
use mimux_models::{
    connections::{ConfiguredServerPort, HostCredentialError, HostCredentialFile},
    server_log::ServerLogFile,
};
use thiserror::Error;
use toml_edit::DocumentMut;

use crate::MimuxClient;

pub mod ask;
pub mod gui_settings;
pub mod open_link;
#[cfg(target_os = "linux")]
pub mod pet_control;
#[cfg(target_os = "linux")]
pub mod pet_state;
pub mod quake;
pub mod shader_catalog;
#[cfg(target_os = "linux")]
pub mod usage_display;

#[derive(Debug, Error)]
pub enum LocalServerError {
    #[error(transparent)]
    InstanceSelection(#[from] InstanceSelectionError),
    #[error("the platform user data directory is unavailable; set MIMUX_DATABASE_PATH")]
    DataDirectoryUnavailable,
    #[error("the Mimux data directory is unavailable")]
    DatabaseDirectoryUnavailable,
    #[error("the platform user state directory is unavailable; set XDG_STATE_HOME")]
    StateDirectoryUnavailable,
    #[error("opening the host credential at {} failed: {error}; start Mimux first", path.display())]
    CredentialMissing { path: PathBuf, error: io::Error },
    #[error("reading host credential permissions failed: {0}")]
    CredentialPermissionsUnreadable(io::Error),
    #[error("reading the host credential failed: {0}")]
    CredentialUnreadable(io::Error),
    #[error(transparent)]
    CredentialInvalid(#[from] HostCredentialError),
    #[error("the host credential is invalid")]
    CredentialHeaderInvalid,
    #[error("locating the socket of the Mimux server on port {port} failed: {error}")]
    SocketUnlocatable {
        port: ConfiguredServerPort,
        error: io::Error,
    },
    #[error("connecting to Mimux failed: {}", describe_with_causes(.0))]
    Unreachable(ConnectError),
    #[error("connecting to Mimux's loopback listener failed: {0}")]
    LoopbackUnreachable(crate::AuthenticatedConnectError),
}

/// Bounds connecting to a server's local socket, which answers at once or not at all.
const LOCAL_CONNECT_TIMEOUT: Duration = Duration::from_secs(1);

/// Selects the configuration file as [`instance::configuration_path`] does.
pub fn configuration_path() -> Result<PathBuf, LocalServerError> {
    Ok(instance::configuration_path()?)
}

/// Reads the configuration document as [`instance::read_configuration`] does.
pub fn read_configuration(path: &Path) -> Result<DocumentMut, LocalServerError> {
    Ok(instance::read_configuration(path)?)
}

/// Reads `server.port` as [`instance::configured_port`] does.
pub fn configured_port(
    document: &DocumentMut,
    path: &Path,
) -> Result<Option<ConfiguredServerPort>, LocalServerError> {
    Ok(instance::configured_port(document, path)?)
}

/// Applies the port precedence as [`instance::resolve_port`] does.
pub fn resolve_port(
    flag: Option<ConfiguredServerPort>,
    environment: Option<&str>,
    configured: Option<ConfiguredServerPort>,
) -> Result<ConfiguredServerPort, LocalServerError> {
    Ok(instance::resolve_port(flag, environment, configured)?)
}

/// Selects the port of the instance this process reaches as
/// [`instance::port_from_environment`] does.
pub fn port_from_environment(
    flag: Option<ConfiguredServerPort>,
) -> Result<ConfiguredServerPort, LocalServerError> {
    Ok(instance::port_from_environment(flag)?)
}

/// Selects the server database: `MIMUX_DATABASE_PATH` when set, otherwise the server's default
/// beneath the local data directory.
pub fn database_path() -> Result<PathBuf, LocalServerError> {
    if let Some(path) = std::env::var_os("MIMUX_DATABASE_PATH").filter(|path| !path.is_empty()) {
        return Ok(path.into());
    }
    // ProjectDirs nests `data` on Windows; the server uses `<local data>/mimux`.
    BaseDirs::new()
        .map(|directories| directories.data_local_dir().join("mimux").join("mimux.db"))
        .ok_or(LocalServerError::DataDirectoryUnavailable)
}

/// The spool `mimux agents report` appends to while the server is down, which the server
/// replays when it starts; like the host credential, it lives beside the selected database.
pub fn agent_report_spool_path() -> Result<PathBuf, LocalServerError> {
    Ok(database_path()?
        .parent()
        .ok_or(LocalServerError::DatabaseDirectoryUnavailable)?
        .join(mimux_wire::agents::report_spool::AGENT_REPORT_SPOOL_FILE_NAME))
}

const ASK_HOME_DIRECTORY_NAME: &str = "ask";

/// The Ask window's conversations' working directory, holding the persona and Claude Code settings
/// the window writes; it lives beside the selected database.
pub fn ask_home_path() -> Result<PathBuf, LocalServerError> {
    Ok(database_path()?
        .parent()
        .ok_or(LocalServerError::DatabaseDirectoryUnavailable)?
        .join(ASK_HOME_DIRECTORY_NAME))
}

/// The log an installed server writes, under the state root it selects outside hermetic mode:
/// a non-empty `XDG_STATE_HOME` on Linux, else the platform state or local data directory.
/// mimux-server's `paths` module owns the precedence, including the development root that debug
/// builds use instead.
pub fn server_log_path() -> Result<PathBuf, LocalServerError> {
    let xdg_state_home = std::env::var_os("XDG_STATE_HOME")
        .filter(|path| cfg!(target_os = "linux") && !path.is_empty())
        .map(PathBuf::from);
    let state_root = match xdg_state_home {
        Some(root) => root,
        None => BaseDirs::new()
            .map(|directories| {
                directories
                    .state_dir()
                    .unwrap_or(directories.data_local_dir())
                    .to_path_buf()
            })
            .ok_or(LocalServerError::StateDirectoryUnavailable)?,
    };
    Ok(ServerLogFile::directory_in(&state_root).join(ServerLogFile::NAME))
}

/// Reads the private host credential that the server keeps beside the selected database.
fn read_host_credential()
-> Result<mimux_models::connections::ConnectionCredential, LocalServerError> {
    let path = database_path()?
        .parent()
        .ok_or(LocalServerError::DatabaseDirectoryUnavailable)?
        .join(HostCredentialFile::NAME);
    let file =
        File::open(&path).map_err(|error| LocalServerError::CredentialMissing { path, error })?;
    #[cfg(unix)]
    let unix_mode = {
        use std::os::unix::fs::PermissionsExt as _;
        let metadata = file
            .metadata()
            .map_err(LocalServerError::CredentialPermissionsUnreadable)?;
        Some(metadata.permissions().mode())
    };
    #[cfg(not(unix))]
    let unix_mode = None;
    let mut contents = String::new();
    file.take(HostCredentialFile::READ_BYTES_MAX)
        .read_to_string(&mut contents)
        .map_err(LocalServerError::CredentialUnreadable)?;
    Ok(HostCredentialFile::decode(unix_mode, contents)?)
}

/// Connects to the local socket of the instance `port` names, which admits only this user and
/// acts as this computer without a credential.
pub async fn connect(port: ConfiguredServerPort) -> Result<MimuxClient, LocalServerError> {
    let endpoint = LocalEndpoint::for_port(port)
        .map_err(|error| LocalServerError::SocketUnlocatable { port, error })?;
    connect_endpoint(&endpoint).await
}

/// Connects to the server whose local socket is `endpoint`, such as a test server's. Each
/// request is bounded by its own deadline.
pub async fn connect_endpoint(endpoint: &LocalEndpoint) -> Result<MimuxClient, LocalServerError> {
    let channel = endpoint
        .connect_with_request_deadlines(LOCAL_CONNECT_TIMEOUT)
        .await
        .map_err(LocalServerError::Unreachable)?;
    Ok(MimuxClient::from_local_channel(channel, endpoint))
}

/// Connects to the loopback listener on `port` with the host credential, for requests that act
/// for a browser origin, such as pairing a device. The channel is open on return; the server
/// checks the credential on each request.
pub async fn connect_loopback(port: ConfiguredServerPort) -> Result<MimuxClient, LocalServerError> {
    let credential = read_host_credential()?;
    let mut authorization = format!("Bearer {}", credential.expose())
        .parse::<tonic::metadata::MetadataValue<_>>()
        .map_err(|_| LocalServerError::CredentialHeaderInvalid)?;
    authorization.set_sensitive(true);
    MimuxClient::connect_authenticated(format!("http://127.0.0.1:{port}"), authorization)
        .await
        .map_err(LocalServerError::LoopbackUnreachable)
}

/// `error` followed by each of its causes, since a connection failure's own message, such as
/// tonic's `transport error`, rarely says why.
fn describe_with_causes(error: &dyn std::error::Error) -> String {
    let mut description = error.to_string();
    let mut source = error.source();
    while let Some(cause) = source {
        description.push_str(": ");
        description.push_str(&cause.to_string());
        source = cause.source();
    }
    description
}
