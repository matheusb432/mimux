//! Reads the box-local `pwf/replication.toml` that names this box, its peers, and where their
//! forwarded server sockets appear. An absent file means this box serves standalone.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use pwf_models::{
    change::{AttributionValueError, BoxName},
    replication::{ReplicationConfig, ReplicationConfigError},
};
use serde::Deserialize;

/// Selects another configuration file, such as an isolated test fleet's.
pub const REPLICATION_CONFIG_PATH_ENV: &str = "PWF_REPLICATION_CONFIG";
const CONFIG_BYTES_MAX: u64 = 64 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum ReplicationConfigFileError {
    #[error("cannot resolve the platform configuration directory")]
    ConfigDirectory,
    #[error("cannot read {}: {source}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("{} exceeds {CONFIG_BYTES_MAX} bytes", path.display())]
    TooLarge { path: PathBuf },
    #[error("{} is not valid replication TOML: {source}", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("{} has an invalid {field}: {source}", path.display())]
    BoxName {
        path: PathBuf,
        field: &'static str,
        #[source]
        source: AttributionValueError,
    },
    #[error("{} is invalid: {source}", path.display())]
    Fleet {
        path: PathBuf,
        #[source]
        source: ReplicationConfigError,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReplicationFile {
    box_name: String,
    peer_socket_dir: PathBuf,
    peers: Vec<String>,
    seed_from: Option<String>,
}

/// Resolves `PWF_REPLICATION_CONFIG`, else `pwf/replication.toml` in the platform
/// configuration directory.
pub fn replication_config_path() -> Result<PathBuf, ReplicationConfigFileError> {
    if let Some(path) = std::env::var_os(REPLICATION_CONFIG_PATH_ENV) {
        return Ok(PathBuf::from(path));
    }
    directories::BaseDirs::new()
        .map(|directories| {
            directories
                .config_dir()
                .join("pwf")
                .join("replication.toml")
        })
        .ok_or(ReplicationConfigFileError::ConfigDirectory)
}

/// Returns `None` when the file does not exist.
pub fn load_replication_config(
    path: &Path,
) -> Result<Option<ReplicationConfig>, ReplicationConfigFileError> {
    let read_error = |source| ReplicationConfigFileError::Read {
        path: path.to_path_buf(),
        source,
    };
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(read_error(error)),
    };
    let mut source = String::new();
    file.take(CONFIG_BYTES_MAX + 1)
        .read_to_string(&mut source)
        .map_err(read_error)?;
    if u64::try_from(source.len()).unwrap_or(u64::MAX) > CONFIG_BYTES_MAX {
        return Err(ReplicationConfigFileError::TooLarge {
            path: path.to_path_buf(),
        });
    }
    let file: ReplicationFile =
        toml::from_str(&source).map_err(|source| ReplicationConfigFileError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
    let name = |field, raw: String| {
        BoxName::try_new(raw).map_err(|source| ReplicationConfigFileError::BoxName {
            path: path.to_path_buf(),
            field,
            source,
        })
    };
    let peers = file
        .peers
        .into_iter()
        .map(|peer| name("peers", peer))
        .collect::<Result<_, _>>()?;
    ReplicationConfig::try_new(
        name("box_name", file.box_name)?,
        file.peer_socket_dir,
        peers,
        file.seed_from
            .map(|seed| name("seed_from", seed))
            .transpose()?,
    )
    .map(Some)
    .map_err(|source| ReplicationConfigFileError::Fleet {
        path: path.to_path_buf(),
        source,
    })
}

#[cfg(test)]
mod tests {
    use std::assert_matches;

    use super::*;

    fn load(source: &str) -> Result<Option<ReplicationConfig>, ReplicationConfigFileError> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("replication.toml");
        std::fs::write(&path, source).unwrap();
        load_replication_config(&path)
    }

    #[test]
    fn a_fleet_file_names_this_box_its_peers_and_its_seed() {
        let config = load(
            "box_name = \"gus\"\npeer_socket_dir = \"/run/user/1000/box-peers\"\npeers = [\"desktop\"]\nseed_from = \"desktop\"\n",
        )
        .unwrap()
        .unwrap();
        assert_eq!(config.box_name().as_ref(), "gus");
        assert_eq!(
            config.peer_socket_path(config.seed_from().unwrap()),
            Path::new("/run/user/1000/box-peers/desktop/pwf.sock")
        );
    }

    #[test]
    fn absent_files_mean_standalone_and_invalid_files_are_rejected() {
        let directory = tempfile::tempdir().unwrap();
        assert!(
            load_replication_config(&directory.path().join("missing.toml"))
                .unwrap()
                .is_none()
        );
        let valid = "box_name = \"gus\"\npeer_socket_dir = \"/peers\"\npeers = [\"desktop\"]\n";
        assert_matches!(
            load(&format!("{valid}extra = 1\n")),
            Err(ReplicationConfigFileError::Parse { .. })
        );
        assert_matches!(
            load(&valid.replace("gus", "gu s")),
            Err(ReplicationConfigFileError::BoxName {
                field: "box_name",
                ..
            })
        );
        assert_matches!(
            load(&format!("{valid}seed_from = \"laptop\"\n")),
            Err(ReplicationConfigFileError::Fleet {
                source: ReplicationConfigError::SeedNotPeer(_),
                ..
            })
        );
        assert_matches!(
            load(&format!("{valid}# {}\n", "x".repeat(70_000))),
            Err(ReplicationConfigFileError::TooLarge { .. })
        );
    }
}
