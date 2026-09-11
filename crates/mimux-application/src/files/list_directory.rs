use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::Context as _;
use mimux_models::{ProjectFileIgnoreMode, ProjectId, ProjectPath};

use super::{FileEntryKind, absolute_path};
use crate::{
    ports::{
        FileDirectoryEntry, FileSystem, FileSystemError, FileSystemErrorKind, ProjectFileVisibility,
    },
    projects::get_project,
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
pub enum DirectoryTarget {
    Home,
    AbsolutePath(AbsoluteDirectoryPath),
    Project {
        project_id: ProjectId,
        path: AbsoluteDirectoryPath,
    },
    ProjectUploads {
        project_id: ProjectId,
        path: AbsoluteDirectoryPath,
    },
}

pub const DIRECTORY_PAGE_SIZE_DEFAULT: usize = 200;
pub const DIRECTORY_PAGE_SIZE_MAX: usize = 500;
const DIRECTORY_ENTRIES_MAX: usize = 100_000;

#[derive(Debug)]
pub struct ListDirectory {
    pub target: DirectoryTarget,
    pub page: DirectoryPage,
}

#[derive(Debug)]
pub struct DirectoryPage {
    size: usize,
    cursor: Option<DirectoryCursor>,
}

#[derive(Debug)]
struct DirectoryCursor {
    context: String,
    after: DirectoryEntryKey,
}

impl DirectoryCursor {
    fn decode(token: &str) -> Result<Self, DirectoryPageError> {
        if token.len() > 16_384 {
            return Err(DirectoryPageError);
        }
        let (context, is_directory, name): (String, bool, String) =
            serde_json::from_str(token).map_err(|_| DirectoryPageError)?;
        if name.is_empty() || name.contains(['/', '\0']) || matches!(name.as_str(), "." | "..") {
            return Err(DirectoryPageError);
        }
        Ok(Self {
            context,
            after: DirectoryEntryKey::new(is_directory, &name),
        })
    }

    fn encode(&self) -> Result<String, serde_json::Error> {
        // Preserve the continuation token's existing JSON tuple shape.
        serde_json::to_string(&(
            &self.context,
            self.after.directory_first.0,
            &self.after.name,
        ))
    }
}

#[derive(Debug, Eq, Ord, PartialEq, PartialOrd)]
struct DirectoryEntryKey {
    directory_first: Reverse<bool>,
    name_lowercase: String,
    name: String,
}

impl DirectoryEntryKey {
    fn new(is_directory: bool, name: &str) -> Self {
        Self {
            directory_first: Reverse(is_directory),
            name_lowercase: name.to_lowercase(),
            name: name.to_owned(),
        }
    }
}

impl Default for DirectoryPage {
    fn default() -> Self {
        Self {
            size: DIRECTORY_PAGE_SIZE_DEFAULT,
            cursor: None,
        }
    }
}

impl DirectoryPage {
    pub fn try_new(size: u32, token: Option<&str>) -> Result<Self, DirectoryPageError> {
        let size = if size == 0 {
            DIRECTORY_PAGE_SIZE_DEFAULT
        } else {
            usize::try_from(size).map_err(|_| DirectoryPageError)?
        };
        if size > DIRECTORY_PAGE_SIZE_MAX {
            return Err(DirectoryPageError);
        }
        let cursor = token.map(DirectoryCursor::decode).transpose()?;
        Ok(Self { size, cursor })
    }
}

#[derive(Debug, thiserror::Error)]
#[error("invalid directory page size or continuation token")]
pub struct DirectoryPageError;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: FileEntryKind,
    pub size: Option<u64>,
    pub modified: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct DirectoryListing {
    pub path: PathBuf,
    pub parent: Option<PathBuf>,
    pub entries: Vec<DirectoryEntry>,
    pub next_page_token: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum ListDirectoryError {
    #[error("directory continuation token does not match this listing")]
    InvalidPageToken,
    #[error("directory exceeds the listing entry limit")]
    EntryLimit { path: String },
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
    #[error("path is outside the project upload directory: {path}")]
    OutsideUploadDirectory { path: String },
}

impl ListDirectoryError {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::NoHomeDirectory | Self::ProjectNotFound { .. } | Self::InvalidPageToken => "",
            Self::NotFound { path, .. }
            | Self::PermissionDenied { path, .. }
            | Self::Unexpected { path, .. }
            | Self::NotDirectory { path }
            | Self::EntryLimit { path }
            | Self::OutsideUploadDirectory { path } => path,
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
    let (requested, project) = requested_directory(query.target, file_system, database).await?;
    let uploads = project.as_ref().is_some_and(|settings| settings.uploads);
    let raw = requested.to_string_lossy().into_owned();
    let opened = match file_system.open(&requested) {
        Ok(opened) => opened,
        Err(error)
            if error.kind == FileSystemErrorKind::NotFound
                && project.as_ref().is_some_and(|settings| {
                    settings.uploads && settings.configured_root.as_ref() == requested
                }) =>
        {
            return Ok(DirectoryListing {
                path: requested.clone(),
                parent: requested.parent().map(PathBuf::from),
                entries: Vec::new(),
                next_page_token: None,
            });
        }
        Err(error) => return Err(ListDirectoryError::from_file_system(raw.clone(), error)),
    };
    let canonical = opened.path().to_path_buf();
    if !opened.metadata().is_dir {
        return Err(ListDirectoryError::NotDirectory { path: raw });
    }

    if let Some(settings) = project.as_ref().filter(|settings| settings.uploads) {
        let root = file_system
            .open(settings.configured_root.as_ref())
            .map_err(|error| ListDirectoryError::from_file_system(raw.clone(), error))?;
        if !canonical.starts_with(root.path()) {
            return Err(ListDirectoryError::OutsideUploadDirectory { path: raw });
        }
    }
    let context = cursor_context(&canonical, project.as_ref())?;
    if query
        .page
        .cursor
        .as_ref()
        .is_some_and(|cursor| cursor.context != context)
    {
        return Err(ListDirectoryError::InvalidPageToken);
    }
    let bounded = opened
        .read_dir_bounded(DIRECTORY_ENTRIES_MAX)
        .map_err(|error| ListDirectoryError::from_file_system(raw.clone(), error))?;
    if bounded.has_more {
        return Err(ListDirectoryError::EntryLimit { path: raw });
    }
    let mut raw_entries = bounded.entries;
    if let Some(project) = project.filter(|project| !project.uploads) {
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
    if let Some(cursor) = query.page.cursor {
        entries.retain(|entry| entry_key(entry) > cursor.after);
    }
    let has_more = entries.len() > query.page.size;
    entries.truncate(query.page.size);
    let next_page_token = if has_more {
        entries
            .last()
            .map(|entry| {
                DirectoryCursor {
                    context,
                    after: entry_key(entry),
                }
                .encode()
            })
            .transpose()
            .map_err(|error| ListDirectoryError::Unexpected {
                path: raw,
                message: error.to_string(),
            })?
    } else {
        None
    };

    let path = if uploads { requested } else { canonical };
    Ok(DirectoryListing {
        parent: path.parent().map(PathBuf::from),
        path,
        entries,
        next_page_token,
    })
}

struct ProjectDirectorySettings {
    project_id: ProjectId,
    configured_root: ProjectPath,
    mode: ProjectFileIgnoreMode,
    uploads: bool,
}

fn cursor_context(
    canonical: &std::path::Path,
    project: Option<&ProjectDirectorySettings>,
) -> Result<String, ListDirectoryError> {
    serde_json::to_string(&(
        canonical,
        project.map(|project| {
            (
                project.project_id.as_ref(),
                project.configured_root.as_path(),
                project.mode.as_str(),
                project.uploads,
            )
        }),
    ))
    .map_err(|error| ListDirectoryError::Unexpected {
        path: canonical.to_string_lossy().into_owned(),
        message: error.to_string(),
    })
}

async fn requested_directory(
    query: DirectoryTarget,
    file_system: &dyn FileSystem,
    database: &sqlx::SqlitePool,
) -> Result<(PathBuf, Option<ProjectDirectorySettings>), ListDirectoryError> {
    match query {
        DirectoryTarget::Home => Ok((
            file_system
                .home_dir()
                .ok_or(ListDirectoryError::NoHomeDirectory)?,
            None,
        )),
        DirectoryTarget::AbsolutePath(path) => Ok((path.0, None)),
        DirectoryTarget::ProjectUploads { project_id, path } => {
            requested_upload_directory(project_id, path, database).await
        }
        DirectoryTarget::Project { project_id, path } => {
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
                    uploads: false,
                }),
            ))
        }
    }
}

