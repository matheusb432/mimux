use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{self, Read},
    os::{
        fd::AsRawFd,
        unix::ffi::{OsStrExt, OsStringExt},
    },
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use mimux_application::ports::file_system::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
    FileSystemRoot, FileSystemRootError, OpenedPath,
};
use rustix::{
    fs::{self, Dir, FileType, Mode, OFlags, ResolveFlags},
    io::Errno,
};

#[derive(Debug, Clone, Copy, Default)]
pub struct LocalFileSystem;

trait DescriptorOpener {
    fn open_unrestricted(&self, path: &Path) -> Result<rustix::fd::OwnedFd, Errno>;
    fn open_root(&self, path: &Path) -> Result<rustix::fd::OwnedFd, Errno>;
}

struct NativeDescriptorOpener;

impl DescriptorOpener for NativeDescriptorOpener {
    fn open_unrestricted(&self, path: &Path) -> Result<rustix::fd::OwnedFd, Errno> {
        fs::openat(fs::CWD, path, OFlags::PATH | OFlags::CLOEXEC, Mode::empty())
    }

    fn open_root(&self, path: &Path) -> Result<rustix::fd::OwnedFd, Errno> {
        fs::openat2(
            fs::CWD,
            path,
            OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::NO_MAGICLINKS,
        )
    }
}

impl FileSystem for LocalFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        dirs::home_dir()
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FileSystemError> {
        path.canonicalize().map_err(|error| io_error(&error))
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| io_error(&error))
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        self.open(path)?.read_dir()
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileSystemError> {
        std::fs::read(path).map_err(|error| io_error(&error))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        Self::open_with(path, &NativeDescriptorOpener)
    }

    fn open_root(&self, path: &Path) -> Result<Arc<dyn FileSystemRoot>, FileSystemRootError> {
        Self::open_root_with(path, &NativeDescriptorOpener)
    }
}

impl LocalFileSystem {
    fn open_with(
        path: &Path,
        opener: &impl DescriptorOpener,
    ) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        let descriptor = opener.open_unrestricted(path).map_err(open_error)?;
        opened_path(File::from(descriptor), None)
            .map(|opened| Box::new(opened) as Box<dyn OpenedPath>)
    }

    fn open_root_with(
        path: &Path,
        opener: &impl DescriptorOpener,
    ) -> Result<Arc<dyn FileSystemRoot>, FileSystemRootError> {
        let descriptor = opener.open_root(path).map_err(root_open_error)?;
        let file = File::from(descriptor);
        let metadata =
            file.metadata()
                .map_err(|error| FileSystemRootError::CapabilityUnavailable {
                    message: format!("inspecting an opened file access root: {error}"),
                })?;
        if !metadata.is_dir() {
            return Err(FileSystemRootError::Unusable(FileSystemError::new(
                FileSystemErrorKind::Unexpected,
                "file access root is not a directory",
            )));
        }
        let path =
            descriptor_path(&file).map_err(|error| FileSystemRootError::CapabilityUnavailable {
                message: format!("resolving an opened root through procfs: {error}"),
            })?;

        Ok(Arc::new(LocalFileRoot {
            file: Arc::new(file),
            path,
        }))
    }
}

struct LocalFileRoot {
    file: Arc<File>,
    path: PathBuf,
}

impl FileSystemRoot for LocalFileRoot {
    fn path(&self) -> &Path {
        &self.path
    }

    fn open(&self, relative_path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        if relative_path.is_absolute() {
            return Err(FileSystemError::new(
                FileSystemErrorKind::PermissionDenied,
                "confined path must be relative",
            ));
        }
        let path = if relative_path.as_os_str().is_empty() {
            Path::new(".")
        } else {
            relative_path
        };
        let descriptor =
            open_beneath(&self.file, &self.path, path, OFlags::PATH | OFlags::CLOEXEC)?;
        let root = Arc::new(Self {
            file: self.file.clone(),
            path: self.path.clone(),
        });
        opened_path(File::from(descriptor), Some(root))
            .map(|opened| Box::new(opened) as Box<dyn OpenedPath>)
    }
}

