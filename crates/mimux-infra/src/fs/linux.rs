use std::{
    ffi::OsStr,
    fs::File,
    io::{self, Read, Write},
    os::{fd::AsRawFd, unix::ffi::OsStrExt},
    path::{Path, PathBuf},
    time::{Duration, UNIX_EPOCH},
};

use mimux_application::ports::{
    FileUploadStore, FileUploadStoreError, FileUploadStoreErrorKind,
    file_system::{
        BoundedFileDirectoryEntries, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError,
        FileSystemErrorKind, FileSystemProbe, OpenedPath,
    },
};
use rustix::{
    fs::{self, AtFlags, Dir, FileType, Mode, OFlags},
    io::Errno,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFileSystem;

impl FileSystemProbe for LocalFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        dirs::home_dir()
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| io_error(&error))
    }
}

impl FileSystem for LocalFileSystem {
    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        let descriptor = fs::openat(fs::CWD, path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())
            .map_err(open_error)?;
        opened_path(File::from(descriptor)).map(|opened| Box::new(opened) as Box<dyn OpenedPath>)
    }
}

impl FileUploadStore for LocalFileSystem {
    fn prepare_project_directory(
        &self,
        project: &mimux_models::ProjectPath,
        destination: &mimux_models::project::upload_directory::ProjectUploadDirectory,
    ) -> Result<PathBuf, FileUploadStoreError> {
        super::project_upload::prepare_directory(project, destination)
    }

    fn write_file_unique_atomic(
        &self,
        directory: &Path,
        file_name: &mimux_models::UploadFileName,
        bytes: &[u8],
    ) -> Result<PathBuf, FileUploadStoreError> {
        super::project_upload::write_unique(directory, file_name, bytes)
    }

    fn write_file_new_atomic(
        &self,
        directory: &Path,
        file_name: &str,
        bytes: &[u8],
    ) -> Result<PathBuf, FileUploadStoreError> {
        let metadata = std::fs::metadata(directory)
            .map_err(|error| upload_store_io_error(directory, &error))?;
        if !metadata.is_dir() {
            return Err(FileUploadStoreError::new(
                FileUploadStoreErrorKind::NotDirectory,
                directory,
                "upload destination is not a directory",
            ));
        }

        let target = directory.join(file_name);
        match std::fs::symlink_metadata(&target) {
            Ok(_) => {
                return Err(FileUploadStoreError::new(
                    FileUploadStoreErrorKind::AlreadyExists,
                    &target,
                    "upload destination already exists",
                ));
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(upload_store_io_error(&target, &error)),
        }

        let mut temporary = tempfile::Builder::new()
            .prefix(".mimux-upload-")
            .tempfile_in(directory)
            .map_err(|error| upload_store_io_error(directory, &error))?;
        temporary
            .write_all(bytes)
            .map_err(|error| upload_store_io_error(&target, &error))?;
        temporary
            .persist_noclobber(&target)
            .map_err(|error| upload_store_io_error(&target, &error.error))?;

        Ok(target)
    }
}

struct LocalOpenedPath {
    file: File,
    path: PathBuf,
    metadata: FileMetadata,
}

impl OpenedPath for LocalOpenedPath {
    fn path(&self) -> &Path {
        &self.path
    }

    fn metadata(&self) -> &FileMetadata {
        &self.metadata
    }