async fn requested_upload_directory(
    project_id: ProjectId,
    path: AbsoluteDirectoryPath,
    database: &sqlx::SqlitePool,
) -> Result<(PathBuf, Option<ProjectDirectorySettings>), ListDirectoryError> {
    let raw = path.0.to_string_lossy().into_owned();
    let mut connection =
        database
            .acquire()
            .await
            .map_err(|error| ListDirectoryError::Unexpected {
                path: raw.clone(),
                message: error.to_string(),
            })?;
    let project = get_project::execute(
        get_project::GetProject {
            project_id: project_id.clone(),
        },
        &mut connection,
    )
    .await
    .map_err(|error| match error {
        get_project::GetProjectError::NotFound { project_id } => {
            ListDirectoryError::ProjectNotFound { project_id }
        }
        get_project::GetProjectError::Unexpected(error) => ListDirectoryError::Unexpected {
            path: raw.clone(),
            message: error.to_string(),
        },
    })?;
    if !project.is_enabled() {
        return Err(ListDirectoryError::ProjectNotFound { project_id });
    }
    let root = project.upload_directory().resolve(project.path());
    if !path.0.starts_with(&root) {
        return Err(ListDirectoryError::OutsideUploadDirectory { path: raw });
    }
    let configured_root =
        ProjectPath::try_new(root).map_err(|error| ListDirectoryError::Unexpected {
            path: raw,
            message: error.to_string(),
        })?;
    Ok((
        path.0,
        Some(ProjectDirectorySettings {
            project_id,
            configured_root,
            mode: ProjectFileIgnoreMode::ShowAll,
            uploads: true,
        }),
    ))
}

