use std::path::Path;

use super::{
    absolute_path,
    access::{self, OpenError},
};
use crate::ports::{
    AppDbStore, FileSystem, FileSystemError, FileSystemErrorKind, OpenedPath, ProjectClient,
};

const MAX_READ_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug)]
pub struct ReadFile {
    pub path: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileContents {
    pub content_type: String,
    pub bytes: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Error {
    #[error("missing path")]
    MissingPath,
    #[error("path must be absolute")]
    PathMustBeAbsolute { path: String },
    #[error("{message}")]
    NotFound { path: String, message: String },
    #[error("{message}")]
    PermissionDenied { path: String, message: String },
    #[error("{message}")]
    Unexpected { path: String, message: String },
    #[error("not a file")]
    NotFile { path: String },
    #[error("file too large ({size} bytes; viewer cap is {MAX_READ_BYTES})")]
    TooLarge { path: String, size: u64 },
    #[error("access denied")]
    AccessDenied { path: String },
    #[error("project source is unavailable: {message}")]
    ProjectSourceUnavailable { message: String },
    #[error("database failure: {message}")]
    Database { message: String },
}

impl Error {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::MissingPath | Self::ProjectSourceUnavailable { .. } | Self::Database { .. } => "",
            Self::PathMustBeAbsolute { path }
            | Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotFile { path }
            | Self::TooLarge { path, .. }
            | Self::AccessDenied { path } => path,
        }
    }

    fn from_file_system(path: String, error: FileSystemError) -> Self {
        match error.kind {
            FileSystemErrorKind::NotFound => Self::NotFound {
                path,
                message: error.message,
            },
            FileSystemErrorKind::PermissionDenied => Self::PermissionDenied {
                path,
                message: error.message,
            },
            FileSystemErrorKind::Unexpected => Self::Unexpected {
                path,
                message: error.message,
            },
        }
    }

    fn from_access(error: access::Error) -> Self {
        match error {
            access::Error::Database { message } => Self::Database { message },
            access::Error::ProjectSourceUnavailable { message } => {
                Self::ProjectSourceUnavailable { message }
            }
            access::Error::FileAccessUnavailable { message } => Self::ProjectSourceUnavailable {
                message: format!("file access capability is unavailable: {message}"),
            },
        }
    }
}

pub async fn execute(
    query: ReadFile,
    database: &impl AppDbStore,
    projects: &impl ProjectClient,
    file_system: &dyn FileSystem,
) -> Result<FileContents, Error> {
    let raw = query.path.ok_or(Error::MissingPath)?;
    let requested =
        absolute_path(&raw).ok_or_else(|| Error::PathMustBeAbsolute { path: raw.clone() })?;
    let access = access::resolve(database, projects, file_system)
        .await
        .map_err(Error::from_access)?;
    let opened = access
        .open(&requested, file_system)
        .map_err(|error| from_open_error(&raw, error))?;
    read_opened(raw, opened.handle, MAX_READ_BYTES)
}

fn read_opened(
    raw: String,
    mut opened: Box<dyn OpenedPath>,
    bytes_max: u64,
) -> Result<FileContents, Error> {
    let canonical = opened.path().to_path_buf();
    let metadata = opened.metadata();
    if !metadata.is_file {
        return Err(Error::NotFile { path: raw });
    }
    let metadata_len = metadata.len;
    if metadata_len > bytes_max {
        return Err(Error::TooLarge {
            path: raw,
            size: metadata_len,
        });
    }
    let bytes = opened
        .read_bounded(bytes_max)
        .map_err(|error| Error::from_file_system(raw.clone(), error))?;
    let bytes_read = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if bytes_read > bytes_max {
        return Err(Error::TooLarge {
            path: raw,
            size: metadata_len.max(bytes_read),
        });
    }

    Ok(FileContents {
        content_type: content_type_for(&canonical, &bytes),
        bytes,
    })
}

fn from_open_error(raw: &str, error: OpenError) -> Error {
    match error {
        OpenError::AccessDenied => Error::AccessDenied {
            path: raw.to_string(),
        },
        OpenError::FileSystem(error) => Error::from_file_system(raw.to_string(), error),
    }
}

fn content_type_for(path: &Path, bytes: &[u8]) -> String {
    match mime_guess::from_path(path).first() {
        Some(mime) => mime.to_string(),
        None if std::str::from_utf8(bytes).is_ok() => "text/plain; charset=utf-8".into(),
        None => "application/octet-stream".into(),
    }
}

#[cfg(test)]
mod tests {
    use std::{
        os::unix::fs::symlink,
        path::{Path, PathBuf},
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };

    use super::*;
    use crate::{
        files::{
            read_file,
            test_support::{ProjectClientStub, TempFileSystem, TestDatabase, project},
        },
        ports::{
            FileDirectoryEntry, FileMetadata, FileSystemRoot, FileSystemRootError, OpenedPath,
        },
    };