    fn read_dir_bounded(
        &self,
        entries_max: usize,
    ) -> Result<BoundedFileDirectoryEntries, FileSystemError> {
        let descriptor = fs::openat(
            &self.file,
            ".",
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map_err(open_error)?;
        let mut directory = Dir::new(descriptor).map_err(open_error)?;
        let mut entries = Vec::new();
        while let Some(entry) = directory.read() {
            let entry = entry.map_err(open_error)?;
            let name_bytes = entry.file_name().to_bytes();
            if matches!(name_bytes, b"." | b"..") {
                continue;
            }
            if entries.len() == entries_max {
                return Ok(BoundedFileDirectoryEntries {
                    entries,
                    has_more: true,
                });
            }
            entries.push(FileDirectoryEntry {
                name: String::from_utf8_lossy(name_bytes).into_owned(),
                is_symlink: entry.file_type() == FileType::Symlink,
                metadata: self.entry_metadata(Path::new(OsStr::from_bytes(name_bytes))),
            });
        }
        Ok(BoundedFileDirectoryEntries {
            entries,
            has_more: false,
        })
    }

    fn read_bounded(&mut self, bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
        let mut readable = self.reopen_for_read()?;
        let mut bytes = Vec::new();
        (&mut readable)
            .take(bytes_max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| io_error(&error))?;
        Ok(bytes)
    }
}

impl LocalOpenedPath {
    fn reopen_for_read(&self) -> Result<File, FileSystemError> {
        if !self.metadata.is_file {
            return Err(FileSystemError::new(
                FileSystemErrorKind::Unexpected,
                "opened path is not a regular file",
            ));
        }
        File::open(format!("/proc/self/fd/{}", self.file.as_raw_fd()))
            .map_err(|error| io_error(&error))
    }

    fn entry_metadata(&self, name: &Path) -> Option<FileMetadata> {
        let stat = fs::statat(&self.file, name, AtFlags::empty()).ok()?;
        let file_type = FileType::from_raw_mode(stat.st_mode);
        let seconds = Duration::from_secs(stat.st_mtime.unsigned_abs());
        let modified = if stat.st_mtime >= 0 {
            UNIX_EPOCH.checked_add(seconds)
        } else {
            UNIX_EPOCH.checked_sub(seconds)
        }
        .and_then(|time| {
            let nanoseconds = u32::try_from(stat.st_mtime_nsec).ok()?;
            time.checked_add(Duration::new(0, nanoseconds))
        });
        Some(FileMetadata {
            is_dir: file_type == FileType::Directory,
            is_file: file_type == FileType::RegularFile,
            len: stat.st_size.cast_unsigned(),
            modified,
        })
    }
}

fn opened_path(file: File) -> Result<LocalOpenedPath, FileSystemError> {
    let path = descriptor_path(&file)?;
    let metadata = file
        .metadata()
        .map(|metadata| file_metadata(&metadata))
        .map_err(|error| io_error(&error))?;
    Ok(LocalOpenedPath {
        file,
        path,
        metadata,
    })
}

fn descriptor_path(file: &File) -> Result<PathBuf, FileSystemError> {
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
        .map_err(|error| io_error(&error))
}

fn file_metadata(metadata: &std::fs::Metadata) -> FileMetadata {
    FileMetadata {
        is_dir: metadata.is_dir(),
        is_file: metadata.is_file(),
        len: metadata.len(),
        modified: metadata.modified().ok(),
    }
}

fn open_error(error: Errno) -> FileSystemError {
    if matches!(error, Errno::XDEV | Errno::LOOP) {
        return FileSystemError::new(FileSystemErrorKind::PermissionDenied, error.to_string());
    }
    io_error(&io::Error::from_raw_os_error(error.raw_os_error()))
}

fn io_error(error: &io::Error) -> FileSystemError {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => FileSystemErrorKind::NotFound,
        io::ErrorKind::PermissionDenied => FileSystemErrorKind::PermissionDenied,
        _ => FileSystemErrorKind::Unexpected,
    };
    FileSystemError::new(kind, error.to_string())
}

fn upload_store_io_error(path: &Path, error: &io::Error) -> FileUploadStoreError {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => FileUploadStoreErrorKind::NotFound,
        io::ErrorKind::NotADirectory => FileUploadStoreErrorKind::NotDirectory,
        io::ErrorKind::PermissionDenied => FileUploadStoreErrorKind::PermissionDenied,
        io::ErrorKind::AlreadyExists => FileUploadStoreErrorKind::AlreadyExists,
        _ => FileUploadStoreErrorKind::Unexpected,
    };
    FileUploadStoreError::new(kind, path, error.to_string())
}

