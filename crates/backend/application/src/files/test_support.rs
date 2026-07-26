use std::{
    fs::File,
    io::{self, Read},
    os::fd::{AsRawFd, RawFd},
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
};

use models::Project;
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

use crate::ports::{
    AppDbStore, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
    FileSystemRoot, FileSystemRootError, OpenedPath, ProjectClient, ProjectClientError,
};

#[derive(Clone)]
pub(super) struct TestDatabase {
    pool: SqlitePool,
}

impl TestDatabase {
    pub(super) async fn new() -> Self {
        let options = SqliteConnectOptions::new()
            .filename(":memory:")
            .create_if_missing(true)
            .foreign_keys(true);
        let pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(options)
            .await
            .expect("connect in-memory test database");

        for statement in [
            "CREATE TABLE tab_profile (
                tab_profile_id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                position INTEGER NOT NULL UNIQUE CHECK (position >= 0),
                all_files_enabled INTEGER NOT NULL DEFAULT 0 CHECK (all_files_enabled IN (0, 1))
            ) STRICT",
            "CREATE TABLE tab_profile_tab (
                tab_profile_tab_id INTEGER PRIMARY KEY,
                tab_profile_id INTEGER NOT NULL REFERENCES tab_profile (tab_profile_id) ON DELETE CASCADE,
                session_name TEXT NOT NULL,
                position INTEGER NOT NULL CHECK (position >= 0),
                UNIQUE (tab_profile_id, position),
                UNIQUE (tab_profile_id, session_name)
            ) STRICT",
            "CREATE TABLE tab_profile_state (
                tab_profile_state_id INTEGER PRIMARY KEY CHECK (tab_profile_state_id = 1),
                tab_profile_id_active INTEGER REFERENCES tab_profile (tab_profile_id) ON DELETE SET NULL
            ) STRICT",
            "INSERT INTO tab_profile_state (tab_profile_state_id, tab_profile_id_active) VALUES (1, NULL)",
        ] {
            sqlx::query(statement)
                .execute(&pool)
                .await
                .expect("create test database schema");
        }

        Self { pool }
    }

    pub(super) async fn create_profile(&self, name: &str, all_files_enabled: bool) {
        sqlx::query(
            "INSERT INTO tab_profile (name, position, all_files_enabled)
             SELECT ?1, COALESCE(MAX(position), -1) + 1, ?2 FROM tab_profile",
        )
        .bind(name)
        .bind(all_files_enabled)
        .execute(&self.pool)
        .await
        .expect("create test profile");
    }

    pub(super) async fn seed_tabs(&self, profile: &str, tabs: &[&str]) {
        let profile_id: i64 =
            sqlx::query_scalar("SELECT tab_profile_id FROM tab_profile WHERE name = ?1")
                .bind(profile)
                .fetch_one(&self.pool)
                .await
                .expect("resolve test profile");
        for (position, tab) in tabs.iter().enumerate() {
            sqlx::query(
                "INSERT INTO tab_profile_tab (tab_profile_id, session_name, position)
                 VALUES (?1, ?2, ?3)",
            )
            .bind(profile_id)
            .bind(tab)
            .bind(i64::try_from(position).expect("test tab position fits i64"))
            .execute(&self.pool)
            .await
            .expect("seed profile tab");
        }
    }

    pub(super) async fn activate(&self, profile: &str) {
        sqlx::query(
            "UPDATE tab_profile_state
             SET tab_profile_id_active = (
                 SELECT tab_profile_id FROM tab_profile WHERE name = ?1
             )
             WHERE tab_profile_state_id = 1",
        )
        .bind(profile)
        .execute(&self.pool)
        .await
        .expect("activate test profile");
    }
}

impl AppDbStore for TestDatabase {
    fn pool(&self) -> &SqlitePool {
        &self.pool
    }
}

pub(super) struct ProjectClientStub {
    projects: Result<Vec<Project>, String>,
    calls: Arc<AtomicUsize>,
}

impl ProjectClientStub {
    pub(super) fn with_projects(projects: Vec<Project>) -> Self {
        Self {
            projects: Ok(projects),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(super) fn unavailable(message: impl Into<String>) -> Self {
        Self {
            projects: Err(message.into()),
            calls: Arc::new(AtomicUsize::new(0)),
        }
    }

    pub(super) fn call_count(&self) -> usize {
        self.calls.load(Ordering::SeqCst)
    }
}

impl ProjectClient for ProjectClientStub {
    fn list_projects(&self) -> Result<Vec<Project>, ProjectClientError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        self.projects
            .clone()
            .map_err(|message| ProjectClientError::Unavailable { message })
    }
}

pub(super) struct TempFileSystem {
    home: PathBuf,
    root_error: Option<FileSystemRootError>,
}

impl TempFileSystem {
    pub(super) fn new(home: impl Into<PathBuf>) -> Self {
        Self {
            home: home.into(),
            root_error: None,
        }
    }

