//! Staged resumable uploads, one file per session in a directory only this server uses.

use std::{
    fs::{self, File, OpenOptions},
    io::{self, Seek as _, SeekFrom, Write as _},
    path::{Path, PathBuf},
    sync::Arc,
};

use mimux_application::ports::{
    FileUploadStoreError, FileUploadStoreErrorKind, UploadStaging, UploadStagingError,
};
use mimux_models::{UploadFileName, files::upload_session::UploadSessionId};

const CREATE_ATTEMPTS: usize = 8;

#[derive(Clone, Debug)]
pub struct UploadStagingDirectory {
    path: Arc<Path>,
}

impl UploadStagingDirectory {
    /// Creates `path` and deletes what an earlier server process staged there, since its
    /// sessions ended with it, keeping the files of other programs that share the folder.
    pub fn open_cleared(path: PathBuf) -> io::Result<Self> {
        fs::create_dir_all(&path)?;
        for entry in fs::read_dir(&path)? {
            let entry = entry?;
            let staged = entry
                .file_name()
                .to_str()
                .and_then(UploadSessionId::from_staged_file_name)
                .is_some();
            if staged && entry.file_type()?.is_file() {
                remove_if_present(&entry.path())?;
            }
        }
        Ok(Self { path: path.into() })
    }

    fn staged_path(&self, id: &UploadSessionId) -> PathBuf {
        self.path.join(id.staged_file_name())
    }

    /// Cuts anything past `size_bytes` a failed write left and makes the bytes durable.
    fn finish(
        &self,
        id: &UploadSessionId,
        size_bytes: u64,
    ) -> Result<PathBuf, FileUploadStoreError> {
        let path = self.staged_path(id);
        OpenOptions::new()
            .write(true)
            .open(&path)
            .and_then(|file| {
                file.set_len(size_bytes)?;
                file.sync_all()
            })
            .map_err(|error| {
                FileUploadStoreError::new(
                    FileUploadStoreErrorKind::Unexpected,
                    &path,
                    format!("finishing the staged upload failed: {error}"),
                )
            })?;
        Ok(path)
    }
}

impl UploadStaging for UploadStagingDirectory {
    fn create_staged_upload(&self) -> Result<UploadSessionId, UploadStagingError> {
        for _ in 0..CREATE_ATTEMPTS {
            let mut bytes = [0; 16];
            getrandom::fill(&mut bytes)
                .map_err(|error| UploadStagingError::new(format!("generating an ID: {error}")))?;
            let id = UploadSessionId::from_random_bytes(bytes);
            match create_new_private(&self.staged_path(&id)) {
                Ok(_) => return Ok(id),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                Err(error) => return Err(staging_error("creating", &error)),
            }
        }
        Err(UploadStagingError::new(
            "no unused staged upload name within the attempt limit",
        ))
    }

    fn write_staged_upload(
        &self,
        id: &UploadSessionId,
        offset_bytes: u64,
        bytes: &[u8],
    ) -> Result<(), UploadStagingError> {
        let mut file = OpenOptions::new()
            .write(true)
            .open(self.staged_path(id))
            .map_err(|error| staging_error("opening", &error))?;
        file.seek(SeekFrom::Start(offset_bytes))
            .and_then(|_| file.write_all(bytes))
            .map_err(|error| staging_error("writing", &error))
    }

    fn remove_staged_upload(&self, id: &UploadSessionId) -> Result<(), UploadStagingError> {
        remove_if_present(&self.staged_path(id)).map_err(|error| staging_error("removing", &error))
    }

    fn publish_staged_upload_new(
        &self,
        id: &UploadSessionId,
        size_bytes: u64,
        directory: &Path,
        file_name: &UploadFileName,
    ) -> Result<PathBuf, FileUploadStoreError> {
        let staged = self.finish(id, size_bytes)?;
        super::project_upload::publish_staged_new(&staged, directory, file_name.as_str())
    }

    fn publish_staged_upload_unique(
        &self,
        id: &UploadSessionId,
        size_bytes: u64,
        directory: &Path,
        file_name: &UploadFileName,
    ) -> Result<PathBuf, FileUploadStoreError> {
        let staged = self.finish(id, size_bytes)?;
        super::project_upload::publish_staged_unique(&staged, directory, file_name)
    }
}

/// Creates a file only its owner can read, as ordinary uploads' temporary files are.
fn create_new_private(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    options.open(path)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
        Ok(()) | Err(_) => Ok(()),
    }
}