struct LocalOpenedPath {
    file: File,
    path: PathBuf,
    metadata: FileMetadata,
    root: Option<Arc<LocalFileRoot>>,
}

impl OpenedPath for LocalOpenedPath {
    fn path(&self) -> &Path {
        &self.path
    }

    fn metadata(&self) -> &FileMetadata {
        &self.metadata
    }

    fn read_dir(&self) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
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
            let name = String::from_utf8_lossy(name_bytes).into_owned();
            let is_symlink = entry.file_type() == FileType::Symlink;
            let metadata =
                self.entry_metadata(Path::new(OsStr::from_bytes(entry.file_name().to_bytes())));
            entries.push(FileDirectoryEntry {
                name,
                is_symlink,
                metadata,
            });
        }
        Ok(entries)
    }

    fn read(&mut self) -> Result<Vec<u8>, FileSystemError> {
        let mut readable = self.reopen_for_read()?;
        let mut bytes = Vec::new();
        readable
            .read_to_end(&mut bytes)
            .map_err(|error| io_error(&error))?;
        Ok(bytes)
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
        let descriptor = match &self.root {
            Some(root) => self.restricted_entry_descriptor(root, name)?,
            None => fs::openat(
                &self.file,
                name,
                OFlags::PATH | OFlags::CLOEXEC,
                Mode::empty(),
            )
            .ok()?,
        };
        File::from(descriptor)
            .metadata()
            .ok()
            .map(|metadata| file_metadata(&metadata))
    }

    fn restricted_entry_descriptor(
        &self,
        root: &LocalFileRoot,
        name: &Path,
    ) -> Option<rustix::fd::OwnedFd> {
        let descriptor = fs::openat2(
            &self.file,
            name,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
        )
        .ok()?;
        let entry = File::from(descriptor);
        if !entry.metadata().ok()?.file_type().is_symlink() {
            return Some(entry.into());
        }

        let target = fs::readlinkat(&entry, "", Vec::new()).ok()?;
        let target = PathBuf::from(OsString::from_vec(target.into_bytes()));
        let root_path = descriptor_path(&root.file).ok()?;
        let directory_path = descriptor_path(&self.file).ok()?;
        let absolute_target = if target.is_absolute() {
            lexical_normalize(&target)
        } else {
            lexical_normalize(&directory_path.join(target))
        };
        let relative_target = absolute_target.strip_prefix(&root_path).ok()?;
        open_beneath(
            &root.file,
            &root_path,
            relative_target,
            OFlags::PATH | OFlags::CLOEXEC,
        )
        .ok()
    }
}

fn opened_path(
    file: File,
    root: Option<Arc<LocalFileRoot>>,
) -> Result<LocalOpenedPath, FileSystemError> {
    let path = descriptor_path(&file)?;
    let metadata = file
        .metadata()
        .map(|metadata| file_metadata(&metadata))
        .map_err(|error| io_error(&error))?;
    Ok(LocalOpenedPath {
        file,
        path,
        metadata,
        root,
    })
}

fn open_beneath(
    directory: &File,
    root_path: &Path,
    relative_path: &Path,
    flags: OFlags,
) -> Result<rustix::fd::OwnedFd, FileSystemError> {
    open_beneath_inner(directory, root_path, relative_path, flags, 8)
}

fn open_beneath_inner(
    directory: &File,
    root_path: &Path,
    relative_path: &Path,
    flags: OFlags,
    remaining_symlinks: usize,
) -> Result<rustix::fd::OwnedFd, FileSystemError> {
    match fs::openat2(
        directory,
        relative_path,
        flags,
        Mode::empty(),
        ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
    ) {
        Ok(descriptor) => Ok(descriptor),
        Err(Errno::XDEV) if remaining_symlinks > 0 => open_absolute_symlink(
            directory,
            root_path,
            relative_path,
            flags,
            remaining_symlinks - 1,
        ),
        Err(error) => Err(open_error(error)),
    }
}