    pub(super) fn with_root_error(home: impl Into<PathBuf>, error: FileSystemRootError) -> Self {
        Self {
            home: home.into(),
            root_error: Some(error),
        }
    }
}

impl FileSystem for TempFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }

    fn canonicalize(&self, path: &Path) -> Result<PathBuf, FileSystemError> {
        path.canonicalize()
            .map_err(|error| file_system_error(&error))
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| file_system_error(&error))
    }

    fn read_dir(&self, path: &Path) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        TempOpenedPath::open(path)?.read_dir()
    }

    fn read(&self, path: &Path) -> Result<Vec<u8>, FileSystemError> {
        std::fs::read(path).map_err(|error| file_system_error(&error))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        TempOpenedPath::open(path).map(|opened| Box::new(opened) as Box<dyn OpenedPath>)
    }

    fn open_root(&self, path: &Path) -> Result<Arc<dyn FileSystemRoot>, FileSystemRootError> {
        if let Some(error) = &self.root_error {
            return Err(error.clone());
        }
        let path = path
            .canonicalize()
            .map_err(|error| FileSystemRootError::Unusable(file_system_error(&error)))?;
        if !path
            .metadata()
            .map_err(|error| FileSystemRootError::Unusable(file_system_error(&error)))?
            .is_dir()
        {
            return Err(FileSystemRootError::Unusable(FileSystemError::new(
                FileSystemErrorKind::Unexpected,
                "test root is not a directory",
            )));
        }
        Ok(Arc::new(TempFileRoot { path }))
    }
}

struct TempFileRoot {
    path: PathBuf,
}

impl FileSystemRoot for TempFileRoot {
    fn path(&self) -> &Path {
        &self.path
    }

    fn open(&self, relative_path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        TempOpenedPath::open(&self.path.join(relative_path))
            .map(|opened| Box::new(opened) as Box<dyn OpenedPath>)
    }
}

struct TempOpenedPath {
    file: File,
    path: PathBuf,
    metadata: FileMetadata,
}

impl TempOpenedPath {
    fn open(path: &Path) -> Result<Self, FileSystemError> {
        let file = File::open(path).map_err(|error| file_system_error(&error))?;
        let metadata = file
            .metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| file_system_error(&error))?;
        let path = descriptor_path(file.as_raw_fd())?;
        Ok(Self {
            file,
            path,
            metadata,
        })
    }
}

impl OpenedPath for TempOpenedPath {
    fn path(&self) -> &Path {
        &self.path
    }

    fn metadata(&self) -> &FileMetadata {
        &self.metadata
    }

    fn read_dir(&self) -> Result<Vec<FileDirectoryEntry>, FileSystemError> {
        let entries = std::fs::read_dir(&self.path).map_err(|error| file_system_error(&error))?;
        Ok(entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let file_type = entry.file_type().ok()?;
                let metadata = std::fs::metadata(entry.path())
                    .ok()
                    .map(|metadata| file_metadata(&metadata));
                Some(FileDirectoryEntry {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    is_symlink: file_type.is_symlink(),
                    metadata,
                })
            })
            .collect())
    }

    fn read(&mut self) -> Result<Vec<u8>, FileSystemError> {
        let mut bytes = Vec::new();
        self.file
            .read_to_end(&mut bytes)
            .map_err(|error| file_system_error(&error))?;
        Ok(bytes)
    }

    fn read_bounded(&mut self, bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
        let mut bytes = Vec::new();
        (&mut self.file)
            .take(bytes_max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| file_system_error(&error))?;
        Ok(bytes)
    }
}

pub(super) fn project(path: impl Into<PathBuf>, session_name: &str) -> Project {
    Project::try_new(path.into(), session_name).expect("valid test project")
}

fn file_system_error(error: &io::Error) -> FileSystemError {
    let kind = match error.kind() {
        io::ErrorKind::NotFound => FileSystemErrorKind::NotFound,
        io::ErrorKind::PermissionDenied => FileSystemErrorKind::PermissionDenied,
        _ => FileSystemErrorKind::Unexpected,
    };
    FileSystemError::new(kind, error.to_string())
}

fn file_metadata(metadata: &std::fs::Metadata) -> FileMetadata {
    FileMetadata {
        is_dir: metadata.is_dir(),
        is_file: metadata.is_file(),
        len: metadata.len(),
        modified: metadata.modified().ok(),
    }
}

fn descriptor_path(descriptor: RawFd) -> Result<PathBuf, FileSystemError> {
    std::fs::read_link(format!("/proc/self/fd/{descriptor}"))
        .map_err(|error| file_system_error(&error))
}