fn directory_entry(entry: FileDirectoryEntry) -> DirectoryEntry {
    let kind = FileEntryKind::from_metadata(entry.is_symlink, entry.metadata.as_ref());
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

fn sort_entries(entries: &mut [DirectoryEntry]) {
    entries.sort_by_cached_key(entry_key);
}

fn entry_key(entry: &DirectoryEntry) -> DirectoryEntryKey {
    DirectoryEntryKey::new(entry.kind.is_directory(), &entry.name)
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
        ports::{FileMetadata, ProjectFileVisibility},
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
        query: DirectoryTarget,
        file_system: &dyn FileSystem,
    ) -> Result<DirectoryListing, ListDirectoryError> {
        let database = TestDatabase::new().await;
        list_directory::execute(
            ListDirectory {
                target: query,
                page: DirectoryPage::default(),
            },
            file_system,
            &PassThroughVisibility,
            database.pool(),
        )
        .await
    }

    #[tokio::test]
    async fn pages_have_a_total_order_and_continue_after_a_removed_entry() {
        let home = tempfile::tempdir().unwrap();
        for name in ["zeta", "alpha"] {
            std::fs::create_dir(home.path().join(name)).unwrap();
        }
        for name in ["apple", "Apple", "beta"] {
            std::fs::write(home.path().join(name), "").unwrap();
        }
        let file_system = TempFileSystem::new(home.path());
        let database = TestDatabase::new().await;
        let first = list_directory::execute(
            ListDirectory {
                target: DirectoryTarget::Home,
                page: DirectoryPage::try_new(2, None).unwrap(),
            },
            &file_system,
            &PassThroughVisibility,
            database.pool(),
        )
        .await
        .unwrap();
        let mut token = first.next_page_token;
        let mut names = first
            .entries
            .into_iter()
            .map(|entry| entry.name)
            .collect::<Vec<_>>();
        std::fs::remove_dir(home.path().join("zeta")).unwrap();
        for _ in 0..2 {
            let listing = list_directory::execute(
                ListDirectory {
                    target: DirectoryTarget::Home,
                    page: DirectoryPage::try_new(2, token.as_deref()).unwrap(),
                },
                &file_system,
                &PassThroughVisibility,
                database.pool(),
            )
            .await
            .unwrap();
            names.extend(listing.entries.into_iter().map(|entry| entry.name));
            token = listing.next_page_token;
        }
        assert_eq!(names, ["alpha", "zeta", "Apple", "apple", "beta"]);
        assert!(token.is_none());
    }

    #[tokio::test]
    async fn continuation_tokens_cannot_be_reused_for_another_directory() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("child")).unwrap();
        std::fs::write(home.path().join("file"), "").unwrap();
        let file_system = TempFileSystem::new(home.path());
        let database = TestDatabase::new().await;
        let first = list_directory::execute(
            ListDirectory {
                target: DirectoryTarget::Home,
                page: DirectoryPage::try_new(1, None).unwrap(),
            },
            &file_system,
            &PassThroughVisibility,
            database.pool(),
        )
        .await
        .unwrap();
        let result = list_directory::execute(
            ListDirectory {
                target: DirectoryTarget::AbsolutePath(
                    AbsoluteDirectoryPath::try_new(home.path().join("child").to_string_lossy())
                        .unwrap(),
                ),
                page: DirectoryPage::try_new(1, first.next_page_token.as_deref()).unwrap(),
            },
            &file_system,
            &PassThroughVisibility,
            database.pool(),
        )
        .await;
        assert!(matches!(result, Err(ListDirectoryError::InvalidPageToken)));
    }

    #[test]
    fn page_requests_reject_oversized_pages_and_malformed_tokens() {
        assert!(DirectoryPage::try_new(501, None).is_err());
        assert!(DirectoryPage::try_new(0, Some("invalid")).is_err());
        assert!(DirectoryPage::try_new(0, Some(r#"["scope",false,"../file"]"#)).is_err());
    }

    #[test]
    fn continuation_tokens_preserve_the_existing_format_and_order() {
        for token in [r#"["scope",true,"Zeta"]"#, r#"["scope",false,"Apple"]"#] {
            let cursor = DirectoryCursor::decode(token).unwrap();
            assert_eq!(cursor.encode().unwrap(), token);
        }

        let directory = DirectoryCursor::decode(r#"["scope",true,"Zeta"]"#).unwrap();
        let file = DirectoryCursor::decode(r#"["scope",false,"Apple"]"#).unwrap();
        assert!(directory.after < file.after);
        assert!(file.after < DirectoryEntryKey::new(false, "apple"));
        assert!(DirectoryEntryKey::new(false, "apple") < DirectoryEntryKey::new(false, "beta"));
    }

    #[tokio::test]
    async fn lists_home_and_sorts_directories_before_files() {
        let home = tempfile::tempdir().unwrap();
        std::fs::create_dir(home.path().join("zeta")).unwrap();
        std::fs::create_dir(home.path().join("alpha")).unwrap();
        std::fs::write(home.path().join("Apple.txt"), "apple\n").unwrap();
        std::fs::write(home.path().join("beta.md"), "# beta\n").unwrap();
        let file_system = TempFileSystem::new(home.path());

        let listing = list(DirectoryTarget::Home, &file_system).await.unwrap();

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
            DirectoryTarget::AbsolutePath(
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
            ListDirectory {
                target: DirectoryTarget::Project {
                    project_id: ProjectId::try_new("MUX").unwrap(),
                    path: AbsoluteDirectoryPath::try_new(project_root.path().to_string_lossy())
                        .unwrap(),
                },
                page: DirectoryPage::default(),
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
                kind: FileEntryKind::SymlinkDirectory,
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
                kind: FileEntryKind::Other,
                size: None,
                modified: None,
            }
        );
    }
}