    struct BoundaryFileSystem {
        len: u64,
        read_called: Arc<AtomicBool>,
    }

    impl BoundaryFileSystem {
        fn new(len: u64) -> Self {
            Self {
                len,
                read_called: Arc::new(AtomicBool::new(false)),
            }
        }

        fn read_called(&self) -> bool {
            self.read_called.load(Ordering::SeqCst)
        }
    }

    impl FileSystem for BoundaryFileSystem {
        fn home_dir(&self) -> Option<PathBuf> {
            panic!("home_dir is not used by read_file boundary tests")
        }

        fn canonicalize(&self, path: &Path) -> Result<PathBuf, FileSystemError> {
            Ok(path.to_path_buf())
        }

        fn metadata(&self, _path: &Path) -> Result<FileMetadata, FileSystemError> {
            Ok(FileMetadata {
                is_dir: false,
                is_file: true,
                len: self.len,
                modified: None,
            })
        }

        fn read_dir(&self, _path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
            panic!("read_dir is not used by read_file boundary tests")
        }

        fn read(&self, _path: &Path) -> Result<Vec<u8>, FileSystemError> {
            self.read_called.store(true, Ordering::SeqCst);
            Ok(b"fixture".to_vec())
        }

        fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
            assert!(path.is_absolute(), "read_file passed a relative path");
            Ok(Box::new(BoundaryOpenedPath {
                path: path.to_path_buf(),
                metadata: FileMetadata {
                    is_dir: false,
                    is_file: true,
                    len: self.len,
                    modified: None,
                },
                bytes: b"fixture".to_vec(),
                read_called: self.read_called.clone(),
            }))
        }