fn open_absolute_symlink(
    directory: &File,
    root_path: &Path,
    relative_path: &Path,
    flags: OFlags,
    remaining_symlinks: usize,
) -> Result<rustix::fd::OwnedFd, FileSystemError> {
    let components = relative_path.components().collect::<Vec<_>>();
    let mut prefix = PathBuf::new();
    for (index, component) in components.iter().enumerate() {
        match component {
            Component::CurDir => continue,
            Component::Normal(part) => prefix.push(part),
            Component::Prefix(_) | Component::RootDir | Component::ParentDir => {
                return Err(FileSystemError::new(
                    FileSystemErrorKind::PermissionDenied,
                    "confined path contains an invalid component",
                ));
            }
        }
        let descriptor = fs::openat2(
            directory,
            &prefix,
            OFlags::PATH | OFlags::NOFOLLOW | OFlags::CLOEXEC,
            Mode::empty(),
            ResolveFlags::BENEATH | ResolveFlags::NO_MAGICLINKS,
        )
        .map_err(open_error)?;
        let symlink = File::from(descriptor);
        if !symlink
            .metadata()
            .map_err(|error| io_error(&error))?
            .file_type()
            .is_symlink()
        {
            continue;
        }
        let target = fs::readlinkat(&symlink, "", Vec::new()).map_err(open_error)?;
        let target = PathBuf::from(OsString::from_vec(target.into_bytes()));
        if !target.is_absolute() {
            continue;
        }
        let absolute_target = lexical_normalize(&target);
        let relative_target = absolute_target.strip_prefix(root_path).map_err(|_| {
            FileSystemError::new(
                FileSystemErrorKind::PermissionDenied,
                "symbolic link target escapes the file access root",
            )
        })?;
        let mut resolved = relative_target.to_path_buf();
        for remaining in &components[index + 1..] {
            resolved.push(remaining.as_os_str());
        }
        return open_beneath_inner(directory, root_path, &resolved, flags, remaining_symlinks);
    }
    Err(FileSystemError::new(
        FileSystemErrorKind::PermissionDenied,
        "confined path resolution failed",
    ))
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => normalized.push(prefix.as_os_str()),
            Component::RootDir => normalized.push(Path::new("/")),
            Component::CurDir => {}
            Component::ParentDir => {
                normalized.pop();
            }
            Component::Normal(part) => normalized.push(part),
        }
    }
    normalized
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

fn root_open_error(error: Errno) -> FileSystemRootError {
    if error == Errno::NOSYS {
        return FileSystemRootError::CapabilityUnavailable {
            message: format!("opening a confined file access root: {error}"),
        };
    }
    FileSystemRootError::Unusable(open_error(error))
}

fn io_error(error: &io::Error) -> FileSystemError {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => FileSystemErrorKind::NotFound,
        io::ErrorKind::PermissionDenied => FileSystemErrorKind::PermissionDenied,
        _ => FileSystemErrorKind::Unexpected,
    };
    FileSystemError::new(kind, error.to_string())
}

#[cfg(test)]
mod tests {
    use std::{
        fs::OpenOptions, io::Write as _, os::unix::fs::symlink, sync::mpsc, thread, time::Duration,
    };

    use super::*;

    struct Openat2Unavailable;

    impl DescriptorOpener for Openat2Unavailable {
        fn open_unrestricted(&self, path: &Path) -> Result<rustix::fd::OwnedFd, Errno> {
            NativeDescriptorOpener.open_unrestricted(path)
        }

        fn open_root(&self, _path: &Path) -> Result<rustix::fd::OwnedFd, Errno> {
            Err(Errno::NOSYS)
        }
    }