#[cfg(test)]
mod tests {
    use std::{fs::OpenOptions, os::unix::fs::symlink, sync::mpsc, thread, time::Duration};

    use super::*;

    fn read_fifo(path: &Path) -> Result<FileMetadata, FileSystemError> {
        LocalFileSystem.open(path).and_then(|mut opened| {
            let metadata = opened.metadata().clone();
            opened.read_bounded(4).map(|_| metadata)
        })
    }

    #[test]
    fn upload_store_publishes_once_and_cleans_collision_temporary_files() {
        let directory = tempfile::tempdir().unwrap();
        let path = LocalFileSystem
            .write_file_new_atomic(directory.path(), "notes.rs", b"first")
            .unwrap();

        assert_eq!(path, directory.path().join("notes.rs"));
        assert_eq!(std::fs::read(&path).unwrap(), b"first");

        let error = LocalFileSystem
            .write_file_new_atomic(directory.path(), "notes.rs", b"second")
            .unwrap_err();

        assert_eq!(error.kind, FileUploadStoreErrorKind::AlreadyExists);
        assert_eq!(error.path, path);
        assert_eq!(std::fs::read(&error.path).unwrap(), b"first");
        assert_eq!(
            std::fs::read_dir(directory.path())
                .unwrap()
                .filter_map(Result::ok)
                .count(),
            1
        );
    }

    #[test]
    fn opened_file_stays_pinned_when_path_is_swapped_to_an_outside_symlink() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let outside = fixture.path().join("outside.txt");
        std::fs::create_dir(&root_path).unwrap();
        std::fs::write(root_path.join("notes.txt"), "inside").unwrap();
        std::fs::write(&outside, "outside").unwrap();
        let mut opened = LocalFileSystem.open(&root_path.join("notes.txt")).unwrap();

        std::fs::remove_file(root_path.join("notes.txt")).unwrap();
        symlink(&outside, root_path.join("notes.txt")).unwrap();

