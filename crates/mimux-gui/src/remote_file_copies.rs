//! Local copies of other hosts' files, which this machine's applications open in their place.
//! Each copy lives in its own private directory under the user's cache, keeps its file's name so
//! applications recognize its type, and is read-only, since changes would not reach the host.

use std::{
    fs, io,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    time::SystemTime,
};

use mimux_models::{RemoteHost, files::AbsoluteFilePath};

/// Bounds the copies kept: storing another removes the oldest past it.
pub const REMOTE_FILE_COPIES_MAX: usize = 32;
/// Copies can hold private files, so only the user reaches them.
const COPY_DIRECTORY_PERMISSIONS_MODE: u32 = 0o700;
const COPY_PERMISSIONS_MODE: u32 = 0o400;
/// Names a copy whose path has no final component, which a read file always has.
const COPY_NAME_FALLBACK: &str = "file";

#[derive(Clone, Debug)]
pub struct RemoteFileCopies {
    root: PathBuf,
}

impl RemoteFileCopies {
    /// Keeps copies directly under `root`, which it creates on the first copy.
    #[must_use]
    pub const fn new(root: PathBuf) -> Self {
        Self { root }
    }

    /// Keeps copies under the user's cache directory; `None` without a home directory.
    #[must_use]
    pub fn in_user_cache() -> Option<Self> {
        directories::BaseDirs::new().map(|directories| {
            Self::new(
                directories
                    .cache_dir()
                    .join("mimux")
                    .join("gui")
                    .join("remote-files"),
            )
        })
    }

    /// Stores `bytes` as a new copy of `path` on `host`, removing the oldest copies past
    /// [`REMOTE_FILE_COPIES_MAX`], and returns where the copy lives.
    ///
    /// # Errors
    ///
    /// Returns the filesystem's error when the copy cannot be written.
    pub fn store(
        &self,
        host: &RemoteHost,
        path: &AbsoluteFilePath,
        bytes: &[u8],
    ) -> io::Result<PathBuf> {
        fs::create_dir_all(&self.root)?;
        self.remove_oldest(REMOTE_FILE_COPIES_MAX.saturating_sub(1))?;
        // The directory removes itself, with a partial copy, unless the copy is written whole.
        let directory = tempfile::Builder::new()
            .prefix(&format!("{}-", host.as_ref()))
            .permissions(fs::Permissions::from_mode(COPY_DIRECTORY_PERMISSIONS_MODE))
            .tempdir_in(&self.root)?;
        let name = path
            .as_path()
            .file_name()
            .unwrap_or(COPY_NAME_FALLBACK.as_ref());
        let copy = directory.path().join(name);
        fs::write(&copy, bytes)?;
        fs::set_permissions(&copy, fs::Permissions::from_mode(COPY_PERMISSIONS_MODE))?;
        Ok(directory.keep().join(name))
    }

    /// Removes the oldest copies until at most `kept` remain.
    fn remove_oldest(&self, kept: usize) -> io::Result<()> {
        let mut copies = fs::read_dir(&self.root)?
            .filter_map(Result::ok)
            .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
            .map(|entry| (modified(&entry.path()), entry.path()))
            .collect::<Vec<_>>();
        let Some(excess) = copies.len().checked_sub(kept).filter(|excess| *excess > 0) else {
            return Ok(());
        };
        copies.sort();
        for (_, copy) in copies.into_iter().take(excess) {
            match fs::remove_dir_all(&copy) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => return Err(error),
            }
        }
        Ok(())
    }
}

/// Unreadable times sort first, so a copy without one goes before the dated ones.
fn modified(path: &Path) -> Option<SystemTime> {
    fs::metadata(path)
        .and_then(|metadata| metadata.modified())
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn host() -> RemoteHost {
        RemoteHost::try_new("notebook".to_owned()).unwrap()
    }

    fn path(value: &str) -> AbsoluteFilePath {
        AbsoluteFilePath::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn copies_keep_their_names_and_bytes_read_only_in_their_own_directories() {
        let root = tempfile::tempdir().unwrap();
        let copies = RemoteFileCopies::new(root.path().join("copies"));

        let first = copies
            .store(&host(), &path("/srv/report.pdf"), b"invented")
            .unwrap();
        let second = copies
            .store(&host(), &path("/srv/report.pdf"), b"changed")
            .unwrap();

        assert_ne!(first.parent(), second.parent());
        for (copy, bytes) in [(&first, b"invented".as_slice()), (&second, b"changed")] {
            assert_eq!(copy.file_name().unwrap(), "report.pdf");
            assert!(copy.starts_with(root.path().join("copies")));
            assert_eq!(fs::read(copy).unwrap(), bytes);
            assert!(fs::metadata(copy).unwrap().permissions().readonly());
        }
        let directory_mode = fs::metadata(second.parent().unwrap())
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(directory_mode & 0o077, 0, "{directory_mode:o}");
    }

    #[test]
    fn a_copy_that_cannot_be_written_leaves_no_directory() {
        let root = tempfile::tempdir().unwrap();
        let copies = RemoteFileCopies::new(root.path().to_owned());
        // Longer than any file name the filesystem takes.
        let unwritable = path(&format!("/srv/{}.txt", "n".repeat(300)));

        assert!(copies.store(&host(), &unwritable, b"invented").is_err());

        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 0);
    }

    #[test]
    fn storing_past_the_bound_removes_the_oldest_copies() {
        let root = tempfile::tempdir().unwrap();
        let copies = RemoteFileCopies::new(root.path().to_owned());
        let stored = (0..=REMOTE_FILE_COPIES_MAX)
            .map(|index| {
                let copy = copies
                    .store(&host(), &path(&format!("/srv/{index}.txt")), b"x")
                    .unwrap();
                let age = std::time::Duration::from_secs(
                    u64::try_from(REMOTE_FILE_COPIES_MAX - index).unwrap() * 60,
                );
                fs::File::open(copy.parent().unwrap())
                    .unwrap()
                    .set_modified(SystemTime::now() - age)
                    .unwrap();
                copy
            })
            .collect::<Vec<_>>();

        assert!(!stored[0].exists());
        assert!(stored[1..].iter().all(|copy| copy.exists()));
        assert_eq!(
            fs::read_dir(root.path()).unwrap().count(),
            REMOTE_FILE_COPIES_MAX
        );
    }
}
