//! Reads this box's name and its peer boxes from the server's box-local `pwf/replication.toml`,
//! which `pwf task land` uses as SSH aliases. The server owns the file and validates the rest of
//! it; this reader takes only the two names.

use std::{
    io::Read as _,
    path::{Path, PathBuf},
};

use pwf_wire::change::{AttributionValueError, BoxName};
use serde::Deserialize;

/// Selects another configuration file, as the server does.
pub const REPLICATION_CONFIG_PATH_ENV: &str = "PWF_REPLICATION_CONFIG";
const CONFIG_BYTES_MAX: u64 = 64 * 1024;
/// The server accepts no more peers than this.
const PEERS_MAX: usize = 16;

/// This box and the boxes it replicates with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplicationPeers {
    box_name: BoxName,
    peers: Vec<BoxName>,
}

impl ReplicationPeers {
    #[must_use]
    pub fn box_name(&self) -> &BoxName {
        &self.box_name
    }

    #[must_use]
    pub fn peers(&self) -> &[BoxName] {
        &self.peers
    }
}

#[derive(Debug, thiserror::Error)]
pub enum ReplicationPeersError {
    #[error("cannot resolve the platform configuration directory for replication.toml")]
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
    #[error("{} names more than {PEERS_MAX} peers", path.display())]
    TooManyPeers { path: PathBuf },
    #[error("{} names an invalid box: {source}", path.display())]
    BoxName {
        path: PathBuf,
        #[source]
        source: AttributionValueError,
    },
}

#[derive(Deserialize)]
struct ReplicationPeersFile {
    box_name: String,
    peers: Vec<String>,
}

/// Resolves `PWF_REPLICATION_CONFIG`, else `pwf/replication.toml` in the platform configuration
/// directory.
pub fn replication_config_path() -> Result<PathBuf, ReplicationPeersError> {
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
        .ok_or(ReplicationPeersError::ConfigDirectory)
}

/// Returns `None` when the file does not exist, so the box replicates with nobody.
pub fn load_replication_peers(
    path: &Path,
) -> Result<Option<ReplicationPeers>, ReplicationPeersError> {
    let read_error = |source| ReplicationPeersError::Read {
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
        return Err(ReplicationPeersError::TooLarge {
            path: path.to_path_buf(),
        });
    }
    let file: ReplicationPeersFile =
        toml::from_str(&source).map_err(|source| ReplicationPeersError::Parse {
            path: path.to_path_buf(),
            source,
        })?;
    let name = |raw: String| {
        BoxName::try_new(raw).map_err(|source| ReplicationPeersError::BoxName {
            path: path.to_path_buf(),
            source,
        })
    };
    if file.peers.len() > PEERS_MAX {
        return Err(ReplicationPeersError::TooManyPeers {
            path: path.to_path_buf(),
        });
    }
    let box_name = name(file.box_name)?;
    let mut peers = file
        .peers
        .into_iter()
        .map(name)
        .collect::<Result<Vec<_>, _>>()?;
    peers.retain(|peer| *peer != box_name);
    Ok(Some(ReplicationPeers { box_name, peers }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_box_and_its_peers_and_ignores_the_server_only_keys() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("replication.toml");
        assert_eq!(load_replication_peers(&path).unwrap(), None);

        std::fs::write(
            &path,
            "box_name = \"tower\"\npeer_socket_dir = \"/run/user/1000/box-peers\"\npeers = [\"gus\"]\n",
        )
        .unwrap();
        let peers = load_replication_peers(&path).unwrap().unwrap();
        assert_eq!(peers.box_name().as_ref(), "tower");
        assert_eq!(
            peers.peers().iter().map(AsRef::as_ref).collect::<Vec<_>>(),
            ["gus"]
        );

        std::fs::write(&path, "box_name = \"tower\"\npeers = [\"gu s\"]\n").unwrap();
        assert!(matches!(
            load_replication_peers(&path),
            Err(ReplicationPeersError::BoxName { .. })
        ));
    }
}
