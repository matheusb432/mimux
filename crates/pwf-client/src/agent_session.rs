//! Box-local dispatch context retained for Claude MCP children across process restarts.

use std::{
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};

const CONTEXT_BYTES_MAX: usize = 1024;

/// Stored launch data; the MCP boundary parses the session and commit before claiming tasks.
#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ClaudeSessionState {
    pub launch: String,
    pub base_commit: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ClaudeSessionStateError {
    #[error("cannot read Claude session state {}", path.display())]
    Read {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid Claude session state {}: {source}", path.display())]
    Parse {
        path: PathBuf,
        #[source]
        source: serde_json::Error,
    },
    #[error("Claude session state exceeds {CONTEXT_BYTES_MAX} bytes: {}", path.display())]
    TooLarge { path: PathBuf },
    #[error("cannot write Claude session state {}", path.display())]
    Write {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl ClaudeSessionState {
    /// Returns the box-local association directory, or `None` without a platform home directory.
    #[must_use]
    pub fn directory() -> Option<PathBuf> {
        directories::BaseDirs::new().map(|directories| {
            directories
                .state_dir()
                .unwrap_or_else(|| directories.data_local_dir())
                .join("pwf/agent-sessions/claude")
        })
    }

    /// Reads at most 1 KiB plus one byte to detect oversized files; absence has no association.
    pub fn load_from(path: &Path) -> Result<Option<Self>, ClaudeSessionStateError> {
        let read = || -> std::io::Result<Option<String>> {
            let file = match std::fs::File::open(path) {
                Ok(file) => file,
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
                Err(error) => return Err(error),
            };
            let mut source = String::new();
            file.take(CONTEXT_BYTES_MAX as u64 + 1)
                .read_to_string(&mut source)?;
            Ok(Some(source))
        };
        let Some(source) = read().map_err(|source| ClaudeSessionStateError::Read {
            path: path.to_path_buf(),
            source,
        })?
        else {
            return Ok(None);
        };
        if source.len() > CONTEXT_BYTES_MAX {
            return Err(ClaudeSessionStateError::TooLarge {
                path: path.to_path_buf(),
            });
        }
        serde_json::from_str(&source)
            .map(Some)
            .map_err(|source| ClaudeSessionStateError::Parse {
                path: path.to_path_buf(),
                source,
            })
    }

    /// Replaces one bounded association atomically, creating private directories on Unix.
    pub fn store_to(&self, path: &Path) -> Result<(), ClaudeSessionStateError> {
        let source = serde_json::to_vec(self).map_err(|source| ClaudeSessionStateError::Write {
            path: path.to_path_buf(),
            source: std::io::Error::other(source),
        })?;
        if source.len() > CONTEXT_BYTES_MAX {
            return Err(ClaudeSessionStateError::TooLarge {
                path: path.to_path_buf(),
            });
        }
        let write = || -> std::io::Result<()> {
            if let Some(parent) = path.parent() {
                let mut directory = std::fs::DirBuilder::new();
                directory.recursive(true);
                #[cfg(unix)]
                std::os::unix::fs::DirBuilderExt::mode(&mut directory, 0o700);
                directory.create(parent)?;
            }
            let mut file = atomic_write_file::AtomicWriteFile::open(path)?;
            file.write_all(&source)?;
            file.commit()
        };
        write().map_err(|source| ClaudeSessionStateError::Write {
            path: path.to_path_buf(),
            source,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_state_cannot_replace_an_existing_association() -> anyhow::Result<()> {
        let directory = tempfile::tempdir()?;
        let path = directory.path().join("state/conversation-1.json");
        let mut state = ClaudeSessionState {
            launch: "3f9c2e:claude:ALP-0001".into(),
            base_commit: None,
        };
        state.store_to(&path)?;
        state.launch = "x".repeat(CONTEXT_BYTES_MAX + 1);
        assert!(matches!(
            state.store_to(&path),
            Err(ClaudeSessionStateError::TooLarge { .. })
        ));
        assert_eq!(
            ClaudeSessionState::load_from(&path)?.unwrap().launch,
            "3f9c2e:claude:ALP-0001"
        );
        std::fs::write(&path, " ".repeat(CONTEXT_BYTES_MAX + 1))?;
        assert!(matches!(
            ClaudeSessionState::load_from(&path),
            Err(ClaudeSessionStateError::TooLarge { .. })
        ));
        Ok(())
    }
}
