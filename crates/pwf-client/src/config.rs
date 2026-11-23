//! Box-local client settings stored in `<platform config directory>/pwf/client.toml`.
//!
//! The server never reads this file, so each box can reach a different server socket and
//! identify itself independently of the shared registry.

use std::path::{Path, PathBuf};

use pwf_wire::change::BoxName;
use serde::Deserialize;

pub const CLIENT_CONFIG_FILE_NAME: &str = "client.toml";

/// Validated client settings; absent keys keep the built-in defaults.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClientConfig {
    /// Connects to this socket, such as an SSH-forwarded one, instead of the local default.
    pub socket_path: Option<PathBuf>,
    /// Attributes this box's changes on the server.
    pub box_name: Option<BoxName>,
}

#[derive(Debug, thiserror::Error)]
pub enum ClientConfigError {
    #[error("cannot resolve the platform configuration directory for {CLIENT_CONFIG_FILE_NAME}")]
    ConfigDirectory,
    #[error("cannot read client configuration {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid client configuration {}: {source}", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("invalid client configuration {}: `{key}` {reason}", path.display())]
    InvalidValue {
        path: PathBuf,
        key: &'static str,
        reason: String,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientConfigFile {
    socket_path: Option<PathBuf>,
    box_name: Option<String>,
    /// Read and ignored: the active mimux profile sets the default project scope.
    #[serde(rename = "default_project_scope")]
    _default_project_scope: Option<toml::Value>,
}

pub fn client_config_path() -> Result<PathBuf, ClientConfigError> {
    directories::BaseDirs::new()
        .map(|directories| {
            directories
                .config_dir()
                .join("pwf")
                .join(CLIENT_CONFIG_FILE_NAME)
        })
        .ok_or(ClientConfigError::ConfigDirectory)
}

/// Holds the logs of session worktree setup commands started from this box.
#[must_use]
pub fn session_setup_log_directory() -> PathBuf {
    directories::BaseDirs::new().map_or_else(
        || std::env::temp_dir().join("pwf/session-setups"),
        |directories| {
            directories
                .state_dir()
                .unwrap_or_else(|| directories.data_local_dir())
                .join("pwf/session-setups")
        },
    )
}

impl ClientConfig {
    /// Reads the current file; a missing file selects every default.
    pub fn load() -> Result<Self, ClientConfigError> {
        Self::load_from(&client_config_path()?)
    }

    pub fn load_from(path: &Path) -> Result<Self, ClientConfigError> {
        read_source(path).and_then(|source| {
            source.map_or_else(|| Ok(Self::default()), |source| Self::parse(path, &source))
        })
    }

    fn parse(path: &Path, source: &str) -> Result<Self, ClientConfigError> {
        let invalid = |key, reason: String| ClientConfigError::InvalidValue {
            path: path.to_path_buf(),
            key,
            reason,
        };
        let file: ClientConfigFile =
            toml::from_str(source).map_err(|source| ClientConfigError::Parse {
                path: path.to_path_buf(),
                source,
            })?;
        let socket_path = file
            .socket_path
            .map(|socket_path| {
                if socket_path.is_absolute() {
                    Ok(socket_path)
                } else {
                    Err(invalid("socket_path", "must be an absolute path".into()))
                }
            })
            .transpose()?;
        let box_name = file
            .box_name
            .map(|box_name| {
                BoxName::try_new(box_name).map_err(|error| invalid("box_name", error.to_string()))
            })
            .transpose()?;
        Ok(Self {
            socket_path,
            box_name,
        })
    }
}

fn read_source(path: &Path) -> Result<Option<String>, ClientConfigError> {
    match std::fs::read_to_string(path) {
        Ok(source) => Ok(Some(source)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(source) => Err(ClientConfigError::Read {
            path: path.to_path_buf(),
            source,
        }),
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::{ClientConfig, ClientConfigError};

    fn parse(source: &str) -> Result<ClientConfig, ClientConfigError> {
        ClientConfig::parse(Path::new("/config/pwf/client.toml"), source)
    }

    #[test]
    fn missing_file_and_empty_file_select_defaults() {
        let directory = tempfile::tempdir().unwrap();

        assert_eq!(
            ClientConfig::load_from(&directory.path().join("client.toml")).unwrap(),
            ClientConfig::default()
        );
        assert_eq!(parse("").unwrap(), ClientConfig::default());
    }

    #[test]
    fn configured_socket_and_box_name_are_validated() {
        let config =
            parse("socket_path = \"/run/user/1000/remote/mimux.sock\"\nbox_name = \"laptop\"\n")
                .unwrap();

        assert_eq!(
            config.socket_path.as_deref(),
            Some(Path::new("/run/user/1000/remote/mimux.sock"))
        );
        assert_eq!(config.box_name.unwrap().as_ref(), "laptop");
        for (source, key) in [
            ("socket_path = \"relative.sock\"", "socket_path"),
            ("box_name = \"two words\"", "box_name"),
        ] {
            assert!(
                matches!(parse(source), Err(ClientConfigError::InvalidValue { key: actual, .. }) if actual == key),
                "{source}"
            );
        }
        assert!(matches!(
            parse("unknown = true"),
            Err(ClientConfigError::Parse { .. })
        ));
        for source in [
            "default_project_scope = []",
            "default_project_scope = [\"BET\", \"BET\"]",
            "default_project_scope = [\"not a project\"]",
        ] {
            assert_eq!(parse(source).unwrap(), ClientConfig::default(), "{source}");
        }
    }
}