        fn open_root(&self, _path: &Path) -> Result<Arc<dyn FileSystemRoot>, FileSystemRootError> {
            panic!("open_root is not used by read_file boundary tests")
        }
    }

    struct BoundaryOpenedPath {
        path: PathBuf,
        metadata: FileMetadata,
        bytes: Vec<u8>,
        read_called: Arc<AtomicBool>,
    }

    impl OpenedPath for BoundaryOpenedPath {
        fn path(&self) -> &Path {
            &self.path
        }

        fn metadata(&self) -> &FileMetadata {
            &self.metadata
        }

        fn read_dir(&self) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
            Err(FileSystemError::new(
                FileSystemErrorKind::Unexpected,
                "read_dir is not used by read_file boundary tests",
            ))
        }

        fn read(&mut self) -> Result<Vec<u8>, FileSystemError> {
            self.read_called.store(true, Ordering::SeqCst);
            Ok(self.bytes.clone())
        }

        fn read_bounded(&mut self, _bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
            self.read()
        }
    }

    #[test]
    fn file_growth_past_the_read_limit_is_rejected_after_the_bounded_read() {
        let read_called = Arc::new(AtomicBool::new(false));
        let opened = Box::new(BoundaryOpenedPath {
            path: PathBuf::from("/growing.txt"),
            metadata: FileMetadata {
                is_dir: false,
                is_file: true,
                len: 1,
                modified: None,
            },
            bytes: b"abcde".to_vec(),
            read_called: read_called.clone(),
        });

        let error = read_opened("growing.txt".into(), opened, 4).unwrap_err();

        assert_eq!(
            error,
            Error::TooLarge {
                path: "growing.txt".into(),
                size: 5,
            }
        );
        assert!(read_called.load(Ordering::SeqCst));
    }

    #[tokio::test]
    async fn restricted_read_allows_exact_root_descendants() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        std::fs::create_dir(&root).unwrap();
        let file = root.join("notes.txt");
        std::fs::write(&file, "inside").unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(file.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(contents.bytes, b"inside");
    }

    #[tokio::test]
    async fn active_profile_without_tabs_denies_reads_without_project_discovery() {
        let home = tempfile::tempdir().unwrap();
        let file = home.path().join("notes.txt");
        std::fs::write(&file, "outside").unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::unavailable("must not be called");
        let file_system = TempFileSystem::new(home.path());
        let raw = file.to_string_lossy().into_owned();

        let error = read_file::execute(
            ReadFile {
                path: Some(raw.clone()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert_eq!(error, Error::AccessDenied { path: raw });
        assert_eq!(projects.call_count(), 0);
    }

    #[tokio::test]
    async fn root_capability_failure_is_reported_as_service_unavailable() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        let file = root.join("notes.txt");
        std::fs::create_dir(&root).unwrap();
        std::fs::write(&file, "inside").unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::with_root_error(
            home.path(),
            FileSystemRootError::CapabilityUnavailable {
                message: "procfs is unavailable".into(),
            },
        );

        let error = read_file::execute(
            ReadFile {
                path: Some(file.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert!(matches!(
            error,
            Error::ProjectSourceUnavailable { message }
                if message.contains("file access capability")
                    && message.contains("procfs is unavailable")
        ));
    }

    #[tokio::test]
    async fn restricted_read_rejects_outside_and_symlink_escape_paths() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        std::fs::create_dir(&root).unwrap();
        let outside = home.path().join("outside.txt");
        let missing_outside = home.path().join("missing-outside.txt");
        std::fs::write(&outside, "outside").unwrap();
        let escape = root.join("escape.txt");
        symlink(&outside, &escape).unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::new(home.path());

        for denied in [&outside, &missing_outside, &escape] {
            let raw = denied.to_string_lossy().into_owned();
            let error = read_file::execute(
                ReadFile {
                    path: Some(raw.clone()),
                },
                &database,
                &projects,
                &file_system,
            )
            .await
            .unwrap_err();

            assert_eq!(error, Error::AccessDenied { path: raw });
        }
    }

    #[tokio::test]
    async fn restricted_read_allows_an_in_root_symlink_target() {
        let home = tempfile::tempdir().unwrap();
        let root = home.path().join("work");
        std::fs::create_dir(&root).unwrap();
        let target = root.join("notes.txt");
        std::fs::write(&target, "inside").unwrap();
        let link = root.join("notes-link");
        symlink(&target, &link).unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", false).await;
        database.seed_projects("phone", &["work"]).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(vec![project(&root, "work")]);
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(link.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(contents.bytes, b"inside");
    }

    #[tokio::test]
    async fn rejects_missing_path() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let error = read_file::execute(ReadFile { path: None }, &database, &projects, &file_system)
            .await
            .unwrap_err();

        assert_eq!(error, Error::MissingPath);
    }

    #[tokio::test]
    async fn accepts_exactly_100_mib_and_reads_the_file() {
        let database = TestDatabase::new().await;
        database.create_profile("phone", true).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::unavailable("must not be called");
        let file_system = BoundaryFileSystem::new(104_857_600);

        let contents = read_file::execute(
            ReadFile {
                path: Some("/fixture.txt".to_string()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(contents.bytes, b"fixture");
        assert!(file_system.read_called());
        assert_eq!(projects.call_count(), 0);
    }

    #[tokio::test]
    async fn rejects_the_first_byte_over_100_mib_before_reading() {
        let database = TestDatabase::new().await;
        database.create_profile("phone", true).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::unavailable("must not be called");
        let file_system = BoundaryFileSystem::new(104_857_601);

        let error = read_file::execute(
            ReadFile {
                path: Some("/fixture.txt".to_string()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert_eq!(
            error,
            Error::TooLarge {
                path: "/fixture.txt".to_string(),
                size: 104_857_601,
            }
        );
        assert!(
            error.to_string().contains("viewer cap is 104857600"),
            "got {error}"
        );
        assert!(!file_system.read_called());
        assert_eq!(projects.call_count(), 0);
    }

    #[tokio::test]
    async fn extensionless_utf8_falls_back_to_text_plain() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("Makefile");
        std::fs::write(&path, "all:\n\techo hi\n").unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", true).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(path.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(contents.content_type, "text/plain; charset=utf-8");
        assert_eq!(contents.bytes, b"all:\n\techo hi\n");
    }

    #[tokio::test]
    async fn extensionless_non_utf8_falls_back_to_octet_stream() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("blob");
        std::fs::write(&path, [0xff, 0x00]).unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", true).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(path.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(contents.content_type, "application/octet-stream");
        assert_eq!(contents.bytes, vec![0xff, 0x00]);
    }

    #[tokio::test]
    async fn extension_guess_beats_utf8_sniffing() {
        let home = tempfile::tempdir().unwrap();
        let path = home.path().join("notes.md");
        std::fs::write(&path, "# hi\n").unwrap();
        let database = TestDatabase::new().await;
        database.create_profile("phone", true).await;
        database.activate("phone").await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let contents = read_file::execute(
            ReadFile {
                path: Some(path.to_string_lossy().into_owned()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap();

        assert!(contents.content_type.starts_with("text/markdown"));
    }

    #[tokio::test]
    async fn rejects_empty_paths() {
        let home = tempfile::tempdir().unwrap();
        let database = TestDatabase::new().await;
        let projects = ProjectClientStub::with_projects(Vec::new());
        let file_system = TempFileSystem::new(home.path());

        let error = read_file::execute(
            ReadFile {
                path: Some(String::new()),
            },
            &database,
            &projects,
            &file_system,
        )
        .await
        .unwrap_err();

        assert_eq!(
            error,
            Error::PathMustBeAbsolute {
                path: String::new()
            }
        );
    }
}
