use std::{
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
use mimux_models::{ProjectFileIgnoreMode, ProjectId, ProjectPath};

use super::absolute_path;
use crate::ports::{
    FileDirectoryEntry, FileMetadata, FileSystem, FileSystemError, FileSystemErrorKind,
    ProjectFileVisibility,
};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AbsoluteDirectoryPath(PathBuf);

impl AbsoluteDirectoryPath {
    pub fn try_new(path: impl Into<String>) -> Result<Self, AbsoluteDirectoryPathError> {
        let raw = path.into();
        absolute_path(&raw)
            .map(Self)
            .ok_or(AbsoluteDirectoryPathError { path: raw })
    }

    #[must_use]
    pub fn as_path(&self) -> &Path {
        &self.0
    }
}

#[derive(Clone, Debug, thiserror::Error, Eq, PartialEq)]
#[error("directory path must be absolute: {path}")]
pub struct AbsoluteDirectoryPathError {
    pub path: String,
}

#[derive(Debug)]
pub enum ListDirectory {
    Home,
    AbsolutePath(AbsoluteDirectoryPath),
    Project {
        project_id: ProjectId,
        path: AbsoluteDirectoryPath,
    },
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum DirectoryEntryKind {
    Directory,
    File,
    SymlinkDirectory,
    SymlinkFile,
    Other,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: DirectoryEntryKind,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryListing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub entries: Vec<DirectoryEntry>,
}

#[derive(Debug, thiserror::Error)]
pub enum ListDirectoryError {
    #[error("no home directory")]
    NoHomeDirectory,
    #[error("{message}")]
    NotFound { path: String, message: String },
    #[error("{message}")]
    PermissionDenied { path: String, message: String },
    #[error("{message}")]
    Unexpected { path: String, message: String },
    #[error("not a directory")]
    NotDirectory { path: String },
    #[error("project not found: {project_id}")]
    ProjectNotFound { project_id: ProjectId },
}

impl ListDirectoryError {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::NoHomeDirectory | Self::ProjectNotFound { .. } => "",
            Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotDirectory { path } => path,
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
}

#[cqrsy::query]
pub async fn execute(
    query: ListDirectory,
    file_system: &dyn FileSystem,
    project_file_visibility: &dyn ProjectFileVisibility,
    database: &sqlx::SqlitePool,
) -> Result<DirectoryListing, ListDirectoryError> {
    let (requested, project) = requested_directory(query, file_system, database).await?;
    let raw = requested.to_string_lossy().into_owned();
    let opened = file_system
        .open(&requested)
        .map_err(|error| ListDirectoryError::from_file_system(raw.clone(), error))?;
    let canonical = opened.path().to_path_buf();
    if !opened.metadata().is_dir {
        return Err(ListDirectoryError::NotDirectory { path: raw });
    }

    let mut raw_entries = opened
        .read_dir()
        .map_err(|error| ListDirectoryError::from_file_system(raw, error))?;
    if let Some(project) = project {
        raw_entries = project_file_visibility.visible_entries(
            &project.project_id,
            project.configured_root.as_path(),
            &canonical,
            project.mode,
            raw_entries,
        );
    }
    let mut entries = raw_entries
        .into_iter()
        .map(directory_entry)
        .collect::<Vec<_>>();
    sort_entries(&mut entries);

    Ok(DirectoryListing {
        parent: canonical.parent().map(PathBuf::from),
        path: canonical,
        entries,
    })
}

struct ProjectDirectorySettings {
    project_id: ProjectId,
    configured_root: ProjectPath,
    mode: ProjectFileIgnoreMode,
}

async fn requested_directory(
    query: ListDirectory,
    file_system: &dyn FileSystem,
    database: &sqlx::SqlitePool,
) -> Result<(PathBuf, Option<ProjectDirectorySettings>), ListDirectoryError> {
    match query {
        ListDirectory::Home => Ok((
            file_system
                .home_dir()
                .ok_or(ListDirectoryError::NoHomeDirectory)?,
            None,
        )),
        ListDirectory::AbsolutePath(path) => Ok((path.0, None)),
        ListDirectory::Project { project_id, path } => {
            let row = sqlx::query!(
                r#"
                SELECT
                    directory AS "directory!",
                    file_ignore_mode AS "file_ignore_mode!"
                FROM project
                WHERE project_id = ?1
                "#,
                project_id.as_ref(),
            )
            .fetch_optional(database)
            .await
            .context("reading project file settings")
            .map_err(|error| ListDirectoryError::Unexpected {
                path: path.0.to_string_lossy().into_owned(),
                message: error.to_string(),
            })?
            .ok_or_else(|| ListDirectoryError::ProjectNotFound {
                project_id: project_id.clone(),
            })?;
            let configured_root = ProjectPath::try_new(row.directory).map_err(|error| {
                ListDirectoryError::Unexpected {
                    path: path.0.to_string_lossy().into_owned(),
                    message: error.to_string(),
                }
            })?;
            let mode = ProjectFileIgnoreMode::try_from(row.file_ignore_mode.as_str()).map_err(
                |error| ListDirectoryError::Unexpected {
                    path: path.0.to_string_lossy().into_owned(),
                    message: error.to_string(),
                },
            )?;
            Ok((
                path.0,
                Some(ProjectDirectorySettings {
                    project_id,
                    configured_root,
                    mode,
                }),
            ))
        }
    }
}

fn directory_entry(entry: FileDirectoryEntry) -> DirectoryEntry {
    let kind = entry_kind(entry.is_symlink, entry.metadata.as_ref());
    let size = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.is_file.then_some(metadata.len));
    let modified = entry
        .metadata
        .as_ref()
        .and_then(|metadata| metadata.modified)
        .and_then(unix_seconds);

    DirectoryEntry {
        name: entry.name,
        kind,
        size,
        modified,
    }
}

fn entry_kind(is_symlink: bool, metadata: Option<&FileMetadata>) -> DirectoryEntryKind {
    let is_directory = metadata.is_some_and(|metadata| metadata.is_dir);
    let is_file = metadata.is_some_and(|metadata| metadata.is_file);
    match (is_symlink, is_directory, is_file) {
        (false, true, _) => DirectoryEntryKind::Directory,
        (false, _, true) => DirectoryEntryKind::File,
        (true, true, _) => DirectoryEntryKind::SymlinkDirectory,
        (true, _, true) => DirectoryEntryKind::SymlinkFile,
        _ => DirectoryEntryKind::Other,
    }
}

fn sort_entries(entries: &mut [DirectoryEntry]) {
    entries.sort_by_cached_key(|entry| {
        let is_directory = matches!(
            entry.kind,
            DirectoryEntryKind::Directory | DirectoryEntryKind::SymlinkDirectory
        );
        (!is_directory, entry.name.to_lowercase())
    });
}

fn unix_seconds(time: SystemTime) -> Option<u64> {
    time.duration_since(UNIX_EPOCH)
        .ok()
        .map(|duration| duration.as_secs())
}

#[cfg(test)]
mod tests {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    use std::time::{Duration, UNIX_EPOCH};

    use mimux_models::{Project, ProjectMuxSessionName, ProjectName, ProjectStatus};

    use super::*;
    use crate::{
        files::{
            list_directory,
            test_support::{TempFileSystem, TestDatabase},
        },
        ports::ProjectFileVisibility,
    };

    struct PassThroughVisibility;

    impl ProjectFileVisibility for PassThroughVisibility {
        fn visible_entries(
            &self,
            _project_id: &ProjectId,
            _configured_root: &Path,
            _directory: &Path,
            _mode: ProjectFileIgnoreMode,
            entries: Vec<FileDirectoryEntry>,
        ) -> Vec<FileDirectoryEntry> {
            entries
        }
    }

    async fn list(
        query: ListDirectory,
        file_system: &dyn FileSystem,
    ) -> Result<DirectoryListing, ListDirectoryError> {
        let database = TestDatabase::new().await;
        list_directory::execute(query, file_system, &PassThroughVisibility, database.pool()).await
    }

    #[tokio::test]
    async fn lists_home_and_sorts_directories_before_files() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("zeta")).unwrap();
        std::fs::create_dir(home.path().join("alpha")).unwrap();
        std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
        std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let listing = list(ListDirectory::Home, &file_system).await.unwrap();

        assert_eq!(listing.path, home.path().canonicalize().unwrap());
        assert_eq!(
            listing.parent,
            home.path()
                .canonicalize()
                .unwrap()
                .parent()
                .map(PathBuf::from)
        );
        assert_eq!(
            listing
                .entries
                .iter()
                .map(|entry| entry.name.as_str())
                .collect::<Vec<_>>(),
            ["alpha", "zeta", "Apple.txt", "beta.md"]
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn canonicalizes_an_absolute_symlink_path() {
        let home = tempfile::tempdir().unwrap();
        let directory = home.path().join("directory");
        std::fs::create_dir(&directory).unwrap();
        let link = home.path().join("link");
        symlink(&directory, &link).unwrap();
        let file_system = TempFileSystem::new(home.path());

        let listing = list(
            ListDirectory::AbsolutePath(
                AbsoluteDirectoryPath::try_new(link.to_string_lossy()).unwrap(),
            ),
            &file_system,
        )
        .await
        .unwrap();

        assert_eq!(listing.path, directory.canonicalize().unwrap());
        assert_eq!(
            listing.parent,
            directory
                .canonicalize()
                .unwrap()
                .parent()
                .map(PathBuf::from)
        );
    }

    struct IgnoreNamedEntry;

    impl ProjectFileVisibility for IgnoreNamedEntry {
        fn visible_entries(
            &self,
            project_id: &ProjectId,
            configured_root: &Path,
            directory: &Path,
            mode: ProjectFileIgnoreMode,
            entries: Vec<FileDirectoryEntry>,
        ) -> Vec<FileDirectoryEntry> {
            assert_eq!(project_id.as_ref(), "MUX");
            assert_eq!(configured_root, directory);
            assert_eq!(mode, ProjectFileIgnoreMode::GitIgnore);
            entries
                .into_iter()
                .filter(|entry| entry.name != "ignored")
                .collect()
        }
    }

    #[tokio::test]
    async fn project_listing_uses_its_persisted_file_visibility_setting() {
        let project_root = tempfile::tempdir().unwrap();
        std::fs::write(project_root.path().join("ignored"), "fixture\n").unwrap();
        std::fs::write(project_root.path().join("visible"), "fixture\n").unwrap();
        let file_system = TempFileSystem::new(project_root.path());
        let database = TestDatabase::new().await;
        let project = Project::new(
            ProjectId::try_new("MUX").unwrap(),
            ProjectName::try_new("Mimux").unwrap(),
            ProjectMuxSessionName::try_new("mimux").unwrap(),
            ProjectPath::try_new(project_root.path()).unwrap(),
            None,
            ProjectStatus::Enabled,
        );
        database.store_projects(&[project]).await;

        let listing = list_directory::execute(
            ListDirectory::Project {
                project_id: ProjectId::try_new("MUX").unwrap(),
                path: AbsoluteDirectoryPath::try_new(project_root.path().to_string_lossy())
                    .unwrap(),
            },
            &file_system,
            &IgnoreNamedEntry,
            database.pool(),
        )
        .await
        .unwrap();

        assert_eq!(
            listing
                .entries
                .into_iter()
                .map(|entry| entry.name)
                .collect::<Vec<_>>(),
            ["visible"]
        );
    }

    #[test]
    fn absolute_directory_path_rejects_relative_and_empty_values() {
        for path in ["alpha", ""] {
            assert_eq!(
                AbsoluteDirectoryPath::try_new(path),
                Err(AbsoluteDirectoryPathError {
                    path: path.to_string(),
                })
            );
        }
    }

    #[test]
    fn classifies_directory_rows_from_adapter_metadata() {
        let entry = FileDirectoryEntry {
            name: "link".into(),
            is_symlink: true,
            metadata: Some(FileMetadata {
                is_dir: true,
                is_file: false,
                len: 0,
                modified: Some(UNIX_EPOCH + Duration::from_secs(12)),
            }),
        };

        assert_eq!(
            directory_entry(entry),
            DirectoryEntry {
                name: "link".into(),
                kind: DirectoryEntryKind::SymlinkDirectory,
                size: None,
                modified: Some(12),
            }
        );
    }

    #[test]
    fn classifies_broken_symlinks_as_other() {
        assert_eq!(
            directory_entry(FileDirectoryEntry {
                name: "dangling".into(),
                is_symlink: true,
                metadata: None,
            }),
            DirectoryEntry {
                name: "dangling".into(),
                kind: DirectoryEntryKind::Other,
                size: None,
                modified: None,
            }
        );
    }
}
