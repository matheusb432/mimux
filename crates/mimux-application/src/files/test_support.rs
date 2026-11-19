use std::{
    fs::File,
    io::{self, Read},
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
    BoundedFileDirectoryEntries, FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError,
    FileSystemErrorKind, FileSystemProbe, OpenedPath,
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
            .unwrap();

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
                file_ignore_mode TEXT NOT NULL DEFAULT 'gitignore',
                paused_at TEXT,
                unmanaged_at TEXT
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
            sqlx::query(statement).execute(&pool).await.unwrap();
        }

        Self { pool }
    }

    pub(super) fn pool(&self) -> &SqlitePool {
        &self.pool
    }

    pub(super) async fn profile_id(&self, name: &str) -> mimux_models::ProfileId {
        let profile_id = sqlx::query_scalar("SELECT profile_id FROM profile WHERE name = ?1")
            .bind(name)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        mimux_models::ProfileId::try_new(profile_id).unwrap()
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
        .unwrap();
    }

    pub(super) async fn seed_projects(&self, profile: &str, projects: &[&str]) {
        let profile_id: i64 = sqlx::query_scalar("SELECT profile_id FROM profile WHERE name = ?1")
            .bind(profile)
            .fetch_one(&self.pool)
            .await
            .unwrap();
        for (position, project) in projects.iter().enumerate() {
            let project_id = ProjectId::try_new((*project).to_owned()).unwrap();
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
            .unwrap();
            sqlx::query(
                "INSERT INTO profile_project (profile_id, project_id, position)
                 VALUES (?1, ?2, ?3)",
            )
            .bind(profile_id)
            .bind(project_id.to_string())
            .bind(i64::try_from(position).unwrap())
            .execute(&self.pool)
            .await
            .unwrap();
        }
    }

    pub(super) async fn store_projects(&self, projects: &[Project]) {
        for project in projects {
            sqlx::query(
                "INSERT INTO project (
                    project_id, display_name, directory, mux_session_name, color, file_ignore_mode
                 )
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                 ON CONFLICT (project_id) DO UPDATE SET
                    display_name = excluded.display_name,
                    directory = excluded.directory,
                    mux_session_name = excluded.mux_session_name,
                    color = excluded.color,
                    file_ignore_mode = excluded.file_ignore_mode,
                    paused_at = NULL",
            )
            .bind(project.id().as_ref())
            .bind(project.display_name().as_ref())
            .bind(project.path().to_string())
            .bind(project.mux_session_name().as_ref())
            .bind(project.configured_color().map(|color| color.to_string()))
            .bind(project.file_ignore_mode().as_str())
            .execute(&self.pool)
            .await
            .unwrap();
        }
    }

    pub(super) async fn pause_project(&self, project_id: &str) {
        sqlx::query("UPDATE project SET paused_at = 'paused' WHERE project_id = ?1")
            .bind(ProjectId::try_new(project_id.to_owned()).unwrap().as_ref())
            .execute(&self.pool)
            .await
            .unwrap();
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

impl FileSystemProbe for TempFileSystem {
    fn home_dir(&self) -> Option<PathBuf> {
        Some(self.home.clone())
    }

    fn metadata(&self, path: &Path) -> Result<FileMetadata, FileSystemError> {
        path.metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| file_system_error(&error))
    }
}

impl FileSystem for TempFileSystem {
    fn open(&self, path: &Path) -> Result<Box<dyn OpenedPath>, FileSystemError> {
        TempOpenedPath::open(path).map(|opened| Box::new(opened) as Box<dyn OpenedPath>)
    }
}

struct TempOpenedPath {
    file: Option<File>,
    path: PathBuf,
    metadata: FileMetadata,
}

impl TempOpenedPath {
    fn open(path: &Path) -> Result<Self, FileSystemError> {
        let path = path
            .canonicalize()
            .map_err(|error| file_system_error(&error))?;
        let metadata = path
            .metadata()
            .map(|metadata| file_metadata(&metadata))
            .map_err(|error| file_system_error(&error))?;
        let file = if metadata.is_file {
            Some(File::open(&path).map_err(|error| file_system_error(&error))?)
        } else {
            None
        };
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

    fn read_dir_bounded(
        &self,
        entries_max: usize,
    ) -> Result<BoundedFileDirectoryEntries, FileSystemError> {
        let entries = std::fs::read_dir(&self.path).map_err(|error| file_system_error(&error))?;
        let mut entries = entries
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
            .collect::<Vec<_>>();
        let has_more = entries.len() > entries_max;
        entries.truncate(entries_max);
        Ok(BoundedFileDirectoryEntries { entries, has_more })
    }

    fn read_bounded(&mut self, bytes_max: u64) -> Result<Vec<u8>, FileSystemError> {
        let mut bytes = Vec::new();
        self.file
            .as_mut()
            .ok_or_else(not_a_file)?
            .take(bytes_max.saturating_add(1))
            .read_to_end(&mut bytes)
            .map_err(|error| file_system_error(&error))?;
        Ok(bytes)
    }
}

pub(super) fn project(path: impl Into<PathBuf>, id: &str) -> Project {
    Project::new(
        ProjectId::try_new(id.to_owned()).unwrap(),
        ProjectName::try_new(id.to_ascii_lowercase()).unwrap(),
        ProjectMuxSessionName::try_new(id.to_ascii_lowercase()).unwrap(),
        mimux_models::ProjectPath::try_new(path.into()).unwrap(),
        Some(ProjectColor::default()),
        mimux_models::ProjectStatus::Active,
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

fn not_a_file() -> FileSystemError {
    FileSystemError::new(
        FileSystemErrorKind::Unexpected,
        "opened path is not a regular file",
    )
}