    struct MixedRootFailures;

    impl DescriptorOpener for MixedRootFailures {
        fn open_unrestricted(&self, path: &Path) -> Result<rustix::fd::OwnedFd, Errno> {
            NativeDescriptorOpener.open_unrestricted(path)
        }

        fn open_root(&self, path: &Path) -> Result<rustix::fd::OwnedFd, Errno> {
            match path.file_name().and_then(OsStr::to_str) {
                Some("inaccessible") => Err(Errno::ACCESS),
                Some("loop") => Err(Errno::LOOP),
                _ => fs::openat2(
                    fs::CWD,
                    path,
                    OFlags::PATH | OFlags::DIRECTORY | OFlags::CLOEXEC,
                    Mode::empty(),
                    ResolveFlags::NO_MAGICLINKS,
                ),
            }
        }
    }

    #[test]
    fn root_path_errors_are_unusable_instead_of_capability_failures() {
        for error in [Errno::ACCESS, Errno::INVAL, Errno::LOOP, Errno::NAMETOOLONG] {
            assert!(
                matches!(root_open_error(error), FileSystemRootError::Unusable(_)),
                "{error} should only omit the unusable project root"
            );
        }
    }

    #[test]
    fn all_files_open_survives_unavailable_confined_openat2() {
        let fixture = tempfile::tempdir().unwrap();
        let file = fixture.path().join("notes.txt");
        std::fs::write(&file, "abcde").unwrap();

        let mut opened = LocalFileSystem::open_with(&file, &Openat2Unavailable).unwrap();
        let Err(root_error) = LocalFileSystem::open_root_with(fixture.path(), &Openat2Unavailable)
        else {
            panic!("confined root opening should report unavailable openat2")
        };

        assert_eq!(opened.read_bounded(4).unwrap(), b"abcde");
        assert!(matches!(
            root_error,
            FileSystemRootError::CapabilityUnavailable { message }
                if message.contains("opening a confined file access root")
        ));
    }

    #[test]
    fn mixed_unusable_roots_leave_the_valid_root_available() {
        let fixture = tempfile::tempdir().unwrap();
        let valid = fixture.path().join("valid");
        std::fs::create_dir(&valid).unwrap();
        let paths = [
            valid.clone(),
            fixture.path().join("inaccessible"),
            fixture.path().join("loop"),
        ];

        let roots = paths
            .iter()
            .filter_map(
                |path| match LocalFileSystem::open_root_with(path, &MixedRootFailures) {
                    Ok(root) => Some(root.path().to_path_buf()),
                    Err(FileSystemRootError::Unusable(_)) => None,
                    Err(error @ FileSystemRootError::CapabilityUnavailable { .. }) => {
                        panic!("ordinary root failure escaped as {error}")
                    }
                },
            )
            .collect::<Vec<_>>();

        assert_eq!(roots, [valid.canonicalize().unwrap()]);
    }

    #[test]
    fn opened_file_stays_pinned_when_path_is_swapped_to_an_outside_symlink() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let outside = fixture.path().join("outside.txt");
        std::fs::create_dir(&root_path).unwrap();
        std::fs::write(root_path.join("notes.txt"), "inside").unwrap();
        std::fs::write(&outside, "outside").unwrap();
        let root = LocalFileSystem.open_root(&root_path).unwrap();
        let mut opened = root.open(Path::new("notes.txt")).unwrap();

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
        let root = LocalFileSystem.open_root(&root_path).unwrap();
        let opened = root.open(Path::new("src")).unwrap();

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
    fn restricted_entry_metadata_stays_on_the_pinned_directory_after_replacement() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let child = root_path.join("src");
        std::fs::create_dir_all(&child).unwrap();
        std::fs::write(child.join("inside.txt"), "inside").unwrap();
        let root = LocalFileSystem.open_root(&root_path).unwrap();
        let opened = root.open(Path::new("src")).unwrap();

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
    fn confined_read_rejects_a_fifo_without_waiting_for_a_writer() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let fifo = root_path.join("events");
        std::fs::create_dir(&root_path).unwrap();
        fs::mkfifoat(fs::CWD, &fifo, Mode::RUSR | Mode::WUSR).unwrap();
        let root = LocalFileSystem.open_root(&root_path).unwrap();
        let (result_tx, result_rx) = mpsc::channel();
        let open_thread = thread::spawn(move || {
            let result = root.open(Path::new("events")).and_then(|mut opened| {
                let metadata = opened.metadata().clone();
                opened.read_bounded(4).map(|_| metadata)
            });
            result_tx.send(result).unwrap();
        });