fn staging_error(action: &str, error: &io::Error) -> UploadStagingError {
    UploadStagingError::new(format!("{action} the staged upload failed: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(value: &str) -> UploadFileName {
        UploadFileName::try_new(value.to_owned()).unwrap()
    }

    #[test]
    fn opening_deletes_what_an_earlier_server_staged_and_keeps_other_files() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("uploads");
        let staging = UploadStagingDirectory::open_cleared(path.clone()).unwrap();
        let id = staging.create_staged_upload().unwrap();
        staging.write_staged_upload(&id, 0, b"left over").unwrap();
        let others = [path.join("notes.txt"), path.join("other.part")];
        for other in &others {
            fs::write(other, b"not mimux's").unwrap();
        }

        UploadStagingDirectory::open_cleared(path.clone()).unwrap();

        assert!(!staging.staged_path(&id).exists());
        assert!(others.iter().all(|other| other.exists()));
    }

    #[test]
    fn a_rewrite_at_an_offset_replaces_a_failed_writes_bytes_and_publishing_cuts_the_rest() {
        let root = tempfile::tempdir().unwrap();
        let staging = UploadStagingDirectory::open_cleared(root.path().join("uploads")).unwrap();
        let destination = root.path().join("inbox");
        fs::create_dir(&destination).unwrap();
        let id = staging.create_staged_upload().unwrap();
        staging.write_staged_upload(&id, 0, b"head-").unwrap();
        staging
            .write_staged_upload(&id, 5, b"garbage-garbage")
            .unwrap();
        staging.write_staged_upload(&id, 5, b"tail").unwrap();

        let path = staging
            .publish_staged_upload_new(&id, 9, &destination, &name("clip.mov"))
            .unwrap();

        assert_eq!(path, destination.join("clip.mov"));
        assert_eq!(fs::read(&path).unwrap(), b"head-tail");
        assert!(!staging.staged_path(&id).exists());
    }

    #[test]
    fn a_taken_name_keeps_the_staged_file_for_another_commit() {
        let root = tempfile::tempdir().unwrap();
        let staging = UploadStagingDirectory::open_cleared(root.path().join("uploads")).unwrap();
        let destination = root.path().join("inbox");
        fs::create_dir(&destination).unwrap();
        fs::write(destination.join("clip.mov"), b"theirs").unwrap();
        let id = staging.create_staged_upload().unwrap();
        staging.write_staged_upload(&id, 0, b"ours").unwrap();

        let error = staging
            .publish_staged_upload_new(&id, 4, &destination, &name("clip.mov"))
            .unwrap_err();
        assert_eq!(error.kind, FileUploadStoreErrorKind::AlreadyExists);
        assert_eq!(fs::read(destination.join("clip.mov")).unwrap(), b"theirs");

        let path = staging
            .publish_staged_upload_unique(&id, 4, &destination, &name("clip.mov"))
            .unwrap();
        assert_eq!(path, destination.join("clip (1).mov"));
        assert_eq!(fs::read(path).unwrap(), b"ours");
    }

    #[test]
    fn writes_to_a_removed_session_fail_without_recreating_it() {
        let root = tempfile::tempdir().unwrap();
        let staging = UploadStagingDirectory::open_cleared(root.path().join("uploads")).unwrap();
        let id = staging.create_staged_upload().unwrap();
        staging.remove_staged_upload(&id).unwrap();
        staging.remove_staged_upload(&id).unwrap();

        assert!(staging.write_staged_upload(&id, 0, b"late").is_err());
        assert!(!staging.staged_path(&id).exists());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn another_filesystem_receives_a_copy() {
        use std::os::unix::fs::MetadataExt as _;

        let Ok(memory) = tempfile::tempdir_in("/dev/shm") else {
            return;
        };
        let root = tempfile::tempdir().unwrap();
        if fs::metadata(memory.path()).unwrap().dev() == fs::metadata(root.path()).unwrap().dev() {
            return;
        }
        let staging = UploadStagingDirectory::open_cleared(memory.path().join("uploads")).unwrap();
        let id = staging.create_staged_upload().unwrap();
        staging.write_staged_upload(&id, 0, b"copied").unwrap();

        let path = staging
            .publish_staged_upload_unique(&id, 6, root.path(), &name("clip.mov"))
            .unwrap();

        assert_eq!(fs::read(path).unwrap(), b"copied");
        assert!(!staging.staged_path(&id).exists());
        assert_eq!(fs::read_dir(root.path()).unwrap().count(), 1);
    }
}
