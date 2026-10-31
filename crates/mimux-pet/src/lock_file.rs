//! Exclusive locks one process holds while it does a job no other process may do at once. A lock's
//! file exists only while it is held: the holder removes it on release, so the files never pile up,
//! and a taker that locked a file just removed takes the path again.

use std::{
    fs::{self, File, OpenOptions},
    io,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, bail};
use rustix::{
    fs::{FlockOperation, flock},
    io::Errno,
};

const TAKE_ATTEMPT_COUNT_MAX: usize = 4;

/// An exclusive lock, released and its file removed when dropped.
#[derive(Debug)]
#[must_use = "dropping the lock releases it"]
pub struct HeldLock {
    path: PathBuf,
    _file: File,
}

/// Takes the exclusive lock at `path` without waiting, or `None` while another holder has it.
pub fn take_exclusive_lock(path: &Path) -> anyhow::Result<Option<HeldLock>> {
    for _ in 0..TAKE_ATTEMPT_COUNT_MAX {
        let file = OpenOptions::new()
            .create(true)
            .write(true)
            .truncate(false)
            .mode(0o600)
            .open(path)
            .with_context(|| format!("could not open {}", path.display()))?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(Errno::WOULDBLOCK) => return Ok(None),
            Err(error) => {
                return Err(error).with_context(|| format!("could not lock {}", path.display()));
            }
        }
        if is_still_at(&file, path)
            .with_context(|| format!("could not check the lock {}", path.display()))?
        {
            return Ok(Some(HeldLock {
                path: path.to_path_buf(),
                _file: file,
            }));
        }
    }
    bail!("{} kept being replaced while it was locked", path.display())
}

/// Whether `path` still names the locked file, which its last holder may have removed meanwhile.
fn is_still_at(file: &File, path: &Path) -> io::Result<bool> {
    let locked = file.metadata()?;
    match fs::metadata(path) {
        Ok(current) => Ok(current.dev() == locked.dev() && current.ino() == locked.ino()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(error) => Err(error),
    }
}

impl Drop for HeldLock {
    fn drop(&mut self) {
        // Removed before the file closes, so no taker can hold a lock whose path is gone.
        if let Err(error) = fs::remove_file(&self.path)
            && error.kind() != io::ErrorKind::NotFound
        {
            eprintln!("could not remove the lock {}: {error}", self.path.display());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_held_lock_turns_other_takers_away_until_released() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("job.lock");

        let held = take_exclusive_lock(&path).unwrap();
        assert!(held.is_some());
        assert!(take_exclusive_lock(&path).unwrap().is_none());

        drop(held);
        assert!(!path.exists());
        assert!(take_exclusive_lock(&path).unwrap().is_some());
    }

    #[test]
    fn a_file_removed_or_replaced_since_opening_is_not_the_lock() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("job.lock");
        fs::write(&path, b"").unwrap();
        let opened = File::open(&path).unwrap();
        assert!(is_still_at(&opened, &path).unwrap());

        fs::remove_file(&path).unwrap();
        assert!(!is_still_at(&opened, &path).unwrap());

        fs::write(&path, b"").unwrap();
        assert!(!is_still_at(&opened, &path).unwrap());
    }
}