        let result = result_rx.recv_timeout(Duration::from_millis(250));
        if result.is_err() {
            let writer = OpenOptions::new().write(true).open(&fifo).unwrap();
            drop(writer);
            let _ = result_rx.recv_timeout(Duration::from_secs(1));
            open_thread.join().unwrap();
            panic!("confined FIFO read blocked for a writer");
        }

        assert!(result.unwrap().is_err());
        open_thread.join().unwrap();
    }

    #[test]
    fn pinned_read_stops_one_byte_after_the_requested_limit_when_the_file_grows() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let file_path = root_path.join("growing.txt");
        std::fs::create_dir(&root_path).unwrap();
        std::fs::write(&file_path, "a").unwrap();
        let root = LocalFileSystem.open_root(&root_path).unwrap();
        let mut opened = root.open(Path::new("growing.txt")).unwrap();
        OpenOptions::new()
            .append(true)
            .open(&file_path)
            .unwrap()
            .write_all(b"bcdefghijk")
            .unwrap();

        let bytes = opened.read_bounded(4).unwrap();

        assert_eq!(bytes, b"abcde");
    }

    #[test]
    fn confined_open_rejects_a_symlink_swapped_to_an_outside_target() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let inside = root_path.join("inside.txt");
        let outside = fixture.path().join("outside.txt");
        let link = root_path.join("notes.txt");
        std::fs::create_dir(&root_path).unwrap();
        std::fs::write(&inside, "inside").unwrap();
        std::fs::write(&outside, "outside").unwrap();
        symlink(&inside, &link).unwrap();
        let root = LocalFileSystem.open_root(&root_path).unwrap();

        std::fs::remove_file(&link).unwrap();
        symlink(&outside, &link).unwrap();

        let Err(error) = root.open(Path::new("notes.txt")) else {
            panic!("outside symlink must be rejected");
        };
        assert_eq!(error.kind, FileSystemErrorKind::PermissionDenied);
    }

    #[test]
    fn confined_open_allows_a_pinned_absolute_symlink_target_inside_the_root() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let inside = root_path.join("inside.txt");
        let link = root_path.join("notes.txt");
        std::fs::create_dir(&root_path).unwrap();
        std::fs::write(&inside, "inside").unwrap();
        symlink(&inside, &link).unwrap();
        let root = LocalFileSystem.open_root(&root_path).unwrap();

        let mut opened = root.open(Path::new("notes.txt")).unwrap();

        assert_eq!(opened.read().unwrap(), b"inside");
    }

    #[test]
    fn confined_open_allows_an_absolute_intermediate_symlink_inside_the_root() {
        let fixture = tempfile::tempdir().unwrap();
        let root_path = fixture.path().join("root");
        let actual = root_path.join("actual");
        let link = root_path.join("linked");
        std::fs::create_dir_all(&actual).unwrap();
        std::fs::write(actual.join("notes.txt"), "inside").unwrap();
        symlink(&actual, &link).unwrap();
        let root = LocalFileSystem.open_root(&root_path).unwrap();

        let mut opened = root.open(Path::new("linked/notes.txt")).unwrap();

        assert_eq!(opened.read().unwrap(), b"inside");
    }
}