        assert_eq!(opened.read().unwrap(), b"inside");
    }

    #[test]
    fn opened_directory_stays_pinned_when_path_is_swapped_to_an_outside_symlink() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let child = root_path.join("src");
        let outside = fixture.path().join("outside");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::create_dir(&outside).unwrap();
        std::fs::write(child.join("inside.txt"), "inside").unwrap();
        std::fs::write(outside.join("outside.txt"), "outside").unwrap();
        let opened = LocalFileSystem.open(&child).unwrap();

        std::fs::rename(&child, root_path.join("original-src")).unwrap();
        symlink(&outside, &child).unwrap();

        let names = opened
            .read_dir()
            .unwrap()
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        assert_eq!(names, ["inside.txt"]);
    }

    #[test]
    fn entry_metadata_stays_on_the_pinned_directory_after_replacement() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let child = root_path.join("src");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("inside.txt"), "inside").unwrap();
        let opened = LocalFileSystem.open(&child).unwrap();

        std::fs::rename(&child, root_path.join("original-src")).unwrap();
        std::fs::create_dir(&child).unwrap();
        std::fs::write(child.join("inside.txt"), "replacement is longer").unwrap();

        let entry = opened
            .read_dir()
            .unwrap()
            .into_iter()
            .find(|entry| entry.name == "inside.txt")
            .unwrap();
        assert_eq!(entry.metadata.unwrap().len, 6);
    }

    #[test]
    fn unrestricted_entry_metadata_follows_a_symlink_outside_the_listed_directory() {
        let fixture = tempfile::tempdir().unwrap();
        let listed = fixture.path().join("listed");
        let outside = fixture.path().join("outside.txt");
        std::fs::create_dir(&listed).unwrap();
        std::fs::write(&outside, "outside").unwrap();
        symlink(&outside, listed.join("outside-link")).unwrap();
        let opened = LocalFileSystem.open(&listed).unwrap();

        let entry = opened
            .read_dir()
            .unwrap()
            .into_iter()
            .find(|entry| entry.name == "outside-link")
            .unwrap();

        assert!(entry.is_symlink);
        assert!(entry.metadata.unwrap().is_file);
    }

    #[test]
    fn directory_entries_preserve_file_types_sizes_and_timestamp_precision() {
        let directory = tempfile::tempdir().unwrap();
        std::fs::create_dir(directory.path().join("child")).unwrap();
        for (name, modified) in [
            (
                "recent",
                std::time::UNIX_EPOCH + Duration::new(1_700_000_000, 123_456_789),
            ),
            ("old", std::time::UNIX_EPOCH - Duration::new(1, 123_456_789)),
        ] {
            let mut file = File::create(directory.path().join(name)).unwrap();
            file.write_all(b"contents").unwrap();
            file.set_times(std::fs::FileTimes::new().set_modified(modified))
                .unwrap();
        }
        symlink("recent", directory.path().join("link")).unwrap();
        symlink("missing", directory.path().join("dangling")).unwrap();
        fs::mkfifoat(
            fs::CWD,
            directory.path().join("fifo"),
            Mode::RUSR | Mode::WUSR,
        )
        .unwrap();

        let entries = LocalFileSystem
            .open(directory.path())
            .unwrap()
            .read_dir()
            .unwrap();

        assert_eq!(entries.len(), 6);
        for entry in entries {
            assert_eq!(
                entry.is_symlink,
                matches!(entry.name.as_str(), "link" | "dangling")
            );
            assert_eq!(
                entry.metadata,
                LocalFileSystem
                    .metadata(&directory.path().join(&entry.name))
                    .ok(),
                "metadata for {}",
                entry.name,
            );
        }
    }

    #[test]
    fn bounded_directory_reads_distinguish_full_pages_from_more_entries() {
        let directory = tempfile::tempdir().unwrap();
        let opened = LocalFileSystem.open(directory.path()).unwrap();
        let empty = opened.read_dir_bounded(0).unwrap();
        assert_eq!(empty.entries, []);
        assert!(!empty.has_more);
        for name in ["one", "two", "three"] {
            std::fs::write(directory.path().join(name), b"x").unwrap();
        }
        for limit in 0..=4 {
            let page = opened.read_dir_bounded(limit).unwrap();
            assert_eq!(page.entries.len(), limit.min(3));
            assert_eq!(page.has_more, limit < 3);
        }
    }

    #[test]
    fn opened_read_rejects_a_fifo_without_waiting_for_a_writer() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let fifo = root_path.join("events");
        std::fs::create_dir(&root_path).unwrap();
        fs::mkfifoat(fs::CWD, &fifo, Mode::RUSR | Mode::WUSR).unwrap();
        let (result_tx, result_rx) = mpsc::channel();
        let fifo_for_reader = fifo.clone();
        let open_thread = thread::spawn(move || {
            let result = read_fifo(&fifo_for_reader);
            result_tx.send(result).unwrap();
        });

        let result = result_rx.recv_timeout(Duration::from_millis(250));
        let read_blocked = result.is_err();
        if read_blocked {
            let writer = OpenOptions::new().write(true).open(&fifo).unwrap();
            drop(writer);
            let _ = result_rx.recv_timeout(Duration::from_secs(1));
        }

        open_thread.join().unwrap();
        assert!(!read_blocked, "FIFO read blocked for a writer");
        assert!(result.unwrap().is_err());
    }

    #[test]
    fn pinned_read_stops_one_byte_after_the_requested_limit_when_the_file_grows() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let file_path = root_path.join("growing.txt");
        std::fs::create_dir(&root_path).unwrap();
        std::fs::write(&file_path, "a").unwrap();
        let mut opened = LocalFileSystem.open(&file_path).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&file_path)
            .unwrap()
            .write_all(b"bcdefghijk")
            .unwrap();

        let bytes = opened.read_bounded(4).unwrap();

        assert_eq!(bytes, b"abcde");
    }
}
