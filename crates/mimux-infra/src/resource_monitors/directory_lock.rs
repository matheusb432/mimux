//! The advisory lock that makes one server the only writer of a monitors directory, so two
//! servers sharing a state directory cannot both resume and sample its recordings.

use std::{
    fs::{File, OpenOptions, TryLockError},
    io::{Read as _, Write as _},
    path::{Path, PathBuf},
};

use mimux_models::resource_monitors::ProcessId;
use thiserror::Error;

const LOCK_FILE_NAME: &str = ".lock";
/// The holder's process ID and a newline.
const HOLDER_BYTES_MAX: u64 = 32;

/// Held until dropped; the file names its holder's process for a server that finds it taken.
#[derive(Debug)]
pub(super) struct DirectoryLock(#[expect(dead_code, reason = "held for its lock")] File);

#[derive(Debug, Error)]
pub enum OpenResourceMonitorStoreError {
    #[error("another process holds the resource monitor directory {}", directory.display())]
    Held {
        directory: PathBuf,
        /// Absent when the holder has not named itself yet.
        holder: Option<ProcessId>,
    },
    #[error("opening the resource monitor directory {} failed", directory.display())]
    Io {
        directory: PathBuf,
        #[source]
        source: std::io::Error,
    },
}

impl DirectoryLock {
    /// Creates `directory` and takes its lock without waiting.
    pub(super) fn acquire(directory: &Path) -> Result<Self, OpenResourceMonitorStoreError> {
        let failed = |source| OpenResourceMonitorStoreError::Io {
            directory: directory.to_path_buf(),
            source,
        };
        std::fs::create_dir_all(directory).map_err(failed)?;
        let mut file = OpenOptions::new()
            .create(true)
            .truncate(false)
            .read(true)
            .write(true)
            .open(directory.join(LOCK_FILE_NAME))
            .map_err(failed)?;
        match file.try_lock() {
            Ok(()) => {}
            Err(TryLockError::WouldBlock) => {
                return Err(OpenResourceMonitorStoreError::Held {
                    directory: directory.to_path_buf(),
                    holder: read_holder(&mut file),
                });
            }
            Err(TryLockError::Error(source)) => return Err(failed(source)),
        }
        file.set_len(0).map_err(failed)?;
        file.write_all(format!("{}\n", std::process::id()).as_bytes())
            .map_err(failed)?;
        Ok(Self(file))
    }
}

fn read_holder(file: &mut File) -> Option<ProcessId> {
    let mut text = String::new();
    file.take(HOLDER_BYTES_MAX).read_to_string(&mut text).ok()?;
    text.trim().parse().ok().map(ProcessId::new)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_holder_at_a_time_names_itself_to_the_next() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("monitors");
        let held = DirectoryLock::acquire(&directory).unwrap();
        let refused = DirectoryLock::acquire(&directory);
        assert!(
            matches!(
                refused,
                Err(OpenResourceMonitorStoreError::Held { holder: Some(holder), .. })
                    if holder == ProcessId::new(std::process::id())
            ),
            "{refused:?}"
        );
        drop(held);
        assert!(DirectoryLock::acquire(&directory).is_ok());
    }
}
