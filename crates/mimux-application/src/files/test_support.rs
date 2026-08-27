use std::{
    fs::File,
    io::{self, Read},
    os::fd::{AsRawFd, RawFd},
    path::{Path, PathBuf},
};

use mimux_models::{
    ProfileFileFilter, Project, ProjectColor, ProjectId, ProjectMuxSessionName, ProjectName,
};
use sqlx::{
    SqlitePool,
    sqlite::{SqliteConnectOptions, SqlitePoolOptions},
};

use crate::ports::{
    AppDbStore, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
    OpenedPath,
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
            "CREATE TABLE profile (
                profile_id INTEGER PRIMARY KEY,
                name TEXT NOT NULL UNIQUE,
                position INTEGER NOT NULL UNIQUE CHECK (position >= 0),
                file_filter TEXT NOT NULL DEFAULT 'profile_projects'
                    CHECK (file_filter IN ('profile_projects', 'all_files'))
            ) STRICT",
            "CREATE TABLE project (
                project_id TEXT PRIMARY KEY,
                display_name TEXT NOT NULL UNIQUE,
                directory TEXT NOT NULL UNIQUE,
                mux_session_name TEXT NOT NULL UNIQUE,
                color TEXT,
                appearance_icon TEXT NOT NULL DEFAULT 'folder-git-2',
                appearance_color_override TEXT,
                disabled_at TEXT
            ) STRICT",
            "CREATE TABLE profile_project (
                profile_project_id INTEGER PRIMARY KEY,
                profile_id INTEGER NOT NULL REFERENCES profile (profile_id) ON DELETE CASCADE,
                project_id TEXT NOT NULL REFERENCES project (project_id) ON DELETE CASCADE,
                position INTEGER CHECK (position IS NULL OR position >= 0),
                UNIQUE (profile_id, position),
                UNIQUE (profile_id, project_id)
            ) STRICT",
            "CREATE TABLE profile_state (
                profile_state_id INTEGER PRIMARY KEY CHECK (profile_state_id = 1),
                active_profile_id INTEGER REFERENCES profile (profile_id) ON DELETE SET NULL
            ) STRICT",
            "INSERT INTO profile_state (profile_state_id, active_profile_id) VALUES (1, NULL)",
        ] {
            sqlx::query(statement)
                .execute(&pool)
                .await
                .expect("create test database schema");
        }

        Self { pool }
    }

    pub(super) async fn create_profile(&self, name: &str, file_filter: ProfileFileFilter) {
        sqlx::query(
            "INSERT INTO profile (name, position, file_filter)
             SELECT ?1, COALESCE(MAX(position), -1) + 1, ?2 FROM profile",
        )
        .bind(name)
        .bind(file_filter.as_str())
        .execute(&self.pool)
        .await
        .expect("create test profile");
    }

    pub(super) async fn seed_projects(&self, profile: &str, projects: &[&str]) {
        let profile_id: i64 = sqlx::query_scalar("SELECT profile_id FROM profile WHERE name = ?1")
            .bind(profile)
            .fetch_one(&self.pool)
            .await
            .expect("resolve test profile");
        for (position, project) in projects.iter().enumerate() {
            let project_id = ProjectId::try_new(*project).expect("valid test project ID");
            sqlx::query(
                "INSERT INTO project (
                    project_id, display_name, directory, mux_session_name
                 )
                 VALUES (?1, ?2, ?3, ?2)
                 ON CONFLICT (project_id) DO NOTHING",
            )
            .bind(project_id.to_string())
            .bind(project_id.to_string().to_ascii_lowercase())
            .bind(format!(
                "/projects/{}",
                project_id.to_string().to_ascii_lowercase()
            ))
            .execute(&self.pool)
            .await
            .expect("seed project");
            sqlx::query(
                "INSERT INTO profile_project (profile_id, project_id, position)
                 VALUES (?1, ?2, ?3)",
            )
            .bind(profile_id)
            .bind(project_id.to_string())
            .bind(i64::try_from(position).expect("test project position fits i64"))
            .execute(&self.pool)
            .await
            .expect("seed profile project");
        }
    }

    pub(super) async fn store_projects(&self, projects: &[Project]) {
        for project in projects {
            sqlx::query(
                "INSERT INTO project (
                    project_id, display_name, directory, mux_session_name, color
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT (project_id) DO UPDATE SET
                    display_name = excluded.display_name,
                    directory = excluded.directory,
                    mux_session_name = excluded.mux_session_name,
                    color = excluded.color,
                    disabled_at = NULL",
            )
            .bind(project.id().as_ref())
            .bind(project.display_name().as_ref())
            .bind(project.path().to_string())
            .bind(project.mux_session_name().as_ref())
            .bind(project.configured_color().map(|color| color.to_string()))
            .execute(&self.pool)
            .await
            .expect("store test project");
        }
    }

    pub(super) async fn disable_project(&self, project_id: &str) {
        sqlx::query("UPDATE project SET disabled_at = 'disabled' WHERE project_id = ?1")
            .bind(
                ProjectId::try_new(project_id)
                    .expect("valid test project ID")
                    .as_ref(),
            )
            .execute(&self.pool)
            .await
            .expect("disable test project");
    }

    pub(super) async fn activate(&self, profile: &str) {
        sqlx::query(
            "UPDATE profile_state
             SET active_profile_id = (
                 SELECT profile_id FROM profile WHERE name = ?1
             )
             WHERE profile_state_id = 1",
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

pub(super) struct TempFileSystem {
    home: PathBuf,
}

impl TempFileSystem {
    pub(super) fn new(home: impl Into<PathBuf>) -> Self {
        Self { home: home.into() }
    }
}

impl FileSystem for TempFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| file_system_error(&error))
    }

    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        TempOpenedPath::open(path).map(|opened| Box::new(opened) as Box<dyn OpenedPath>)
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

pub(super) fn project(path: impl Into<PathBuf>, id: &str) -> Project {
    Project::new(
        ProjectId::try_new(id).expect("valid test project ID"),
        ProjectName::try_new(id.to_ascii_lowercase()).expect("valid test project name"),
        ProjectMuxSessionName::try_new(id.to_ascii_lowercase())
            .expect("valid test project mux session name"),
        mimux_models::ProjectPath::try_new(path).expect("valid test project path"),
        Some(ProjectColor::default()),
        mimux_models::ProjectStatus::Enabled,
    )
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
