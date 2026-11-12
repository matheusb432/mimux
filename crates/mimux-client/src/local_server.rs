//! Locates this machine's Mimux configuration, port, and host credential, and connects native
//! clients to the local server the way the installed CLI does.

use std::{
    ffi::OsString,
    fs::{self, File},
    io::{self, Read as _},
    path::{Path, PathBuf},
};

use directories::BaseDirs;
use mimux_models::{
    connections::{ConfiguredServerPort, HostCredentialError, HostCredentialFile},
    server_log::ServerLogFile,
};
use thiserror::Error;
use toml_edit::DocumentMut;

use crate::MimuxClient;

pub mod ask;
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
    #[error("MIMUX_CONFIG must name a configuration file")]
    ConfigurationOverrideEmpty,
    #[error("the platform user configuration directory is unavailable; set MIMUX_CONFIG")]
    ConfigurationDirectoryUnavailable,
    #[error("reading configuration at `{}` failed: {error}", path.display())]
    ConfigurationUnreadable { path: PathBuf, error: io::Error },
    #[error("configuration at `{}` is not valid TOML: {error}", path.display())]
    ConfigurationInvalid {
        path: PathBuf,
        error: toml_edit::TomlError,
    },
    #[error("`server.port` in `{}` must be an integer from 1 through 65535", path.display())]
    ConfiguredPortInvalid { path: PathBuf },
    #[error("MIMUX_PORT must be an integer from 1 through 65535")]
    EnvironmentPortInvalid,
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
    #[error("connecting to Mimux failed: {0}")]
    Unreachable(tonic::transport::Error),
}

/// Selects the configuration file: `MIMUX_CONFIG` when set, otherwise `mimux/config.toml` in the
/// user configuration directory.
pub fn configuration_path() -> Result<PathBuf, LocalServerError> {
    configuration_path_from(std::env::var_os("MIMUX_CONFIG"))
}

fn configuration_path_from(override_path: Option<OsString>) -> Result<PathBuf, LocalServerError> {
    if let Some(path) = override_path {
        if path.is_empty() {
            return Err(LocalServerError::ConfigurationOverrideEmpty);
        }
        return Ok(PathBuf::from(path));
    }
    BaseDirs::new()
        .map(|directories| directories.config_dir().join("mimux").join("config.toml"))
        .ok_or(LocalServerError::ConfigurationDirectoryUnavailable)
}

/// Reads the configuration document; a missing file is an empty document.
pub fn read_configuration(path: &Path) -> Result<DocumentMut, LocalServerError> {
    match fs::read_to_string(path) {
        Ok(contents) => contents
            .parse()
            .map_err(|error| LocalServerError::ConfigurationInvalid {
                path: path.to_owned(),
                error,
            }),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(DocumentMut::new()),
        Err(error) => Err(LocalServerError::ConfigurationUnreadable {
            path: path.to_owned(),
            error,
        }),
    }
}

/// Reads `server.port` from the configuration document read from `path`.
pub fn configured_port(
    document: &DocumentMut,
    path: &Path,
) -> Result<Option<ConfiguredServerPort>, LocalServerError> {
    let invalid = || LocalServerError::ConfiguredPortInvalid {
        path: path.to_owned(),
    };
    let Some(server) = document.get("server") else {
        return Ok(None);
    };
    let Some(port) = server.as_table_like().ok_or_else(invalid)?.get("port") else {
        return Ok(None);
    };
    let port = port
        .as_integer()
        .and_then(|port| u16::try_from(port).ok())
        .ok_or_else(invalid)?;
    ConfiguredServerPort::try_new(port)
        .map(Some)
        .map_err(|_| invalid())
}

/// Applies the port precedence: flag, then the `MIMUX_PORT` value, then the configuration, then
/// [`ConfiguredServerPort::DEFAULT`].
pub fn resolve_port(
    flag: Option<ConfiguredServerPort>,
    environment: Option<&str>,
    configured: Option<ConfiguredServerPort>,
) -> Result<ConfiguredServerPort, LocalServerError> {
    if let Some(port) = flag {
        return Ok(port);
    }
    match environment {
        Some(value) => value
            .trim()
            .parse()
            .map_err(|_| LocalServerError::EnvironmentPortInvalid),
        None => Ok(configured.unwrap_or(ConfiguredServerPort::DEFAULT)),
    }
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
pub fn read_host_credential()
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

/// Connects to the loopback server on `port` with the host credential. The channel is open on
/// return; the server checks the credential on each request.
pub async fn connect(port: ConfiguredServerPort) -> Result<MimuxClient, LocalServerError> {
    let credential = read_host_credential()?;
    let authorization = format!("Bearer {}", credential.expose())
        .parse::<tonic::metadata::MetadataValue<_>>()
        .map_err(|_| LocalServerError::CredentialHeaderInvalid)?;
    MimuxClient::connect_authenticated(format!("http://127.0.0.1:{port}"), authorization)
        .await
        .map_err(LocalServerError::Unreachable)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn port(value: u16) -> ConfiguredServerPort {
        ConfiguredServerPort::try_new(value).unwrap()
    }

    #[test]
    fn port_precedence_is_flag_then_environment_then_configuration_then_default() {
        for (flag, environment, saved, expected) in [
            (Some(9000), Some("8000"), Some(7000), 9000),
            (None, Some("8000"), Some(7000), 8000),
            (None, None, Some(7000), 7000),
            (None, None, None, 7681),
        ] {
            let resolved = resolve_port(flag.map(port), environment, saved.map(port)).unwrap();
            assert_eq!(resolved.get(), expected);
        }
    }

    #[test]
    fn invalid_environment_ports_are_rejected() {
        for value in ["nope", "0", "65536"] {
            assert!(matches!(
                resolve_port(None, Some(value), None),
                Err(LocalServerError::EnvironmentPortInvalid)
            ));
        }
    }

    #[test]
    fn configured_port_reads_server_port_and_rejects_invalid_values() {
        let path = Path::new("config.toml");
        let read = |contents: &str| configured_port(&contents.parse().unwrap(), path);
        assert_eq!(read("title = 'x'\n").unwrap(), None);
        assert_eq!(read("[server]\n").unwrap(), None);
        assert_eq!(read("[server]\nport = 7000\n").unwrap(), Some(port(7000)));
        for invalid in [
            "server = 1\n",
            "[server]\nport = 0\n",
            "[server]\nport = 'x'\n",
        ] {
            assert!(
                matches!(
                    read(invalid),
                    Err(LocalServerError::ConfiguredPortInvalid { .. })
                ),
                "{invalid}"
            );
        }
    }

    #[test]
    fn a_missing_configuration_is_empty_and_invalid_toml_names_the_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("config.toml");
        assert!(read_configuration(&path).unwrap().is_empty());
        fs::write(&path, "[server\n").unwrap();
        let error = read_configuration(&path).unwrap_err();
        assert!(error.to_string().contains("is not valid TOML"), "{error}");
    }

    #[test]
    fn an_empty_configuration_override_is_rejected() {
        assert!(matches!(
            configuration_path_from(Some(OsString::new())),
            Err(LocalServerError::ConfigurationOverrideEmpty)
        ));
        assert_eq!(
            configuration_path_from(Some("custom.toml".into())).unwrap(),
            PathBuf::from("custom.toml")
        );
    }
}
