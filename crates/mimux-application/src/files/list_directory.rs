use std::{
    cmp::Reverse,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

pub use mimux_models::files::{AbsoluteDirectoryPath, AbsoluteDirectoryPathError};
use mimux_models::{
    ProjectFileIgnoreMode, ProjectId, ProjectPath, ProjectQuickReadPolicy, SessionName,
};

use super::FileEntryKind;
use crate::{
    ports::{
        FileDirectoryEntry, FileSystem, FileSystemError, FileSystemErrorKind, ProjectFileVisibility,
    },
    projects::get_project,
    terminal::quick_read::get_terminal_quick_read_policy::{self, GetTerminalQuickReadPolicy},
};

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
    /// A folder the session's terminal shows, filtered by its project's quick-read policy.
    TerminalSession {
        session_name: SessionName,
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
    pub show_hidden_files: bool,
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
    #[error("the project of {session_name} disables quick-read")]
    QuickReadDisabled { session_name: SessionName },
}

impl ListDirectoryError {
    #[must_use]
    pub fn path(&self) -> &str {
        match self {
            Self::NoHomeDirectory
            | Self::ProjectNotFound { .. }
            | Self::InvalidPageToken
            | Self::QuickReadDisabled { .. } => "",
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
    database: &impl crate::ports::app_db::AppDb,
) -> Result<DirectoryListing, ListDirectoryError> {
    let filter = EntryFilter {
        show_hidden_files: query.show_hidden_files,
        quick_read: terminal_session_policy(&query.target, database).await?,
    };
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
    let context = cursor_context(&canonical, project.as_ref(), &filter)?;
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
    raw_entries.retain(|entry| filter.offers(entry));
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
        let start = entries.partition_point(|entry| entry_key(entry) <= cursor.after);
        entries.drain(..start);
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

/// The quick-read policy of a terminal session's listing, which refuses a disabled project.
async fn terminal_session_policy(
    target: &DirectoryTarget,
    database: &impl crate::ports::app_db::AppDb,
) -> Result<Option<ProjectQuickReadPolicy>, ListDirectoryError> {
    let DirectoryTarget::TerminalSession { session_name, path } = target else {
        return Ok(None);
    };
    let policy = get_terminal_quick_read_policy::execute(
        GetTerminalQuickReadPolicy {
            session_name: session_name.clone(),
        },
        database,
    )
    .await
    .map_err(|error| ListDirectoryError::Unexpected {
        path: path.as_path().to_string_lossy().into_owned(),
        message: error.to_string(),
    })?;
    if !policy.allows_directories() {
        return Err(ListDirectoryError::QuickReadDisabled {
            session_name: session_name.clone(),
        });
    }
    Ok(Some(policy))
}

/// Which entries a listing keeps, before a project's ignore rules.
struct EntryFilter {
    show_hidden_files: bool,
    /// A terminal session's policy, which keeps subfolders and the files it allows.
    quick_read: Option<ProjectQuickReadPolicy>,
}

impl EntryFilter {
    /// Other entries, such as broken links, never pass a terminal session's policy.
    fn offers(&self, entry: &FileDirectoryEntry) -> bool {
        (self.show_hidden_files || !entry.name.starts_with('.'))
            && self.quick_read.as_ref().is_none_or(|policy| {
                entry.metadata.as_ref().is_some_and(|metadata| {
                    metadata.is_dir || (metadata.is_file && policy.allows(Path::new(&entry.name)))
                })
            })
    }
}

fn cursor_context(
    canonical: &Path,
    project: Option<&ProjectDirectorySettings>,
    filter: &EntryFilter,
) -> Result<String, ListDirectoryError> {
    let project = project.map(|project| {
        (
            project.project_id.as_ref(),
            project.configured_root.as_path(),
            project.mode.as_str(),
            project.uploads,
        )
    });
    let show_hidden_files = filter.show_hidden_files;
    // Listings without a quick-read policy keep the context their earlier tokens carry.
    match &filter.quick_read {
        None => serde_json::to_string(&(canonical, show_hidden_files, project)),
        Some(policy) => {
            let extensions = policy
                .extensions()
                .as_slice()
                .iter()
                .map(mimux_models::ViewableFileExtension::as_str);
            let policy = (policy.mode().as_str(), extensions.collect::<Vec<_>>());
            serde_json::to_string(&(canonical, show_hidden_files, project, policy))
        }
    }
    .map_err(|error| ListDirectoryError::Unexpected {
        path: canonical.to_string_lossy().into_owned(),
        message: error.to_string(),
    })
}

async fn requested_directory(
    query: DirectoryTarget,
    file_system: &dyn FileSystem,
    database: &impl crate::ports::app_db::AppDb,
) -> Result<(PathBuf, Option<ProjectDirectorySettings>), ListDirectoryError> {
    match query {
        DirectoryTarget::Home => Ok((
            file_system
                .home_dir()
                .ok_or(ListDirectoryError::NoHomeDirectory)?,
            None,
        )),
        DirectoryTarget::AbsolutePath(path) | DirectoryTarget::TerminalSession { path, .. } => {
            Ok((path.into_inner().into(), None))
        }
        DirectoryTarget::ProjectUploads { project_id, path } => {
            requested_upload_directory(project_id, path, database).await
        }
        DirectoryTarget::Project { project_id, path } => {
            let project = get_project::execute(
                get_project::GetProject {
                    project_id: project_id.clone(),
                },
                database,
            )
            .await
            .map_err(|error| match error {
                get_project::GetProjectError::NotFound { project_id } => {
                    ListDirectoryError::ProjectNotFound { project_id }
                }
                get_project::GetProjectError::Unexpected(error) => ListDirectoryError::Unexpected {
                    path: path.as_path().to_string_lossy().into_owned(),
                    message: error.to_string(),
                },
            })?;
            let configured_root = project.path().clone();
            let mode = project.file_ignore_mode();
            Ok((
                path.into_inner().into(),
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
    database: &impl crate::ports::app_db::AppDb,
) -> Result<(PathBuf, Option<ProjectDirectorySettings>), ListDirectoryError> {
    let raw = path.as_path().to_string_lossy();
    let project = get_project::execute(
        get_project::GetProject {
            project_id: project_id.clone(),
        },
        database,
    )
    .await
    .map_err(|error| match error {
        get_project::GetProjectError::NotFound { project_id } => {
            ListDirectoryError::ProjectNotFound { project_id }
        }
        get_project::GetProjectError::Unexpected(error) => ListDirectoryError::Unexpected {
            path: raw.to_string(),
            message: error.to_string(),
        },
    })?;
    if !project.is_active() {
        return Err(ListDirectoryError::ProjectNotFound { project_id });
    }
    let root = project.upload_directory().resolve(project.path());
    if !path.as_path().starts_with(&root) {
        return Err(ListDirectoryError::OutsideUploadDirectory {
            path: raw.into_owned(),
        });
    }
    let configured_root =
        ProjectPath::try_new(root).map_err(|error| ListDirectoryError::Unexpected {
            path: raw.into_owned(),
            message: error.to_string(),
        })?;
    Ok((
        path.into_inner().into(),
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
    use std::time::{Duration, UNIX_EPOCH};

    use super::*;
    use crate::ports::FileMetadata;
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

    #[test]
    fn continuation_tokens_bind_a_terminal_sessions_quick_read_policy() {
        use mimux_models::{ProjectQuickReadMode, ViewableFileExtensions};

        let context = |quick_read| {
            cursor_context(
                Path::new("/work"),
                None,
                &EntryFilter {
                    show_hidden_files: false,
                    quick_read,
                },
            )
            .unwrap()
        };
        let policy = |mode, extension: &str| {
            let extensions = ViewableFileExtensions::try_new(vec![extension.to_owned()]).unwrap();
            Some(ProjectQuickReadPolicy::new(mode, extensions))
        };
        let markdown = context(policy(ProjectQuickReadMode::Include, "md"));
        assert_eq!(context(None), r#"["/work",false,null]"#);
        assert_eq!(
            markdown,
            context(policy(ProjectQuickReadMode::Include, "md"))
        );
        for changed in [
            policy(ProjectQuickReadMode::Include, "rs"),
            policy(ProjectQuickReadMode::Exclude, "md"),
            None,
        ] {
            assert_ne!(context(changed), markdown);
        }
    }

    #[test]
    fn absolute_directory_path_rejects_relative_and_empty_values() {
        for path in ["alpha", ""] {
            assert_eq!(
                AbsoluteDirectoryPath::try_new(path.to_owned()),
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
