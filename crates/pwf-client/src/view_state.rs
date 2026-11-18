//! Box-local terminal UI view choices stored in `<platform state directory>/pwf/tui.toml`.
//!
//! Unlike `client.toml`, the terminal UI rewrites this file whenever the user changes the view.

use std::{
    io::Write as _,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

/// Absent keys keep the defaults; unknown keys from newer versions are ignored.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct TuiViewState {
    /// Lets the preview or editor fill the main area.
    #[serde(default)]
    pub records_hidden: bool,
}

#[derive(Debug, thiserror::Error)]
pub enum TuiViewStateError {
    #[error("cannot read terminal UI state {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid terminal UI state {}: {source}", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: toml::de::Error,
    },
    #[error("cannot write terminal UI state {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl TuiViewState {
    /// Returns `None` when the platform has no home directory.
    #[must_use]
    pub fn path() -> Option<PathBuf> {
        directories::BaseDirs::new().map(|directories| {
            directories
                .state_dir()
                .unwrap_or_else(|| directories.data_local_dir())
                .join("pwf/tui.toml")
        })
    }

    /// A missing file selects the defaults.
    pub fn load_from(path: &Path) -> Result<Self, TuiViewStateError> {
        let source = match std::fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(Self::default());
            }
            Err(source) => {
                return Err(TuiViewStateError::Read {
                    path: path.to_path_buf(),
                    source,
                });
            }
        };
        toml::from_str(&source).map_err(|source| TuiViewStateError::Parse {
            path: path.to_path_buf(),
            source,
        })
    }

    /// Replaces the file atomically, creating its directory.
    pub fn store_to(self, path: &Path) -> Result<(), TuiViewStateError> {
        let write = || -> std::io::Result<()> {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent)?;
            }
            let source = toml::to_string(&self).map_err(std::io::Error::other)?;
            let mut file = atomic_write_file::AtomicWriteFile::open(path)?;
            file.write_all(source.as_bytes())?;
            file.commit()
        };
        write().map_err(|source| TuiViewStateError::Write {
            path: path.to_path_buf(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{TuiViewState, TuiViewStateError};

    #[test]
    fn missing_and_written_files_round_trip_the_view_state() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("state/pwf/tui.toml");
        assert_eq!(
            TuiViewState::load_from(&path).unwrap(),
            TuiViewState::default()
        );
        for records_hidden in [true, false] {
            TuiViewState { records_hidden }.store_to(&path).unwrap();
            assert_eq!(
                TuiViewState::load_from(&path).unwrap(),
                TuiViewState { records_hidden }
            );
        }
        std::fs::write(&path, "records_hidden = true\nfuture_key = 1\n").unwrap();
        assert!(TuiViewState::load_from(&path).unwrap().records_hidden);
        std::fs::write(&path, "records_hidden = \"yes\"").unwrap();
        assert!(matches!(
            TuiViewState::load_from(&path),
            Err(TuiViewStateError::Parse { .. })
        ));
    }
}
